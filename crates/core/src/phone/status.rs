//! **WHAT THE SHELL DRAWS ON THE BACKUP SCREEN** (`backup_status`, spec §6.6).
//!
//! Read from the device state, the tree nodes it caches and the vault's rows; it dials nothing,
//! because drawing a screen must not depend on somebody else's network.
//!
//! "Backed up" is per gateway and per class: records at `conf`; thumbnails and originals whole
//! when `troot` and `oroot` equal `conf`'s root (`engine::standing`). A file is confirmed when
//! every paired gateway lists its chunks in the confirmed tree of its class, so the line counts
//! what a restore would bring back and nothing a gateway merely said once.

use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::{self, Class, Name, PlaintextHash, Ref};
use centraid_vault::Vault;
use centraid_vault::backup::engine::{self, Env, Policy};
use centraid_vault::backup::files::{ContentFile, content_files};
use centraid_vault::backup::state::{DeviceState, Gateway, LocalSource, Reach};
use centraid_vault::backup::tree;

use super::drive::Conditions;
use super::{Keyring, Plane, first_item_ms, moved, plane_error, wire_destination};
use crate::error::Result;

/// How a gateway last answered, in the word the Backup screen draws.
const fn reach_state_of(reach: Reach, repairing: bool) -> wire::DestinationReach {
    use wire::DestinationReach as R;
    match reach {
        Reach::Ok if repairing => R::Repairing,
        Reach::Ok => R::Ok,
        Reach::Unreachable => R::Unreachable,
        Reach::Busy => R::Busy,
        Reach::Untrusted => R::Untrusted,
        Reach::PairAgain => R::PairAgain,
        Reach::Moved => R::Moved,
        Reach::Frozen => R::Frozen,
        Reach::TooOld => R::GatewayOld,
    }
}

/// The reason a gateway's last answer gives for waiting, when it gives one.
const fn wait_reason_of(reach: Reach) -> Option<wire::WaitReason> {
    use wire::WaitReason as W;
    match reach {
        Reach::Ok => None,
        Reach::Unreachable | Reach::Busy | Reach::Frozen => Some(W::Gateway),
        Reach::Untrusted => Some(W::Untrusted),
        Reach::PairAgain => Some(W::PairAgain),
        Reach::Moved => None,
        // "Update your gateway" is drawn from `DestinationReach::GatewayOld`; as a wait it is the
        // gateway's.
        Reach::TooOld => Some(W::Gateway),
    }
}

/// The sealed ref of a cached tree node, when the cache holds it and it still seals to its name.
pub(crate) fn node_ref(state: &DeviceState, keys: &sealed::BackupKeys, name: &Name) -> Option<Ref> {
    let plaintext = state.get_node(name).ok()??;
    sealed::records_ref(keys, name, &plaintext).ok()
}

/// The blobs subtree ref of a confirmed root, reading only the root node (1 SQLite lookup).
fn root_blobs_of(
    state: &DeviceState,
    keys: &sealed::BackupKeys,
    pointer: Option<(Name, u64)>,
) -> Option<Ref> {
    let (name, _) = pointer?;
    let reference = node_ref(state, keys, &name)?;
    let root = tree::root_of(state, &reference).ok()?;
    Some(root.blobs)
}

/// The hashes a confirmed root lists whole, by class: originals whose chunks are all listed, and
/// derivatives whose chunks are.
pub(crate) fn listed_hashes(
    state: &DeviceState,
    keys: &sealed::BackupKeys,
    pointer: Option<(Name, u64)>,
    class: Class,
) -> BTreeSet<PlaintextHash> {
    let mut out = BTreeSet::new();
    let Some(blobs) = root_blobs_of(state, keys, pointer) else {
        return out;
    };
    let Ok(entries) = tree::entries_of(state, &blobs) else {
        return out;
    };
    let want = match class {
        Class::Originals => tree::EntryKind::Original,
        Class::Thumbnails => tree::EntryKind::Thumbnail,
        Class::Records => return out,
    };
    for entry in entries {
        if entry.kind == want && entry.has_bytes() {
            out.insert(entry.h);
        }
    }
    out
}

