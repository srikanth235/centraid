//! PAIR WITH A GATEWAY FROM ITS QR (#1080 rulings 1, 8).
//!
//! The gateway's `pair` verb prints `{v: 2, gw, addrs, pin, secret, exp_ms}`.
//! The phone parses it with the gateway's own parser, dials the addresses
//! trusting only the certificate whose BLAKE3 is `pin`, checks the gateway
//! answers as `gw`, and pairs this vault with the one-use secret. What the
//! ledger keeps is everything a later contact needs and nothing it does not:
//! the addresses, the certificate's exact DER — pinned by byte equality from
//! now on, and handed to a shell whose own TLS pins it — and the bearer token.
//!
//! **The gateway is asked before anything is kept.** A destination written for
//! a gateway that never answered is a phone that believes it is paired.
//!
//! # A GATEWAY THAT ALREADY HOLDS THIS VAULT IS TAKEN OVER BY A CLAIM
//!
//! A secret admits only a vault the gateway has never seen; one it holds
//! answers `VAULT_KNOWN`. That is this phone pairing again after its ledger was
//! lost, or a vault another phone holds. Either way the phone holding the
//! vault's identity key may claim it — the claim a restore makes: read the
//! head under a read-only grant, then claim the writer epoch one past it,
//! naming that head. Any other phone writing the vault there is then refused
//! `MOVED` and freezes, which is what pairing a phone to its vault means.
//!
//! # A SUPERSEDED PHONE TAKES NOTHING OVER
//!
//! A claim makes the claiming phone's own copy the vault: its next pass sets
//! that copy's snapshot as the head, and retention then collects every file
//! the copy does not name. So a phone another phone superseded — its ledger
//! carries a `MOVED` mark, or records this gateway at a writer epoch below
//! the one the gateway answers — is refused `VAULT_MOVED` before anything is
//! claimed or cleared, and a pairing that finds the higher epoch freezes it as
//! a pass would. Its copy is older than the head by definition; claimed, it
//! would put the vault back where it was and delete what the newer phone
//! backed up (the root's simulator repro, #1080). The way back is a restore
//! from the 24 words, which starts from the gateway's head.
//!
//! # A TAKEOVER BY AN OLDER COPY IS REFUSED TOO (the sweep's F4, spec §6)
//!
//! A phone with no record of the gateway — its ledger was lost — cannot be
//! told it was superseded, and its copy can still be older than the head:
//! another phone restored the vault, wrote to it and set a newer head, and
//! this one, frozen and then stripped of its ledger, pairs again. The claim
//! would make the older copy the vault: its next pass sets its snapshot as the
//! head, and the newer phone's records leave the history. So the claim first
//! compares the head with the copy: the head's manifest says how many writes
//! (the vault's `writes` counter, which only grows) the vault had made when
//! it was taken: more than this copy has made, and the head holds writes this
//! copy never saw, so it is refused `VAULT_MOVED` and the way back is a
//! restore. A local timestamp never masks a remote head with more writes. A
//! head that holds no more writes than this copy has made is this phone's own.
//! The files the newer phone backed up are kept regardless, as long as a kept
//! snapshot names them (the exact collection in `drain::retain`).
//!
//! # THE NUMBER THE MEMBER READS ALOUD (#1029 W15-D5, the root's ruling A17)
//!
//! `safety_number_of_bytes` over the vault's identity key and the pin, both 32
//! bytes, sorted — the function the gateway's `serve` prints its digits with
//! when the pairing lands, so the two screens agree.

