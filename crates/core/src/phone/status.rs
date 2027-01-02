use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_blobs::{ByteStore, ContentHash};
use centraid_media::sealed::{self, Name, PlaintextHash, RecordsRef};
use centraid_vault::Vault;
use centraid_vault::backup::state::{Absent, BlobRow, BlobStatus, DeviceState, Gateway, Reach};
use centraid_vault::backup::tree;

use super::drive::Conditions;
use super::{Keyring, Plane, first_item_ms, plane_error, wire_destination};
use crate::error::Result;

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

const fn wait_reason_of(reach: Reach) -> Option<wire::WaitReason> {
    use wire::WaitReason as W;
    match reach {
        Reach::Ok | Reach::Moved => None,
        Reach::Unreachable | Reach::Busy | Reach::Frozen | Reach::TooOld => Some(W::Gateway),
        Reach::Untrusted => Some(W::Untrusted),
        Reach::PairAgain => Some(W::PairAgain),
    }
}

const MAX_RESTORE_STATE_HASHES: usize = 2_000;

pub(crate) fn node_ref(
    state: &DeviceState,
    keys: &sealed::BackupKeys,
    name: &Name,
) -> Option<RecordsRef> {
    let plaintext = state.get_node(name).ok()??;
    sealed::records_ref(keys, name, &plaintext)
        .ok()?
        .try_into()
        .ok()
}

pub(crate) fn holders(
    state: &DeviceState,
    _keys: &sealed::BackupKeys,
    hash: &PlaintextHash,
) -> Result<Vec<String>> {
    if !state.blob_confirmed(hash).map_err(plane_error)? {
        return Ok(Vec::new());
    }
    Ok(state
        .paired_gateway()
        .map_err(plane_error)?
        .into_iter()
        .filter(|gateway| gateway.is_writer() && gateway.conf.is_some())
        .map(|gateway| gateway.gateway_id)
        .collect())
}

pub(crate) fn unheld(
    state: &DeviceState,
    _keys: &sealed::BackupKeys,
    hashes: &[PlaintextHash],
) -> Result<Vec<PlaintextHash>> {
    let paired = state
        .paired_gateway()
        .map_err(plane_error)?
        .is_some_and(|gateway| gateway.is_writer() && gateway.conf.is_some());
    let mut seen = BTreeSet::new();
    let mut missing = Vec::new();
    for hash in hashes {
        if seen.insert(*hash) && (!paired || !state.blob_confirmed(hash).map_err(plane_error)?) {
            missing.push(*hash);
        }
    }
    Ok(missing)
}

pub(crate) type LibraryUnread<'a> = &'a dyn Fn(&DeviceState) -> Result<bool>;

/// The ledger's counts, those of originals no copy exists of apart: they are in no other count.
fn counts_of(state: &DeviceState, library_unread: LibraryUnread<'_>) -> Result<BlobStatus> {
    let mut counts = state.blob_status().map_err(plane_error)?;
    if counts.absent != Absent::default() && library_unread(state)? {
        counts.absent = Absent::default();
    }
    Ok(counts.without_absent())
}

pub(crate) fn restore_progress(
    plane: &Plane,
    bytes: &ByteStore,
    library_unread: LibraryUnread<'_>,
) -> Result<Option<wire::RestoreProgress>> {
    progress_of(plane, &*plane.state()?, Some(bytes), library_unread)
}

pub(super) fn needs_space(free: Option<u64>, bytes: &ByteStore, next: &BlobRow) -> bool {
    let Some(free) = free else {
        return false;
    };
    if next.size <= free {
        return false;
    }
    let hash = ContentHash::from_bytes(*next.hash.as_bytes());
    matches!(bytes.path_of(hash), Ok(None))
        && bytes
            .recovery_size(hash)
            .is_some_and(|partial| next.size.saturating_sub(partial) > free)
}

fn progress_of(
    plane: &Plane,
    state: &DeviceState,
    bytes: Option<&ByteStore>,
    library_unread: LibraryUnread<'_>,
) -> Result<Option<wire::RestoreProgress>> {
    let pending = state.restore_blob_page(None, 1).map_err(plane_error)?;
    let Some(next) = pending.first() else {
        return Ok(None);
    };
    let counts = counts_of(state, library_unread)?;
    Ok(Some(wire::RestoreProgress {
        needs_space: bytes
            .is_some_and(|store| needs_space(plane.available_bytes(store.root()), store, next)),
        previews_total: counts.tiers[0].total,
        previews_back: counts.tiers[0].local_count,
        originals_total: counts.tiers[1].total.saturating_add(counts.tiers[2].total),
        originals_back: counts.tiers[1]
            .local_count
            .saturating_add(counts.tiers[2].local_count),
    }))
}