pub(crate) fn held_hashes(
    state: &DeviceState,
    keys: &sealed::BackupKeys,
    gateway: &Gateway,
    class: Class,
) -> BTreeSet<PlaintextHash> {
    let pointer = if class == Class::Originals {
        gateway.oroot
    } else {
        gateway.troot
    };
    let mut hashes = listed_hashes(state, keys, pointer, class);
    if let Some((root, _)) = gateway.conf {
        hashes.extend(
            state
                .confirmed_media(&gateway.gateway_id, &root, class)
                .unwrap_or_default(),
        );
    }
    hashes
}

/// R4: the gateways that hold the original `h` whole, from the device state alone: every chunk of
/// it listed in the tree the gateway's `oroot` names, checked in `O(depth)` via `lookup_entry`. A
/// gateway a newer writer superseded is not one this phone feeds, and not one that counts.
///
/// # Errors
/// The device state's refusal.
pub(crate) fn holders(
    state: &DeviceState,
    keys: &sealed::BackupKeys,
    h: &PlaintextHash,
) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for gateway in state.gateways().map_err(plane_error)? {
        if gateway.moved_epoch.is_none()
            && (gateway.conf.is_some_and(|(root, _)| {
                state
                    .confirmed_media(&gateway.gateway_id, &root, Class::Originals)
                    .is_ok_and(|hashes| hashes.contains(h))
            }) || root_blobs_of(state, keys, gateway.oroot).is_some_and(|blobs_ref| {
                tree::lookup_entry(state, &blobs_ref, h)
                    .ok()
                    .flatten()
                    .is_some_and(|e| e.kind == tree::EntryKind::Original && e.has_bytes())
            }))
        {
            out.push(gateway.gateway_id);
        }
    }
    Ok(out)
}

/// **A RESTORE'S PROGRESS** (R3): `None` unless the restore left its marker. Previews and originals
/// are counted from the vault's content rows against the content store; what the OS library holds
/// is not owed, and counts as back.
///
/// # Errors
/// The device state's or the vault's refusal.
pub(crate) fn restore_progress(
    plane: &Plane,
    vault: &Vault,
    bytes: &centraid_blobs::ByteStore,
) -> Result<Option<wire::RestoreProgress>> {
    if !plane.originals_marker().exists() {
        return Ok(None);
    }
    let state = plane.state()?;
    let mut out = wire::RestoreProgress::default();
    let exclude_videos = plane.remembered().is_some_and(|c| c.exclude_videos);
    let have_local = |h: &PlaintextHash| -> Result<bool> {
        Ok(bytes
            .path_of(centraid_blobs::ContentHash::from_bytes(*h.as_bytes()))
            .map(|path| path.is_some())
            .unwrap_or(false)
            || state
                .local(h)
                .map_err(plane_error)?
                .is_some_and(|local| local.source == LocalSource::Os))
    };
    if let Some((root_name, _)) = state.device().map_err(plane_error)?.newest
        && let Some(plaintext) = state.get_node(&root_name).map_err(plane_error)?
        && let Ok(tree::Node::Root(root)) = tree::Node::decode(&plaintext)
        && let Ok(entries) = tree::entries_of(&state, &root.blobs)
    {
        for entry in entries {
            match entry.kind {
                tree::EntryKind::ExcludedOriginal => {}
                tree::EntryKind::Thumbnail => {
                    out.previews_total += 1;
                    out.previews_back += u64::from(have_local(&entry.h)?);
                }
                tree::EntryKind::Original => {
                    let video = entry
                        .media_type
                        .trim()
                        .to_ascii_lowercase()
                        .starts_with("video/");
                    if video && exclude_videos {
                        continue;
                    }
                    out.originals_total += 1;
                    out.originals_back += u64::from(have_local(&entry.h)?);
                }
            }
        }
        return Ok(Some(out));
    }
    for file in content_files(vault).map_err(plane_error)? {
        if file.is_original() && file.video && exclude_videos {
            continue;
        }
        let have = have_local(&file.h)?;
        let (total, back) = if file.is_original() {
            (&mut out.originals_total, &mut out.originals_back)
        } else {
            (&mut out.previews_total, &mut out.previews_back)
        };
        *total += 1;
        *back += u64::from(have);
    }
    Ok(Some(out))
}