use std::sync::{Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::client::pkarr::{
    default_pkarr_client, pkarr_client_with_relays, resolve_short_code, resolve_short_code_mdns,
};
use centraid_gateway::client::{Client, ClientError, HeadState, generate_token};
use centraid_gateway::rules::code::Refusal;
use centraid_gateway::rules::ids::{GatewayId, Nonce, Token};
use centraid_gateway::rules::payload::{PAYLOAD_VERSION, PairPayload, PayloadError};
use centraid_gateway::rules::short_code::ShortCode;
use centraid_gateway::rules::signing::{sign_claim, sign_pair, sign_read, verify_claim};
use centraid_gateway::rules::wire::{ClaimBody, PairKind, PairRequest, ReadBody, SecretBody};
use centraid_media::sealed::{self, Class, Name as PlaneName};
use centraid_vault::Vault;
use centraid_vault::backup::state::{DeviceState, Gateway, Reach};
use centraid_vault::backup::tree::Node;

use super::{Keyring, Plane, now_ms, plane_error, wire_destination};
use crate::error::{CoreError, Result};

/// How long Pkarr short-code resolution may wait.
const SHORT_CODE_PKARR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long local mDNS short-code browsing waits.
const SHORT_CODE_MDNS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// The last code this phone resolved. A restore sends its code again with each yes the member
/// gives, and a lookup that failed there would call a good code wrong.
static RESOLVED: Mutex<Option<(ShortCode, PairPayload)>> = Mutex::new(None);

/// How far a vault copy has run: `vault.writes` and `vault.written_at`, so a phone can tell
/// whether a head holds writes its own copy never made (#1080, the sweep's F4) without opening it.
/// `head_is_ahead` compares `writes` only; `last_write_ms` records `vault.written_at` on the
/// vault's clock without masking higher `writes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct History {
    /// `vault.writes`.
    pub writes: u64,
    /// `vault.written_at`, on the vault's clock; `None` for a vault nothing has been written to
    /// (recorded for diagnostics/history without masking higher `writes` in `head_is_ahead`).
    pub last_write_ms: Option<u64>,
}

impl History {
    /// What `vault`'s `vault` row says; a file with no vault row has run nothing.
    ///
    /// # Errors
    /// The vault's refusal to read.
    pub fn of(vault: &Vault) -> Result<Self> {
        let (writes, at) = vault.read(centraid_vault::clock::writes_and_written_at)?;
        Ok(Self {
            writes: u64::try_from(writes).unwrap_or(0),
            last_write_ms: at
                .as_deref()
                .and_then(centraid_vault::clock::parse_iso_ms)
                .and_then(|at| u64::try_from(at).ok()),
        })
    }
}

/// What this phone calls itself to a gateway, which `pairings` prints.
pub const DEVICE_LABEL: &str = "phone";

/// How many times a takeover re-reads a head that moved under it.
const CLAIM_ATTEMPTS: u32 = 3;

/// Read a scanned payload, refusing what is not one before anything dials.
/// Its day is not judged here: a restore spends no secret.
///
/// # Errors
/// [`CoreError::InvalidRequest`] for text that is not a version-3 pairing
/// payload with a relay or address to reach.
pub fn parse(text: &str) -> Result<PairPayload> {
    PairPayload::parse(text).map_err(|error| CoreError::InvalidRequest {
        detail: match error {
            PayloadError::Version(version) => format!(
                "this pairing code is version {version}; this build reads the gateway's version {PAYLOAD_VERSION}"
            ),
            PayloadError::Addresses => {
                "the pairing code names neither a relay nor an address to reach".to_owned()
            }
            PayloadError::Malformed(_) => "that is not a Centraid pairing code".to_owned(),
        },
    })
}

/// The pairing the member may stop, by the number its screen gave it. The last stop stays, so one
/// that arrives before its attempt still ends it.
#[derive(Debug)]
pub(crate) struct Attempts(tokio::sync::watch::Sender<u64>);

impl Default for Attempts {
    fn default() -> Self {
        Self(tokio::sync::watch::Sender::new(0))
    }
}

impl Attempts {
    pub(crate) fn stop(&self, attempt: u64) {
        self.0.send_replace(attempt);
    }

    fn run<T>(
        &self,
        attempt: u64,
        runtime: &tokio::runtime::Handle,
        work: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let mut stopped = self.0.subscribe();
        runtime.block_on(async {
            tokio::select! {
                biased;
                Ok(_) = stopped.wait_for(|stopped| attempt != 0 && *stopped == attempt) => {
                    Err(CoreError::Cancelled { request_id: 0 })
                }
                answer = work => answer,
            }
        })
    }
}

/// Resolve an 8-character short pairing code over Pkarr and the local network at once
/// (`_centraid-pair._udp.local.`, the only way for a `--relay off` LAN); the first to find it wins.
async fn resolve_code(code: &ShortCode, pkarr_relays: Option<&[String]>) -> Result<PairPayload> {
    let now = i64::try_from(now_ms()).unwrap_or(i64::MAX);
    if let Some((_, payload)) = resolved()
        .as_ref()
        .filter(|(held, payload)| held == code && !payload.is_expired(now))
    {
        return Ok(payload.clone());
    }
    let payload = look_up(code, pkarr_relays).await?;
    *resolved() = Some((*code, payload.clone()));
    Ok(payload)
}