pub(crate) fn restore_state(
    plane: &Plane,
    bytes: Option<&ByteStore>,
    library_unread: LibraryUnread<'_>,
    request: &wire::RestoreStateRequest,
) -> Result<wire::RestoreStateResponse> {
    let state = plane.state()?;
    let asked = request
        .content_hashes
        .iter()
        .take(MAX_RESTORE_STATE_HASHES)
        .map(|raw| super::hash_of(raw))
        .collect::<Result<Vec<_>>>()?;
    let raw = |hashes: Vec<PlaintextHash>| {
        hashes
            .into_iter()
            .map(|hash| hash.as_bytes().to_vec())
            .collect::<Vec<_>>()
    };
    let mut absent = state.originals_absent(&asked).map_err(plane_error)?;
    if !absent.is_empty() && library_unread(&state)? {
        absent.clear();
    }
    let progress = progress_of(plane, &state, bytes, library_unread)?;
    let not_back = if progress.is_some() {
        state.originals_not_back(&asked).map_err(plane_error)?
    } else {
        Vec::new()
    };
    Ok(wire::RestoreStateResponse {
        progress,
        not_back: raw(not_back),
        absent: raw(absent),
    })
}

struct BackupHealth {
    paired: Option<Gateway>,
    counts: BlobStatus,
    writes: Option<u64>,
    snapshot_ms: Option<i64>,
}

pub fn backup_status(
    plane: &Plane,
    vault: Option<&Vault>,
    keys: Option<&Keyring>,
    library_unread: LibraryUnread<'_>,
) -> Result<wire::BackupStatusResponse> {
    let state = plane.state()?;
    let _snapshot = state.check_read_snapshot().map_err(plane_error)?;
    let paired = state.paired_gateway().map_err(plane_error)?;
    let counts = counts_of(&state, library_unread)?;
    let mut conditions = Conditions::remembered(plane, plane.asking());
    // Until a pass has read the link, nothing may be said to wait for Wi-Fi.
    conditions.metered &= plane.remembered().is_some();
    let writes = vault
        .map(|vault| vault.read(centraid_vault::clock::writes_and_written_at))
        .transpose()?
        .map(|(writes, _)| u64::try_from(writes).unwrap_or(0));
    let snapshot_ms = paired.as_ref().and_then(|gateway| {
        let (name, _) = gateway.conf?;
        let reference = node_ref(&state, &keys?.backup, &name)?;
        let root = tree::root_of(&*state, &reference).ok()?;
        i64::try_from(root.taken_at_ms).ok()
    });
    let health = BackupHealth {
        paired,
        counts,
        writes,
        snapshot_ms,
    };
    let forgotten = if health.paired.is_some() {
        None
    } else {
        state.forgotten_gateway().map_err(plane_error)?
    };
    Ok(wire::BackupStatusResponse {
        gateway_tries: plane.gateway_tries() as u64,
        forgotten: forgotten
            .map(|(label, last_ack_ms)| wire::ForgottenGateway { label, last_ack_ms }),
        ..health.status(conditions, vault.and_then(first_item_ms))
    })
}