/// R4 for many at once: of `hashes`, the ones no gateway holds whole, in the order given and
/// without repeats. Each gateway's `oroot` blobs ref is resolved once, then each hash is checked
/// in `O(depth)` via `lookup_entry`.
///
/// # Errors
/// The device state's refusal.
pub(crate) fn unheld(
    state: &DeviceState,
    keys: &sealed::BackupKeys,
    hashes: &[PlaintextHash],
) -> Result<Vec<PlaintextHash>> {
    let mut blobs_refs = Vec::new();
    for gateway in state.gateways().map_err(plane_error)? {
        if gateway.moved_epoch.is_none()
            && let Some(blobs_ref) = root_blobs_of(state, keys, gateway.oroot)
        {
            blobs_refs.push(blobs_ref);
        }
    }
    let mut seen = BTreeSet::new();
    Ok(hashes
        .iter()
        .filter(|h| {
            seen.insert(**h)
                && !blobs_refs.iter().any(|blobs| {
                    tree::lookup_entry(state, blobs, h)
                        .ok()
                        .flatten()
                        .is_some_and(|e| e.kind == tree::EntryKind::Original && e.has_bytes())
                })
        })
        .copied()
        .collect())
}

/// One paired gateway as a file is judged against it.
struct Replica {
    gateway: Gateway,
    originals: BTreeSet<PlaintextHash>,
    thumbnails: BTreeSet<PlaintextHash>,
    standing: engine::Standing,
    debt: engine::Debt,
    /// `conf` is the newest snapshot's root: records are backed up as of now.
    current: bool,
    behind_files: u64,
    behind_bytes: u64,
    held_bytes: u64,
    /// Files of each media class this gateway holds whole (the counts behind `ClassStatus.held`).
    held_thumbnails: u64,
    held_originals: u64,
    /// The reason the gateway gave when it refused the last pass, while it has not been fed since.
    refusal: Option<wire::WaitReason>,
}

impl Replica {
    fn holds(&self, file: &ContentFile) -> bool {
        if file.is_original() {
            self.originals.contains(&file.h)
        } else {
            self.thumbnails.contains(&file.h)
        }
    }

    fn classes(&self, total: &Totals) -> Vec<wire::ClassStatus> {
        class_rows(
            self.current,
            self.current && self.standing.thumbnails && self.held_thumbnails == total.thumbnails,
            self.current && self.standing.originals && self.held_originals == total.originals,
            self.debt,
            total,
            (self.held_thumbnails, self.held_originals),
        )
    }
}

fn class_rows(
    records: bool,
    thumbnails: bool,
    originals: bool,
    debt: engine::Debt,
    total: &Totals,
    held: (u64, u64),
) -> Vec<wire::ClassStatus> {
    vec![
        wire::ClassStatus {
            class: wire::BackupClass::Records as i32,
            backed_up: records,
            owed: debt.records,
            total: 0,
            held: 0,
            waiting: Vec::new(),
        },
        wire::ClassStatus {
            class: wire::BackupClass::Thumbnails as i32,
            backed_up: thumbnails,
            owed: debt.thumbnails,
            total: total.thumbnails,
            held: held.0,
            waiting: Vec::new(),
        },
        wire::ClassStatus {
            class: wire::BackupClass::Originals as i32,
            backed_up: originals,
            owed: debt.originals,
            total: total.originals,
            held: held.1,
            waiting: Vec::new(),
        },
    ]
}

/// How many files each media class covers, a video the member left out not among them.
#[derive(Debug, Default, Clone)]
struct Totals {
    thumbnails: u64,
    originals: u64,
    /// Why files wait, by class: (thumbnails, originals).
    waiting: (BTreeMap<i32, u64>, BTreeMap<i32, u64>),
}