fn resolved() -> std::sync::MutexGuard<'static, Option<(ShortCode, PairPayload)>> {
    RESOLVED.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn look_up(code: &ShortCode, pkarr_relays: Option<&[String]>) -> Result<PairPayload> {
    let listed = async {
        let pkarr = match pkarr_relays {
            Some([]) => return None,
            Some(list) => {
                let refs: Vec<&str> = list.iter().map(String::as_str).collect();
                pkarr_client_with_relays(&refs)
            }
            None => default_pkarr_client(),
        }
        .ok()?;
        tokio::time::timeout(SHORT_CODE_PKARR_TIMEOUT, resolve_short_code(code, &pkarr))
            .await
            .ok()?
            .ok()
    };
    let nearby = {
        let code = *code;
        async move {
            tokio::task::spawn_blocking(move || {
                resolve_short_code_mdns(&code, SHORT_CODE_MDNS_TIMEOUT)
            })
            .await
            .ok()?
            .ok()?
        }
    };
    tokio::pin!(listed, nearby);
    let found = tokio::select! {
        Some(payload) = &mut listed => Some(payload),
        Some(payload) = &mut nearby => Some(payload),
        else => None,
    };
    found.ok_or(CoreError::PairingCodeNotFound)
}

/// Resolve either a JSON v3 QR payload or an 8-character short pairing code
/// (`XXXX-XXXX`).
///
/// # Errors
/// [`CoreError::InvalidRequest`] for malformed or (when `check_expiry` is true)
/// expired input; [`CoreError::Unavailable`] when a short code cannot be found.
pub(crate) async fn resolve_payload(
    raw_payload: &str,
    raw_short_code: &str,
    pkarr_relays: Option<&[String]>,
    check_expiry: bool,
) -> Result<PairPayload> {
    let trimmed_code = raw_short_code.trim();
    let trimmed_payload = raw_payload.trim();
    let payload = if !trimmed_code.is_empty() {
        let code = ShortCode::parse(trimmed_code).map_err(|_| CoreError::InvalidRequest {
            detail: "that is not a valid 8-character pairing code".to_owned(),
        })?;
        resolve_code(&code, pkarr_relays).await?
    } else if !trimmed_payload.starts_with('{')
        && let Ok(code) = ShortCode::parse(trimmed_payload)
    {
        resolve_code(&code, pkarr_relays).await?
    } else {
        parse(trimmed_payload)?
    };
    if check_expiry && payload.is_expired(i64::try_from(now_ms()).unwrap_or(i64::MAX)) {
        return Err(CoreError::PairingCodeExpired);
    }
    Ok(payload)
}

/// What a client failure is to a pairing or a restore: a gateway that did not
/// answer wants waking; one that answered and refused wants a new code; and
/// a machine that answered as another EndpointId is not the gateway the code
/// names.
pub(crate) fn pairing_error(error: ClientError) -> CoreError {
    match error {
        ClientError::Unreachable(reason) => CoreError::Unavailable {
            reason: format!("the gateway did not answer: {reason}"),
        },
        ClientError::GatewayFault => CoreError::Unavailable {
            reason: "the gateway's own store failed; try again".to_owned(),
        },
        ClientError::Untrusted => CoreError::GatewayRefused {
            reason: "the machine at that address is not the gateway that printed this code"
                .to_owned(),
        },
        ClientError::Refused(refusal) => CoreError::GatewayRefused {
            reason: refusal.code().as_str().to_owned(),
        },
        other => CoreError::Unavailable {
            reason: format!("the gateway's answer: {other}"),
        },
    }
}

/// Dial the payload's gateway over iroh authenticating its 32-byte EndpointId,
/// and check the gateway that answered is the one it names. One that did not answer has its code
/// looked up afresh next time: it may have moved.
pub(crate) async fn first_contact(payload: &PairPayload) -> Result<Client> {
    let client = Client::from_payload(payload);
    let info = client.info().await.map_err(|error| {
        let _ = resolved().take_if(|(_, held)| held == payload);
        pairing_error(error)
    })?;
    if info.gateway_id != payload.gw {
        return Err(CoreError::GatewayRefused {
            reason: format!(
                "the gateway at that address is {}, and the code names {}",
                info.gateway_id, payload.gw
            ),
        });
    }
    Ok(client)
}

