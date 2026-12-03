//! **BRING EVERY VAULT BACK FROM 24 WORDS** (#1029 §5, #1080, "Restore").
//!
//! The input is the phrase — or the seed it becomes, for a phone the
//! platform's synchronised keychain handed the seed and no words (#1047,
//! Q-1047-18) — and the pairing payload of the gateway to restore from. F2 is
//! held structurally: there is no vault id here, no key and no path on the
//! lost phone, and no index the shell chose.
//!
//! # HOW A PHONE LEARNS WHICH VAULTS EXIST, WITH NO ACCOUNT AND NO LISTING
//!
//! A vault's identity public key IS its id, and the gateway files everything
//! under it, so a restoring phone **derives candidates by index and asks the
//! gateway about each one**, gap-limited. The ask is a read-only grant: the
//! claim preimage at epoch 0, signed by the candidate's identity key. A gateway
//! that holds the vault grants a token that reads and never writes; one that
//! does not answers as it answers a stranger, and the index is a miss. The
//! gateway learns nothing it did not hold, and links no vault to another.
//!
//! # FETCH, CHECK, AND ONLY THEN CLAIM (#1047 R3, M1, L1)
//!
//! Under the read grant the phone reads the head, fetches the snapshot it
//! names and rebuilds the file — every range opened and checked against its
//! name, then `db_hash`, `integrity_check` and the census, and the file opened
//! through the forward-only ladder (`backup::restore`). **Every vault checks
//! before any writer epoch moves**: one that will not refuses the restore and
//! leaves every vault, and the new phone's directory, as it found them. Then
//! each vault is claimed at the writer epoch plus one, **naming the head it
//! checked**: if the old phone set a new head in between, the gateway refuses
//! the claim and nothing moves; the phone fetches and checks the new head and
//! claims again. The old phone's next write is then refused `MOVED`, and it
//! freezes — which is what restoring means.
//!
//! A claim can still fail after an earlier one landed (the gateway dropped, or
//! refused). The claimed vaults are answered and adopted; each one that was
//! not is named in `RestoreResponse.unclaimed`, its file removed and its
//! writer still the old phone. A claimed vault is never dropped.
//!
//! # WHAT A CLAIMED VAULT LEAVES BESIDE ITSELF
//!
//! The gateway, its certificate and the write token go in the restored vault's
//! own ledger, with the restored snapshot recorded as the head this phone now
//! continues: the first pass compares-and-sets from it. Every derivative comes
//! back in `fetch` bundles, so the grid is whole the moment the vault opens;
//! originals stay on the gateway until the rule or a tap brings one back
//! (`fetch_original`).
//!
//! # A VAULT THAT STAYED, ASKED FOR AGAIN (R-1047-R6)
//!
//! `RestoreRequest.indices` names the indices an earlier restore answered as
//! `unclaimed`, and the scan then visits exactly those.
//!
//! # THE SAME PHONE (#1173, item 22)
//!
//! **A vault this phone already holds is replaced, not skipped.** Its directory
//! has a `vault.db` that is an older copy of the head the gateway holds; the
//! restore lays the head down beside it, checks it and claims it like any other,
//! and then the held file, its WAL and its ledger give way to the restored
//! ones. There is no other phone to hand the vault to, so nothing is frozen and
//! no "moved to your other phone" is recorded: that marker is only for a real
//! move, where a claim from another directory supersedes a phone that is not
//! this one. A held vault the gateway holds no head for is left as it is, and so is one whose copy is
//! the **newer**: a copy that ran writes its backup lacks is answered as unclaimed, never
//! replaced. While the restored file is adopted the held one is set aside out of the name
//! `vault.db` (and put back if the adoption fails), so a crash never leaves an older file under
//! the name beside a ledger that already names the restored head.
//!
//! # A VAULT IS NAMED `vault.db` ONLY ONCE IT IS CLAIMED AND KEPT
//!
//! A vault is laid down and checked as `vault.db.restoring`, and renamed to
//! `vault.db` last, after its claim landed and its ledger records the
//! gateway, the token and the head. So a restore the phone did not live to
//! finish — killed between the check and the claim, or after the claim and
//! before the ledger — leaves nothing that reads as a held vault: the next
//! restore lays it down and claims it again, rather than skipping a vault no
//! gateway backs up while the old phone goes on as its writer.
//!
//! # SINGLE-VAULT RESTORE (R1)
//!
//! v0 holds one vault per phone at index 0, so restore probes index 0 directly
//! (or the explicit indices named in `RestoreRequest.indices`).

use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::client::Client;
use centraid_gateway::rules::ids::{GatewayId, Name as WireName};
use centraid_gateway::rules::payload::PairPayload;
use centraid_media::sealed::Name;
use centraid_vault::Vault;
use centraid_vault::backup::PlaneError;
use centraid_vault::backup::restore::{Restore, RestoreError};
use centraid_vault::backup::state::{Device, Gateway};
use centraid_vault::backup::store::StoreError;
use centraid_vault::backup::tree::{self, LineageOrder, Root};

use super::link::GatewayStore;
use super::pair::{self, ClaimAnswer, GrantedToken};
use super::{Keyring, Plane, now_ms, plane_error};
use crate::error::{CoreError, Result};

/// What a vault is called while it is laid down, checked and claimed: never
/// `vault.db`, which is a vault this phone holds (the module header).
const RESTORING: &str = "vault.db.restoring";

/// What a vault this phone holds is called in its directory.
const HELD: &str = "vault.db";

/// How many times a claimed vault is adopted before it is answered as claimed and unfinished.
/// The claim is already on the gateway, so this is retried rather than given up on at once.
const ADOPT_ATTEMPTS: u32 = 2;

/// How many times one vault's claim is tried when the epoch or the head moved
/// under it. A vault still moving after this is being fought over, which is
/// for the member to see rather than for a loop to win.
const CLAIM_ATTEMPTS: u32 = 3;

/// **Bring every vault back.**
///
/// # Errors
/// [`CoreError::InvalidRequest`] for words that are not 24 valid BIP-39 words
/// (refused before anything is derived), a seed that is not 64 bytes, both, or
/// a missing or unreadable pairing payload. [`CoreError::Unavailable`] when the
/// gateway cannot be reached. [`CoreError::Invariant`] (`INTERNAL`) when any
/// snapshot the gateway holds would not open, rebuild or pass its checks — no
/// writer epoch has moved and nothing is left on disk.
/// [`CoreError::GatewayRefused`] (`UNAUTHORIZED`) when the gateway answered
/// and no claim landed at all. A refusal after some claim landed is not an
/// error: it is `RestoreResponse.unclaimed`.
pub fn run(
    vault_file: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
) -> Result<wire::RestoreResponse> {
    run_observed(vault_file, request, runtime, &mut |_| {})
}

/// [`run`], calling `before_claim` with a vault's index just before each of
/// its claims is sent.
///
/// The product calls [`run`]. This exists because the window it opens —
/// between the check and the claim, where the old phone can still set a head
/// — cannot be timed from outside, and the rule that a head moving in it moves
/// no writer epoch (#1047 L1) is one a test has to drive rather than wait for.
///
/// # Errors
/// As [`run`].
pub fn run_observed(
    vault_file: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    before_claim: &mut dyn FnMut(u32),
) -> Result<wire::RestoreResponse> {
    run_controlled(
        vault_file,
        request,
        runtime,
        before_claim,
        &mut |_| {},
        None,
        None,
        None,
    )
}

/// [`run_observed`] that also calls `after_claim` once a claim has landed and before it is
/// adopted: the window in which a failure must not forget a vault the gateway already moved.
///
/// # Errors
/// As [`run`].
pub fn run_hooked(
    vault_file: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    before_claim: &mut dyn FnMut(u32),
    after_claim: &mut dyn FnMut(u32),
) -> Result<wire::RestoreResponse> {
    run_controlled(
        vault_file,
        request,
        runtime,
        before_claim,
        after_claim,
        None,
        None,
        None,
    )
}

pub(crate) fn run_cancellable(
    vault_file: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: crate::handle::Cancellation,
    pkarr_relays: Option<&[String]>,
) -> Result<wire::RestoreResponse> {
    run_controlled(
        vault_file,
        request,
        runtime,
        &mut |_| {},
        &mut |_| {},
        Some(cancellation),
        None,
        pkarr_relays,
    )
}

/// **RESTORE OVER A VAULT THAT FAILED TO OPEN AS DAMAGED** (#1191, decision 35): the core that
/// runs it holds no vault and never opened `damaged`. The restore replaces only that vault's
/// file, by an atomic rename and only after its snapshot checked; until then `damaged` is
/// byte-for-byte untouched, and so is every healthy vault the phone holds.
///
/// # Errors
/// As [`run`].
pub(crate) fn run_over_damaged(
    damaged: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<crate::handle::Cancellation>,
    pkarr_relays: Option<&[String]>,
    before_claim: &mut dyn FnMut(u32),
) -> Result<wire::RestoreResponse> {
    let dir = damaged.parent().unwrap_or_else(|| Path::new("."));
    let root = dir.parent().unwrap_or_else(|| Path::new("."));
    run_controlled(
        &root.join(crate::config::FRONT_FILE),
        request,
        runtime,
        before_claim,
        &mut |_| {},
        cancellation,
        Some(dir),
        pkarr_relays,
    )
}

/// [`run_over_damaged`] for a test that drives the window before a claim.
///
/// # Errors
/// As [`run`].
#[doc(hidden)]
pub fn run_over_damaged_observed(
    damaged: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    before_claim: &mut dyn FnMut(u32),
) -> Result<wire::RestoreResponse> {
    run_over_damaged(damaged, request, runtime, None, None, before_claim)
}

/// A candidate backup gateway discovered from a scanned payload, a `CD2` Pkarr
/// slot, or a `Directory` v2 entry.
#[derive(Clone)]
struct Candidate {
    payload: PairPayload,
    relay_custom: bool,
    label: String,
    slot: Option<u8>,
}