/// What the files say, in the shape the status needs.
#[derive(Debug, Default, Clone)]
struct Counted {
    total: u64,
    confirmed: u64,
    total_bytes: u64,
    confirmed_bytes: u64,
    pending_bytes: u64,
    left_out_items: u64,
    left_out_bytes: u64,
    waiting: BTreeMap<i32, u64>,
    oldest_waiting_ms: Option<i64>,
    library: (u64, u64),
}

#[derive(Debug, PartialEq, Eq)]
struct CoverageKey {
    generation: u64,
    blobs: Name,
    revision: i64,
    gateway: String,
    confirmed: Option<Name>,
    thumbnails: Option<Name>,
    originals: Option<Name>,
    conditions: Conditions,
    reach: Reach,
    refusal: Option<wire::WaitReason>,
    relayed: bool,
    custom: bool,
    no_room: bool,
    paired: u64,
}

#[derive(Debug, Clone)]
pub(super) struct Coverage {
    key: std::sync::Arc<CoverageKey>,
    counted: Counted,
    totals: Totals,
    held: (u64, u64),
}

/// **What the shell draws on the backup screen** (`backup_status`).
///
/// # Errors
/// The device state's refusal, or a vault that will not read.
pub fn backup_status(
    plane: &Plane,
    vault: Option<&Vault>,
    keys: Option<&Keyring>,
) -> Result<wire::BackupStatusResponse> {
    let state = plane.state()?;
    let staging_bytes = plane.staging()?.used().map_err(plane_error)?;
    let gateways = state.gateways().map_err(plane_error)?;
    let conditions = Conditions::remembered(plane, plane.asking());
    let staging = plane.staging()?;
    let env = match (vault, keys) {
        (Some(vault), Some(keys)) => Some(Env::new(
            vault,
            &keys.backup,
            &state,
            &staging,
            Policy::WIFI,
            super::now_ms(),
        )),
        _ => None,
    };
    let newest = match &env {
        Some(env) => env.newest().map_err(plane_error)?,
        None => None,
    };
    let records_current = match (vault, newest.as_ref()) {
        (Some(vault), Some(reference)) => {
            let root = tree::root_of(&state, reference).map_err(plane_error)?;
            vault.read(|connection| {
                Ok(centraid_vault::clock::writes_and_written_at(connection)?.0)
            })? == i64::try_from(root.writes).unwrap_or(i64::MAX)
        }
        _ => false,
    };
    let cache_key = match (vault, keys, newest.as_ref(), gateways.as_slice()) {
        (Some(vault), Some(keys), Some(reference), [g]) if g.moved_epoch.is_none() => {
            let root = tree::root_of(&state, reference).map_err(plane_error)?;
            let notes = plane.notes(&g.gateway_id);
            if centraid_vault::backup::snapshot::inventory_current(vault, &root.blobs.name)
                .map_err(plane_error)?
            {
                let blobs = |pointer| root_blobs_of(&state, &keys.backup, pointer).map(|r| r.name);
                Some(std::sync::Arc::new(CoverageKey {
                    generation: centraid_vault::backup::files::library_generation(vault),
                    blobs: root.blobs.name,
                    revision: state.coverage_revision().map_err(plane_error)?,
                    gateway: g.gateway_id.clone(),
                    confirmed: blobs(g.conf),
                    thumbnails: blobs(g.troot),
                    originals: blobs(g.oroot),
                    conditions,
                    reach: g.reach,
                    refusal: notes.refusal,
                    relayed: notes.relayed,
                    custom: g.relay_custom,
                    no_room: plane.no_room(),
                    paired: g.paired_ms,
                }))
            } else {
                None
            }
        }
        _ => None,
    };
    let cached = plane
        .coverage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .filter(|c| Some(&c.key) == cache_key.as_ref())
        .cloned();
    let mut replicas: Vec<Replica> = Vec::new();
    for gateway in &gateways {
        let standing = engine::standing(&state, &gateway.gateway_id).map_err(plane_error)?;
        let debt = match &env {
            Some(env) => engine::debt(env, &gateway.gateway_id).map_err(plane_error)?,
            None => engine::Debt::default(),
        };
        let (originals, thumbnails) = match keys.filter(|_| cached.is_none()) {
            Some(keys) => (
                held_hashes(&state, &keys.backup, gateway, Class::Originals),
                held_hashes(&state, &keys.backup, gateway, Class::Thumbnails),
            ),
            None => (BTreeSet::new(), BTreeSet::new()),
        };
        replicas.push(Replica {
            current: gateway
                .conf
                .zip(newest.as_ref())
                .is_some_and(|((name, _), root)| records_current && name == root.name),
            gateway: gateway.clone(),
            originals,
            thumbnails,
            standing,
            debt,
            behind_files: 0,
            behind_bytes: 0,
            held_bytes: 0,
            held_thumbnails: 0,
            held_originals: 0,
            refusal: plane
                .notes(&gateway.gateway_id)
                .refusal
                .filter(|_| matches!(gateway.reach, Reach::Ok | Reach::Unreachable)),
        });
    }
    // A GATEWAY A NEWER WRITER SUPERSEDED IS NOT FED, and so is not one a file waits for.
    let fed: Vec<usize> = replicas
        .iter()
        .enumerate()
        .filter(|(_, replica)| replica.gateway.moved_epoch.is_none())
        .map(|(index, _)| index)
        .collect();

    let mut counted = Counted::default();
    let mut totals = Totals::default();
    if let Some(saved) = cached {
        counted = saved.counted;
        totals = saved.totals;
        let replica = &mut replicas[0];
        replica.held_bytes = counted.confirmed_bytes;
        replica.behind_bytes = counted.pending_bytes;
        replica.behind_files = totals.originals + totals.thumbnails - counted.confirmed;
        (replica.held_thumbnails, replica.held_originals) = saved.held;
    } else if let Some(vault) = vault
        && keys.is_some()
    {
        let earliest_pairing = gateways
            .iter()
            .filter(|gateway| gateway.moved_epoch.is_none())
            .map(|gateway| i64::try_from(gateway.paired_ms).unwrap_or(0))
            .min();
        for file in content_files(vault).map_err(plane_error)? {
            counted.total += 1;
            let leaves_out = file.is_original() && file.video && !conditions.counts(true);
            if leaves_out {
                counted.left_out_items += 1;
                counted.left_out_bytes = counted.left_out_bytes.saturating_add(file.len);
                continue;
            }
            counted.total_bytes = counted.total_bytes.saturating_add(file.len);
            if file.is_original() {
                totals.originals += 1;
            } else {
                totals.thumbnails += 1;
            }
            let lagging: Vec<usize> = fed
                .iter()
                .copied()
                .filter(|index| !replicas[*index].holds(&file))
                .collect();
            for index in &fed {
                if replicas[*index].holds(&file) {
                    replicas[*index].held_bytes =
                        replicas[*index].held_bytes.saturating_add(file.len);
                    if file.is_original() {
                        replicas[*index].held_originals += 1;
                    } else {
                        replicas[*index].held_thumbnails += 1;
                    }
                }
            }
            if !fed.is_empty() && lagging.is_empty() {
                counted.confirmed += 1;
                counted.confirmed_bytes = counted.confirmed_bytes.saturating_add(file.len);
                continue;
            }
            counted.pending_bytes = counted.pending_bytes.saturating_add(file.len);
            if let Some(made) = centraid_vault::clock::parse_iso_ms(&file.created_at) {
                counted.oldest_waiting_ms =
                    Some(counted.oldest_waiting_ms.map_or(made, |old| old.min(made)));
            }
            for index in &lagging {
                replicas[*index].behind_files += 1;
                replicas[*index].behind_bytes =
                    replicas[*index].behind_bytes.saturating_add(file.len);
            }
            let reason = match lagging.first().map(|index| &replicas[*index]) {
                None => wire::WaitReason::Gateway,
                Some(replica) => {
                    waiting_reason(plane, &state, &conditions, replica, &file, newest.as_ref())?
                }
            };
            *counted.waiting.entry(reason as i32).or_default() += 1;
            let class = if file.is_original() {
                &mut totals.waiting.1
            } else {
                &mut totals.waiting.0
            };
            *class.entry(reason as i32).or_default() += 1;
        }
        counted.library = centraid_vault::backup::files::library_coverage(
            vault,
            |h| !fed.is_empty() && fed.iter().all(|i| replicas[*i].originals.contains(h)),
            &state.waiting_ids().map_err(plane_error)?,
        )
        .map_err(plane_error)?;
        counted.oldest_waiting_ms = counted
            .oldest_waiting_ms
            .map(|made| made.max(earliest_pairing.unwrap_or(0)));
        if let Some(key) = cache_key
            && state.coverage_revision().map_err(plane_error)? == key.revision
        {
            *plane
                .coverage
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Coverage {
                key,
                counted: counted.clone(),
                totals: totals.clone(),
                held: (replicas[0].held_thumbnails, replicas[0].held_originals),
            });
        }
    }

    // THE OLDEST CONFIRMATION, not the newest: "backed up" says all are current (NB1).
    let acked_at_ms = fed
        .iter()
        .filter_map(|index| replicas[*index].gateway.conf.map(|(_, at)| at))
        .min()
        .filter(|_| {
            fed.iter()
                .all(|index| replicas[*index].gateway.conf.is_some())
        });
    let snapshot_ms = |gateway: &Gateway| -> Option<u64> {
        let (name, _) = gateway.conf?;
        let reference = node_ref(&state, &keys?.backup, &name)?;
        tree::root_of(&state, &reference)
            .ok()
            .map(|root| root.taken_at_ms)
    };
    let last_snapshot_ms = fed
        .iter()
        .map(|index| snapshot_ms(&replicas[*index].gateway))
        .collect::<Option<Vec<u64>>>()
        .and_then(|all| all.into_iter().min());
    let mut wired = Vec::with_capacity(replicas.len());
    for replica in &replicas {
        let gateway = &replica.gateway;
        let mut row = wire_destination(gateway);
        row.held_bytes = replica.held_bytes;
        row.behind_files = replica.behind_files;
        row.behind_bytes = replica.behind_bytes;
        let head_ms = snapshot_ms(gateway);
        row.head_snapshot_ms = head_ms.and_then(|at| i64::try_from(at).ok());
        row.records_behind = !replica.current;
        // A gateway whose head went backwards is found by the engine's recovery pass (§6.2 step
        // 1), which keeps that on the gateway's row until a new head is confirmed there.
        row.rolled_back = gateway.regressed;
        let notes = plane.notes(&gateway.gateway_id);
        row.held_count = notes.held_count;
        row.held_purge_at_ms = notes.held_purge_at_ms;
        row.held_undoable = notes.held_count;
        row.sample_checked = notes.sample_checked;
        row.sample_of = notes.sample_of;
        row.manifest_unreadable = notes.manifest_unreadable;
        row.reach_state = if replica.refusal.is_some() {
            wire::DestinationReach::Refused
        } else {
            reach_state_of(gateway.reach, notes.damaged)
        } as i32;
        row.reach = replica
            .refusal
            .or_else(|| wait_reason_of(gateway.reach))
            .unwrap_or(wire::WaitReason::Unspecified) as i32;
        row.classes = replica.classes(&totals);
        wired.push(row);
    }
    let classes = aggregate(&replicas, &fed, &totals);
    Ok(wire::BackupStatusResponse {
        destinations: wired,
        acked_at_ms: acked_at_ms.and_then(|ms| i64::try_from(ms).ok()),
        last_snapshot_ms: last_snapshot_ms.and_then(|ms| i64::try_from(ms).ok()),
        pending_bytes: counted.pending_bytes,
        content_total: counted.total,
        content_confirmed: counted.confirmed,
        spool_bytes: staging_bytes,
        waiting: counted
            .waiting
            .iter()
            .map(|(reason, count)| wire::Waiting {
                reason: *reason,
                count: *count,
            })
            .collect(),
        frozen: moved(&state)?.is_some(),
        total_bytes: counted.total_bytes,
        confirmed_bytes: counted.confirmed_bytes,
        left_out_items: counted.left_out_items,
        left_out_bytes: counted.left_out_bytes,
        oldest_waiting_ms: counted.oldest_waiting_ms,
        first_item_ms: vault.and_then(first_item_ms),
        classes,
        restoring: None,
        library_total: counted.library.0,
        library_confirmed: (!fed.is_empty() && fed.iter().all(|i| replicas[*i].current))
            .then_some(counted.library.1),
        library_waiting: state.library_waiting().map_err(plane_error)?,
    })
}