/// A single-use nonce from the gateway, which every pairing kind signs (E5):
/// a recorded request cannot be replayed.
async fn nonce(client: &Client) -> Result<Nonce> {
    Ok(client.nonce().await.map_err(pairing_error)?.nonce)
}

/// A client-generated bearer token confirmed by the gateway at `epoch`.
pub(crate) struct GrantedToken {
    pub(crate) token: Token,
    pub(crate) epoch: u64,
    pub(crate) gateway_id: GatewayId,
}

fn new_token() -> Result<Token> {
    generate_token().map_err(pairing_error)
}

pub(super) fn writer_token(
    credentials: Option<&wire::WriterCredentials>,
    vault: &str,
    gateway: &str,
) -> Result<(Token, bool)> {
    if let Some(saved) = credentials.and_then(|set| {
        set.saved
            .iter()
            .find(|given| given.vault_id == vault && given.gateway_id == gateway)
    }) {
        let token = saved.token.parse().map_err(|_| CoreError::InvalidRequest {
            detail: "malformed stored gateway credential".to_owned(),
        })?;
        return Ok((token, true));
    }
    Ok((new_token()?, false))
}

fn standing_of(
    client: &Client,
    keyring: &Keyring,
    gateway: &GatewayId,
    token: Token,
    runtime: &tokio::runtime::Handle,
) -> std::result::Result<HeadState, ClientError> {
    let probe = client.sibling();
    probe.set_token(token);
    runtime.block_on(probe.head_state(&keyring.vault_id(), gateway))
}

fn existing_writer(
    client: &Client,
    keyring: &Keyring,
    gateway: &GatewayId,
    token: Token,
    runtime: &tokio::runtime::Handle,
) -> Option<HeadState> {
    let state = standing_of(client, keyring, gateway, token, runtime).ok()?;
    (state.writer == Some(token.hash()) || (state.epoch == 1 && state.writer.is_none()))
        .then_some(state)
}

/// The epoch another phone took the vault over at, when the gateway proves that with its claim.
fn proven_takeover(
    answer: &std::result::Result<HeadState, ClientError>,
    keyring: &Keyring,
    gateway: &GatewayId,
) -> Option<u64> {
    let Err(ClientError::Refused(Refusal::Moved { claim, .. })) = answer else {
        return None;
    };
    verify_claim(
        gateway,
        &keyring.vault_id(),
        claim.epoch,
        claim.head_seen.as_ref(),
        &claim.nonce,
        &claim.token_hash,
        &claim.signature,
    )
    .then_some(claim.epoch)
}

/// A read-only grant for this vault: a token at epoch 0 that reads the head
/// and never writes, signed over a fresh nonce. `None` for a vault the
/// gateway does not hold.
pub(crate) fn read_grant(
    client: &Client,
    keyring: &Keyring,
    gateway: &GatewayId,
    runtime: &tokio::runtime::Handle,
) -> Result<Option<GrantedToken>> {
    let nonce = runtime.block_on(nonce(client))?;
    let token = new_token()?;
    let token_hash = token.hash();
    let request = PairRequest {
        vault_id: keyring.vault_id(),
        label: DEVICE_LABEL.to_owned(),
        kind: PairKind::Read,
        nonce,
        token_hash,
        secret: None,
        claim: None,
        read: Some(ReadBody {
            signature: sign_read(
                keyring.vault.identity.signing(),
                gateway,
                &nonce,
                &token_hash,
            ),
        }),
    };
    match runtime.block_on(client.pair_with_token(&request, token)) {
        Ok(paired) => Ok(Some(GrantedToken {
            token,
            epoch: paired.epoch,
            gateway_id: paired.gateway_id,
        })),
        // A VAULT THE GATEWAY HAS NEVER SEEN answers as a stranger does.
        Err(ClientError::Refused(Refusal::Unauthorized)) => Ok(None),
        Err(error) => Err(pairing_error(error)),
    }
}

/// What one claim came to.
pub(crate) enum ClaimAnswer {
    /// The writer epoch moved to this phone; the token writes at it.
    Claimed(GrantedToken),
    /// The epoch or the head is not what the claim named: here is where they
    /// stand. Nothing moved.
    Conflict {
        epoch: u64,
        head: Option<centraid_gateway::rules::ids::Name>,
    },
}