/// Resolve all active `CD2` blind Pkarr discovery slots (`0..8`) for `seed`
/// and `indices`, deduplicated by `GatewayId` (newest `updated_ms` wins).
fn discover_slot_candidates(
    seed: &centraid_identity::Seed,
    indices: &[u32],
    pkarr_relays: Option<&[String]>,
    runtime: &tokio::runtime::Handle,
) -> Vec<Candidate> {
    use centraid_gateway::client::pkarr::{
        default_pkarr_client, pkarr_client_with_relays, resolve_all_discovery_slots,
    };
    use centraid_gateway::rules::ids::Secret;
    use centraid_gateway::rules::payload::PAYLOAD_VERSION;

    if matches!(pkarr_relays, Some([])) {
        return Vec::new();
    }
    let pkarr = match pkarr_relays {
        Some(list) => {
            let refs: Vec<&str> = list.iter().map(String::as_str).collect();
            pkarr_client_with_relays(&refs)
        }
        None => default_pkarr_client(),
    };
    let Ok(pkarr) = pkarr else {
        return Vec::new();
    };

    let target_indices: Vec<u32> = if indices.is_empty() {
        vec![0]
    } else {
        indices.to_vec()
    };

    let mut by_gw: std::collections::BTreeMap<String, (i64, Candidate)> =
        std::collections::BTreeMap::new();
    for index in target_indices {
        let Ok(keys) = centraid_identity::derive::restore_vault_keys(seed, index) else {
            continue;
        };
        let keyring = Keyring::of(keys);
        let k_backup = *keyring.backup.k_backup();
        let resolved = runtime.block_on(async {
            tokio::time::timeout(
                std::time::Duration::from_secs(10),
                resolve_all_discovery_slots(&k_backup, &pkarr),
            )
            .await
        });
        if let Ok(Ok(slots)) = resolved {
            for slot in slots {
                if !slot.active {
                    continue;
                }
                let gw_hex = slot.gw.hex();
                let payload = PairPayload {
                    relay_custom: Some(slot.relay_custom),
                    v: PAYLOAD_VERSION,
                    gw: slot.gw,
                    relay: slot.relay,
                    addrs: slot.addrs,
                    secret: Secret::from_bytes([0; 16]),
                    exp_ms: 0,
                    label: None,
                };
                let label = pair::label_of(&payload);
                let candidate = Candidate {
                    payload,
                    relay_custom: slot.relay_custom,
                    label,
                    slot: Some(slot.slot),
                };
                match by_gw.get(&gw_hex) {
                    Some((prev_ms, _)) if *prev_ms >= slot.updated_ms => {}
                    _ => {
                        by_gw.insert(gw_hex, (slot.updated_ms, candidate));
                    }
                }
            }
        }
    }
    by_gw
        .into_values()
        .map(|(_, candidate)| candidate)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn run_controlled(
    vault_file: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    before_claim: &mut dyn FnMut(u32),
    after_claim: &mut dyn FnMut(u32),
    cancellation: Option<crate::handle::Cancellation>,
    only: Option<&Path>,
    pkarr_relays: Option<&[String]>,
) -> Result<wire::RestoreResponse> {
    if let Some(stop) = &cancellation {
        stop.check()?;
    }
    let seed = seed_of(request)?;
    let mut candidates = discover_slot_candidates(&seed, &request.indices, pkarr_relays, runtime);
    if !request.payload.trim().is_empty() {
        let payload = pair::resolve_payload(&request.payload, "", pkarr_relays, runtime, false)?;
        let matching = candidates
            .iter()
            .position(|c| c.payload.gw == payload.gw)
            .map(|at| candidates.remove(at));
        candidates.insert(
            0,
            Candidate {
                relay_custom: matching.as_ref().map_or_else(
                    || {
                        payload
                            .relay_custom
                            .unwrap_or_else(|| super::is_custom_relay_url(payload.relay.as_deref()))
                    },
                    |c| c.relay_custom,
                ),
                slot: matching.and_then(|c| c.slot),
                label: pair::label_of(&payload),
                payload,
            },
        );
    }
    let mut error = None;
    let first =
        candidates.iter().enumerate().find_map(|(at, candidate)| {
            match pair::first_contact(&candidate.payload, runtime) {
                Ok(client) => Some((at, client)),
                Err(why) => {
                    error = Some(why);
                    None
                }
            }
        });
    let (at, client) = first.ok_or_else(|| error.unwrap_or_else(|| CoreError::Unavailable {
        reason: "no backup gateway was found for these 24 words; scan a gateway's pairing code or check your connection".to_owned(),
    }))?;
    let primary_candidate = candidates.remove(at);
    let extra_candidates = candidates;
    let payload = primary_candidate.payload.clone();
    let root = vault_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    // A STOP IS WATCHED WHILE A CALL WAITS, and every question about an index (the read grant
    // included) is bounded by the client's own header and idle limits.
    client.set_stop(cancellation.clone().map(|held| {
        std::sync::Arc::new(move || held.check().is_err()) as centraid_gateway::client::Stop
    }));
    let scan = Scan {
        recovery_seed: &seed,
        open: vault_file,
        payload: &payload,
        relay_custom: primary_candidate.relay_custom,
        slot: primary_candidate.slot,
        extra_candidates: &extra_candidates,
        client: &client,
        runtime,
        cancellation,
        use_older: request.use_older,
        only,
        minted: std::cell::RefCell::new(Vec::new()),
        left: std::cell::RefCell::new(Vec::new()),
    };

    // FIRST, EVERY VAULT IS FETCHED, LAID DOWN AND CHECKED — and no writer
    // epoch moves (#1047 M1). One that will not check refuses the restore,
    // and every vault already laid down goes with it.
    let mut staged: Vec<Staged> = Vec::new();
    // A held copy that ran writes its backup lacks is left as it is, and answered as such.
    let mut newer: Vec<wire::UnclaimedVault> = Vec::new();
    // Vaults whose newest backup will not open and an older one does, offered and not restored.
    let mut offers: Vec<wire::OlderOffer> = Vec::new();
    let mut visit = |index: u32| -> Result<bool> {
        let keyring = centraid_identity::derive::restore_vault_keys(&seed, index)
            .map(Keyring::of)
            .map_err(|error| CoreError::InvalidRequest {
                detail: format!("index {index} will not derive: {error}"),
            });
        let found = keyring.and_then(|keyring| {
            scan.checkpoint()?;
            // A VAULT THIS PHONE ALREADY HOLDS IS A HIT FOR THE GAP, and when
            // the gateway holds a head for it too, the restore replaces the
            // copy (the module header, "the same phone").
            let held = vault_dir(&root, &keyring).join(HELD).exists();
            // OVER A DAMAGED VAULT, ONLY THAT ONE IS LOOKED AT: a healthy vault this phone holds
            // is a hit for the gap and is never touched (decision 35).
            if let Some(only) = scan.only
                && vault_dir(&root, &keyring) != only
            {
                return Ok(held);
            }
            let vault_id = keyring.vault_hex();
            scan.check(keyring, &root, index)
                .map(|checked| match checked {
                    Checked::Miss => held,
                    Checked::Staged(one) => {
                        staged.push(*one);
                        true
                    }
                    Checked::Offer {
                        newest_ms,
                        offered_ms,
                    } => {
                        offers.push(wire::OlderOffer {
                            index,
                            vault_id,
                            newest_taken_at_ms: newest_ms,
                            offered_taken_at_ms: offered_ms,
                            device: pair::label_of(&payload),
                        });
                        true
                    }
                    Checked::HeldIsNewer => {
                        newer.push(wire::UnclaimedVault {
                            index,
                            vault_id,
                            reason: "this phone's copy is newer than its backup".to_owned(),
                            claimed: false,
                        });
                        true
                    }
                })
        });
        found
            .map_err(|error| scan.checkpoint().err().unwrap_or(error))
            .inspect_err(|_| staged.iter().for_each(Staged::forget))
    };
    let mut gap_scanned = 0_u32;
    if request.indices.is_empty() {
        if !visit(0)? {
            gap_scanned = 1;
        }
    } else {
        let named: std::collections::BTreeSet<u32> = request.indices.iter().copied().collect();
        for index in named {
            visit(index)?;
        }
    }

    // AN OFFER UNANSWERED CLAIMS NOTHING: the member decides, and a second restore with
    // `use_older` takes the older backup. What was laid down for the other vaults goes.
    if !offers.is_empty() {
        staged.iter().for_each(Staged::forget);
        return Ok(wire::RestoreResponse {
            vaults: Vec::new(),
            gap_scanned,
            unclaimed: Vec::new(),
            older_offers: offers,
            tokens: Vec::new(),
            unproven_newest: Vec::new(),
            credentials_to_store: Vec::new(),
        });
    }

    // A RESTORE THAT CANNOT PROVE IT HOLDS THE NEWEST CLAIMS NOTHING (E8): the member is told
    // which backup it found and decides. A second restore with `confirm_unproven` goes ahead
    // with the greatest head it could verify.
    let unproven: Vec<wire::UnprovenNewest> = staged
        .iter()
        .filter_map(|one| one.unproven.clone())
        .collect();
    if !unproven.is_empty() && !request.confirm_unproven {
        staged.iter().for_each(Staged::forget);
        return Ok(wire::RestoreResponse {
            vaults: Vec::new(),
            gap_scanned,
            unclaimed: Vec::new(),
            older_offers: Vec::new(),
            tokens: Vec::new(),
            unproven_newest: unproven,
            credentials_to_store: Vec::new(),
        });
    }

    let mut prepare = Vec::new();
    for one in &mut staged {
        let vault = one.keyring.vault_hex();
        let gateways = std::iter::once(one.gateway.hex())
            .chain(one.others.iter().map(|other| other.payload.gw.hex()))
            .chain(one.unreached.iter().map(|other| other.gateway_id.clone()));
        for gateway in gateways {
            let (token, saved) =
                pair::writer_token(request.credentials.as_ref(), &vault, &gateway)?;
            one.writer_tokens.insert(gateway.clone(), token);
            if !saved {
                prepare.push(wire::GatewayToken {
                    vault_id: vault.clone(),
                    gateway_id: gateway,
                    token: token.hex(),
                });
            }
        }
    }
    if !prepare.is_empty() {
        staged.iter().for_each(Staged::forget);
        return Ok(wire::RestoreResponse {
            credentials_to_store: prepare,
            ..Default::default()
        });
    }

    // ONLY THEN, THE CLAIMS. A claim that fails after an earlier one landed
    // cannot take that one back, so the claimed vaults are answered and the
    // rest named.
    let mut vaults = Vec::new();
    let left_alone = newer.len();
    let mut unclaimed = std::mem::take(&mut newer);
    let mut first_refusal = None;
    for mut one in staged {
        match scan.claim(&mut one, before_claim, after_claim) {
            Ok(restored) => vaults.push(restored),
            // THE CLAIM LANDED AND ADOPTING FAILED: the old phone is frozen already, so this
            // phone keeps the checked file and says the vault was claimed. A second restore
            // names it again and finishes it.
            Err(ClaimFailure::Adopt(error)) => {
                // NOT A REFUSAL: a claim that landed is answered, never returned as an error.
                unclaimed.push(wire::UnclaimedVault {
                    index: one.index,
                    vault_id: one.keyring.vault_hex(),
                    reason: error.to_string(),
                    claimed: true,
                });
            }
            Err(ClaimFailure::Claim(error)) => {
                let error = scan.checkpoint().err().unwrap_or(error);
                one.forget();
                unclaimed.push(wire::UnclaimedVault {
                    index: one.index,
                    vault_id: one.keyring.vault_hex(),
                    reason: error.to_string(),
                    claimed: false,
                });
                first_refusal.get_or_insert(error);
            }
        }
    }
    unclaimed.extend(scan.left.take());
    if vaults.is_empty()
        && left_alone == 0
        && let Some(error) = first_refusal
    {
        return Err(error);
    }
    Ok(wire::RestoreResponse {
        vaults,
        gap_scanned,
        // NOTHING IS MINTED (#1080): the gateway admits the restored phone by
        // the token its claim answered, which the restored vault's ledger
        // keeps, so the response carries no device secret (field 3 reserved).
        unclaimed,
        older_offers: Vec::new(),
        tokens: scan.minted.take(),
        unproven_newest: Vec::new(),
        credentials_to_store: Vec::new(),
    })
}

/// THE WORDS OR THE SEED, AND EXACTLY ONE (#1047, Q-1047-18). No refusal
/// quotes a word or a byte of either.
fn seed_of(request: &wire::RestoreRequest) -> Result<centraid_identity::Seed> {
    match (request.phrase.trim(), request.seed.as_deref()) {
        ("", Some(bytes)) => {
            let raw: [u8; 64] = bytes.try_into().map_err(|_| CoreError::InvalidRequest {
                detail: format!("a seed is 64 bytes, and this one is {}", bytes.len()),
            })?;
            Ok(centraid_identity::Seed::from_bytes(raw))
        }
        (_, Some(_)) => Err(CoreError::InvalidRequest {
            detail: "a restore takes the 24 words or the seed, not both".to_owned(),
        }),
        (typed, None) => centraid_identity::RecoveryPhrase::parse(typed)
            .map(|phrase| phrase.seed())
            .map_err(|error| CoreError::InvalidRequest {
                detail: format!("those are not your 24 words: {error}"),
            }),
    }
}

/// Where a vault's directory is on this phone: the first 16 hex characters of
/// its identity key, under the directory the core was opened on.
fn vault_dir(root: &Path, keyring: &Keyring) -> PathBuf {
    root.join(&keyring.vault_hex()[..16])
}

/// Remove a restored file and everything the plane keeps beside it.
fn discard(file: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut path = file.as_os_str().to_owned();
        path.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(path));
    }
}

