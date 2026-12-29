use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::client::Client;
use centraid_gateway::rules::ids::{GatewayId, Name as WireName};
use centraid_gateway::rules::payload::PairPayload;
use centraid_media::sealed::{self, Name};
use centraid_vault::Vault;
use centraid_vault::backup::PlaneError;
use centraid_vault::backup::restore::{Restore, RestoreError};
use centraid_vault::backup::state::Gateway;
use centraid_vault::backup::store::StoreError;
use centraid_vault::backup::tree::{self, LineageOrder, Root};

use super::link::GatewayStore;
use super::pair::{self, ClaimAnswer, GrantedToken};
use super::{Keyring, Plane, now_ms, plane_error};
use crate::error::{CoreError, Result};

const FIND_GATEWAY: std::time::Duration = std::time::Duration::from_secs(10);
const CHECK_ELSEWHERE: std::time::Duration = std::time::Duration::from_secs(2);

const RESTORING: &str = "vault.db.restoring";

const HELD: &str = "vault.db";

const ADOPT_ATTEMPTS: u32 = 2;

const CLAIM_ATTEMPTS: u32 = 3;

#[doc(hidden)]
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
        Some(&[]),
        None,
    )
}

pub(crate) fn run_cancellable(
    vault_file: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: crate::handle::Cancellation,
    pkarr_relays: Option<&[String]>,
    owner: &crate::handle::HandleState,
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
        Some(owner),
    )
    .inspect_err(log_unchecked)
}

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
        None,
    )
    .inspect_err(log_unchecked)
}

fn log_unchecked(error: &CoreError) {
    if let Some(reason) = unchecked_reason(error) {
        tracing::warn!(%reason, "a restore failed a check");
    }
}

fn unchecked_reason(error: &CoreError) -> Option<String> {
    if error.code() != wire::ErrorCode::Internal {
        return None;
    }
    let said = match error {
        CoreError::Invariant { context } => context.clone(),
        CoreError::Vault(vault) => format!("the vault: {}", variant_of(vault)),
        other => variant_of(other),
    };
    let words: Vec<&str> = said
        .split_whitespace()
        .map(|word| {
            if word.contains(['/', '\\']) {
                "<path>"
            } else if word
                .split(|c: char| !c.is_ascii_hexdigit())
                .any(|run| run.len() >= 16)
            {
                "<id>"
            } else {
                word
            }
        })
        .collect();
    Some(words.join(" "))
}