/// Claim this vault's writer epoch at `gateway` at `epoch`, naming `head_seen`
/// — the head the claimer checked — signed by the vault's identity key.
pub(crate) fn try_claim(
    client: &Client,
    token: Token,
    keyring: &Keyring,
    gateway: &GatewayId,
    epoch: u64,
    head_seen: Option<centraid_gateway::rules::ids::Name>,
    runtime: &tokio::runtime::Handle,
) -> Result<ClaimAnswer> {
    if let Some(state) = existing_writer(client, keyring, gateway, token, runtime)
        && state.epoch >= epoch.saturating_sub(1)
        && state.writer == Some(token.hash())
    {
        if state.head.map(|h| h.name) != head_seen {
            return Ok(ClaimAnswer::Conflict {
                epoch: state.epoch,
                head: state.head.map(|h| h.name),
            });
        }
        client.set_token(token);
        return Ok(ClaimAnswer::Claimed(GrantedToken {
            token,
            epoch: state.epoch,
            gateway_id: *gateway,
        }));
    }
    let nonce = runtime.block_on(nonce(client))?;
    let token_hash = token.hash();
    let request = PairRequest {
        vault_id: keyring.vault_id(),
        label: DEVICE_LABEL.to_owned(),
        kind: PairKind::Claim,
        nonce,
        token_hash,
        secret: None,
        claim: Some(ClaimBody {
            epoch,
            head_seen,
            signature: sign_claim(
                keyring.vault.identity.signing(),
                gateway,
                epoch,
                head_seen.as_ref(),
                &nonce,
                &token_hash,
            ),
        }),
        read: None,
    };
    match runtime.block_on(client.pair_with_token(&request, token)) {
        Ok(paired) => Ok(ClaimAnswer::Claimed(GrantedToken {
            token,
            epoch: paired.epoch,
            gateway_id: paired.gateway_id,
        })),
        Err(ClientError::Refused(
            Refusal::EpochConflict { epoch, head } | Refusal::HeadConflict { epoch, head },
        )) => Ok(ClaimAnswer::Conflict {
            epoch,
            head: head.map(|view| view.name),
        }),
        Err(error) => Err(pairing_error(error)),
    }
}

/// The refusal a superseded phone's pairing answers: another phone holds the
/// vault at `current_epoch`, and this phone's copy is older than its head.
const fn superseded(current_epoch: u64) -> CoreError {
    CoreError::VaultMoved {
        current_epoch,
        moved_at_ms: 0,
    }
}

/// **WHETHER THE HEAD HOLDS WRITES THIS COPY NEVER MADE** (the sweep's F4, spec §6):
/// its manifest counts more writes than this copy holds (`writes > own.writes`).
/// A local timestamp never masks a remote head with more writes. A head that
/// will not open cannot be judged — and holds nothing a claim would lose — so
/// it is not newer.
fn head_is_ahead(
    client: &Client,
    keyring: &Keyring,
    head: &centraid_gateway::rules::wire::HeadView,
    own: &History,
    runtime: &tokio::runtime::Handle,
) -> Result<bool> {
    let sealed_bytes = match runtime.block_on(client.get(&keyring.vault_id(), &head.name, None)) {
        Ok(bytes) => bytes,
        Err(ClientError::Refused(Refusal::NotFound { .. })) => return Ok(false),
        Err(error) => return Err(pairing_error(error)),
    };
    let name = PlaneName::from_bytes(*head.name.as_bytes());
    let opened = sealed::open_checked(
        &keyring.backup,
        &name,
        Class::Records,
        None,
        None,
        &sealed_bytes,
    )
    .map_err(|error| error.to_string())
    .and_then(|plain| Node::decode(&plain).map_err(|error| error.to_string()))
    .and_then(|node| match node {
        Node::Root(root) => Ok(root.writes),
        _ => Err("the head is not a root".to_owned()),
    });
    match opened {
        Ok(writes) => Ok(writes > own.writes),
        Err(reason) => {
            tracing::warn!(%reason, "the gateway's head would not open; a claim cannot be judged against it");
            Ok(false)
        }
    }
}