/// Every class, least advanced gateway first: backed up only if every fed gateway has it, and
/// the most any of them is still owed.
fn aggregate(replicas: &[Replica], fed: &[usize], totals: &Totals) -> Vec<wire::ClassStatus> {
    let waiting_rows = |by: &BTreeMap<i32, u64>| {
        by.iter()
            .map(|(reason, count)| wire::Waiting {
                reason: *reason,
                count: *count,
            })
            .collect::<Vec<_>>()
    };
    let mut rows = class_rows(
        !fed.is_empty(),
        !fed.is_empty(),
        !fed.is_empty(),
        engine::Debt::default(),
        totals,
        if fed.is_empty() {
            (0, 0)
        } else {
            (totals.thumbnails, totals.originals)
        },
    );
    for index in fed {
        for (row, theirs) in rows.iter_mut().zip(replicas[*index].classes(totals)) {
            row.backed_up &= theirs.backed_up;
            row.owed = row.owed.max(theirs.owed);
            row.held = row.held.min(theirs.held);
        }
    }
    rows[1].held = totals
        .thumbnails
        .saturating_sub(totals.waiting.0.values().sum());
    rows[2].held = totals
        .originals
        .saturating_sub(totals.waiting.1.values().sum());
    rows[1].waiting = waiting_rows(&totals.waiting.0);
    rows[2].waiting = waiting_rows(&totals.waiting.1);
    rows
}