impl BackupHealth {
    fn status(
        self,
        conditions: Conditions,
        first_item_ms: Option<i64>,
    ) -> wire::BackupStatusResponse {
        let Self {
            paired: destination,
            counts,
            writes,
            snapshot_ms,
        } = self;
        let notes = destination
            .as_ref()
            .map(|gateway| gateway.notes)
            .unwrap_or_default();
        let frozen = destination
            .as_ref()
            .is_some_and(|gateway| gateway.superseded().is_some());
        let gateway = destination.as_ref().filter(|_| !frozen);
        let paired = gateway.is_some();
        let checkpoint = gateway.is_some_and(|gateway| gateway.conf.is_some());
        let records_current = gateway.is_some_and(|gateway| {
            gateway.conf.is_some() && writes.is_some_and(|writes| gateway.acked_writes >= writes)
        });
        let previews = &counts.tiers[0];
        let originals_total = counts.tiers[1].total.saturating_add(counts.tiers[2].total);
        let originals_held = counts.tiers[1].held.saturating_add(counts.tiers[2].held);
        let total = previews.total.saturating_add(originals_total);
        let held = previews.held.saturating_add(originals_held);
        let total_bytes = counts
            .tiers
            .iter()
            .map(|tier| tier.total_bytes)
            .sum::<u64>();
        let held_bytes = counts.tiers.iter().map(|tier| tier.held_bytes).sum::<u64>();
        let photos = counts.tiers.iter().map(|tier| tier.photos).sum::<u64>();
        let photos_held = counts
            .tiers
            .iter()
            .map(|tier| tier.photos_held)
            .sum::<u64>();
        let pending = total.saturating_sub(held);
        let refusal = notes
            .refusal_code
            .and_then(|code| wire::WaitReason::try_from(code).ok())
            .filter(|reason| *reason != wire::WaitReason::Unspecified)
            .filter(|_| gateway.is_some_and(|d| d.reach == Reach::Ok));
        let reason = gateway
            .and_then(|gateway| refusal.or_else(|| wait_reason_of(gateway.reach)))
            .unwrap_or_else(|| {
                if !paired {
                    wire::WaitReason::Gateway
                } else if conditions.rule == wire::TransferRule::Manual && !conditions.asked {
                    wire::WaitReason::Ask
                } else if !conditions
                    .policy()
                    .allows(centraid_media::sealed::Class::Originals, false)
                {
                    wire::WaitReason::Wifi
                } else {
                    wire::WaitReason::Window
                }
            });
        let waiting = |tiers: &[centraid_vault::backup::state::TierStatus], discovery: bool| {
            use wire::WaitReason as Reason;
            let mut by_reason = std::collections::BTreeMap::<i32, u64>::new();
            let mut note = |reason: Reason, count| {
                if count > 0 {
                    *by_reason.entry(reason as i32).or_default() += count;
                }
            };
            for tier in tiers {
                let unresolved = tier.total.saturating_sub(tier.held);
                let mut remaining = unresolved;
                for (reason, count) in [
                    (Reason::Wifi, tier.waiting_wifi),
                    (Reason::Relayed, tier.waiting_direct),
                    (Reason::Icloud, tier.waiting_cloud),
                    (Reason::LibraryUnreadable, tier.waiting_unreadable),
                    (
                        Reason::Bytes,
                        if paired
                            && gateway.is_some_and(|gateway| gateway.reach == Reach::Ok)
                            && !conditions.metered
                        {
                            tier.os_pending
                        } else {
                            0
                        },
                    ),
                ] {
                    let count = count.min(remaining);
                    note(reason, count);
                    remaining -= count;
                }
                note(reason, remaining);
            }
            if discovery {
                note(Reason::Icloud, counts.discovery_cloud);
                note(Reason::LibraryUnreadable, counts.discovery_unreadable);
                note(
                    Reason::Bytes,
                    counts
                        .discovery_pending
                        .saturating_sub(counts.discovery_cloud)
                        .saturating_sub(counts.discovery_unreadable),
                );
            }
            by_reason
                .into_iter()
                .map(|(reason, count)| wire::Waiting { reason, count })
                .collect()
        };
        let classes = vec![
            wire::ClassStatus {
                class: wire::BackupClass::Records as i32,
                backed_up: records_current,
                owed: u64::from(!records_current),
                total: 0,
                held: 0,
                waiting: Vec::new(),
            },
            wire::ClassStatus {
                class: wire::BackupClass::Thumbnails as i32,
                backed_up: checkpoint
                    && counts.discovery_pending == 0
                    && previews.held == previews.total,
                owed: previews.total.saturating_sub(previews.held),
                total: previews.total,
                held: if paired { previews.held } else { 0 },
                waiting: waiting(&counts.tiers[..1], false),
            },
            wire::ClassStatus {
                class: wire::BackupClass::Originals as i32,
                backed_up: checkpoint
                    && counts.discovery_pending == 0
                    && originals_held == originals_total,
                owed: originals_total.saturating_sub(originals_held),
                total: originals_total,
                held: if paired { originals_held } else { 0 },
                waiting: waiting(&counts.tiers[1..], true),
            },
        ];
        let mut destinations = Vec::new();
        if let Some(gateway) = &destination {
            let mut row = wire_destination(gateway);
            row.held_bytes = held_bytes;
            row.behind_files = pending.saturating_add(counts.discovery_pending);
            row.behind_bytes = total_bytes.saturating_sub(held_bytes);
            row.head_snapshot_ms = snapshot_ms;
            row.records_behind = writes.is_some_and(|writes| gateway.acked_writes < writes);
            row.rolled_back = gateway.regressed;
            row.held_count = u32::try_from(notes.held_count).unwrap_or(u32::MAX);
            row.held_purge_at_ms = notes.held_purge_at_ms.unwrap_or(0);
            row.held_undoable = row.held_count;
            row.sample_checked = u32::try_from(notes.sample_checked).unwrap_or(u32::MAX);
            row.sample_of = u32::try_from(notes.sample_of).unwrap_or(u32::MAX);
            row.manifest_unreadable = notes.manifest_unreadable;
            row.reach_state = if gateway.claim_sent && gateway.reach != Reach::TooOld {
                wire::DestinationReach::Unsettled
            } else if refusal.is_some() {
                wire::DestinationReach::Refused
            } else {
                reach_state_of(gateway.reach, notes.damaged)
            } as i32;
            row.reach = refusal
                .or_else(|| wait_reason_of(gateway.reach))
                .unwrap_or(wire::WaitReason::Unspecified) as i32;
            row.classes = classes.clone();
            destinations.push(row);
        }
        wire::BackupStatusResponse {
            destinations,
            acked_at_ms: gateway
                .and_then(|gateway| gateway.conf)
                .and_then(|(_, at)| i64::try_from(at).ok()),
            last_snapshot_ms: gateway.and(snapshot_ms),
            pending_bytes: total_bytes.saturating_sub(held_bytes),
            content_total: total.saturating_add(counts.excluded_count),
            content_confirmed: if paired { held } else { 0 },
            spool_bytes: 0,
            waiting: waiting(&counts.tiers, true),
            frozen,
            total_bytes,
            confirmed_bytes: if paired { held_bytes } else { 0 },
            left_out_items: counts.excluded_count,
            left_out_bytes: counts.excluded_bytes,
            oldest_waiting_ms: counts
                .tiers
                .iter()
                .filter_map(|tier| tier.oldest_pending_ms)
                .min()
                .map(|oldest| {
                    oldest.max(
                        gateway
                            .and_then(|gateway| i64::try_from(gateway.paired_ms).ok())
                            .unwrap_or(0),
                    )
                }),
            first_item_ms,
            classes,
            restoring: None,
            pending_writes: writes
                .unwrap_or(0)
                .saturating_sub(gateway.map_or(0, |gateway| gateway.acked_writes)),
            discovery_pending: counts.discovery_pending,
            discovery_unreadable: counts.discovery_unreadable,
            photos_total: photos.saturating_add(counts.discovery_pending),
            photos_held: if paired { photos_held } else { 0 },
            gateway_tries: 0,
            checking: None,
            forgotten: None,
            absent_photos: counts.absent.photos,
            absent_videos: counts.absent.videos,
            absent_files: counts.absent.files,
            record_damaged: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_imports_are_distinct_from_unreadable_stored_photos() {
        let mut counts = BlobStatus::default();
        counts.tiers[1].total = 2;
        counts.tiers[1].waiting_unreadable = 2;
        counts.discovery_pending = 3;
        counts.discovery_unreadable = 1;
        let status = BackupHealth {
            paired: None,
            counts,
            writes: None,
            snapshot_ms: None,
        }
        .status(Conditions::of(&wire::DrainRequest::default()), None);
        assert_eq!(status.discovery_pending, 3);
        assert_eq!(status.discovery_unreadable, 1);
        assert!(status.waiting.iter().any(|item| {
            item.reason == wire::WaitReason::LibraryUnreadable as i32 && item.count == 3
        }));
    }

    #[test]
    fn backup_health_uses_the_same_pause_and_receipts_for_the_card_and_rows() {
        let mut gateway =
            Gateway::paired("home".into(), Vec::new(), None, false, "Home".into(), 1, 5);
        gateway.conf = Some((Name::from_bytes([1; 32]), 12));
        gateway.acked_writes = 4;
        gateway.reach = Reach::Frozen;
        gateway.notes.refusal_code = Some(wire::WaitReason::TooLarge as i32);
        let mut counts = BlobStatus::default();
        counts.tiers[1].total = 3;
        counts.tiers[1].held = 1;
        counts.discovery_pending = 1;
        let status = BackupHealth {
            paired: Some(gateway),
            counts,
            writes: Some(5),
            snapshot_ms: Some(10),
        }
        .status(Conditions::of(&wire::DrainRequest::default()), None);
        let row = &status.destinations[0];
        assert_eq!(row.reach_state, wire::DestinationReach::Frozen as i32);
        assert_eq!(row.head_snapshot_ms, status.last_snapshot_ms);
        assert_eq!(row.classes, status.classes);
        assert_eq!(status.pending_writes, 1);
        assert!(row.records_behind);
        assert_eq!(row.behind_files, 3);
        assert_eq!(
            status.waiting.iter().map(|item| item.count).sum::<u64>(),
            row.behind_files
        );
        assert!(
            !status
                .waiting
                .iter()
                .any(|item| item.reason == wire::WaitReason::TooLarge as i32)
        );
    }
}