/// Take this vault over at `gateway`: read its head under a read-only grant,
/// then claim the writer epoch one past it, naming that head — retried when
/// either moved under the claim. Answers the pairing and the head the claim
/// named, which is the head the gateway holds as this phone becomes its
/// writer.
///
/// `held` is the writer epoch this phone's token at `gateway` was minted at,
/// when its ledger records the gateway. A writer epoch above it is another
/// phone's claim since — a restore, or a takeover — and this phone's copy is
/// older than the head that phone set, so it is refused
/// [`CoreError::VaultMoved`] and nothing is claimed.
///
/// `own` is how far this phone's copy has run, when it holds one: a head that
/// holds writes the copy never made is refused the same way, claimed by
/// nobody ([`head_is_ahead`], the sweep's F4).
pub(crate) fn take_over(
    client: &Client,
    token: Token,
    keyring: &Keyring,
    gateway: &GatewayId,
    held: Option<u64>,
    own: Option<&History>,
    runtime: &tokio::runtime::Handle,
) -> Result<(GrantedToken, Option<centraid_gateway::rules::ids::Name>)> {
    let Some(grant) = read_grant(client, keyring, gateway, runtime)? else {
        return Err(CoreError::GatewayRefused {
            reason: "the gateway does not hold this vault".to_owned(),
        });
    };
    client.set_token(grant.token);
    for _ in 0..CLAIM_ATTEMPTS {
        let state = runtime
            .block_on(client.head_state(&keyring.vault_id(), gateway))
            .map_err(pairing_error)?;
        let epoch = state.epoch;
        if held.is_some_and(|mine| epoch > mine) {
            return Err(superseded(epoch));
        }
        if let (Some(head), Some(own)) = (state.head.as_ref(), own)
            && head_is_ahead(client, keyring, head, own, runtime)?
        {
            return Err(superseded(epoch));
        }
        let head = state.head.map(|head| head.name);
        match try_claim(
            client,
            token,
            keyring,
            gateway,
            epoch.saturating_add(1),
            head,
            runtime,
        )? {
            ClaimAnswer::Claimed(paired) => return Ok((paired, head)),
            ClaimAnswer::Conflict { .. } => {}
        }
    }
    Err(CoreError::GatewayRefused {
        reason: "the vault's head kept moving at the gateway; pair again".to_owned(),
    })
}