/// What every index of one restore shares.
struct Scan<'a> {
    recovery_seed: &'a centraid_identity::Seed,
    /// The file the core running this restore has open, if it has one: never replaced.
    open: &'a Path,
    payload: &'a PairPayload,
    relay_custom: bool,
    slot: Option<u8>,
    extra_candidates: &'a [Candidate],
    /// The scan's connection: every question about an index is a [`Client::sibling`] of it.
    client: &'a Client,
    runtime: &'a tokio::runtime::Handle,
    cancellation: Option<crate::handle::Cancellation>,
    /// The member said yes to an older backup (`RestoreRequest.use_older`).
    use_older: bool,
    /// Set when the restore is over a vault that failed to open as damaged (decision 35): the one
    /// vault directory it may replace. Every other vault is left exactly as it is.
    only: Option<&'a Path>,
    /// The tokens this restore's claims minted, for the shell to keep (#1191, E12).
    minted: std::cell::RefCell<Vec<wire::GatewayToken>>,
    /// Listed gateways a restored vault could not be claimed at, for the answer (E8).
    left: std::cell::RefCell<Vec<wire::UnclaimedVault>>,
}

/// What looking at one index came to.
enum Checked {
    /// The gateway holds nothing for it (or no head yet).
    Miss,
    /// Laid down and checked; the claim is next.
    Staged(Box<Staged>),
    /// This phone's held copy has writes the backup lacks, so it is not replaced.
    HeldIsNewer,
    /// The newest backup would not open and an older one does: offered, nothing laid down.
    Offer { newest_ms: i64, offered_ms: i64 },
}

/// Whether the copy at `held` has run writes that the restored file at `restored` has not.
/// A file that will not open is not newer: it is the damaged one.
fn held_is_newer(held: &Path, restored: &Path) -> bool {
    let writes = |file: &Path| -> Option<u64> {
        let vault = Vault::open(file).ok()?;
        let writes = vault
            .read(centraid_vault::clock::writes_and_written_at)
            .ok()
            .and_then(|(writes, _)| u64::try_from(writes).ok());
        let _ = vault.close();
        writes
    };
    matches!((writes(held), writes(restored)), (Some(held), Some(head)) if held > head)
}

/// The held copy of a vault, moved out of the name `vault.db` for the whole of an adoption, so
/// that nothing reads as a held vault while the ledger already names the restored head (the
/// module header: the name is last). A failed adoption puts it back.
struct Aside {
    moved: Vec<(PathBuf, PathBuf)>,
}