/// Why one unconfirmed file waits at `replica`, in the order the member can act on: what the
/// gateway last said, the phone's room, the member's rule, the bytes only the OS holds, then
/// nothing but time.
fn waiting_reason(
    plane: &Plane,
    state: &DeviceState,
    conditions: &Conditions,
    replica: &Replica,
    file: &ContentFile,
    newest: Option<&Ref>,
) -> Result<wire::WaitReason> {
    if let Some(reason) = replica
        .refusal
        .or_else(|| wait_reason_of(replica.gateway.reach))
    {
        return Ok(reason);
    }
    if plane.no_room() {
        return Ok(wire::WaitReason::NoRoom);
    }
    let class = if file.is_original() {
        Class::Originals
    } else {
        Class::Thumbnails
    };
    if !conditions.admits(class, file.video) {
        return Ok(
            if conditions.rule == wire::TransferRule::Manual && !conditions.asked {
                wire::WaitReason::Ask
            } else if file.video && !conditions.metered && !conditions.charging && !conditions.asked
            {
                wire::WaitReason::Charger
            } else {
                wire::WaitReason::Wifi
            },
        );
    }
    if file.is_original()
        && plane.notes(&replica.gateway.gateway_id).relayed
        && !replica.gateway.relay_custom
    {
        return Ok(wire::WaitReason::Relayed);
    }
    if file.is_original()
        && state
            .local(&file.h)
            .map_err(plane_error)?
            .is_some_and(|local| local.source == LocalSource::Os)
    {
        // The bytes are the library's until they stream once and then, window by window, again.
        return Ok(wire::WaitReason::Bytes);
    }
    let _ = newest;
    Ok(wire::WaitReason::Window)
}