/// **Redeem the pairing payload the member scanned** (`pair_phone`).
///
/// # Errors
/// [`CoreError::Cancelled`] for an attempt the member stopped before its code was sent;
/// [`CoreError::InvalidRequest`] for a payload that is not one or has
/// expired; [`CoreError::Unavailable`] for a core with no vault keys, or a
/// gateway that did not answer; [`CoreError::GatewayRefused`] for a gateway
/// that answered and refused, or a machine that is not the gateway the code
/// names.
///
/// `start_record_over` puts a damaged record aside, once the gateway has answered.
pub fn pair(
    plane: &Plane,
    keyring: Option<&Keyring>,
    own: Option<&History>,
    request: &wire::PairRequest,
    runtime: &tokio::runtime::Handle,
    start_record_over: &dyn Fn() -> Result<()>,
) -> Result<wire::PairResponse> {
    let payload = plane.pairing().run(
        request.attempt,
        runtime,
        resolve_payload(
            &request.payload,
            &request.short_code,
            plane.pkarr_relays(),
            true,
        ),
    )?;
    let Some(keyring) = keyring else {
        return Err(CoreError::Unavailable {
            reason: "this core holds no vault keys, so it cannot pair a vault; open it with a seed"
                .to_owned(),
        });
    };
    // A SUPERSEDED PHONE PAIRS NOTHING (the module header's "superseded").
    // Asked of the ledger before anything is dialled, claimed or cleared:
    // clearing this gateway's row below would clear the mark that freezes it.
    let gateway_hex = payload.gw.hex();
    // AT THIS GATEWAY (E4): a takeover another gateway proved says nothing of
    // this one, whose own claim decides.
    let before = match plane
        .state()
        .and_then(|ledger| ledger.gateway(&gateway_hex).map_err(plane_error))
    {
        Err(error) if plane.blames_the_record(&error) => None,
        read => read?,
    };
    if let Some(epoch) = before.as_ref().and_then(Gateway::superseded) {
        return Err(superseded(epoch));
    }
    let damaged = plane.record_damaged();
    let slot = if damaged {
        0
    } else {
        super::allocate_discovery_slot(&*plane.state()?, Some(&gateway_hex))?
    };
    let (secret_token, durable) = writer_token(
        request.credentials.as_ref(),
        &keyring.vault_hex(),
        &gateway_hex,
    )?;
    if !durable {
        return Ok(wire::PairResponse {
            credentials_to_store: vec![wire::GatewayToken {
                vault_id: keyring.vault_hex(),
                gateway_id: gateway_hex,
                token: secret_token.hex(),
            }],
            ..Default::default()
        });
    }
    let held = before.map(|row| row.epoch);
    // THE SECRET PROVES NOTHING ALONE (E7): the vault key signs it with the
    // gateway's id and a fresh nonce, so a photograph of the code cannot
    // admit somebody else's vault id.
    let (client, nonce) = plane.pairing().run(request.attempt, runtime, async {
        let client = first_contact(&payload).await?;
        let nonce = nonce(&client).await?;
        Ok((client, nonce))
    })?;
    let secret_token_hash = secret_token.hash();
    let secret = PairRequest {
        vault_id: keyring.vault_id(),
        label: DEVICE_LABEL.to_owned(),
        kind: PairKind::Secret,
        nonce,
        token_hash: secret_token_hash,
        secret: Some(SecretBody {
            secret: payload.secret,
            signature: sign_pair(
                keyring.vault.identity.signing(),
                &payload.gw,
                &payload.secret,
                &nonce,
                &secret_token_hash,
            ),
        }),
        claim: None,
        read: None,
    };
    let row = |gateway_id: String, epoch: u64, now: u64| {
        Gateway::paired(
            gateway_id,
            payload.addrs.clone(),
            payload.relay.clone(),
            payload
                .relay_custom
                .unwrap_or_else(|| super::is_custom_relay_url(payload.relay.as_deref())),
            label_of(&payload),
            epoch,
            now,
        )
    };
    let freeze = |epoch: u64| -> Result<CoreError> {
        if damaged {
            start_record_over()?;
        }
        let ledger = plane.state()?;
        if damaged {
            ledger
                .add_gateway(&row(gateway_hex.clone(), epoch.saturating_sub(1), now_ms()))
                .map_err(plane_error)?;
        }
        if ledger.gateway(&gateway_hex).map_err(plane_error)?.is_some() {
            ledger
                .set_reach(&gateway_hex, Reach::Moved, Some(epoch), now_ms())
                .map_err(plane_error)?;
        }
        Ok(superseded(epoch))
    };
    // A PHONE WITHOUT ITS RECORD can still hold the token it wrote with, and the gateway knows
    // what became of that one.
    if held.is_none()
        && let Some(saved) = plane.tokens().get(&gateway_hex).copied()
        && let Some(epoch) = proven_takeover(
            &standing_of(&client, keyring, &payload.gw, saved, runtime),
            keyring,
            &payload.gw,
        )
    {
        return Err(freeze(epoch)?);
    }
    let existing = existing_writer(&client, keyring, &payload.gw, secret_token, runtime);
    let (paired, head) = if let Some(state) = existing {
        client.set_token(secret_token);
        if let (Some(head), Some(own)) = (&state.head, own)
            && head_is_ahead(&client, keyring, head, own, runtime)?
        {
            return Err(superseded(state.epoch));
        }
        (
            GrantedToken {
                token: secret_token,
                epoch: state.epoch,
                gateway_id: payload.gw,
            },
            state.head.map(|h| h.name),
        )
    } else {
        match runtime.block_on(client.pair_with_token(&secret, secret_token)) {
            // A SECRET ADMITS ONLY A VAULT THE GATEWAY HOLDS NOTHING OF: no head.
            Ok(paired) => (
                GrantedToken {
                    token: secret_token,
                    epoch: paired.epoch,
                    gateway_id: paired.gateway_id,
                },
                None,
            ),
            Err(ClientError::Refused(Refusal::VaultKnown)) => {
                match take_over(
                    &client,
                    secret_token,
                    keyring,
                    &payload.gw,
                    held,
                    own,
                    runtime,
                ) {
                    Err(CoreError::VaultMoved { current_epoch, .. }) => {
                        return Err(freeze(current_epoch)?);
                    }
                    taken => taken?,
                }
            }
            Err(error) => {
                return Err(pairing_error(error));
            }
        }
    };
    let token: Token = paired.token;
    let mut held_tokens = plane.tokens();
    held_tokens.insert(gateway_hex.clone(), token);
    plane.set_tokens(held_tokens);
    let gateway_id = paired.gateway_id.hex();
    let now = now_ms();
    let mut destination = row(gateway_id.clone(), paired.epoch, now);
    destination.reach_ms = Some(now);
    destination.discovery_slot = Some(slot);
    destination.discovery_dirty = true;
    destination.writer_token = Some(*token.hash().as_bytes());
    if damaged {
        start_record_over()?;
    }
    let ledger = plane.state()?;
    // A PAIRING STARTS THIS GATEWAY'S RECORD OVER (#1080, the sweep's B3 and
    // R-1080-C17).
    ledger.remove_gateway(&gateway_id).map_err(plane_error)?;
    ledger.add_gateway(&destination).map_err(plane_error)?;
    if let Some(head_name) = head {
        // THE BACKUP ALREADY THERE STAYS WHOLE until this phone's own is complete
        // ([`let_go`]): it may be the only good one.
        ledger
            .pin_checkpoint(
                &gateway_id,
                &PlaneName::from_bytes(*head_name.as_bytes()),
                i64::try_from(now).unwrap_or(i64::MAX),
            )
            .map_err(plane_error)?;
        match super::link::GatewayStore::for_gateway(
            &destination,
            token,
            keyring.vault.identity.signing(),
            runtime,
        ) {
            Ok(store) => {
                let root_name = PlaneName::from_bytes(*head_name.as_bytes());
                let stores: [&dyn centraid_vault::backup::store::Store; 1] = [&store];
                match centraid_vault::backup::restore::Restore::open(
                    &keyring.backup,
                    &stores,
                    &root_name,
                ) {
                    Ok(restore) => {
                        restore.cache_range_metadata(&ledger).map_err(plane_error)?;
                    }
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            gateway = %gateway_id,
                            "standing head did not open during re-pair"
                        );
                    }
                }
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    gateway = %gateway_id,
                    "gateway store did not open during re-pair"
                );
            }
        }
    }
    plane.set_snapshot_owed(true);
    plane.set_tokens({
        let mut held = plane.tokens();
        held.insert(gateway_id.clone(), token);
        held
    });
    plane.with_contact(super::link::Contact::try_now);
    super::sync_dirty_discovery_slots(plane, keyring, &ledger, runtime);
    Ok(wire::PairResponse {
        credentials_to_store: Vec::new(),
        safety_number: safety_number(keyring, &payload.gw),
        destination: Some(wire_destination(&destination)),
        tokens: vec![wire::GatewayToken {
            vault_id: keyring.vault_hex(),
            gateway_id,
            token: token.hex(),
        }],
    })
}