fn variant_of(error: &impl std::fmt::Debug) -> String {
    let shown = format!("{error:?}");
    shown
        .split([' ', '(', '{'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[doc(hidden)]
pub fn run_over_damaged_observed(
    damaged: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    before_claim: &mut dyn FnMut(u32),
) -> Result<wire::RestoreResponse> {
    run_over_damaged(damaged, request, runtime, None, Some(&[]), before_claim)
}

#[derive(Clone)]
struct Candidate {
    payload: PairPayload,
    relay_custom: bool,
    slot: Option<u8>,
}

/// The backup device the vault at `held` is paired with, by its own ledger: a restore reaches it
/// without a code, because the key alone proves the vault.
fn paired_here(held: &Path) -> Option<Candidate> {
    use centraid_gateway::rules::ids::Secret;
    use centraid_gateway::rules::payload::PAYLOAD_VERSION;

    if !centraid_vault::backup::state::DeviceState::path_for(held).exists() {
        return None;
    }
    let row = centraid_vault::backup::state::DeviceState::open_beside(held)
        .ok()?
        .paired_gateway()
        .ok()??;
    Some(Candidate {
        relay_custom: row.relay_custom,
        slot: row.discovery_slot,
        payload: PairPayload {
            relay_custom: Some(row.relay_custom),
            v: PAYLOAD_VERSION,
            gw: row.gateway_id.parse().ok()?,
            relay: row.relay_url,
            addrs: row.addrs,
            secret: Secret::from_bytes([0; 16]),
            exp_ms: 0,
            label: Some(row.label).filter(|label| !label.trim().is_empty()),
        },
    })
}

/// Whether the ledger of the vault at `held` says no backup device ever had it. One that cannot be
/// read says nothing.
fn never_paired(held: &Path) -> bool {
    use centraid_vault::backup::state::DeviceState;

    DeviceState::path_for(held).exists()
        && DeviceState::open_beside(held).is_ok_and(|ledger| {
            matches!(ledger.paired_gateway(), Ok(None))
                && matches!(ledger.forgotten_gateway(), Ok(None))
        })
}

/// What this phone already has for a key, whose vaults are kept under `root`.
pub(crate) fn here(root: &Path, seed: &centraid_identity::Seed) -> Result<wire::PhraseFound> {
    let keys = centraid_identity::derive::restore_vault_keys(seed, 0).map_err(|error| {
        CoreError::InvalidRequest {
            detail: error.to_string(),
        }
    })?;
    let held = vault_dir(root, &Keyring::of(keys)).join(HELD);
    Ok(wire::PhraseFound {
        vault: held.exists(),
        device: paired_here(&held).map(|known| pair::label_of(&known.payload)),
        never_paired: never_paired(&held),
    })
}

fn discover_slot_candidates(
    seed: &centraid_identity::Seed,
    indices: &[u32],
    pkarr_relays: Option<&[String]>,
    runtime: &tokio::runtime::Handle,
    budget: std::time::Duration,
) -> Vec<Candidate> {
    use centraid_gateway::client::pkarr::{phone_pkarr_client, resolve_all_discovery_slots};
    use centraid_gateway::rules::ids::Secret;
    use centraid_gateway::rules::payload::PAYLOAD_VERSION;

    if matches!(pkarr_relays, Some([])) {
        return Vec::new();
    }
    let pkarr = tokio::sync::OnceCell::new();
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
            tokio::time::timeout(budget, async {
                let client = pkarr
                    .get_or_try_init(|| phone_pkarr_client(pkarr_relays))
                    .await?;
                resolve_all_discovery_slots(&k_backup, client).await
            })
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
                let candidate = Candidate {
                    payload,
                    relay_custom: slot.relay_custom,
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
pub(super) fn run_controlled(
    vault_file: &Path,
    request: &wire::RestoreRequest,
    runtime: &tokio::runtime::Handle,
    before_claim: &mut dyn FnMut(u32),
    after_claim: &mut dyn FnMut(u32),
    cancellation: Option<crate::handle::Cancellation>,
    only: Option<&Path>,
    pkarr_relays: Option<&[String]>,
    owner: Option<&crate::handle::HandleState>,
) -> Result<wire::RestoreResponse> {
    if let Some(stop) = &cancellation {
        stop.check()?;
    }
    let seed = seed_of(request)?;
    let root = vault_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let known = centraid_identity::derive::restore_vault_keys(
        &seed,
        request.indices.first().copied().unwrap_or(0),
    )
    .ok()
    .and_then(|keys| paired_here(&vault_dir(&root, &Keyring::of(keys)).join(HELD)));
    let named = if request.payload.trim().is_empty() {
        known.clone()
    } else {
        let payload = runtime.block_on(pair::resolve_payload(
            &request.payload,
            "",
            pkarr_relays,
            false,
        ))?;
        Some(Candidate {
            relay_custom: payload
                .relay_custom
                .unwrap_or_else(|| super::is_custom_relay_url(payload.relay.as_deref())),
            slot: None,
            payload,
        })
    };
    let mut error = None;
    let mut reach =
        |candidate: &Candidate| match runtime.block_on(pair::first_contact(&candidate.payload)) {
            Ok(client) => Some((candidate.clone(), client)),
            Err(why) => {
                error = Some(why);
                None
            }
        };
    // THE DEVICE THE MEMBER NAMED, OR THE ONE THIS PHONE KNOWS, IS ASKED FIRST: the lookup over the
    // internet runs only when it did not answer.
    let mut listed = None;
    let first = named.as_ref().and_then(&mut reach).or_else(|| {
        listed
            .insert(discover_slot_candidates(
                &seed,
                &request.indices,
                pkarr_relays,
                runtime,
                FIND_GATEWAY,
            ))
            .iter()
            .find_map(&mut reach)
    });
    let (primary_candidate, client) = first.ok_or_else(|| {
        error.unwrap_or_else(|| CoreError::Unavailable {
            reason: "no backup gateway was found for these 24 words; scan a gateway's pairing code or check your connection".to_owned(),
        })
    })?;
    let payload = primary_candidate.payload.clone();
    client.set_stop(cancellation.clone().map(|held| {
        std::sync::Arc::new(move || held.check().is_err()) as centraid_gateway::client::Stop
    }));
    let indices: std::collections::BTreeSet<_> = if request.indices.is_empty() {
        std::collections::BTreeSet::from([0])
    } else {
        request.indices.iter().copied().collect()
    };
    let mut credentials = Vec::new();
    for index in indices {
        let keyring = centraid_identity::derive::restore_vault_keys(&seed, index)
            .map(Keyring::of)
            .map_err(|error| CoreError::InvalidRequest {
                detail: error.to_string(),
            })?;
        let (token, saved) = pair::writer_token(
            request.credentials.as_ref(),
            &keyring.vault_hex(),
            &payload.gw.hex(),
        )?;
        if saved {
            continue;
        }
        let probe = client.sibling();
        let Some(grant) = pair::read_grant(&probe, &keyring, &payload.gw, runtime)? else {
            continue;
        };
        probe.set_token(grant.token);
        let head = runtime
            .block_on(probe.head_state(&keyring.vault_id(), &payload.gw))
            .map_err(pair::pairing_error)?;
        if head.head.is_some() {
            credentials.push(wire::GatewayToken {
                vault_id: keyring.vault_hex(),
                gateway_id: payload.gw.hex(),
                token: token.hex(),
            });
        }
    }
    if !credentials.is_empty() {
        return Ok(wire::RestoreResponse {
            device: pair::label_of(&payload),
            credentials_to_store: credentials,
            ..Default::default()
        });
    }
    // ASKED BEFORE ANYTHING IS LAID DOWN: a restore that will be stopped downloads nothing.
    if request.use_older || request.confirm_unproven {
        let here = here_of(owner, &homes_of(&seed, &root, &request.indices)?);
        if let Some(here) = here.filter(|here| unanswered(here, &request.replace_here)) {
            return Ok(wire::RestoreResponse {
                device: pair::label_of(&payload),
                vault_here: Some(here),
                ..Default::default()
            });
        }
    }
    let scan = Scan {
        seed: &seed,
        known,
        listed: std::cell::RefCell::new(listed),
        pkarr_relays,
        payload: &payload,
        relay_custom: primary_candidate.relay_custom,
        slot: primary_candidate.slot,
        client: &client,
        runtime,
        cancellation,
        use_older: request.use_older,
        confirm_unproven: request.confirm_unproven,
        consents: &request.consents,
        replace: &request.replace_unsent,
        agreed: &request.replace_here,
        credentials: request.credentials.as_ref(),
        only,
        owner,
        minted: std::cell::RefCell::new(Vec::new()),
    };

    let mut staged: Vec<Staged> = Vec::new();
    let mut newer: Vec<wire::UnclaimedVault> = Vec::new();
    let mut offers: Vec<wire::OlderOffer> = Vec::new();
    let mut unproven = Vec::new();
    let mut pending_credentials = Vec::new();
    let mut asks: Vec<wire::UnsentLocal> = Vec::new();
    let mut visit = |index: u32| -> Result<bool> {
        let keyring = centraid_identity::derive::restore_vault_keys(&seed, index)
            .map(Keyring::of)
            .map_err(|error| CoreError::InvalidRequest {
                detail: format!("index {index} will not derive: {error}"),
            });
        let found = keyring.and_then(|keyring| {
            scan.checkpoint()?;
            if let Some(owner) = scan.owner {
                owner.refuse_a_vault_held_elsewhere(&keyring, &vault_dir(&root, &keyring))?;
            }
            let held = vault_dir(&root, &keyring).join(HELD).exists();
            if let Some(only) = scan.only
                && vault_dir(&root, &keyring) != only
            {
                return Ok(held);
            }
            let vault_id = keyring.vault_hex();
            scan.check(keyring, &root, index)
                .map(|checked| match checked {
                    Checked::Miss => held,
                    Checked::Prepare(credential) => {
                        pending_credentials.push(credential);
                        true
                    }
                    Checked::Unproven(offer) => {
                        unproven.push(offer);
                        true
                    }
                    Checked::Staged(one) => {
                        staged.push(*one);
                        true
                    }
                    Checked::Offer {
                        newest_ms,
                        offered_ms,
                        consent,
                    } => {
                        offers.push(wire::OlderOffer {
                            index,
                            vault_id,
                            newest_taken_at_ms: newest_ms,
                            offered_taken_at_ms: offered_ms,
                            device: pair::label_of(&payload),
                            consent: Some(consent),
                        });
                        true
                    }
                    Checked::HeldIsNewer(ask) => {
                        asks.extend(ask);
                        newer.push(wire::UnclaimedVault {
                            index,
                            vault_id,
                            reason: "this phone has changes outside this backup".to_owned(),
                            claimed: false,
                            newer_here: true,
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

    if !pending_credentials.is_empty() {
        staged.iter().for_each(Staged::forget);
        return Ok(wire::RestoreResponse {
            device: pair::label_of(&payload),
            credentials_to_store: pending_credentials,
            ..Default::default()
        });
    }
    if !offers.is_empty() || !unproven.is_empty() {
        staged.iter().for_each(Staged::forget);
        let asked: Vec<u32> = (offers.iter().map(|offer| offer.index))
            .chain(unproven.iter().map(|newest| newest.index))
            .collect();
        let here = here_of(owner, &homes_of(&seed, &root, &asked)?);
        if here.as_ref().is_some_and(stops) {
            (offers, unproven) = (Vec::new(), Vec::new());
        } else if !offers.is_empty() {
            unproven.clear();
        }
        return Ok(wire::RestoreResponse {
            device: pair::label_of(&payload),
            gap_scanned,
            older_offers: offers,
            unproven_newest: unproven,
            vault_here: here,
            ..Default::default()
        });
    }

    let mut prepare = Vec::new();
    for one in &mut staged {
        let vault = one.keyring.vault_hex();
        {
            let gateway = one.gateway.hex();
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
            device: pair::label_of(&payload),
            credentials_to_store: prepare,
            ..Default::default()
        });
    }

    let mut vaults = Vec::new();
    let left_alone = newer.len();
    let mut unclaimed = std::mem::take(&mut newer);
    let mut first_refusal = None;
    let mut here = None;
    for mut one in staged {
        match scan.claim(&mut one, before_claim, after_claim) {
            Ok(restored) => vaults.push(restored),
            Err(ClaimFailure::Adopt(error)) => {
                unclaimed.push(wire::UnclaimedVault {
                    index: one.index,
                    vault_id: one.keyring.vault_hex(),
                    reason: error.to_string(),
                    claimed: true,
                    newer_here: false,
                });
            }
            Err(ClaimFailure::Ask(ask)) => {
                one.forget();
                asks.push(ask);
            }
            Err(ClaimFailure::Here(standing)) => {
                one.forget();
                here = Some(*standing);
            }
            Err(ClaimFailure::Claim(error)) => {
                let error = scan.checkpoint().err().unwrap_or(error);
                one.forget();
                unclaimed.push(wire::UnclaimedVault {
                    index: one.index,
                    vault_id: one.keyring.vault_hex(),
                    reason: error.to_string(),
                    claimed: false,
                    newer_here: false,
                });
                first_refusal.get_or_insert(error);
            }
        }
    }
    if vaults.is_empty()
        && left_alone == 0
        && let Some(error) = first_refusal
    {
        return Err(error);
    }
    Ok(wire::RestoreResponse {
        device: pair::label_of(&payload),
        vaults,
        gap_scanned,
        unclaimed,
        older_offers: Vec::new(),
        tokens: scan.minted.take(),
        unproven_newest: Vec::new(),
        credentials_to_store: Vec::new(),
        unsent_local: asks,
        vault_here: here,
    })
}

/// Where the vaults the seed opens at `indices` are kept on this phone; the first with none named.
fn homes_of(seed: &centraid_identity::Seed, root: &Path, indices: &[u32]) -> Result<Vec<PathBuf>> {
    let indices = if indices.is_empty() { &[0] } else { indices };
    indices
        .iter()
        .map(|index| {
            centraid_identity::derive::restore_vault_keys(seed, *index)
                .map(|keys| vault_dir(root, &Keyring::of(keys)))
                .map_err(|error| CoreError::InvalidRequest {
                    detail: error.to_string(),
                })
        })
        .collect()
}

fn here_of(
    owner: Option<&crate::handle::HandleState>,
    homes: &[PathBuf],
) -> Option<wire::VaultHere> {
    owner?.vaults()?.vault_here(homes)
}

fn stops(here: &wire::VaultHere) -> bool {
    here.stop != wire::vault_here::Stop::Unspecified as i32
}

fn unanswered(here: &wire::VaultHere, agreed: &str) -> bool {
    stops(here) || here.vault_id != agreed
}

pub(crate) fn seed_of(request: &wire::RestoreRequest) -> Result<centraid_identity::Seed> {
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

fn vault_dir(root: &Path, keyring: &Keyring) -> PathBuf {
    root.join(keyring.home_name())
}

/// Delete a laid-down restore's files. A download cut short (`.restore-partial` and its
/// checkpoint) stays: the next restore goes on from it.
fn discard(file: &Path) {
    for suffix in [
        "",
        "-wal",
        "-shm",
        ".restore-partial-wal",
        ".restore-partial-shm",
    ] {
        let mut path = file.as_os_str().to_owned();
        path.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(path));
    }
    discard_node_cache(file);
}

/// Delete the copy a restore laid down beside the vault at `kept` and never put in its place.
pub(crate) fn discard_unplaced(kept: &Path) {
    discard(&kept.with_file_name(RESTORING));
}

fn discard_node_cache(file: &Path) {
    let cache = centraid_vault::backup::state::DeviceState::path_for(file);
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut path = cache.as_os_str().to_owned();
        path.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(path));
    }
}

struct Scan<'a> {
    seed: &'a centraid_identity::Seed,
    /// The device this phone's own copy of the vault is paired with.
    known: Option<Candidate>,
    /// The devices the vault's own record on the internet names, once it was read.
    listed: std::cell::RefCell<Option<Vec<Candidate>>>,
    pkarr_relays: Option<&'a [String]>,
    payload: &'a PairPayload,
    relay_custom: bool,
    slot: Option<u8>,
    client: &'a Client,
    runtime: &'a tokio::runtime::Handle,
    cancellation: Option<crate::handle::Cancellation>,
    use_older: bool,
    confirm_unproven: bool,
    consents: &'a [wire::RestoreConsent],
    replace: &'a [wire::UnsentConsent],
    /// The vault in front the member agreed to have removed; empty for none.
    agreed: &'a str,
    credentials: Option<&'a wire::WriterCredentials>,
    only: Option<&'a Path>,
    owner: Option<&'a crate::handle::HandleState>,
    minted: std::cell::RefCell<Vec<wire::GatewayToken>>,
}

enum Checked {
    Miss,
    Prepare(wire::GatewayToken),
    Unproven(wire::UnprovenNewest),
    Staged(Box<Staged>),
    HeldIsNewer(Option<wire::UnsentLocal>),
    Offer {
        newest_ms: i64,
        offered_ms: i64,
        consent: wire::RestoreConsent,
    },
}

fn held_is_newer(
    held: &Path,
    keys: &sealed::BackupKeys,
    incoming_name: &Name,
    incoming: &Root,
) -> bool {
    let vault = match Vault::open(held) {
        Ok(vault) => vault,
        Err(centraid_vault::VaultError::Damaged { .. }) => return false,
        Err(_) => return true,
    };
    let writes = vault
        .read(centraid_vault::clock::writes_and_written_at)
        .ok()
        .and_then(|(writes, _)| u64::try_from(writes).ok());
    let _ = vault.close();
    let Some(writes) = writes else {
        return true;
    };
    let lineage = (|| -> Option<bool> {
        let state = centraid_vault::backup::state::DeviceState::open_beside(held).ok()?;
        let (name, _) = state.device().ok()?.newest?;
        let bytes = state.get_node(&name).ok()??;
        let reference = sealed::records_ref(keys, &name, &bytes)
            .ok()?
            .try_into()
            .ok()?;
        let verified = tree::VerifiedSource {
            keys,
            source: &state,
        };
        let local = tree::root_of(&verified, &reference).ok()?;
        if writes != local.writes {
            return Some(true);
        }
        Some(matches!(
            tree::compare_lineage(incoming_name, incoming, &name, &local),
            LineageOrder::Divergent | LineageOrder::SecondNewer
        ))
    })();
    lineage.unwrap_or(writes > 0)
}

enum ClaimFailure {
    Claim(CoreError),
    Adopt(CoreError),
    Ask(wire::UnsentLocal),
    /// The vault in front may not go: the member is asked or stopped again.
    Here(Box<wire::VaultHere>),
}

enum Standing {
    Whole,
    Permitted,
    Unsent(Option<wire::UnsentLocal>),
}

struct Unsent {
    frozen: bool,
    writes: Option<u64>,
    items: Option<u64>,
}

fn ask_of(
    facts: &Unsent,
    index: u32,
    vault_id: String,
    incoming: &Name,
    taken_at_ms: u64,
) -> Option<wire::UnsentLocal> {
    let local_writes = facts.writes.filter(|_| facts.frozen)?;
    Some(wire::UnsentLocal {
        index,
        vault_id: vault_id.clone(),
        items: facts.items,
        taken_at_ms: i64::try_from(taken_at_ms).unwrap_or(i64::MAX),
        consent: Some(wire::UnsentConsent {
            index,
            vault_id,
            incoming_root: incoming.as_bytes().to_vec(),
            local_writes,
        }),
    })
}

fn shared_writes(
    state: &centraid_vault::backup::state::DeviceState,
    keys: &sealed::BackupKeys,
    incoming_name: &Name,
    incoming: &Root,
) -> Option<u64> {
    let (mut name, _) = state.device().ok()?.newest?;
    for _ in 0..=tree::MAX_ANCESTORS {
        let bytes = state.get_node(&name).ok()??;
        sealed::records_ref(keys, &name, &bytes).ok()?;
        let tree::Node::Root(root) = tree::Node::decode(&bytes).ok()? else {
            return None;
        };
        if name == *incoming_name || incoming.has_ancestor(&name) {
            return Some(root.writes);
        }
        name = root.parent_root?;
    }
    None
}

fn unsent_of(
    held: &Path,
    keys: &sealed::BackupKeys,
    incoming_name: &Name,
    incoming: &Root,
) -> Unsent {
    let state = centraid_vault::backup::state::DeviceState::open_beside(held).ok();
    let frozen = state
        .as_ref()
        .is_some_and(|state| matches!(super::moved_epoch(state), Ok(Some(_))));
    let writes = Vault::open(held).ok().and_then(|vault| {
        let writes = vault
            .read(centraid_vault::clock::writes_and_written_at)
            .ok()
            .and_then(|(writes, _)| u64::try_from(writes).ok());
        let _ = vault.close();
        writes
    });
    let items = writes.zip(state.as_ref()).and_then(|(writes, state)| {
        let since = shared_writes(state, keys, incoming_name, incoming)?;
        state.items_changed_since(since, writes).ok().flatten()
    });
    Unsent {
        frozen,
        writes,
        items,
    }
}

struct Staged {
    keyring: Keyring,
    index: u32,
    head: WireName,
    older: Option<(WireName, i64)>,
    head_set_ms: i64,
    epoch: u64,
    incarnation: [u8; 16],
    file: PathBuf,
    made: Option<PathBuf>,
    store: GatewayStore,
    restored: Restored,
    gateway: GatewayId,
    addrs: Vec<String>,
    relay_url: Option<String>,
    relay_custom: bool,
    slot: Option<u8>,
    label: String,
    pinned_checkpoints: Vec<Name>,
    writer_tokens: std::collections::BTreeMap<String, centraid_gateway::rules::ids::Token>,
    permit: Option<wire::UnsentConsent>,
}

impl Staged {
    fn forget(&self) {
        discard(&self.file);
        if let Some(dir) = &self.made {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

struct Restored {
    manifest: Root,
    manifest_name: Name,
}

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
        RestoreError::NewerBuild { found, supported } => {
            CoreError::BackupFromNewerBuild { found, supported }
        }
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

    fn client(&self) -> Client {
        self.client.sibling()
    }

    fn check(&self, keyring: Keyring, root: &Path, index: u32) -> Result<Checked> {
        self.check_one(keyring, root, index)
    }

    fn check_one(&self, keyring: Keyring, root: &Path, index: u32) -> Result<Checked> {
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
        let (token, saved) = pair::writer_token(
            self.credentials,
            &keyring.vault_hex(),
            &self.payload.gw.hex(),
        )?;
        if !saved {
            return Ok(Checked::Prepare(wire::GatewayToken {
                vault_id: keyring.vault_hex(),
                gateway_id: self.payload.gw.hex(),
                token: token.hex(),
            }));
        }
        let mut store = GatewayStore::over(
            client,
            keyring.vault.identity.signing(),
            self.payload.gw.hex(),
            state.epoch,
            0,
            self.runtime,
        )?;
        store.set_cancellation(self.cancellation.clone());
        let incarnation = centraid_vault::backup::store::Store::incarnation(&store)
            .map_err(super::store_error)?;
        let consent = |selected: &[u8]| wire::RestoreConsent {
            index,
            vault_id: keyring.vault_hex(),
            newest_root: head.name.as_bytes().to_vec(),
            selected_root: selected.to_vec(),
        };
        let accepted = self
            .consents
            .iter()
            .find(|c| c.index == index && c.vault_id == keyring.vault_hex());
        let same_offer = if self.consents.is_empty() {
            true
        } else {
            accepted.is_some_and(|c| c.newest_root.as_slice() == head.name.as_bytes())
        };
        let confirmed = self.confirm_unproven && same_offer;
        let use_older = self.use_older && same_offer;
        if !confirmed && !use_older {
            let name = Name::from_bytes(*head.name.as_bytes());
            match Restore::open(&keyring.backup, &[&store], &name)
                .map_err(RestoreError::from)
                .map_err(|error| restore_error(error, index))
            {
                Ok(restore) => {
                    return Ok(Checked::Unproven(wire::UnprovenNewest {
                        index,
                        vault_id: keyring.vault_hex(),
                        taken_at_ms: i64::try_from(restore.root.taken_at_ms).unwrap_or(i64::MAX),
                        label: pair::label_of(self.payload),
                        consent: Some(consent(head.name.as_bytes())),
                        bytes: restore.bytes().unwrap_or(0),
                        elsewhere: self.elsewhere(&keyring, index, head.set_at_ms)?,
                        replaces: vault_dir(root, &keyring).join(HELD).exists(),
                    }));
                }
                Err(error @ CoreError::BackupUnreadable { .. }) => {
                    use centraid_vault::backup::store::Store as _;
                    let mut entries = store.snapshots().map_err(super::store_error)?;
                    entries.sort_by_key(|entry| std::cmp::Reverse(entry.taken_at_ms));
                    for entry in entries {
                        self.checkpoint()?;
                        if entry.name == name {
                            continue;
                        }
                        match Restore::open(&keyring.backup, &[&store], &entry.name)
                            .map_err(RestoreError::from)
                            .map_err(|error| restore_error(error, index))
                        {
                            Ok(_) => {
                                return Ok(Checked::Offer {
                                    newest_ms: head.set_at_ms,
                                    offered_ms: i64::try_from(entry.taken_at_ms)
                                        .unwrap_or(i64::MAX),
                                    consent: consent(entry.name.as_bytes()),
                                });
                            }
                            Err(CoreError::BackupUnreadable { .. }) => {}
                            Err(error) => return Err(error),
                        }
                    }
                    return Err(error);
                }
                Err(error) => return Err(error),
            }
        }
        let dir = vault_dir(root, &keyring);
        let made = (!dir.exists()).then(|| dir.clone());
        std::fs::create_dir_all(&dir).map_err(|error| CoreError::Invariant {
            context: format!("making {}: {error}", dir.display()),
        })?;
        let file = dir.join(RESTORING);
        let mut older = None;
        let laid = match lay_down(&store, &keyring, &head.name, &file, index, self.owner) {
            Err(CoreError::BackupUnreadable { detail }) => {
                match self.newest_that_opens(&store, &keyring, &head, &file, index) {
                    Ok(Some((entry, restored))) => {
                        if !use_older
                            || accepted
                                .is_some_and(|c| c.selected_root.as_slice() != entry.0.as_bytes())
                        {
                            discard(&file);
                            if let Some(dir) = &made {
                                let _ = std::fs::remove_dir_all(dir);
                            }
                            return Ok(Checked::Offer {
                                newest_ms: self.taken_at_of(&store, &head),
                                offered_ms: entry.1,
                                consent: consent(entry.0.as_bytes()),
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
                if older.is_none() && !confirmed {
                    let taken_at_ms =
                        i64::try_from(restored.manifest.taken_at_ms).unwrap_or(i64::MAX);
                    discard(&file);
                    if let Some(dir) = &made {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                    return Ok(Checked::Unproven(wire::UnprovenNewest {
                        index,
                        vault_id: keyring.vault_hex(),
                        taken_at_ms,
                        label: pair::label_of(self.payload),
                        consent: Some(consent(head.name.as_bytes())),
                        bytes: 0,
                        elsewhere: Vec::new(),
                        replaces: dir.join(HELD).exists(),
                    }));
                }
                let held = dir.join(HELD);
                let mut permit = None;
                if self.only.is_none()
                    && held.exists()
                    && held_is_newer(
                        &held,
                        &keyring.backup,
                        &restored.manifest_name,
                        &restored.manifest,
                    )
                {
                    let facts = unsent_of(
                        &held,
                        &keyring.backup,
                        &restored.manifest_name,
                        &restored.manifest,
                    );
                    let vault_id = keyring.vault_hex();
                    permit = self
                        .replace
                        .iter()
                        .find(|consent| {
                            facts.frozen
                                && consent.index == index
                                && consent.vault_id == vault_id
                                && consent.incoming_root.as_slice()
                                    == restored.manifest_name.as_bytes()
                                && Some(consent.local_writes) == facts.writes
                        })
                        .cloned();
                    if permit.is_none() {
                        discard(&file);
                        return Ok(Checked::HeldIsNewer(ask_of(
                            &facts,
                            index,
                            vault_id,
                            &restored.manifest_name,
                            restored.manifest.taken_at_ms,
                        )));
                    }
                }
                Ok(Checked::Staged(Box::new(Staged {
                    keyring,
                    index,
                    head_set_ms: older.as_ref().map_or(head.set_at_ms, |(_, taken)| *taken),
                    head: head.name,
                    older,
                    epoch: state.epoch,
                    incarnation,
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
                    pinned_checkpoints: Vec::new(),
                    writer_tokens: Default::default(),
                    permit,
                })))
            }
            Err(error) => Err(error),
        }
    }

    /// The other devices this vault is known to use that did not answer, or that hold a newer
    /// backup than the one set at `newest_ms`.
    fn elsewhere(
        &self,
        keyring: &Keyring,
        index: u32,
        newest_ms: i64,
    ) -> Result<Vec<wire::BackupElsewhere>> {
        let mut listed = self.listed.borrow_mut();
        let listed = listed.get_or_insert_with(|| {
            discover_slot_candidates(
                self.seed,
                &[index],
                self.pkarr_relays,
                self.runtime,
                CHECK_ELSEWHERE,
            )
        });
        let mut asked = std::collections::BTreeSet::from([self.payload.gw.hex()]);
        let mut found = Vec::new();
        for other in self.known.iter().chain(listed.iter()) {
            self.checkpoint()?;
            if !asked.insert(other.payload.gw.hex()) {
                continue;
            }
            let newer_ms = match self.newest_on(keyring, other) {
                Ok(Some(at)) if at > newest_ms => at,
                Ok(_) => continue,
                Err(_) => 0,
            };
            found.push(wire::BackupElsewhere {
                name: other.payload.label.clone().unwrap_or_default(),
                newer_ms,
            });
        }
        Ok(found)
    }

    /// When the newest backup of the vault on `other` was set; `None` when it holds none.
    fn newest_on(&self, keyring: &Keyring, other: &Candidate) -> Result<Option<i64>> {
        let client = self.runtime.block_on(pair::first_contact(&other.payload))?;
        let Some(grant) = pair::read_grant(&client, keyring, &other.payload.gw, self.runtime)?
        else {
            return Ok(None);
        };
        client.set_token(grant.token);
        Ok(self
            .runtime
            .block_on(client.head_state(&keyring.vault_id(), &other.payload.gw))
            .map_err(pair::pairing_error)?
            .head
            .map(|head| head.set_at_ms))
    }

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

    fn newest_that_opens(
        &self,
        store: &GatewayStore,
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
            match lay_down(store, keyring, &wire, file, index, self.owner) {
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

    fn preserve_sibling_checkpoints(&self, staged: &Staged) -> Result<()> {
        use centraid_vault::backup::content::MemoryBudget;
        use centraid_vault::backup::store::Store as _;
        let source = centraid_vault::backup::state::DeviceState::open_beside(&staged.file)
            .map_err(plane_error)?;
        let mut gateway = Gateway::paired(
            staged.gateway.hex(),
            staged.addrs.clone(),
            staged.relay_url.clone(),
            staged.relay_custom,
            staged.label.clone(),
            staged.epoch,
            now_ms(),
        );
        gateway.discovery_slot = Some(staged.slot.unwrap_or(0));
        source.add_gateway(&gateway).map_err(plane_error)?;
        let mut after = None;
        loop {
            self.checkpoint()?;
            let page = self
                .runtime
                .block_on(staged.store.client().snapshots(
                    &staged.keyring.vault_id(),
                    after.as_ref(),
                    128,
                ))
                .map_err(pair::pairing_error)?;
            let full = page.len() == 128;
            for entry in &page {
                self.checkpoint()?;
                let name = Name::from_bytes(*entry.name.as_bytes());
                if name == staged.restored.manifest_name {
                    continue;
                }
                let _memory = MemoryBudget::acquire(512 * 1024).map_err(plane_error)?;
                let Ok(object) = staged.store.get_owned_bounded(
                    &name,
                    centraid_vault::backup::content::sealed_capacity(
                        tree::MAX_NODE_PLAINTEXT_BYTES,
                    ),
                ) else {
                    continue;
                };
                let Ok(plain) = sealed::open_records_named_owned(
                    &staged.keyring.backup,
                    &name,
                    object,
                    tree::MAX_NODE_PLAINTEXT_BYTES,
                ) else {
                    continue;
                };
                let Ok(tree::Node::Root(root)) = tree::Node::decode(&plain) else {
                    continue;
                };
                if matches!(
                    tree::compare_lineage_with(
                        &staged.restored.manifest_name,
                        &staged.restored.manifest,
                        &name,
                        &root,
                        |parent| {
                            let plain = match source.get_node(parent)? {
                                Some(plain) => plain,
                                None => {
                                    let object = match staged.store.get_owned_bounded(
                                        parent,
                                        centraid_vault::backup::content::sealed_capacity(
                                            tree::MAX_NODE_PLAINTEXT_BYTES,
                                        ),
                                    ) {
                                        Ok(object) => object,
                                        Err(_) => return Ok(None),
                                    };
                                    let plain = sealed::open_records_named_owned(
                                        &staged.keyring.backup,
                                        parent,
                                        object,
                                        tree::MAX_NODE_PLAINTEXT_BYTES,
                                    )?;
                                    source.put_node(parent, &plain)?;
                                    plain
                                }
                            };
                            sealed::records_ref(&staged.keyring.backup, parent, &plain)?;
                            Ok(match tree::Node::decode(&plain)? {
                                tree::Node::Root(root) => Some(*root),
                                _ => None,
                            })
                        },
                    )
                    .map_err(plane_error)?,
                    LineageOrder::Divergent | LineageOrder::SecondNewer
                ) {
                    source
                        .pin_checkpoint(
                            &staged.gateway.hex(),
                            &name,
                            i64::try_from(now_ms()).unwrap_or(i64::MAX),
                        )
                        .map_err(plane_error)?;
                }
            }
            if !full {
                break;
            }
            after = page.last().map(|entry| entry.name);
        }
        Ok(())
    }

    fn claim(
        &self,
        staged: &mut Staged,
        before_claim: &mut dyn FnMut(u32),
        after_claim: &mut dyn FnMut(u32),
    ) -> std::result::Result<wire::RestoredVault, ClaimFailure> {
        self.claimed(staged, before_claim, after_claim)
            .inspect_err(|_| {
                if let (Some(vaults), Some(home)) = (self.vaults(), staged.file.parent()) {
                    vaults.keep_here(home);
                }
            })
    }

    fn vaults(&self) -> Option<&std::sync::Arc<dyn crate::vaults::Vaults>> {
        self.owner?.vaults()
    }

    fn make_room(&self, staged: &Staged) -> std::result::Result<(), ClaimFailure> {
        let (Some(vaults), Some(home)) = (self.vaults(), staged.file.parent()) else {
            return Ok(());
        };
        match vaults
            .make_room(home, self.agreed)
            .map_err(ClaimFailure::Claim)?
        {
            Some(here) => Err(ClaimFailure::Here(Box::new(here))),
            None => Ok(()),
        }
    }

    fn claimed(
        &self,
        staged: &mut Staged,
        before_claim: &mut dyn FnMut(u32),
        after_claim: &mut dyn FnMut(u32),
    ) -> std::result::Result<wire::RestoredVault, ClaimFailure> {
        for _ in 0..CLAIM_ATTEMPTS {
            self.checkpoint().map_err(ClaimFailure::Claim)?;
            before_claim(staged.index);
            self.checkpoint().map_err(ClaimFailure::Claim)?;
            match self.standing(staged) {
                Standing::Whole | Standing::Permitted => {}
                Standing::Unsent(Some(ask)) => return Err(ClaimFailure::Ask(ask)),
                Standing::Unsent(None) => {
                    return Err(ClaimFailure::Claim(CoreError::BackupUnreadable {
                        detail: "this phone has changes outside this backup".to_owned(),
                    }));
                }
            }
            self.preserve_sibling_checkpoints(staged)
                .map_err(ClaimFailure::Claim)?;
            self.make_room(staged)?;
            self.note_claim(staged);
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
                    staged.store.claimed(paired.token, paired.epoch);
                    self.minted.borrow_mut().push(wire::GatewayToken {
                        vault_id: staged.keyring.vault_hex(),
                        gateway_id: paired.gateway_id.hex(),
                        token: paired.token.hex(),
                    });
                    staged.store.set_cancellation(None);
                    let restored = self.adopt_retrying(staged, &paired)?;
                    return Ok(restored);
                }
                ClaimAnswer::Conflict { epoch, head } => {
                    if !self.consents.is_empty() && head != Some(staged.head) {
                        return Err(ClaimFailure::Claim(CoreError::Unavailable {
                            reason: "the backup changed; restore again to review its checkpoint"
                                .to_owned(),
                        }));
                    }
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
                        let updated = lay_down(
                            &staged.store,
                            &staged.keyring,
                            &view.name,
                            &staged.file,
                            staged.index,
                            None,
                        )
                        .map_err(ClaimFailure::Claim)?;
                        if matches!(
                            tree::compare_lineage(
                                &updated.manifest_name,
                                &updated.manifest,
                                &staged.restored.manifest_name,
                                &staged.restored.manifest,
                            ),
                            LineageOrder::Divergent | LineageOrder::SecondNewer
                        ) {
                            staged
                                .pinned_checkpoints
                                .push(staged.restored.manifest_name);
                        }
                        staged.restored = updated;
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

    /// Tells the copy this restore replaces that a claim is on its way, before it is sent: if the
    /// restore stops here, that copy comes back and must not write until the gateway has said
    /// whose claim stands (`drive::settle_claim`). A copy another phone took over stays so.
    fn note_claim(&self, staged: &Staged) {
        let kept = staged.file.with_file_name(HELD);
        if !kept.exists() {
            return;
        }
        let gateway = staged.gateway.hex();
        let note = |plane: &Plane| -> Result<()> {
            if !plane.state_path().exists() {
                return Ok(());
            }
            let ledger = plane.state()?;
            if ledger
                .gateway(&gateway)
                .map_err(plane_error)?
                .is_some_and(|row| row.superseded().is_none())
            {
                ledger.set_claim_sent(&gateway, true).map_err(plane_error)?;
                plane.hold_pending(&gateway, staged.writer_tokens[&gateway]);
            }
            Ok(())
        };
        let noted = match self.owner.and_then(|owner| owner.core_over(&kept)) {
            Some(core) => note(core.plane()),
            None => note(&Plane::of(&kept)),
        };
        if let Err(error) = noted {
            tracing::warn!(%error, "the copy being replaced was not told of the claim");
        }
    }

    fn adopt_retrying(
        &self,
        staged: &Staged,
        paired: &GrantedToken,
    ) -> std::result::Result<wire::RestoredVault, ClaimFailure> {
        let mut first = None;
        for _ in 0..ADOPT_ATTEMPTS {
            match self.adopt(staged, paired) {
                Ok(restored) => return Ok(restored),
                Err(error) => {
                    first.get_or_insert(error);
                    if !staged.file.exists() {
                        break;
                    }
                }
            }
        }
        Err(ClaimFailure::Adopt(first.unwrap_or(CoreError::Invariant {
            context: "adopting a claimed vault was not attempted".to_owned(),
        })))
    }

    fn adopt(&self, staged: &Staged, paired: &GrantedToken) -> Result<wire::RestoredVault> {
        let kept = staged.file.with_file_name(HELD);
        if let Some(owner) = self.owner {
            return owner
                .install_restored_file(&kept, paired, self.cancellation.as_ref(), || {
                    self.adopt_locked(staged, paired)
                })
                .inspect(|_| discard(&staged.file));
        }
        let restored = self.adopt_locked(staged, paired)?;
        if let Err(error) = super::swap::opened(&kept) {
            if let Err(recovery) = super::swap::recover(&kept) {
                tracing::error!(%recovery, "the replaced copy could not be put back; launch will");
            }
            return Err(error);
        }
        if let Err(error) = super::swap::settle(&kept) {
            tracing::error!(%error, "the replaced copy was not deleted; launch will");
        }
        discard(&staged.file);
        Ok(restored)
    }

    fn adopt_locked(&self, staged: &Staged, paired: &GrantedToken) -> Result<wire::RestoredVault> {
        if super::dev_adopt::fails(&staged.file) {
            return Err(CoreError::from(centraid_vault::VaultError::DiskFull {
                context: "installing the restored vault".to_owned(),
            }));
        }
        self.preserve_local(staged)?;
        let kept = staged.file.with_file_name(HELD);
        super::swap::begin(&kept)?;
        match self.adopt_over(staged, paired, &kept) {
            Ok(restored) => Ok(restored),
            Err(error) => {
                if kept.exists() && !staged.file.exists() {
                    let _ = std::fs::rename(&kept, &staged.file);
                }
                if let Err(recovery) = super::swap::recover(&kept) {
                    tracing::error!(%recovery, "the replaced copy could not be put back; launch will");
                }
                Err(error)
            }
        }
    }

    fn standing(&self, staged: &Staged) -> Standing {
        let held = staged.file.with_file_name(HELD);
        if self.only.is_some()
            || !held.exists()
            || !held_is_newer(
                &held,
                &staged.keyring.backup,
                &staged.restored.manifest_name,
                &staged.restored.manifest,
            )
        {
            return Standing::Whole;
        }
        let facts = unsent_of(
            &held,
            &staged.keyring.backup,
            &staged.restored.manifest_name,
            &staged.restored.manifest,
        );
        let permitted = staged.permit.as_ref().is_some_and(|consent| {
            facts.frozen
                && Some(consent.local_writes) == facts.writes
                && consent.incoming_root.as_slice() == staged.restored.manifest_name.as_bytes()
        });
        if permitted {
            return Standing::Permitted;
        }
        Standing::Unsent(ask_of(
            &facts,
            staged.index,
            staged.keyring.vault_hex(),
            &staged.restored.manifest_name,
            staged.restored.manifest.taken_at_ms,
        ))
    }

    fn preserve_local(&self, staged: &Staged) -> Result<()> {
        match self.standing(staged) {
            Standing::Whole | Standing::Permitted => Ok(()),
            Standing::Unsent(_) => Err(CoreError::BackupUnreadable {
                detail: "this phone has changes outside this backup".to_owned(),
            }),
        }
    }

    fn adopt_over(
        &self,
        staged: &Staged,
        paired: &GrantedToken,
        kept: &Path,
    ) -> Result<wire::RestoredVault> {
        let gateway_id = paired.gateway_id.hex();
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
        reset_device_files(&plane);
        let ledger = plane.state()?;
        let now = now_ms();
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
        row.writer_token = Some(*paired.token.hash().as_bytes());
        ledger.add_gateway(&row).map_err(plane_error)?;
        ledger
            .observe_gateway_incarnation(&gateway_id, &staged.incarnation)
            .map_err(plane_error)?;
        ledger
            .confirm_records_writes(
                &gateway_id,
                &name,
                manifest.writes,
                u64::try_from(staged.head_set_ms).unwrap_or(0),
            )
            .map_err(plane_error)?;

        for checkpoint in &staged.pinned_checkpoints {
            ledger
                .pin_checkpoint(
                    &gateway_id,
                    checkpoint,
                    i64::try_from(now).unwrap_or(i64::MAX),
                )
                .map_err(plane_error)?;
        }
        let source = centraid_vault::backup::state::DeviceState::open_beside(&staged.file)
            .map_err(plane_error)?;
        let mut after = None;
        loop {
            let page = source
                .pinned_checkpoint_page(&gateway_id, after.as_ref(), 128)
                .map_err(plane_error)?;
            for checkpoint in &page {
                ledger
                    .pin_checkpoint(
                        &gateway_id,
                        checkpoint,
                        i64::try_from(now).unwrap_or(i64::MAX),
                    )
                    .map_err(plane_error)?;
            }
            if page.len() < 128 {
                break;
            }
            after = page.last().copied();
        }
        let root_bytes = tree::Node::Root(Box::new(manifest.clone())).encode();
        let root_ref = sealed::records_ref(&staged.keyring.backup, &name, &root_bytes)
            .and_then(TryInto::try_into)
            .map_err(|error| plane_error(error.into()))?;
        centraid_vault::backup::restore::adopt_baseline(
            &staged.keyring.backup,
            &root_ref,
            &source,
            &ledger,
            &staged.file,
        )
        .map_err(plane_error)?;
        drop(source);
        let derivatives_total =
            u32::try_from(ledger.blob_status().map_err(plane_error)?.tiers[0].total)
                .unwrap_or(u32::MAX);
        ledger.mark_restore_sources().map_err(plane_error)?;
        let reencoded = centraid_vault::file::protection::protect_restored(&staged.file, kept)?;
        centraid_vault::backup::restore::discard_index_file(kept)
            .map_err(|error| restore_error(error, staged.index))?;
        let restored_index = staged.file.with_extension("index.db");
        let kept_index = kept.with_extension("index.db");
        if restored_index.exists() {
            std::fs::rename(&restored_index, &kept_index).map_err(|error| {
                CoreError::Invariant {
                    context: format!("keeping the restored index: {error}"),
                }
            })?;
        }
        std::fs::rename(&staged.file, kept).map_err(|error| CoreError::Invariant {
            context: format!("keeping the restored vault as {}: {error}", kept.display()),
        })?;
        std::fs::File::open(
            kept.parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )
        .and_then(|parent| parent.sync_all())
        .map_err(|error| plane_error(error.into()))?;
        super::swap::placed(kept)?;
        // SQLCipher export changes the layout. Keep the mark invalid until a full range read.
        if !reencoded
            && let Err(error) =
                centraid_vault::backup::snapshot::record_restored_disk_mark(kept, &ledger)
        {
            tracing::warn!(%error,"restored vault will verify its physical ranges again");
        }
        let restored_vault = Vault::open(kept)?;
        ledger
            .reconcile_from_vault(&restored_vault)
            .map_err(plane_error)?;
        let rows = restored_vault.read(|connection| {
            Ok(centraid_vault::pagesource::census_of(connection)?
                .values()
                .copied()
                .sum::<i64>())
        })?;
        restored_vault.close()?;
        discard_node_cache(&staged.file);
        Ok(wire::RestoredVault {
            vault_id: staged.keyring.vault_hex(),
            index: staged.index,
            path: kept.to_string_lossy().into_owned(),
            rows,
            safety_number: pair::safety_number(&staged.keyring, &staged.gateway),
            derivatives_landed: 0,
            derivatives_total,
        })
    }
}

fn lay_down(
    store: &dyn centraid_vault::backup::store::Store,
    keyring: &Keyring,
    head: &WireName,
    file: &Path,
    index: u32,
    owner: Option<&crate::handle::HandleState>,
) -> Result<Restored> {
    let name = Name::from_bytes(*head.as_bytes());
    Restore::open(&keyring.backup, &[store], &name)
        .map_err(RestoreError::from)
        .and_then(|restore| {
            restore.records_with(file, &mut |done, total| {
                if let Some(owner) = owner {
                    owner.events().push(wire::Event {
                        kind: Some(wire::event::Kind::RestoreBytes(wire::RestoreBytes {
                            done,
                            total,
                        })),
                    });
                }
            })?;
            Ok(Restored {
                manifest: restore.root.clone(),
                manifest_name: restore.root_ref.name,
            })
        })
        .map_err(|error| restore_error(error, index))
}

fn reset_device_files(plane: &Plane) {
    let path = plane.state_path();
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.clone().into_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
#[path = "../../tests/common/writer.rs"]
pub(super) mod test_writer;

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
                    ..Default::default()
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
                None,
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
                let gateway = Plane::of(&file)
                    .state()
                    .expect("ledger")
                    .paired_gateway()
                    .expect("gateway")
                    .expect("the landed token survives cancellation");
                assert_eq!(gateway.epoch, epoch);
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
mod error_tests {
    use super::*;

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

    fn baseline(path: &Path, keys: &sealed::BackupKeys) -> (Name, Root) {
        let vault = Vault::open(path).expect("opens fixture");
        let state = centraid_vault::backup::state::DeviceState::open_beside(path).expect("state");
        let store = centraid_vault::backup::store::MemoryStore::new("held");
        let taken = centraid_vault::backup::snapshot::take_streaming(
            &vault,
            keys,
            &state,
            &store,
            centraid_vault::backup::snapshot::Options::at(10),
        )
        .expect("authenticated snapshot");
        let root = tree::root_of(&state, &taken.root).expect("root");
        vault.close().expect("closes");
        (taken.root.name, root)
    }

    fn root_name(keys: &sealed::BackupKeys, root: &Root) -> Name {
        tree::Node::Root(Box::new(root.clone()))
            .seal(keys)
            .expect("seals root")
            .name
    }

    #[test]
    fn an_authenticated_descendant_may_replace_a_fully_snapshotted_local_copy() {
        let dir = tempfile::tempdir().expect("directory");
        let held = dir.path().join("held.db");
        vault_with(&held, 1);
        let keys = sealed::BackupKeys::from_root(&[7; 32], &[42; 32]);
        let (name, local) = baseline(&held, &keys);
        let mut incoming = local.clone();
        incoming.parent_root = Some(name);
        incoming.ancestors.clear();
        incoming.writes += 1;
        incoming.taken_at_ms += 1;
        let incoming_name = root_name(&keys, &incoming);
        assert!(!held_is_newer(&held, &keys, &incoming_name, &incoming));
        assert!(!held_is_newer(&held, &keys, &name, &local));
    }

    #[test]
    fn divergent_or_locally_newer_checkpoints_are_preserved_without_count_ordering() {
        let dir = tempfile::tempdir().expect("directory");
        let held = dir.path().join("held.db");
        vault_with(&held, 1);
        let keys = sealed::BackupKeys::from_root(&[7; 32], &[42; 32]);
        let (name, local) = baseline(&held, &keys);
        let mut divergent = local.clone();
        divergent.taken_at_ms += 1;
        let divergent_name = root_name(&keys, &divergent);
        assert!(held_is_newer(&held, &keys, &divergent_name, &divergent));
        divergent.writes += 100;
        assert!(held_is_newer(
            &held,
            &keys,
            &root_name(&keys, &divergent),
            &divergent
        ));
        let mut parent = local.clone();
        parent.writes = parent.writes.saturating_sub(1);
        parent.taken_at_ms = 0;
        let parent_name = root_name(&keys, &parent);
        let mut child = local;
        child.parent_root = Some(parent_name);
        child.ancestors.clear();
        let child_plain = tree::Node::Root(Box::new(child)).encode();
        let child_name = sealed::name_of(&keys, sealed::Class::Records, &child_plain);
        let state = centraid_vault::backup::state::DeviceState::open_beside(&held).expect("state");
        state
            .put_node(&child_name, &child_plain)
            .expect("cache checkpoint");
        state
            .set_device(&centraid_vault::backup::state::Device {
                newest: Some((child_name, 11)),
            })
            .expect("local checkpoint");
        assert!(held_is_newer(&held, &keys, &parent_name, &parent));
        assert_ne!(name, parent_name);
    }

    #[test]
    fn unsnapshotted_local_edits_survive_a_remote_descendant_with_more_writes() {
        let dir = tempfile::tempdir().expect("directory");
        let held = dir.path().join("held.db");
        vault_with(&held, 1);
        let keys = sealed::BackupKeys::from_root(&[7; 32], &[42; 32]);
        let (name, local) = baseline(&held, &keys);
        let vault = Vault::open(&held).expect("opens");
        centraid_vault::testdoor::seed_backup_notes(&vault, 1, 64).expect("offline local edit");
        vault.close().expect("closes");
        let mut incoming = local;
        incoming.parent_root = Some(name);
        incoming.ancestors.clear();
        incoming.writes += 100;
        assert!(held_is_newer(
            &held,
            &keys,
            &root_name(&keys, &incoming),
            &incoming
        ));
    }

    #[test]
    fn a_missing_or_invalid_local_checkpoint_does_not_authorize_overwriting_healthy_data() {
        let dir = tempfile::tempdir().expect("directory");
        let held = dir.path().join("held.db");
        vault_with(&held, 1);
        let keys = sealed::BackupKeys::from_root(&[7; 32], &[42; 32]);
        let (name, root) = baseline(&held, &keys);
        let state = centraid_vault::backup::state::DeviceState::open_beside(&held).expect("state");
        assert!(
            state
                .forget_nodes_except(&std::collections::BTreeSet::new())
                .expect("loses cached nodes")
                > 0
        );
        state
            .put_node(&name, b"damaged cache")
            .expect("simulates cache corruption");
        assert_eq!(
            state.get_node(&name).expect("damaged cached node"),
            Some(b"damaged cache".to_vec())
        );
        assert!(held_is_newer(&held, &keys, &name, &root));
        state
            .set_device(&centraid_vault::backup::state::Device::default())
            .expect("cache lost");
        assert!(held_is_newer(&held, &keys, &name, &root));
    }

    #[test]
    fn a_restore_can_replace_a_structurally_damaged_local_copy() {
        let dir = tempfile::tempdir().expect("directory");
        let held = dir.path().join("held.db");
        vault_with(&held, 3);
        let keys = sealed::BackupKeys::from_root(&[7; 32], &[42; 32]);
        let (name, root) = baseline(&held, &keys);
        let mut bytes = std::fs::read(&held).expect("reads");
        let page = centraid_vault::file::PAGE_SIZE as usize;
        bytes[4 * page..5 * page].fill(0xA5);
        std::fs::write(&held, bytes).expect("corrupts pages");
        assert!(!held_is_newer(&held, &keys, &name, &root));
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
            fn incarnation(&self) -> std::result::Result<[u8; 16], StoreError> {
                Ok([0x42; 16])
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

#[cfg(test)]
mod unchecked_tests {
    use super::*;
    use crate::{Core, CoreConfig, Handle};
    use std::sync::Arc;

    const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

    struct Holds(Handle);

    impl crate::vaults::Vaults for Holds {
        fn foreground_id(&self) -> Option<String> {
            None
        }
        fn foreground_core(&self) -> Option<Handle> {
            None
        }
        fn held(&self) -> Vec<crate::vaults::HeldVault> {
            Vec::new()
        }
        fn core_of(&self, _: &str) -> Option<Handle> {
            None
        }
        fn awake(&self) -> Vec<Handle> {
            vec![self.0.clone()]
        }
        fn holdings(&self) -> wire::Holdings {
            wire::Holdings::default()
        }
        fn bring_to_front(&self, _: &str) -> bool {
            false
        }
        fn freeze(&self, _: &str, _: &str, _: u64) {}
        fn close_all(&self) {}
    }

    fn ask(handle: &Handle, kind: wire::request::Kind) -> Result<wire::response::Kind> {
        super::test_writer::with_writer_credentials(kind, |request| {
            handle
                .call(&wire::Request {
                    kind: Some(request),
                })
                .map(|reply| reply.kind.expect("an answer"))
        })
    }

    #[test]
    fn a_vault_held_outside_its_directory_fails_the_check_and_says_which() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let gateway_dir = tempfile::tempdir().expect("a directory");
        let gateway = runtime
            .block_on(centraid_gateway::server::harness::spawn(gateway_dir.path()))
            .expect("the gateway starts");
        let seed = || {
            centraid_identity::RecoveryPhrase::parse(WORDS)
                .expect("words")
                .seed()
        };
        let config = |path: PathBuf| {
            CoreConfig::new(path)
                .with_seed(seed(), 0)
                .with_pkarr_relays(Vec::new())
        };
        let old_dir = tempfile::tempdir().expect("a directory");
        let old = Core::open(config(old_dir.path().join("vault.db"))).expect("opens");
        old.with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("founds");
        ask(
            &old,
            wire::request::Kind::PairPhone(wire::PairRequest {
                credentials: None,
                payload: gateway.payload().to_json(),
                short_code: String::new(),
                ..Default::default()
            }),
        )
        .expect("pairs");
        ask(
            &old,
            wire::request::Kind::Drain(wire::DrainRequest {
                wants_snapshot: true,
                rule: wire::TransferRule::WifiOnly as i32,
                ..wire::DrainRequest::default()
            }),
        )
        .expect("drains");
        old.close();

        let phone = tempfile::tempdir().expect("a directory");
        let placed = phone.path().join("placed");
        std::fs::create_dir(&placed).expect("a directory");
        let held = Core::open(config(placed.join("vault.db"))).expect("opens");
        let mut front =
            CoreConfig::new(phone.path().join("custody.db")).with_pkarr_relays(Vec::new());
        front.create = false;
        let front = Core::open(front).expect("the restore door opens");
        front.attach_vaults(Arc::new(Holds(held)));
        let refused = ask(
            &front,
            wire::request::Kind::Restore(wire::RestoreRequest {
                phrase: WORDS.to_owned(),
                payload: gateway.payload().to_json(),
                confirm_unproven: true,
                ..wire::RestoreRequest::default()
            }),
        )
        .expect_err("the second copy is refused");

        assert_eq!(refused.code(), wire::ErrorCode::Internal);
        assert_eq!(
            unchecked_reason(&refused).as_deref(),
            Some("the vault this phone holds is not in its own directory")
        );
        front.close();
        runtime.block_on(gateway.shutdown());
    }

    #[test]
    fn the_logged_reason_holds_no_path_or_id() {
        let error = CoreError::Invariant {
            context: format!(
                "keeping /var/mobile/Documents/centraid-vault-0123456789abcdef/vault.db: node {} is not held",
                "ab".repeat(32)
            ),
        };
        assert_eq!(
            unchecked_reason(&error).as_deref(),
            Some("keeping <path> node <id> is not held")
        );
        assert_eq!(unchecked_reason(&CoreError::Unpaired), None);
    }
}