impl Aside {
    const SUFFIXES: [&'static str; 3] = ["", "-wal", "-shm"];

    fn named(file: &Path, suffix: &str, tag: &str) -> PathBuf {
        let mut name = file.as_os_str().to_owned();
        name.push(tag);
        name.push(suffix);
        PathBuf::from(name)
    }

    fn take(kept: &Path) -> Result<Self> {
        let mut moved = Vec::new();
        for suffix in Self::SUFFIXES {
            // An earlier adoption's leftovers go first.
            let aside = Self::named(kept, suffix, ".replaced");
            let _ = std::fs::remove_file(&aside);
            let from = Self::named(kept, suffix, "");
            if from.exists() {
                std::fs::rename(&from, &aside).map_err(|error| CoreError::Invariant {
                    context: format!("setting {} aside: {error}", from.display()),
                })?;
                moved.push((from, aside));
            }
        }
        Ok(Self { moved })
    }

    /// The restored file is kept: the older copy goes.
    fn discard(self) {
        for (_, aside) in self.moved {
            let _ = std::fs::remove_file(aside);
        }
    }

    /// The adoption failed: the older copy is the vault again.
    fn put_back(self) {
        for (from, aside) in self.moved {
            let _ = std::fs::rename(aside, from);
        }
    }
}

/// Why a claim did not give the member a vault. The two are told apart because the first leaves
/// the gateway as it was and the second does not.
enum ClaimFailure {
    /// The claim did not land: the old phone is still the writer, and the file goes.
    Claim(CoreError),
    /// The claim landed and keeping the vault failed: the old phone is frozen and the checked
    /// file stays, so a second restore finishes the vault.
    Adopt(CoreError),
}

/// One vault fetched, laid down and checked, and not yet claimed.
struct Staged {
    keyring: Keyring,
    index: u32,
    /// The head this phone checked; the claim names it. When `older` is set it is the gateway's
    /// head, the one that would not open, which the claim is made against.
    head: WireName,
    /// Set when the newest backup would not open and the member took an older one: when that
    /// backup was taken, and the gateway's head is moved to it once the claim lands.
    older: Option<(WireName, i64)>,
    /// When the gateway set it, on its clock.
    head_set_ms: i64,
    /// The writer epoch the gateway last reported; the claim is one above.
    epoch: u64,
    /// Where it is laid down: `vault.db.restoring` until it is kept.
    file: PathBuf,
    /// The vault's directory, when this restore made it: a refusal removes it
    /// whole, its content store and ledger with it (#1047 L7).
    made: Option<PathBuf>,
    /// The client, under the read grant until the claim lands.
    store: GatewayStore,
    restored: Restored,
    /// The gateway this backup was read from, and how to reach it again: the claim, the pairing
    /// row and the safety number are its (E8: not always the gateway the member scanned).
    gateway: GatewayId,
    addrs: Vec<String>,
    relay_url: Option<String>,
    relay_custom: bool,
    slot: Option<u8>,
    label: String,
    /// The head's signed order: `(epoch, generation, writes)`.
    order: (u64, u64, u64),
    /// Set when this restore cannot prove it holds the newest backup (E8).
    unproven: Option<wire::UnprovenNewest>,
    /// Every OTHER gateway the directory or discovery lists that answered with a verified head:
    /// claimed too once this one is, each naming the head it checked (E8).
    others: Vec<Heard>,
    /// Listed/discovered gateways that did not answer: recorded with `claim_owed = true` and reported.
    unreached: Vec<UnreachedGateway>,
    /// Divergent (`LineageOrder::Incomparable`) remote heads to durably pin on adoption.
    divergent_checkpoints: Vec<(String, Name)>,
    writer_tokens: std::collections::BTreeMap<String, centraid_gateway::rules::ids::Token>,
}

/// A listed/discovered gateway that did not answer during restore.
struct UnreachedGateway {
    gateway_id: String,
    addrs: Vec<String>,
    relay_url: Option<String>,
    relay_custom: bool,
    label: String,
    slot: Option<u8>,
}

/// A listed/discovered gateway that answered: how to reach it and the verified head it showed.
struct Heard {
    payload: PairPayload,
    relay_custom: bool,
    slot: Option<u8>,
    client: Client,
    store: GatewayStore,
    /// The writer epoch it reported; a claim is one above.
    epoch: u64,
    head: WireName,
    root: Option<Root>,
    /// The head's signed order, `(epoch, generation, writes)`.
    order: (u64, u64, u64),
}

impl Staged {
    /// Leave nothing of this vault on the phone.
    fn forget(&self) {
        discard(&self.file);
        if let Some(dir) = &self.made {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// One backup laid down: the root the head names, its sealed ref, and every tree node under it
/// (plaintext), so the restored vault's device state continues from this tree and a first pass
/// owes only what changed since.
struct Restored {
    /// The root (`manifest` in the words of the plane before the tree).
    manifest: Root,
    manifest_name: Name,
    nodes: Vec<(Name, Vec<u8>)>,
}

/// What a rebuild that would not finish is to the shell: a gateway that
/// stopped answering is `Unavailable`; a machine that is not the pinned
/// gateway is refused, as at pairing; anything else is a snapshot this phone
/// would not accept, `INTERNAL`.
fn restore_error(error: RestoreError, index: u32) -> CoreError {
    match error {
        RestoreError::Plane(PlaneError::Store(StoreError::Unreachable(reason))) => {
            CoreError::Unavailable {
                reason: format!("the gateway stopped answering: {reason}"),
            }
        }
        RestoreError::Plane(PlaneError::Store(StoreError::Untrusted(reason))) => {
            CoreError::GatewayRefused { reason }
        }
        // A NEWER BUILD'S BACKUP asks for an update, which is the one remedy a member has.
        RestoreError::NewerBuild { found, supported } => {
            CoreError::BackupFromNewerBuild { found, supported }
        }
        // EVERYTHING ELSE IS A SNAPSHOT THAT WILL NOT OPEN, said so in a sentence the member can
        // read: not "restart", which cannot help (#1188, B2, ruling 17).
        other => CoreError::BackupUnreadable {
            detail: format!("the snapshot of the vault at index {index}: {other}"),
        },
    }
}

impl Scan<'_> {
    fn checkpoint(&self) -> Result<()> {
        self.cancellation
            .as_ref()
            .map_or(Ok(()), crate::handle::Cancellation::check)
    }

    /// A client for one vault's questions: its own token, **the scan's one connection**. A scan
    /// asks about twenty indices past the last vault it found, and a handshake per question
    /// (#1188, item 17) was a TLS negotiation each.
    fn client(&self) -> Client {
        self.client.sibling()
    }

    /// Ask about one index, and fetch, lay down and check its snapshot when
    /// the gateway holds it. **No writer epoch moves here.** `Ok(None)` is a
    /// miss: a vault the gateway does not hold, or holds with no head yet —
    /// paired, never backed up, which is nothing to lay down.
    fn check(&self, keyring: Keyring, root: &Path, index: u32) -> Result<Checked> {
        let primary = Candidate {
            payload: self.payload.clone(),
            relay_custom: self.relay_custom,
            label: pair::label_of(self.payload),
            slot: self.slot,
        };
        let candidates: Vec<_> = std::iter::once(primary)
            .chain(self.extra_candidates.iter().cloned())
            .collect();
        let first = self.check_one(keyring, root, index);
        if let Ok(Checked::Staged(one)) = first {
            return self.across(*one, root, index);
        }
        if candidates.len() == 1 {
            return first;
        }
        let derive = || {
            centraid_identity::derive::restore_vault_keys(self.recovery_seed, index)
                .map(Keyring::of)
                .map_err(|error| CoreError::InvalidRequest {
                    detail: error.to_string(),
                })
        };
        let keys = derive()?;
        let mut peers = Vec::new();
        let mut failure = None;
        for candidate in &candidates {
            self.checkpoint()?;
            match self.look_at(candidate, &keys) {
                Some(Some(peer)) => peers.push(peer),
                Some(None) => {}
                None => {
                    failure.get_or_insert_with(|| CoreError::Unavailable {
                        reason: format!(
                            "could not check gateway {} for this vault",
                            candidate.label
                        ),
                    });
                }
            }
        }
        let mut offer = match first {
            Ok(Checked::Miss) => None,
            Ok(other) => Some(other),
            Err(error) => {
                failure = Some(error);
                None
            }
        };
        for peer in &peers {
            self.checkpoint()?;
            let extras: Vec<_> = candidates
                .iter()
                .filter(|c| c.payload.gw != peer.payload.gw)
                .cloned()
                .collect();
            let stores: Vec<_> = peers
                .iter()
                .filter(|other| other.payload.gw != peer.payload.gw)
                .map(|other| &other.store as &dyn centraid_vault::backup::store::Store)
                .collect();
            let alternate = Scan {
                payload: &peer.payload,
                client: &peer.client,
                slot: peer.slot,
                relay_custom: peer.relay_custom,
                extra_candidates: &extras,
                cancellation: self.cancellation.clone(),
                minted: Default::default(),
                left: Default::default(),
                ..*self
            };
            match alternate.check_one_with_peers(derive()?, root, index, &stores) {
                Ok(Checked::Staged(one)) => return alternate.across(*one, root, index),
                Ok(Checked::Miss) => {}
                Ok(other) => {
                    offer.get_or_insert(other);
                }
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        if let Some(result) = offer {
            return Ok(result);
        }
        failure.map_or(Ok(Checked::Miss), Err)
    }

    /// **THE NEWEST BACKUP ACROSS ALL DISCOVERED AND LISTED GATEWAYS** (E8).
    /// Probes every candidate from `CD2` discovery slots ∪ scanned QR ∪ readable
    /// `Directory` v2, deduplicated by `GatewayId`, compares heads via
    /// `tree::compare_lineage`, surfaces `unproven` and pins divergent
    /// checkpoints on `LineageOrder::Incomparable`, and passes all reachable
    /// stores to `Restore::open`.
    #[allow(clippy::too_many_lines)]
    fn across(&self, mut staged: Staged, root: &Path, index: u32) -> Result<Checked> {
        let unproven = |staged: &Staged| wire::UnprovenNewest {
            index,
            vault_id: staged.keyring.vault_hex(),
            taken_at_ms: staged
                .restored
                .manifest
                .taken_at_ms
                .try_into()
                .unwrap_or(i64::MAX),
            label: staged.label.clone(),
        };
        let listed = self.directory_of(&staged);
        let mine = staged.gateway.hex();

        let mut candidates: std::collections::BTreeMap<String, Candidate> =
            std::collections::BTreeMap::new();
        for extra in self.extra_candidates {
            let gw_hex = extra.payload.gw.hex();
            if gw_hex != mine {
                candidates.insert(gw_hex, extra.clone());
            }
        }
        if let Some(directory) = &listed {
            for entry in &directory.gateways {
                if entry.gateway_id == mine {
                    continue;
                }
                let Ok(gw) = entry.gateway_id.parse::<GatewayId>() else {
                    continue;
                };
                if let Some(existing) = candidates.get_mut(&entry.gateway_id) {
                    if !entry.label.is_empty() {
                        existing.label.clone_from(&entry.label);
                        existing.payload.label = Some(entry.label.clone());
                    }
                    if existing.payload.relay.is_none() && entry.relay_url.is_some() {
                        existing.payload.relay.clone_from(&entry.relay_url);
                        existing.relay_custom = entry.relay_custom.unwrap_or_else(|| {
                            super::is_custom_relay_url(entry.relay_url.as_deref())
                        });
                    }
                    for addr in &entry.addrs {
                        if !existing.payload.addrs.contains(addr) {
                            existing.payload.addrs.push(addr.clone());
                        }
                    }
                } else {
                    let payload = PairPayload {
                        relay_custom: entry.relay_custom,
                        v: centraid_gateway::rules::payload::PAYLOAD_VERSION,
                        gw,
                        relay: entry.relay_url.clone(),
                        addrs: entry.addrs.clone(),
                        secret: centraid_gateway::rules::ids::Secret::from_bytes([0; 16]),
                        exp_ms: 0,
                        label: (!entry.label.is_empty()).then(|| entry.label.clone()),
                    };
                    let label = if entry.label.is_empty() {
                        pair::label_of(&payload)
                    } else {
                        entry.label.clone()
                    };
                    candidates.insert(
                        entry.gateway_id.clone(),
                        Candidate {
                            relay_custom: entry.relay_custom.unwrap_or_else(|| {
                                super::is_custom_relay_url(entry.relay_url.as_deref())
                            }),
                            label,
                            slot: None,
                            payload,
                        },
                    );
                }
            }
        }

        if listed.is_none() && candidates.is_empty() {
            staged.unproven = Some(unproven(&staged));
            return Ok(Checked::Staged(Box::new(staged)));
        }

        let primary_store = GatewayStore::over(
            staged.store.client().sibling(),
            staged.keyring.vault.identity.signing(),
            mine.clone(),
            staged.epoch,
            0,
            self.runtime,
        )?;
        // THE GATEWAY SCANNED IS ONE THAT ANSWERED, with the head it showed.
        let mut heard: Vec<Heard> = vec![Heard {
            payload: self.payload.clone(),
            relay_custom: staged.relay_custom,
            slot: staged.slot,
            client: staged.store.client().sibling(),
            store: primary_store,
            epoch: staged.epoch,
            head: staged.head,
            root: Some(staged.restored.manifest.clone()),
            order: staged.order,
        }];
        let mut unreached: Vec<UnreachedGateway> = Vec::new();
        for candidate in candidates.into_values() {
            self.checkpoint()?;
            match self.look_at(&candidate, &staged.keyring) {
                None => unreached.push(UnreachedGateway {
                    gateway_id: candidate.payload.gw.hex(),
                    addrs: candidate.payload.addrs,
                    relay_url: candidate.payload.relay,
                    relay_custom: candidate.relay_custom,
                    label: candidate.label,
                    slot: candidate.slot,
                }),
                // ANSWERED, HOLDING NO HEAD OF THIS VAULT: nothing to claim there.
                Some(None) => {}
                Some(Some(seen)) => heard.push(seen),
            }
        }

        // LINEAGE-BASED HEAD SELECTION (Phase 2.2): auto-select only if one
        // head is strictly `Descendant` or `Same` of every other reachable head.
        let all_roots_decoded = heard.iter().all(|h| h.root.is_some());
        let mut divergent = false;
        let mut lineage_winner: Option<usize> = None;
        if all_roots_decoded {
            for i in 0..heard.len() {
                let name_i = Name::from_bytes(*heard[i].head.as_bytes());
                let Some(root_i) = heard[i].root.as_ref() else {
                    continue;
                };
                let mut dominates_all = true;
                for (j, other) in heard.iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    let name_j = Name::from_bytes(*other.head.as_bytes());
                    let Some(root_j) = other.root.as_ref() else {
                        dominates_all = false;
                        break;
                    };
                    match tree::compare_lineage(&name_i, root_i, &name_j, root_j) {
                        LineageOrder::FirstNewer | LineageOrder::Same => {}
                        LineageOrder::SecondNewer => {
                            dominates_all = false;
                        }
                        LineageOrder::Divergent => {
                            dominates_all = false;
                            divergent = true;
                        }
                    }
                }
                if dominates_all {
                    lineage_winner = Some(i);
                    break;
                }
            }
        }

        let best = lineage_winner.unwrap_or_else(|| {
            (0..heard.len())
                .max_by_key(|at| (heard[*at].order, std::cmp::Reverse(*at)))
                .unwrap_or(0)
        });
        let chosen_name = Name::from_bytes(*heard[best].head.as_bytes());
        let chosen_root = heard[best].root.clone();
        let mut divergent_checkpoints: Vec<(String, Name)> = Vec::new();
        if divergent && let Some(chosen_root) = chosen_root.as_ref() {
            for (idx, other) in heard.iter().enumerate() {
                if idx == best {
                    continue;
                }
                let other_name = Name::from_bytes(*other.head.as_bytes());
                if let Some(other_root) = other.root.as_ref()
                    && tree::compare_lineage(&chosen_name, chosen_root, &other_name, other_root)
                        == LineageOrder::Divergent
                {
                    divergent_checkpoints.push((other.payload.gw.hex(), other_name));
                }
            }
        }

        let proven = listed.as_ref().is_some_and(|dir| dir.gateways.len() > 1)
            && unreached.is_empty()
            && !divergent
            && all_roots_decoded
            && lineage_winner.is_some();

        let chosen = heard.remove(best);
        let mut finished = if chosen.payload.gw == staged.gateway {
            staged
        } else {
            // A GREATER HEAD ELSEWHERE IS THE BACKUP: lay it down across ALL
            // reachable stores so batched fetches span the fleet.
            staged.forget();
            let keyring = staged.keyring;
            let peer_stores: Vec<&dyn centraid_vault::backup::store::Store> = heard
                .iter()
                .map(|h| &h.store as &dyn centraid_vault::backup::store::Store)
                .collect();
            let there = Scan {
                recovery_seed: self.recovery_seed,
                open: self.open,
                payload: &chosen.payload,
                relay_custom: chosen.relay_custom,
                slot: chosen.slot,
                extra_candidates: &[],
                client: &chosen.client,
                runtime: self.runtime,
                cancellation: self.cancellation.clone(),
                use_older: self.use_older,
                only: self.only,
                minted: std::cell::RefCell::new(Vec::new()),
                left: std::cell::RefCell::new(Vec::new()),
            };
            match there.check_one_with_peers(keyring, root, index, &peer_stores)? {
                Checked::Staged(other) => *other,
                other => return Ok(other),
            }
        };
        if !proven {
            finished.unproven = Some(unproven(&finished));
        }
        // Discovery supplies addresses. Only members in the chosen authenticated directory may become writers.
        if let Some(directory) = self.directory_of(&finished) {
            let member = |id: &str| {
                directory
                    .gateways
                    .iter()
                    .any(|entry| entry.gateway_id == id)
            };
            heard.retain(|other| member(&other.payload.gw.hex()));
            unreached.retain(|other| member(&other.gateway_id));
            divergent_checkpoints.retain(|(id, _)| member(id));
        } else {
            heard.clear();
            unreached.clear();
            divergent_checkpoints.clear();
        }
        finished.others = heard;
        finished.unreached = unreached;
        finished.divergent_checkpoints = divergent_checkpoints;
        Ok(Checked::Staged(Box::new(finished)))
    }

    /// The directory the staged backup's manifest names, read from the gateway it came from.
    /// `None` when there is none, or it will not read.
    fn directory_of(
        &self,
        staged: &Staged,
    ) -> Option<centraid_vault::backup::directory::Directory> {
        use centraid_vault::backup::store::Store as _;
        let named = staged.restored.manifest.directory;
        let mut bytes = Vec::new();
        staged.store.get(&named.name, &mut bytes).ok()?;
        let plain = centraid_media::sealed::open(&staged.keyring.backup, &named, &bytes).ok()?;
        centraid_vault::backup::directory::Directory::from_json(&plain).ok()
    }

    /// One candidate gateway: dialled by its EndpointId, relay, and addresses,
    /// asked for a read grant, its verified head, and its root node. `None`
    /// when it did not answer; `Some(None)` when it answered and holds no head
    /// for this vault; otherwise the verified head it showed.
    fn look_at(&self, candidate: &Candidate, keyring: &Keyring) -> Option<Option<Heard>> {
        let client = pair::first_contact(&candidate.payload, self.runtime).ok()?;
        let sibling = client.sibling();
        let grant =
            pair::read_grant(&sibling, keyring, &candidate.payload.gw, self.runtime).ok()?;
        let Some(grant) = grant else {
            return Some(None);
        };
        sibling.set_token(grant.token);
        let state = self
            .runtime
            .block_on(sibling.head_state(&keyring.vault_id(), &candidate.payload.gw))
            .ok()?;
        let Some(head) = state.head else {
            return Some(None);
        };
        let mut store = GatewayStore::over(
            sibling,
            keyring.vault.identity.signing(),
            candidate.payload.gw.hex(),
            state.epoch,
            0,
            self.runtime,
        )
        .ok()?;
        store.set_cancellation(self.cancellation.clone());
        let head_name = Name::from_bytes(*head.name.as_bytes());
        let root = {
            use centraid_vault::backup::store::Store as _;
            let mut bytes = Vec::new();
            store.get(&head_name, &mut bytes).ok().and_then(|_| {
                let plain = centraid_media::sealed::open_checked(
                    &keyring.backup,
                    &head_name,
                    centraid_media::sealed::Class::Records,
                    None,
                    None,
                    &bytes,
                )
                .ok()?;
                match tree::Node::decode(&plain).ok()? {
                    tree::Node::Root(root) => Some(*root),
                    _ => None,
                }
            })
        };
        Some(Some(Heard {
            payload: candidate.payload.clone(),
            relay_custom: candidate.relay_custom,
            slot: candidate.slot,
            client,
            store,
            epoch: state.epoch,
            head: head.name,
            root,
            order: (head.epoch, head.generation, head.writes),
        }))
    }

    fn check_one(&self, keyring: Keyring, root: &Path, index: u32) -> Result<Checked> {
        self.check_one_with_peers(keyring, root, index, &[])
    }

    fn check_one_with_peers(
        &self,
        keyring: Keyring,
        root: &Path,
        index: u32,
        peers: &[&dyn centraid_vault::backup::store::Store],
    ) -> Result<Checked> {
        let client = self.client();
        let Some(grant) = pair::read_grant(&client, &keyring, &self.payload.gw, self.runtime)?
        else {
            return Ok(Checked::Miss);
        };
        client.set_token(grant.token);
        let state = self
            .runtime
            .block_on(client.head_state(&keyring.vault_id(), &self.payload.gw))
            .map_err(pair::pairing_error)?;
        let Some(head) = state.head else {
            return Ok(Checked::Miss);
        };
        let dir = vault_dir(root, &keyring);
        let made = (!dir.exists()).then(|| dir.clone());
        std::fs::create_dir_all(&dir).map_err(|error| CoreError::Invariant {
            context: format!("making {}: {error}", dir.display()),
        })?;
        let file = dir.join(RESTORING);
        // A READ GRANT WRITES NOTHING: the store signs nothing until the
        // claim makes it this phone's, at the claim's epoch.
        let mut store = GatewayStore::over(
            client,
            keyring.vault.identity.signing(),
            self.payload.gw.hex(),
            state.epoch,
            0,
            self.runtime,
        )?;
        store.set_cancellation(self.cancellation.clone());
        let mut stores: Vec<&dyn centraid_vault::backup::store::Store> =
            Vec::with_capacity(1 + peers.len());
        stores.push(&store);
        stores.extend_from_slice(peers);
        let mut older = None;
        let laid = match lay_down(&stores, &keyring, &head.name, &file, index) {
            Err(CoreError::BackupUnreadable { detail }) => {
                // THE NEWEST WILL NOT OPEN: the newest older one that does is the member's to
                // take or leave (#1188, B5). Anything but "will not open" (a gateway that
                // stopped answering, a newer build) is not a reason to go back in time.
                match self.newest_that_opens(&store, &stores, &keyring, &head, &file, index) {
                    Ok(Some((entry, restored))) => {
                        if !self.use_older {
                            discard(&file);
                            if let Some(dir) = &made {
                                let _ = std::fs::remove_dir_all(dir);
                            }
                            return Ok(Checked::Offer {
                                newest_ms: self.taken_at_of(&store, &head),
                                offered_ms: entry.1,
                            });
                        }
                        older = Some(entry);
                        Ok(restored)
                    }
                    Ok(None) => Err(CoreError::BackupUnreadable { detail }),
                    Err(error) => Err(error),
                }
            }
            other => other,
        };
        match laid {
            Ok(restored) => {
                // THE SAME PHONE: a copy this phone holds is replaced only when it is the older
                // one. One that ran writes the head lacks is the newer, and it is left alone.
                let held = dir.join(HELD);
                // A DAMAGED COPY IS NEVER OPENED to be compared: it is the one being replaced.
                if self.only.is_none()
                    && held != self.open
                    && held.exists()
                    && held_is_newer(&held, &file)
                {
                    discard(&file);
                    return Ok(Checked::HeldIsNewer);
                }
                Ok(Checked::Staged(Box::new(Staged {
                    keyring,
                    index,
                    head_set_ms: older.as_ref().map_or(head.set_at_ms, |(_, taken)| *taken),
                    head: head.name,
                    older,
                    epoch: state.epoch,
                    file,
                    made,
                    store,
                    restored,
                    gateway: self.payload.gw,
                    addrs: self.payload.addrs.clone(),
                    relay_url: self.payload.relay.clone(),
                    relay_custom: self.relay_custom,
                    slot: self.slot,
                    label: pair::label_of(self.payload),
                    order: (head.epoch, head.generation, head.writes),
                    unproven: None,
                    others: Vec::new(),
                    unreached: Vec::new(),
                    divergent_checkpoints: Vec::new(),
                    writer_tokens: Default::default(),
                })))
            }
            Err(error) => {
                if let Some(dir) = &made {
                    let _ = std::fs::remove_dir_all(dir);
                }
                Err(error)
            }
        }
    }

    /// When the gateway says `head` was taken, for the offer's "the newest was ...".
    fn taken_at_of(
        &self,
        store: &GatewayStore,
        head: &centraid_gateway::rules::wire::HeadView,
    ) -> i64 {
        use centraid_vault::backup::store::Store as _;
        let name = Name::from_bytes(*head.name.as_bytes());
        store
            .snapshots()
            .ok()
            .and_then(|entries| entries.into_iter().find(|entry| entry.name == name))
            .map_or(head.set_at_ms, |entry| {
                i64::try_from(entry.taken_at_ms).unwrap_or(i64::MAX)
            })
    }

    /// Lay down, newest first, each snapshot the gateway kept other than `head`, and answer the
    /// first that passes every check, with when it was taken. `None` when none does.
    fn newest_that_opens(
        &self,
        store: &GatewayStore,
        stores: &[&dyn centraid_vault::backup::store::Store],
        keyring: &Keyring,
        head: &centraid_gateway::rules::wire::HeadView,
        file: &Path,
        index: u32,
    ) -> Result<Option<((WireName, i64), Restored)>> {
        use centraid_vault::backup::store::Store as _;
        let mut kept = store.snapshots().map_err(|error| CoreError::Unavailable {
            reason: format!("the backup device did not list its backups: {error}"),
        })?;
        kept.sort_by_key(|entry| std::cmp::Reverse(entry.taken_at_ms));
        for entry in kept {
            self.checkpoint()?;
            let wire = WireName::from_bytes(*entry.name.as_bytes());
            if wire == head.name {
                continue;
            }
            match lay_down(stores, keyring, &wire, file, index) {
                Ok(restored) => {
                    let taken = i64::try_from(entry.taken_at_ms).unwrap_or(i64::MAX);
                    return Ok(Some(((wire, taken), restored)));
                }
                Err(CoreError::BackupUnreadable { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// Claim one checked vault at the head it checked, and adopt it.
    fn claim(
        &self,
        staged: &mut Staged,
        before_claim: &mut dyn FnMut(u32),
        after_claim: &mut dyn FnMut(u32),
    ) -> std::result::Result<wire::RestoredVault, ClaimFailure> {
        for _ in 0..CLAIM_ATTEMPTS {
            self.checkpoint().map_err(ClaimFailure::Claim)?;
            before_claim(staged.index);
            self.checkpoint().map_err(ClaimFailure::Claim)?;
            match pair::try_claim(
                staged.store.client(),
                staged.writer_tokens[&staged.gateway.hex()],
                &staged.keyring,
                &staged.gateway,
                staged.epoch.saturating_add(1),
                Some(staged.head),
                self.runtime,
            )
            .map_err(ClaimFailure::Claim)?
            {
                ClaimAnswer::Claimed(paired) => {
                    after_claim(staged.index);
                    // THIS PHONE WRITES THERE NOW, at the claim's epoch and from
                    // generation zero (E3), under the token the claim minted.
                    staged.store.claimed(paired.token, paired.epoch);
                    self.minted.borrow_mut().push(wire::GatewayToken {
                        vault_id: staged.keyring.vault_hex(),
                        gateway_id: paired.gateway_id.hex(),
                        token: paired.token.hex(),
                    });
                    // Once writer authority moved, finish keeping the vault and
                    // its token before honoring a stop at the next vault.
                    staged.store.set_cancellation(None);
                    let restored = self.adopt_retrying(staged, &paired)?;
                    self.claim_others(staged).map_err(ClaimFailure::Adopt)?;
                    return Ok(restored);
                }
                ClaimAnswer::Conflict { epoch, head } => {
                    staged.epoch = epoch;
                    let Some(head) = head else {
                        return Err(ClaimFailure::Claim(CoreError::Invariant {
                            context: format!(
                                "the gateway's head for index {} went back to none",
                                staged.index
                            ),
                        }));
                    };
                    if head != staged.head {
                        // THE HEAD MOVED BETWEEN THE CHECK AND THE CLAIM: the
                        // old phone backed up in that window, and nothing
                        // moved. Lay the new head down and check it first.
                        // VERIFIED, as every head this phone acts on (E2).
                        let state = self
                            .runtime
                            .block_on(
                                staged
                                    .store
                                    .client()
                                    .head_state(&staged.keyring.vault_id(), &staged.gateway),
                            )
                            .map_err(pair::pairing_error)
                            .map_err(ClaimFailure::Claim)?;
                        let Some(view) = state.head else {
                            return Err(ClaimFailure::Claim(CoreError::Invariant {
                                context: format!(
                                    "the gateway's head for index {} went back to none",
                                    staged.index
                                ),
                            }));
                        };
                        let mut stores: Vec<&dyn centraid_vault::backup::store::Store> =
                            Vec::with_capacity(1 + staged.others.len());
                        stores.push(&staged.store);
                        for other in &staged.others {
                            stores.push(&other.store);
                        }
                        staged.restored = lay_down(
                            &stores,
                            &staged.keyring,
                            &view.name,
                            &staged.file,
                            staged.index,
                        )
                        .map_err(ClaimFailure::Claim)?;
                        staged.head = view.name;
                        staged.older = None;
                        staged.head_set_ms = view.set_at_ms;
                        staged.epoch = state.epoch;
                    }
                }
            }
        }
        Err(ClaimFailure::Claim(CoreError::GatewayRefused {
            reason: format!(
                "the gateway's head for index {} kept moving; restore again",
                staged.index
            ),
        }))
    }

    /// **CLAIM AT EVERY OTHER GATEWAY THE DIRECTORY OR DISCOVERY LISTS** (E8),
    /// each naming the head this phone checked there, and keep each as a gateway
    /// of the restored vault. One that did not answer, or whose claim did not
    /// land, is recorded with `claim_owed = true` and reported; the next pass
    /// inspects its lineage, pins if divergent/ahead, and claims it.
    fn claim_others(&self, staged: &Staged) -> Result<()> {
        let ledger = Plane::of(&staged.file.with_file_name(HELD)).state()?;
        let now = now_ms();
        let remember = |mut row: Gateway, slot: Option<u8>| -> Result<Gateway> {
            let id = &row.gateway_id;
            row.discovery_slot = Some(match slot {
                Some(slot) => slot,
                None => super::allocate_discovery_slot(&ledger, Some(id))?,
            });
            row.claim_owed = true;
            ledger.add_gateway(&row).map_err(plane_error)?;
            self.minted.borrow_mut().push(wire::GatewayToken {
                vault_id: staged.keyring.vault_hex(),
                gateway_id: id.clone(),
                token: staged.writer_tokens[id].hex(),
            });
            if let Some((_, head)) = staged.divergent_checkpoints.iter().find(|(gw, _)| gw == id) {
                ledger
                    .pin_checkpoint(id, head, i64::try_from(now).unwrap_or(i64::MAX))
                    .map_err(plane_error)?;
            }
            Ok(row)
        };
        let report = |label: &str, why: &str| {
            self.left.borrow_mut().push(wire::UnclaimedVault {
                index: staged.index,
                vault_id: staged.keyring.vault_hex(),
                reason: format!("{label}: {why}"),
                claimed: false,
            });
        };
        for peer in &staged.unreached {
            let name = if peer.label.is_empty() {
                &peer.gateway_id
            } else {
                &peer.label
            };
            remember(
                Gateway::paired(
                    peer.gateway_id.clone(),
                    peer.addrs.clone(),
                    peer.relay_url.clone(),
                    peer.relay_custom,
                    name.clone(),
                    1,
                    now,
                ),
                peer.slot,
            )?;
            report(name, "did not answer, so it was not claimed");
        }
        for peer in &staged.others {
            let gw = peer.payload.gw.hex();
            let mut row = remember(
                Gateway::paired(
                    gw.clone(),
                    peer.payload.addrs.clone(),
                    peer.payload.relay.clone(),
                    peer.relay_custom,
                    pair::label_of(&peer.payload),
                    peer.epoch.max(1),
                    now,
                ),
                peer.slot,
            )?;
            match pair::try_claim(
                &peer.client,
                staged.writer_tokens[&gw],
                &staged.keyring,
                &peer.payload.gw,
                peer.epoch.saturating_add(1),
                Some(peer.head),
                self.runtime,
            ) {
                Ok(ClaimAnswer::Claimed(grant)) => {
                    row.reach_ms = Some(now);
                    row.epoch = grant.epoch;
                    row.claim_owed = false;
                    ledger.add_gateway(&row).map_err(plane_error)?;
                }
                Ok(ClaimAnswer::Conflict { .. }) => report(
                    &row.label,
                    "its head moved while it was claimed, so it was not claimed",
                ),
                Err(error) => report(&row.label, &format!("was not claimed: {error}")),
            }
        }
        Ok(())
    }

    fn adopt_retrying(
        &self,
        staged: &Staged,
        paired: &GrantedToken,
    ) -> std::result::Result<wire::RestoredVault, ClaimFailure> {
        let mut last = None;
        for _ in 0..ADOPT_ATTEMPTS {
            match self.adopt(staged, paired) {
                Ok(restored) => return Ok(restored),
                Err(error) => last = Some(error),
            }
        }
        Err(ClaimFailure::Adopt(last.unwrap_or(CoreError::Invariant {
            context: "adopting a claimed vault was not attempted".to_owned(),
        })))
    }

    /// The claim landed: keep the gateway and the restored head beside the
    /// file, bring every derivative back, name the file `vault.db`, and
    /// answer the vault. The name is last: until then nothing here reads as a
    /// held vault (the module header).
    fn adopt(&self, staged: &Staged, paired: &GrantedToken) -> Result<wire::RestoredVault> {
        let kept = staged.file.with_file_name(HELD);
        // A copy this phone held gives way first, out of the name `vault.db`.
        let aside = Aside::take(&kept)?;
        match self.adopt_over(staged, paired, &kept) {
            Ok(restored) => {
                aside.discard();
                Ok(restored)
            }
            Err(error) => {
                aside.put_back();
                Err(error)
            }
        }
    }

    fn adopt_over(
        &self,
        staged: &Staged,
        paired: &GrantedToken,
        kept: &Path,
    ) -> Result<wire::RestoredVault> {
        let gateway_id = paired.gateway_id.hex();
        // AN OLDER BACKUP TAKEN: the gateway's head is the one that would not open. This phone is
        // the writer now, so the head is moved to the backup it restored, and the first pass
        // continues from a head that opens.
        if let Some((older, taken)) = &staged.older {
            staged.store.client().set_token(paired.token);
            move_head_to_older(
                &staged.store,
                &Name::from_bytes(*older.as_bytes()),
                &Name::from_bytes(*staged.head.as_bytes()),
                u64::try_from(*taken).unwrap_or(0),
                staged.restored.manifest.writes,
            )?;
        }
        let plane = Plane::of(kept);
        // THE SAME PHONE: a copy this one held is an older copy of this vault, and its device
        // state (what it confirmed, its cached trees, its staging) is not the truth of the vault
        // restored over it. It is derived, so it starts over: this gateway's row below is the
        // only thing it knows.
        reset_device_files(&plane);
        let ledger = plane.state()?;
        let now = now_ms();
        // THE HEAD THIS PHONE NOW CONTINUES, as a tree it checked: the first pass's compare-and-set
        // names it, and the engine finds nothing owed beyond what changed since.
        let manifest = &staged.restored.manifest;
        let name = staged.restored.manifest_name;
        let mut row = Gateway::paired(
            gateway_id.clone(),
            staged.addrs.clone(),
            staged.relay_url.clone(),
            staged.relay_custom,
            staged.label.clone(),
            paired.epoch,
            now,
        );
        row.reach_ms = Some(now);
        row.discovery_slot = Some(staged.slot.unwrap_or(0));
        row.discovery_dirty = true;
        ledger.add_gateway(&row).map_err(plane_error)?;
        for (node, plaintext) in &staged.restored.nodes {
            ledger.put_node(node, plaintext).map_err(plane_error)?;
        }
        ledger
            .confirm_records(
                &gateway_id,
                &name,
                u64::try_from(staged.head_set_ms).unwrap_or(0),
            )
            .map_err(plane_error)?;
        ledger
            .set_device(&Device {
                newest: Some((name, manifest.taken_at_ms)),
                since_full: 0,
                full_ms: None,
                carry: Vec::new(),
            })
            .map_err(plane_error)?;
        // THE ORIGINALS ARE OWED (R3): the marker says this restore left them to come back, a pass
        // at a time, newest first.
        let _ = std::fs::write(plane.originals_marker(), b"");

        let derivatives_total = tree::stats_of(&ledger, &manifest.blobs)
            .map(|stats| stats.thumb_files)
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX));
        // THE FILE FIRST: it takes the name `vault.db`, so the vault opens immediately once the
        // records are in (R3). Thumbnails and then originals follow in background passes.
        std::fs::rename(&staged.file, kept).map_err(|error| CoreError::Invariant {
            context: format!("keeping the restored vault as {}: {error}", kept.display()),
        })?;
        Ok(wire::RestoredVault {
            vault_id: staged.keyring.vault_hex(),
            index: staged.index,
            path: kept.to_string_lossy().into_owned(),
            rows: i64::try_from(manifest.census.values().sum::<u64>()).unwrap_or(i64::MAX),
            safety_number: pair::safety_number(&staged.keyring, &staged.gateway),
            derivatives_landed: 0,
            derivatives_total,
        })
    }
}

/// Fetch the snapshot `head` names across all reachable `stores` and rebuild
/// the vault at `file`, every check passed, then open it through the ladder
/// once. **Any refusal removes the file**, so a snapshot this phone would not
/// accept is never left for a shell to open.
fn lay_down(
    stores: &[&dyn centraid_vault::backup::store::Store],
    keyring: &Keyring,
    head: &WireName,
    file: &Path,
    index: u32,
) -> Result<Restored> {
    discard(file);
    let name = Name::from_bytes(*head.as_bytes());
    let outcome = Restore::open(&keyring.backup, stores, &name)
        .map_err(RestoreError::from)
        .and_then(|restore| {
            // R3, PHASE 1: the pages are written, `db_hash` is verified when the root has one, the
            // schema and the census are checked. After this the vault opens.
            restore.records(file)?;
            let _ = restore.entries();
            let names = tree::nodes_of(&restore, &restore.root_ref).unwrap_or_else(|_| {
                let mut base = std::collections::BTreeSet::new();
                base.insert(restore.root_ref.name);
                for leaf in &restore.root.range_leaves {
                    base.insert(leaf.name);
                }
                base
            });
            let mut nodes = Vec::with_capacity(names.len());
            for node in names {
                if let Some(plaintext) =
                    tree::NodeSource::plaintext(&restore, &node).map_err(RestoreError::from)?
                {
                    nodes.push((node, plaintext));
                }
            }
            Ok(Restored {
                manifest: restore.root.clone(),
                manifest_name: restore.root_ref.name,
                nodes,
            })
        })
        .map_err(|error| restore_error(error, index))
        .and_then(|restored| {
            // THE LADDER, ONCE, HERE: a snapshot an older build took is
            // migrated forward now, and one that will not open is refused
            // before any claim rather than found by the shell.
            let vault = Vault::open(file).map_err(|error| CoreError::BackupUnreadable {
                detail: format!("the restored vault at index {index} would not open: {error}"),
            })?;
            vault.close()?;
            Ok(restored)
        });
    if outcome.is_err() {
        discard(file);
    }
    outcome
}

/// A restored vault's device state and staging start over: they are derived from the vault the
/// restore laid down, never from the copy it replaces.
fn reset_device_files(plane: &Plane) {
    let path = plane.state_path();
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.clone().into_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
    let _ = std::fs::remove_dir_all(plane.staging_dir());
}

#[cfg(test)]
#[path = "../../tests/common/writer.rs"]
mod test_writer;

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use crate::{Core, CoreConfig};

    const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

    fn ask(handle: &crate::Handle, kind: wire::request::Kind) -> wire::response::Kind {
        super::test_writer::with_writer_credentials(kind, |request| {
            handle
                .call(&wire::Request {
                    kind: Some(request),
                })
                .map(|reply| reply.kind.expect("an answer"))
        })
        .expect("the request succeeds")
    }

    #[test]
    fn cancellation_before_claim_preserves_writer_and_after_claim_finishes_adoption() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let gateway_dir = tempfile::tempdir().expect("a directory");
        let gateway = runtime
            .block_on(centraid_gateway::server::harness::spawn(gateway_dir.path()))
            .expect("the gateway starts");
        let old_dir = tempfile::tempdir().expect("a directory");
        for index in 0..2 {
            let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
                .expect("words")
                .seed();
            let old = Core::open(
                CoreConfig::new(old_dir.path().join(format!("{index}.db")))
                    .with_seed(seed, index)
                    .with_pkarr_relays(Vec::new()),
            )
            .expect("the old phone opens");
            old.with_vault(|vault| Ok(vault.found("Test", "Owner")?))
                .expect("it founds");
            ask(
                &old,
                wire::request::Kind::PairPhone(wire::PairRequest {
                    credentials: None,
                    payload: gateway.payload().to_json(),
                    short_code: String::new(),
                }),
            );
            ask(
                &old,
                wire::request::Kind::Drain(wire::DrainRequest {
                    wants_snapshot: true,
                    rule: wire::TransferRule::WifiOnly as i32,
                    ..wire::DrainRequest::default()
                }),
            );
            old.close();
        }
        for after_claim in [false, true] {
            let restored_dir = tempfile::tempdir().expect("a directory");
            let mut config = CoreConfig::new(restored_dir.path().join("custody.db"))
                .with_pkarr_relays(Vec::new());
            config.create = false;
            let front = Core::open(config).expect("the restore door opens");
            let cancellation = front.registered_cancellation(42);
            let mut request = wire::RestoreRequest {
                phrase: WORDS.to_owned(),
                payload: gateway.payload().to_json(),
                indices: vec![0, 1],
                confirm_unproven: true,
                ..wire::RestoreRequest::default()
            };
            let response = front
                .call(&wire::Request {
                    kind: Some(wire::request::Kind::Restore(request.clone())),
                })
                .expect("prepare the writer credentials");
            let Some(wire::response::Kind::Restore(prepared)) = response.kind else {
                panic!("expected a restore response");
            };
            assert_eq!(prepared.credentials_to_store.len(), 2);
            request.credentials = Some(wire::WriterCredentials {
                saved: prepared.credentials_to_store,
            });
            let mut before = |index| {
                if !after_claim && index == 0 {
                    front.cancel(42).expect("cancels");
                }
            };
            let mut after = |index| {
                if after_claim && index == 0 {
                    front.cancel(42).expect("cancels");
                }
            };
            let result = run_controlled(
                front.path(),
                &request,
                runtime.handle(),
                &mut before,
                &mut after,
                Some(cancellation),
                None,
                Some(&[]),
            );
            let pairings = gateway
                .shared()
                .rules(|rules| rules.pairings())
                .expect("pairings");
            let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
                .expect("words")
                .seed();
            let keyring = Keyring::derive(&seed, 0).expect("keys");
            let epoch = pairings
                .iter()
                .find(|pairing| pairing.vault.vault == keyring.vault_id())
                .expect("the first vault")
                .vault
                .writer_epoch;
            if after_claim {
                let restored = result.expect("a landed claim is kept and answered");
                assert_eq!(restored.vaults.len(), 1);
                assert_eq!(restored.unclaimed.len(), 1);
                assert_eq!(restored.unclaimed[0].index, 1);
                let file = PathBuf::from(&restored.vaults[0].path);
                let vault = Vault::open(&file).expect("the adopted vault opens");
                vault.close().expect("closes");
                let destinations = Plane::of(&file)
                    .state()
                    .expect("ledger")
                    .gateways()
                    .expect("destinations");
                assert_eq!(
                    destinations.len(),
                    1,
                    "the landed token survives cancellation"
                );
                assert_eq!(destinations[0].epoch, epoch);
                assert_eq!(epoch, 2);
            } else {
                assert!(matches!(
                    result,
                    Err(CoreError::Cancelled { request_id: 42 })
                ));
                assert_eq!(epoch, 1, "no claim crossed the cancellation boundary");
                assert!(
                    !vault_dir(restored_dir.path(), &keyring).exists(),
                    "staging was discarded"
                );
            }
            front.close();
        }
        runtime.block_on(gateway.shutdown());
    }
}

#[cfg(test)]
mod aside_tests {
    use super::*;

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("a directory")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_held_copy_leaves_the_name_for_the_whole_adoption_and_comes_back_if_it_fails() {
        let dir = tempfile::tempdir().expect("a directory");
        let kept = dir.path().join(HELD);
        for suffix in ["", "-wal", "-shm"] {
            std::fs::write(Aside::named(&kept, suffix, ""), b"older").expect("written");
        }
        // A leftover of an adoption that was killed.
        std::fs::write(dir.path().join("vault.db.replaced"), b"stale").expect("written");

        let aside = Aside::take(&kept).expect("set aside");
        assert!(!kept.exists(), "nothing reads as a held vault meanwhile");
        assert_eq!(
            std::fs::read(dir.path().join("vault.db.replaced")).expect("kept"),
            b"older"
        );
        aside.put_back();
        assert_eq!(
            files(dir.path()),
            ["vault.db", "vault.db-shm", "vault.db-wal"]
        );
        assert_eq!(std::fs::read(&kept).expect("back"), b"older");

        let aside = Aside::take(&kept).expect("set aside");
        aside.discard();
        assert!(
            files(dir.path()).is_empty(),
            "the older copy is gone once the restored one is kept"
        );
    }
}

#[cfg(test)]
mod error_tests {
    use super::*;

    /// **B2, ruling 17.** A backup a newer build made asks for an update; one that predates an
    /// in-place baseline edit (its rung-one digest is not this baseline's) or will not open is
    /// said in a plain sentence. Neither is `Internal`, whose remedy ("restart") cannot help.
    #[test]
    fn an_unreadable_or_newer_backup_is_said_in_a_sentence_that_helps() {
        let newer = restore_error(
            RestoreError::NewerBuild {
                found: 9,
                supported: 1,
            },
            0,
        );
        assert_eq!(
            newer.code(),
            centraid_api_proto::core_v1::ErrorCode::BackupFromNewerBuild
        );
        assert_eq!(
            newer.sentence(),
            "A newer Centraid made this backup. Update Centraid."
        );

        let early = restore_error(
            RestoreError::SchemaMismatch {
                rung: 1,
                found: "old".to_owned(),
                expected: "now".to_owned(),
            },
            0,
        );
        assert_eq!(
            early.code(),
            centraid_api_proto::core_v1::ErrorCode::BackupUnreadable
        );
        assert_eq!(
            early.sentence(),
            "This version of Centraid can't open this backup."
        );
        assert!(!early.sentence().contains("Restart"));
    }
}

#[cfg(test)]
mod held_tests {
    use super::*;
    use centraid_vault::commands::Registry;
    use centraid_vault::{Command, CommandStatus, Principal};

    /// A founded vault file with `notes` notes written, closed so its WAL is folded in.
    fn vault_with(path: &Path, notes: usize) {
        let vault = Vault::create(path).expect("founds");
        vault.found("Home", "Ada").expect("founds");
        let registry = Registry::with_system_commands().expect("a registry");
        for index in 0..notes {
            let outcome = vault
                .execute(
                    &registry,
                    &Principal::owner("phone"),
                    &Command::new(
                        "note.create",
                        serde_json::json!({ "title": format!("note {index}"), "body": "words" }),
                    ),
                )
                .expect("runs");
            assert_eq!(outcome.status, CommandStatus::Executed);
        }
        vault.close().expect("closes");
    }

    /// **A damaged held copy is never kept over a restore** (#1191, V21). The held copy has more
    /// writes than the restored file, so it is "newer"; with one of its pages really damaged it
    /// does not open, and it is not.
    #[test]
    fn a_restore_prefers_a_healthy_backup_over_a_damaged_local_copy() {
        let dir = tempfile::tempdir().expect("a directory");
        let (held, restored) = (dir.path().join("held.db"), dir.path().join("restored.db"));
        vault_with(&held, 3);
        vault_with(&restored, 0);
        assert!(
            held_is_newer(&held, &restored),
            "the intact held copy is ahead"
        );

        let mut bytes = std::fs::read(&held).expect("reads");
        let page = usize::try_from(centraid_vault::file::PAGE_SIZE).expect("a size");
        for byte in &mut bytes[4 * page..5 * page] {
            *byte = 0xA5;
        }
        std::fs::write(&held, bytes).expect("writes");
        assert!(
            !held_is_newer(&held, &restored),
            "a damaged held copy answers not newer"
        );
    }

    #[test]
    fn move_head_to_older_treats_head_already_equal_to_older_as_success() {
        use centraid_vault::backup::store::{
            Deleted, FrameAnswer, Head, HeldEntry, ObjectEntry, Outgoing, SnapshotEntry, Store,
            StoreError,
        };

        struct ConflictStore {
            current: Option<Head>,
        }

        impl Store for ConflictStore {
            fn gateway_id(&self) -> &str {
                "gw"
            }
            fn head(&self) -> std::result::Result<Option<Head>, StoreError> {
                Ok(self.current)
            }
            fn set_head(
                &self,
                _name: &Name,
                _prev: Option<&Name>,
                _taken_at_ms: u64,
                _writes: u64,
            ) -> std::result::Result<Head, StoreError> {
                Err(StoreError::HeadConflict {
                    current: self.current,
                })
            }
            fn snapshots(&self) -> std::result::Result<Vec<SnapshotEntry>, StoreError> {
                Ok(Vec::new())
            }
            fn exists(&self, _names: &[Name]) -> std::result::Result<Vec<Name>, StoreError> {
                Ok(Vec::new())
            }
            fn bundle(
                &self,
                _parts: &[Outgoing],
            ) -> std::result::Result<Vec<(Name, FrameAnswer)>, StoreError> {
                Ok(Vec::new())
            }
            fn get(
                &self,
                name: &Name,
                _sink: &mut dyn std::io::Write,
            ) -> std::result::Result<u64, StoreError> {
                Err(StoreError::Missing(*name))
            }
            fn list(
                &self,
                _after: Option<&Name>,
                _limit: usize,
            ) -> std::result::Result<Vec<ObjectEntry>, StoreError> {
                Ok(Vec::new())
            }
            fn held(
                &self,
                _after: Option<&Name>,
                _limit: usize,
            ) -> std::result::Result<Vec<HeldEntry>, StoreError> {
                Ok(Vec::new())
            }
            fn delete(
                &self,
                _names: &[Name],
                _head_root: Option<&Name>,
            ) -> std::result::Result<Deleted, StoreError> {
                Ok(Deleted {
                    deleted: Vec::new(),
                    freed: Vec::new(),
                    refused: Vec::new(),
                })
            }
            fn undo(&self, _names: Option<&[Name]>) -> std::result::Result<u64, StoreError> {
                Ok(0)
            }
        }

        let older = Name::from_bytes([1; 32]);
        let prev = Name::from_bytes([2; 32]);
        let other = Name::from_bytes([3; 32]);
        let head_of = |name| Head {
            name,
            prev: None,
            taken_at_ms: 100,
            epoch: 2,
            generation: 1,
            writes: 5,
            set_at_ms: 100,
        };

        let already = ConflictStore {
            current: Some(head_of(older)),
        };
        assert!(
            move_head_to_older(&already, &older, &prev, 100, 5).is_ok(),
            "head already equal to older succeeds on retry"
        );

        let moved_elsewhere = ConflictStore {
            current: Some(head_of(other)),
        };
        assert!(
            move_head_to_older(&moved_elsewhere, &older, &prev, 100, 5).is_err(),
            "head equal to a different snapshot still fails"
        );
    }
}

/// Move a gateway's head from `prev` to `older` during restore adoption. If a prior attempt
/// already landed `older` as the gateway's head, the resulting `HeadConflict` is treated as
/// success so retrying adoption is idempotent.
fn move_head_to_older(
    store: &dyn centraid_vault::backup::store::Store,
    older: &Name,
    prev: &Name,
    taken_at_ms: u64,
    writes: u64,
) -> Result<()> {
    use centraid_vault::backup::store::StoreError;
    match store.set_head(older, Some(prev), taken_at_ms, writes) {
        Ok(_) => Ok(()),
        Err(StoreError::HeadConflict {
            current: Some(head),
        }) if head.name == *older => Ok(()),
        Err(error) => Err(CoreError::Unavailable {
            reason: format!("the backup device did not take the older backup as its head: {error}"),
        }),
    }
}