/// The gateway holds a complete backup of this phone's own: the one a pairing found there is kept
/// like any other from now on, and a damaged record set aside is no longer wanted.
pub(crate) fn let_go(plane: &Plane, ledger: &DeviceState, gateway_id: &str) -> Result<()> {
    if !ledger
        .pinned_checkpoints(gateway_id)
        .map_err(plane_error)?
        .is_empty()
    {
        ledger.unpin_paired(gateway_id).map_err(plane_error)?;
    }
    DeviceState::drop_asides(&plane.state_path()).map_err(plane_error)
}

/// The digits a member compares with the gateway's terminal.
pub(crate) fn safety_number(keyring: &Keyring, gateway_id: &GatewayId) -> String {
    centraid_identity::safety_number_of_bytes(
        keyring.vault.identity.public().as_bytes(),
        gateway_id.as_bytes(),
    )
    .grouped()
}

/// What a destination is called on this phone: the gateway's configured label
/// (`--name` or clean hostname) when the payload carries one, else the host of
/// the first address the code names — `laptop.local`, `192.168.1.20` — else
/// the short prefix of its gateway id.
pub(crate) fn label_of(payload: &PairPayload) -> String {
    if let Some(label) = payload
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return label.to_owned();
    }
    payload
        .addrs
        .first()
        .map(|addr| {
            addr.rsplit_once(':')
                .map_or(addr.as_str(), |(host, _)| host)
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_owned()
        })
        .unwrap_or_else(|| payload.gw.hex()[..8].to_owned())
}
