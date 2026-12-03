//! **THE DRIVER: ONE PASS OVER EVERY GATEWAY** (`drain`, spec §6,
//! [#1209](https://github.com/srikanth235/centraid/issues/1209)).
//!
//! The engine (`centraid_vault::backup::engine`) is the library's: it decides what a gateway is
//! owed, sends it, and is the only thing that confirms. This file is the I/O around it, and
//! nothing else:
//!
//! | Step | Who |
//! |---|---|
//! | the windows and the deadline | here: a pass stops between two engine steps, never inside one |
//! | the member's rule per class | here, as [`Conditions`], read by the engine as a `Policy` |
//! | a snapshot when one is due | the library's `snapshot::take`, under the vault, briefly |
//! | the gateways' answers | `link::reach_all`, every gateway at once under one cap |
//! | the work | `engine::GatewayPass`, one per reached gateway, stepped here in the order of §6.3 |
//! | read-back, retention, housekeeping | the library's, after a pass that ended whole |
//! | photo-library originals | `need_bytes`: the shell streams them in through the stage door, which can send or stage chunks (`crate::stage`) |
//! | the status | `phone::status`, read once at the end |
//!
//! **A pass holds the vault only to take a snapshot.** The engine's source reads go through a
//! real vault path and the independent content store, so a pass that runs for minutes never
//! stops the app's own commits.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::client::SelectedPath;
use centraid_media::sealed::{Class, Name};
use centraid_vault::Vault;
use centraid_vault::backup::PlaneError;
use centraid_vault::backup::directory::{Directory, Entry as DirectoryEntry};
use centraid_vault::backup::engine::{self, Env, GatewayPass, Link, PassStats, Policy, Step, Stop};
use centraid_vault::backup::retention::{self, Collected};
use centraid_vault::backup::snapshot::{self, Options};
use centraid_vault::backup::state::DeviceState;
use centraid_vault::backup::store::{NAMES_PER_CALL, Store as _};
use centraid_vault::backup::tree;

use super::link::{self, Fleet};
use super::{Keyring, Plane, plane_error, status};
use crate::error::{CoreError, Result};
use crate::handle::{Cancellation, HandleState as Handle};
use crate::stage::Planned;

/// How long a changed vault settles before the next snapshot of it, unless something asks for
/// one at once: a burst of typing is one snapshot (the conductor's debounce keeps the passes
/// themselves apart).
pub const SNAPSHOT_SETTLE_MS: u64 = 30_000;

/// How long a gateway goes between two retention collections. Collecting lists every name the
/// gateway holds, so it is not worth doing on every pass.
pub const COLLECT_EVERY_MS: u64 = 6 * 60 * 60 * 1000;

/// The most library items one pass asks the shell to stream.
pub const NEED_BYTES_MAX: usize = 64;

/// The most originals a restore's third phase brings back in one pass.
pub const ORIGINALS_PER_PASS: usize = 32;

/// How many engine steps make one window: a chunk is read and sealed once per window and sent
/// to every gateway that owes it.
pub const WINDOW_STEPS: usize = 8;

/// The member's rule and the link, as the pass saw them (§6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conditions {
    pub rule: wire::TransferRule,
    pub metered: bool,
    pub charging: bool,
    /// The member tapped "Back up now" in this pass, and nothing else sets it.
    pub asked: bool,
    /// The member left videos out of the backup.
    pub exclude_videos: bool,
}

impl Conditions {
    /// The rule a request carries. An unspecified rule is Wi-Fi only.
    #[must_use]
    pub fn of(request: &wire::DrainRequest) -> Self {
        let rule = match wire::TransferRule::try_from(request.rule) {
            Ok(wire::TransferRule::Unspecified) | Err(_) => wire::TransferRule::WifiOnly,
            Ok(rule) => rule,
        };
        Self {
            rule,
            metered: request.metered,
            charging: request.charging,
            asked: request.asked,
            exclude_videos: request.exclude_videos,
        }
    }

    /// What the last request said, with `asked` as the status read knows it: the pass running
    /// now is the tap's, a pass that ended is not. Before any pass the reading is the expensive
    /// one (metered, not charging), as a shell that cannot tell would send it.
    #[must_use]
    pub fn remembered(plane: &Plane, asking: bool) -> Self {
        let mut held = plane.remembered().unwrap_or(Self {
            rule: wire::TransferRule::WifiOnly,
            metered: true,
            charging: false,
            asked: false,
            exclude_videos: false,
        });
        held.asked = asking;
        held
    }

    /// The rule as the engine reads it. Excluded videos are left out of the snapshot's originals
    /// class rather than blocked here, so an unmetered pass stays [`Link::Unmetered`] (keeping
    /// full read-back sampling) and confirms `oroot` once all included originals are held.
    #[must_use]
    pub const fn policy(&self) -> Policy {
        let photos_on_cellular = matches!(self.rule, wire::TransferRule::WifiAndCellularPhotos);
        Policy {
            charging: self.charging,
            link: if self.metered {
                Link::Metered
            } else {
                Link::Unmetered
            },
            photos_on_cellular,
            asked: self.asked,
        }
    }

    /// Whether `class` of this kind of file may cross now. `Manual` keeps every original home
    /// until the member taps.
    #[must_use]
    pub fn admits(&self, class: Class, video: bool) -> bool {
        if class == Class::Originals {
            if self.rule == wire::TransferRule::Manual && !self.asked {
                return false;
            }
            if self.exclude_videos && video {
                return false;
            }
        }
        self.policy().allows(class, video)
    }

    /// Whether a video is part of the backup at all (the member's "Include videos").
    #[must_use]
    pub const fn counts(&self, video: bool) -> bool {
        !(video && self.exclude_videos)
    }
}

/// What the vault says about itself, for deciding whether a snapshot is owed.
struct History {
    writes: u64,
}

fn history(vault: &Vault) -> Result<History> {
    let (writes, _) = vault
        .read(centraid_vault::clock::writes_and_written_at)
        .map_err(|error| plane_error(error.into()))?;
    Ok(History {
        writes: u64::try_from(writes).unwrap_or(0),
    })
}

/// The directory of gateways a snapshot writes (E8): every paired gateway, never a token.
fn directory_of(state: &DeviceState) -> Result<Directory> {
    let entries = state
        .gateways()
        .map_err(plane_error)?
        .into_iter()
        .map(|gateway| DirectoryEntry {
            relay_custom: Some(gateway.relay_custom),
            gateway_id: gateway.gateway_id,
            relay_url: gateway.relay_url,
            addrs: gateway.addrs,
            label: gateway.label,
        })
        .collect();
    Directory::new(entries).map_err(plane_error)
}

/// Whether a snapshot is due (§5): never while the vault is unchanged and nothing owes one; at
/// once when asked, when a gateway's directory is stale, when a gateway's head went backwards,
/// or when something staged since the last snapshot needs listing; otherwise once a change has
/// settled.
fn snapshot_due(
    plane: &Plane,
    state: &DeviceState,
    vault: &Vault,
    keyring: &Keyring,
    request: &wire::DrainRequest,
    now_ms: u64,
) -> Result<bool> {
    let gateways = state.gateways().map_err(plane_error)?;
    if gateways.is_empty() {
        return Ok(false);
    }
    let device = state.device().map_err(plane_error)?;
    let Some((name, _)) = device.newest else {
        return Ok(true);
    };
    let dirty = gateways.iter().any(|gateway| gateway.directory_dirty);
    let regressed = gateways
        .iter()
        .any(|gateway| gateway.moved_epoch.is_none() && gateway.regressed);
    let video_setting_changed =
        state.exclude_videos().map_err(plane_error)? != request.exclude_videos;
    let (generation, listed) = state.media_generation().map_err(plane_error)?;
    if generation != listed || plane.snapshot_owed() || dirty || regressed || video_setting_changed
    {
        return Ok(true);
    }
    let reference = status::node_ref(state, &keyring.backup, &name);
    let Some(root) = reference.and_then(|reference| tree::root_of(state, &reference).ok()) else {
        // The newest snapshot's node is gone from the cache: only a new one can be listed.
        return Ok(true);
    };
    let changed = history(vault)?.writes != root.writes;
    if !changed {
        return Ok(false);
    }
    Ok(request.wants_snapshot || now_ms.saturating_sub(root.taken_at_ms) >= SNAPSHOT_SETTLE_MS)
}

/// What the stops of a pass add up to, as the shell is told.
fn stop_of(stops: &[Stop]) -> Option<wire::DrainStop> {
    let mut worst: Option<wire::DrainStop> = None;
    let rank = |stop: wire::DrainStop| match stop {
        wire::DrainStop::Refused => 4,
        wire::DrainStop::Untrusted => 3,
        wire::DrainStop::TooOld => 2,
        _ => 1,
    };
    for stop in stops {
        let this = match stop {
            Stop::Unreachable | Stop::Busy | Stop::Frozen => wire::DrainStop::Unreachable,
            Stop::Untrusted => wire::DrainStop::Untrusted,
            Stop::TooOld => wire::DrainStop::TooOld,
            Stop::PairAgain | Stop::Full | Stop::Restage | Stop::Refused(_) => {
                wire::DrainStop::Refused
            }
            // A gateway that proved a takeover stops its own pass and is told apart by the
            // status; it does not stop the others.
            Stop::Moved { .. } => continue,
        };
        if worst.is_none_or(|held| rank(this) > rank(held)) {
            worst = Some(this);
        }
    }
    worst
}

/// For any reached gateway with `claim_owed == true` (e.g. an offline gateway
/// from `Directory` / discovery during restore), inspect its head first,
/// durably pin its checkpoint if incomparable with or ahead of our lineage,
/// then claim the writer epoch and clear `claim_owed` before any upload runs.
fn resolve_owed_claims(
    plane: &Plane,
    state: &DeviceState,
    keyring: &Keyring,
    fleet: &mut Fleet,
    now_ms: u64,
    runtime: &tokio::runtime::Handle,
) -> Result<()> {
    let local_newest = state
        .device()
        .map_err(plane_error)?
        .newest
        .and_then(|(name, _)| {
            let reference = status::node_ref(state, &keyring.backup, &name)?;
            let root = tree::root_of(state, &reference).ok()?;
            Some((name, root))
        });

    let mut kept = Vec::with_capacity(fleet.reached.len());
    for mut reached in std::mem::take(&mut fleet.reached) {
        if !reached.gateway.claim_owed {
            kept.push(reached);
            continue;
        }
        let gw_hex = reached.gateway.gateway_id.clone();
        let gw_id = link::gateway_of(&gw_hex)?;
        let Some(token) = plane.tokens().get(&gw_hex).copied() else {
            continue;
        };
        let Ok(Some(read_grant)) =
            super::pair::read_grant(reached.store.client(), keyring, &gw_id, runtime)
        else {
            continue;
        };
        reached.store.client().set_token(read_grant.token);
        let Ok((epoch, head)) = reached.store.head_and_epoch() else {
            continue;
        };
        if let Some(remote_head) = &head {
            let mut bytes = Vec::new();
            let remote_root = reached
                .store
                .get(&remote_head.name, &mut bytes)
                .ok()
                .and_then(|_| {
                    centraid_media::sealed::open_checked(
                        &keyring.backup,
                        &remote_head.name,
                        Class::Records,
                        None,
                        None,
                        &bytes,
                    )
                    .ok()
                })
                .and_then(|plain| tree::Node::decode(&plain).ok())
                .and_then(|node| match node {
                    tree::Node::Root(root) => Some(*root),
                    _ => None,
                });
            let should_pin = match (&local_newest, &remote_root) {
                (Some((local_name, local_root)), Some(remote_root)) => matches!(
                    tree::compare_lineage(local_name, local_root, &remote_head.name, remote_root),
                    tree::LineageOrder::Divergent | tree::LineageOrder::SecondNewer
                ),
                (None, Some(_)) => true,
                (_, None) => continue,
            };
            if should_pin {
                state
                    .pin_checkpoint(
                        &gw_hex,
                        &remote_head.name,
                        i64::try_from(now_ms).unwrap_or(i64::MAX),
                    )
                    .map_err(plane_error)?;
            }
        }
        let head_wire = head.as_ref().map(|h| link::wire_name(&h.name));
        if let Ok(super::pair::ClaimAnswer::Claimed(granted)) = super::pair::try_claim(
            reached.store.client(),
            token,
            keyring,
            &gw_id,
            epoch.saturating_add(1),
            head_wire,
            runtime,
        ) {
            reached.store.claimed(granted.token, granted.epoch);
            if let Some(mut row) = state.gateway(&gw_hex).map_err(plane_error)? {
                row.epoch = granted.epoch;
                row.claim_owed = false;
                state.add_gateway(&row).map_err(plane_error)?;
                reached.gateway = row;
            }
            kept.push(reached);
        }
    }
    fleet.reached = kept;
    Ok(())
}

/// One pass: a snapshot when one is due, then every reached gateway's engine pass until nothing
/// the rule admits is left, the deadline, or a stop.
///
/// # Errors
/// [`CoreError::VaultMoved`] when every paired gateway superseded this phone;
/// [`CoreError::InvalidRequest`] for a request that names no rule the core reads; a cancelled
/// request; the device state's, staging's or vault's refusal.
#[allow(clippy::too_many_lines)]
pub(crate) fn run_cancellable(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::DrainRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<Cancellation>,
) -> Result<wire::DrainResponse> {
    let plane = handle.plane();
    let conditions = Conditions::of(request);
    plane.remember(conditions);
    plane.finish_library_reads();
    let state = plane.state()?;
    let staging = plane.staging()?;
    if let Some(epoch) = super::superseded_everywhere(&state)? {
        return Err(CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        });
    }
    let started = Instant::now();
    let deadline = (request.deadline_ms > 0).then(|| Duration::from_millis(request.deadline_ms));
    let check = || cancellation.as_ref().map_or(Ok(()), Cancellation::check);
    check()?;

    let phone_ms =
        handle.with_vault(|vault| Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0)))?;

    // The gateways, all at once under one cap.
    let gateways = state.gateways().map_err(plane_error)?;
    let mut fleet: Fleet = link::reach_all(
        &gateways,
        &state,
        &plane.tokens(),
        keyring.vault.identity.signing(),
        runtime,
    )?;
    for reached in &mut fleet.reached {
        reached.store.set_cancellation(cancellation.clone());
    }
    let now_ms = fleet
        .reached
        .iter()
        .map(|reached| u64::try_from(reached.gateway_ms).unwrap_or(0))
        .filter(|ms| *ms > 0)
        .min()
        .unwrap_or_else(super::now_ms);

    resolve_owed_claims(plane, &state, keyring, &mut fleet, now_ms, runtime)?;

    let records_path = handle.with_vault(|vault| Ok(vault.path().to_owned()))?;
    let blobs_door = handle.bytes();
    let blobs_ref: Option<&dyn centraid_vault::bytes::BlobStore> = blobs_door
        .as_ref()
        .map(|bytes| bytes as &dyn centraid_vault::bytes::BlobStore);
    let peer_stores: Vec<&dyn centraid_vault::backup::store::Store> = fleet
        .reached
        .iter()
        .map(|reached| &reached.store as &dyn centraid_vault::backup::store::Store)
        .collect();
    if plane.originals_marker().exists()
        && let Some((name, _)) = state.device().map_err(plane_error)?.newest
        && let Some(reference) = status::node_ref(&state, &keyring.backup, &name)
    {
        let root = tree::root_of(&state, &reference).map_err(plane_error)?;
        if state
            .get_node(&root.blobs.name)
            .map_err(plane_error)?
            .is_none()
        {
            if peer_stores.is_empty() || !conditions.admits(Class::Records, false) {
                return Err(CoreError::Unavailable {
                    reason: "the restored media catalog needs a connection to the backup device"
                        .to_owned(),
                });
            }
            // A new snapshot needs the original chunk references even when records
            // recovery succeeded while the media catalog was unavailable.
            let recovered = centraid_vault::backup::restore::Restore::open(
                &keyring.backup,
                &peer_stores,
                &name,
            )
            .map_err(plane_error)?;
            recovered.ensure_blobs_loaded().map_err(plane_error)?;
            let nodes = recovered.into_cached_nodes().map_err(plane_error)?;
            state
                .put_nodes(nodes.iter().map(|(n, bytes)| (n, bytes.as_slice())))
                .map_err(plane_error)?;
        }
    }
    let env = Env::from_sources(
        &records_path,
        blobs_ref,
        &keyring.backup,
        &state,
        &staging,
        conditions.policy(),
        now_ms,
    )
    .with_peers(peer_stores);
    let mut room_stop = false;
    let mut restage = false;
    let mut attempts = 0_u8;
    let mut stats;
    let mut stops: Vec<Stop> = Vec::new();
    let mut full_gateways = BTreeSet::new();
    let mut stopped_gateways: BTreeSet<String> = BTreeSet::new();
    let mut deadline_hit;
    loop {
        let new_gateway = state
            .gateways()
            .map_err(plane_error)?
            .iter()
            .any(|gateway| gateway.moved_epoch.is_none() && gateway.conf.is_none());
        // A snapshot, when one is due: the vault is held only briefly for metadata before the pin
        // and for checkpointing after tree assembly, never during the pin/sealing work.
        let due = handle
            .with_vault(|vault| snapshot_due(plane, &state, vault, keyring, request, phone_ms))?;
        if due || restage {
            let _snap_guard = plane.begin_snapshot();
            let directory = directory_of(&state)?;
            let take_snapshot = || -> Result<std::result::Result<snapshot::Taken, PlaneError>> {
                let mut core_err: Option<CoreError> = None;
                let out = snapshot::take_with_vault_slot(
                    blobs_ref,
                    &keyring.backup,
                    &state,
                    &staging,
                    &directory,
                    Options {
                        // A gateway that confirmed nothing yet is owed every range, and ranges a
                        // gateway confirmed were released: the snapshot stages them all again.
                        restage_all: restage || new_gateway,
                        // Every range is read to be staged: a clean one is not otherwise read.
                        force_full: restage || new_gateway,
                        exclude_videos: conditions.exclude_videos,
                        defer_content: true,
                        ..Options::at(phone_ms)
                    },
                    |step| {
                        handle.with_vault(|vault| Ok(step(vault)?)).map_err(|err| {
                            core_err = Some(err);
                            centraid_vault::VaultError::Invariant {
                                context: "core vault slot unavailable during snapshot".to_owned(),
                            }
                        })
                    },
                );
                if let Some(err) = core_err {
                    return Err(err);
                }
                Ok(out)
            };
            let outcome = take_snapshot()?;
            match outcome {
                Ok(taken) => {
                    handle.note_walk(taken.ranges_read);
                    plane.set_snapshot_owed(false);
                    plane.set_no_room(false);
                    for gateway in state.gateways().map_err(plane_error)? {
                        // The directory in the new root is the one just written.
                        state
                            .set_directory_dirty(&gateway.gateway_id, false)
                            .map_err(plane_error)?;
                    }
                }
                Err(PlaneError::StagingFull) => {
                    plane.set_no_room(true);
                    room_stop = true;
                }
                Err(error) => return Err(plane_error(error)),
            }
        } else {
            // Unpaired, offline, or inside the settle window: fold oversized WALs so `-wal`
            // stays bounded while preserving `dirty_range` for the next snapshot (spec §5, R5).
            handle.with_vault(|vault| {
                let _ = snapshot::fold_wal_if_needed(
                    vault,
                    &state,
                    phone_ms,
                    snapshot::WAL_FOLD_FRAMES,
                );
                Ok(())
            })?;
        }

        stats = PassStats::default();
        stops.clear();
        stopped_gateways.clear();
        deadline_hit = false;
        if env.newest().map_err(plane_error)?.is_some() {
            engine::release_staged(&env).map_err(plane_error)?;
            let mut passes: Vec<GatewayPass<'_, '_>> = Vec::new();
            for reached in &fleet.reached {
                passes.push(GatewayPass::new(&env, &reached.store).map_err(plane_error)?);
            }
            let recheck = engine::head_recheck_every(passes.len(), WINDOW_STEPS);
            let mut stepped = vec![false; passes.len()];
            let mut steps = 0_usize;
            let mut turn = 0_usize;
            'run: loop {
                check()?;
                if deadline.is_some_and(|limit| started.elapsed() >= limit) {
                    deadline_hit = passes.iter().any(|pass| !pass.is_over());
                    break;
                }
                if steps.is_multiple_of(WINDOW_STEPS) {
                    env.new_window();
                }
                if steps > 0 && steps.is_multiple_of(recheck * WINDOW_STEPS) {
                    for pass in &mut passes {
                        pass.recheck_head().map_err(plane_error)?;
                    }
                }
                // Records of every gateway before thumbnails of any, before originals of any; round
                // robin inside a class (§6.3). A class the member's rule keeps home is not owed now.
                let owed = |pass: &GatewayPass<'_, '_>| {
                    pass.next_class()
                        .filter(|class| conditions.admits(*class, false))
                };
                let Some(best) = passes.iter().filter_map(owed).min() else {
                    break;
                };
                let count = passes.len();
                for offset in 0..count {
                    let index = (turn + offset) % count;
                    if owed(&passes[index]) == Some(best) {
                        turn = index + 1;
                        steps += 1;
                        stepped[index] = true;
                        match passes[index].step().map_err(plane_error)? {
                            Step::Worked | Step::Done | Step::Restarted | Step::Stopped(_) => {}
                        }
                        let path = fleet.reached[index].store.selected_path();
                        let relayed =
                            matches!(path, SelectedPath::PublicRelay | SelectedPath::CustomRelay);
                        plane.note(&fleet.reached[index].gateway.gateway_id, |notes| {
                            notes.relayed = relayed;
                        });
                        continue 'run;
                    }
                }
                break;
            }
            for (pass, ran) in passes.iter().zip(stepped) {
                stats.stored += pass.stats.stored;
                stats.there += pass.stats.there;
                stats.held += pass.stats.held;
                stats.bundles += pass.stats.bundles;
                stats.waiting += pass.stats.waiting;
                stats.waiting_relayed += pass.stats.waiting_relayed;
                if let Some(stop) = pass.stop_reason() {
                    if matches!(stop, Stop::Full) {
                        full_gateways.insert(pass.gateway_id().to_owned());
                    }
                    stops.push(stop.clone());
                    stopped_gateways.insert(pass.gateway_id().to_owned());
                }
                if ran {
                    // A REFUSAL IS NAMED BY ITS REASON, at the gateway that gave it and no other.
                    // Only updated when this pass actually stepped the gateway: a zero-step pass
                    // (e.g. metered under Wi-Fi-only) must not clear an earlier refusal.
                    let refusal = match pass.stop_reason() {
                        Some(Stop::Full) => Some(wire::WaitReason::Refused),
                        Some(Stop::Refused(code)) if code == "TOO_LARGE" => {
                            Some(wire::WaitReason::TooLarge)
                        }
                        Some(Stop::Refused(_)) => Some(wire::WaitReason::RefusedOther),
                        _ => None,
                    };
                    let repaired = pass.stop_reason().is_none()
                        && pass.is_over()
                        && state
                            .gateway(pass.gateway_id())
                            .ok()
                            .flatten()
                            .is_some_and(|row| row.conf.is_some());
                    plane.note(pass.gateway_id(), |notes| {
                        notes.refusal = refusal;
                        if repaired {
                            notes.damaged = false;
                        }
                    });
                }
            }
            drop(passes);
            for reached in &fleet.reached {
                let relayed = matches!(
                    reached.store.selected_path(),
                    SelectedPath::PublicRelay | SelectedPath::CustomRelay
                );
                plane.note(&reached.gateway.gateway_id, |notes| {
                    notes.relayed = relayed;
                });
            }
        }
        // A GATEWAY OWED A RANGE STAGING NO LONGER HOLDS (it was paired after the others
        // confirmed, and the ranges were released) is fed by a snapshot that stages them all
        // again: one more attempt, then the pass is what it was.
        if attempts == 0 && stops.iter().any(|stop| matches!(stop, Stop::Restage)) {
            attempts += 1;
            restage = true;
            continue;
        }
        if !deadline_hit
            && !room_stop
            && prepare_local_content(handle, &env, &conditions, &|| {
                check()?;
                Ok(deadline.is_some_and(|limit| started.elapsed() >= limit))
            })?
        {
            plane.set_snapshot_owed(true);
            continue;
        }
        break;
    }

    // Every gateway that is not whole at records stops the claim "backed up" on its own: the
    // engine wrote the reach; what a stop says of the member's gateway is the status's to draw.
    if let Some(epoch) = super::superseded_everywhere(&state)? {
        return Err(CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        });
    }

    // R3, PHASE 3: the originals a restore left behind come back, newest first; an asked or
    // unbounded pass fetches until done, cancellation, or deadline.
    if !deadline_hit && !room_stop {
        let admits = |video: bool| conditions.admits(Class::Originals, video);
        let out_of_time = || deadline.is_some_and(|limit| started.elapsed() >= limit);
        let restore_limit = if deadline.is_none() || conditions.asked {
            usize::MAX
        } else {
            ORIGINALS_PER_PASS
        };
        super::fetch::bring_originals(
            handle,
            keyring,
            runtime,
            cancellation.clone(),
            &admits,
            &out_of_time,
            restore_limit,
        )?;
    }

    if !deadline_hit {
        super::sync_dirty_discovery_slots(plane, keyring, &state, runtime);
    }

    // Read-back and retention, only for a gateway whose pass ended whole, and retention only once
    // in a while: it lists everything the gateway holds. On a metered link, read-back only runs
    // when the member's rule allows cellular transfers (never under Wi-Fi-only or Manual).
    let read_back_allowed =
        !conditions.metered || conditions.rule == wire::TransferRule::WifiAndCellularPhotos;
    if !deadline_hit && !room_stop {
        for reached in &fleet.reached {
            check()?;
            let gateway_id = &reached.gateway.gateway_id;
            let Some(row) = state.gateway(gateway_id).map_err(plane_error)? else {
                continue;
            };
            if row.reach != centraid_vault::backup::state::Reach::Ok {
                continue;
            }
            let last_sample = state.sampled_ms(gateway_id).map_err(plane_error)?;
            let large = env
                .newest()
                .map_err(plane_error)?
                .and_then(|r| tree::root_of(&state, &r).ok())
                .and_then(|r| tree::stats_of(&state, &r.blobs).ok())
                .is_some_and(|s| {
                    s.orig_files.saturating_add(s.thumb_files) > NAMES_PER_CALL as u64
                });
            if read_back_allowed
                && (!large
                    || last_sample == 0
                    || now_ms.saturating_sub(last_sample) >= COLLECT_EVERY_MS)
                && !stopped_gateways.contains(gateway_id)
                && let Ok(Some(report)) = engine::read_back_window(&env, &reached.store, 64)
            {
                if report.damaged.is_empty() {
                    state.sampled(gateway_id, now_ms).map_err(plane_error)?;
                }
                plane.note(gateway_id, |notes| {
                    notes.sample_checked = u32::try_from(report.drawn).unwrap_or(u32::MAX);
                    notes.sample_of = u32::try_from(report.population).unwrap_or(u32::MAX);
                    notes.damaged = !report.damaged.is_empty();
                });
            }
            // Collecting lists everything the gateway holds: once in a while, never on a metered
            // link, and not on the first sight of a gateway.
            let last = plane.notes(gateway_id).collected_ms;
            let pressure = full_gateways.contains(gateway_id) && row.conf.is_some();
            let collecting = state.collecting(gateway_id).map_err(plane_error)?;
            if last == 0 && !pressure && !collecting {
                plane.note(gateway_id, |notes| notes.collected_ms = now_ms);
            }
            if conditions.metered
                || (!collecting
                    && !pressure
                    && (last == 0 || now_ms.saturating_sub(last) < COLLECT_EVERY_MS))
            {
                continue;
            }
            match retention::collect_window(&env, &reached.store, 64) {
                Ok(None) => continue,
                Ok(Some(Collected::Done { .. })) => plane.note(gateway_id, |notes| {
                    notes.collected_ms = now_ms;
                    notes.manifest_unreadable = false;
                }),
                Ok(Some(Collected::Doubt(why))) => {
                    tracing::debug!(gateway = %gateway_id, %why, "collection was left alone");
                    plane.note(gateway_id, |notes| notes.manifest_unreadable = true);
                    continue;
                }
                Err(error) => {
                    tracing::debug!(gateway = %gateway_id, %error, "collection failed");
                    continue;
                }
            }
            let mut total_held = 0_usize;
            let mut earliest_purge: Option<u64> = None;
            let mut after = None;
            let mut held_ok = true;
            loop {
                match reached.store.held(after.as_ref(), 200) {
                    Ok(page) => {
                        let Some(last) = page.last().map(|entry| entry.name) else {
                            break;
                        };
                        total_held = total_held.saturating_add(page.len());
                        for entry in &page {
                            earliest_purge = Some(match earliest_purge {
                                Some(min) => min.min(entry.purge_after_ms),
                                None => entry.purge_after_ms,
                            });
                        }
                        if page.len() < 200 {
                            break;
                        }
                        after = Some(last);
                    }
                    Err(_) => {
                        held_ok = false;
                        break;
                    }
                }
            }
            if held_ok {
                plane.note(gateway_id, |notes| {
                    notes.held_count = u32::try_from(total_held).unwrap_or(u32::MAX);
                    notes.held_purge_at_ms = earliest_purge
                        .and_then(|ms| i64::try_from(ms).ok())
                        .unwrap_or(0);
                });
            }
        }
    }

    // WHAT THIS PASS CONFIRMED IS RELEASED NOW, not at the next pass: the sealed ranges of the
    // snapshot it took stood in staging only until a gateway held them, and the room is what a
    // library item's next window is staged into.
    if env.newest().map_err(plane_error)?.is_some() {
        engine::release_staged(&env).map_err(plane_error)?;
        let last = state.pruned_ms().map_err(plane_error)?;
        if !deadline_hit && (last == 0 || now_ms.saturating_sub(last) >= COLLECT_EVERY_MS) {
            engine::prune_nodes(&env, &[]).map_err(plane_error)?;
            state.pruned(now_ms).map_err(plane_error)?;
        }
    }

    // What the shell is asked to stream.
    let (need, plan) = need_bytes(&state, &staging, &conditions, &fleet)?;
    handle.plan_library(plan);

    let status =
        handle.with_vault(|vault| status::backup_status(plane, Some(vault), Some(keyring)))?;
    let stopped = if deadline_hit {
        wire::DrainStop::Deadline
    } else if room_stop {
        wire::DrainStop::Refused
    } else if fleet.reached.is_empty() {
        if !fleet.untrusted.is_empty() {
            wire::DrainStop::Untrusted
        } else if !fleet.too_old.is_empty() && fleet.silent.is_empty() {
            wire::DrainStop::TooOld
        } else if !fleet.pair_again.is_empty() && fleet.silent.is_empty() {
            wire::DrainStop::Refused
        } else {
            wire::DrainStop::Unreachable
        }
    } else if let Some(stop) = stop_of(&stops) {
        stop
    } else if !fleet.untrusted.is_empty() {
        wire::DrainStop::Untrusted
    } else {
        wire::DrainStop::Empty
    };
    let acked_at_ms = fleet
        .reached
        .iter()
        .filter_map(|reached| {
            state
                .gateway(&reached.gateway.gateway_id)
                .ok()
                .flatten()
                .and_then(|row| row.conf.map(|(_, at)| at))
        })
        .min()
        .and_then(|ms| i64::try_from(ms).ok());
    Ok(wire::DrainResponse {
        pending_bytes: status.pending_bytes,
        stopped: stopped as i32,
        acked_at_ms,
        confirmed_parts: u32::try_from(stats.stored + stats.there + stats.held).unwrap_or(u32::MAX),
        waiting_bytes_parts: u32::try_from(need.len()).unwrap_or(u32::MAX),
        need_bytes: need,
        classes: status.classes,
    })
}

fn prepare_local_content(
    handle: &Handle,
    env: &Env<'_>,
    conditions: &Conditions,
    stop: &dyn Fn() -> Result<bool>,
) -> Result<bool> {
    let Some(newest) = env.newest().map_err(plane_error)? else {
        return Ok(false);
    };
    if !env
        .state
        .gateways()
        .map_err(plane_error)?
        .iter()
        .any(|gateway| gateway.conf.is_some_and(|(name, _)| name == newest.name))
    {
        return Ok(false);
    }
    let bytes = handle.bytes();
    loop {
        if stop()? {
            return Ok(false);
        }
        let files = env
            .state
            .to_prepare(
                conditions.admits(Class::Originals, false),
                conditions.admits(Class::Originals, true),
                conditions.admits(Class::Thumbnails, false),
                NEED_BYTES_MAX,
            )
            .map_err(plane_error)?;
        let mut checked = Vec::new();
        let mut changed = false;
        for (hash, class, len) in files {
            if stop()? {
                break;
            }
            if let Some(refs) = centraid_vault::backup::content::refs_of_from(
                bytes
                    .as_ref()
                    .map(|bytes| bytes as &dyn centraid_vault::bytes::BlobStore),
                env.keys,
                &hash,
                len,
                class,
            )
            .map_err(plane_error)?
            {
                env.state
                    .put_blob_chunks(&hash, class, &refs)
                    .map_err(plane_error)?;
                changed = true;
            }
            checked.push(hash);
        }
        env.state.prepared(&checked).map_err(plane_error)?;
        if changed || checked.len() < NEED_BYTES_MAX {
            return Ok(changed);
        }
    }
}

fn need_bytes(
    state: &DeviceState,
    staging: &centraid_vault::backup::staging::Staging,
    conditions: &Conditions,
    fleet: &Fleet,
) -> Result<(Vec<wire::NeedBytes>, BTreeMap<String, Planned>)> {
    let mut need = Vec::new();
    let mut plan = BTreeMap::new();
    if fleet.reached.is_empty() || !conditions.admits(Class::Originals, false) {
        return Ok((need, plan));
    }
    let newest = state.device().map_err(plane_error)?.newest.map(|p| p.0);
    if newest.is_some()
        && state
            .gateways()
            .map_err(plane_error)?
            .iter()
            .all(|g| g.moved_epoch.is_some() || g.oroot.map(|p| p.0) == newest)
    {
        return Ok((need, plan));
    }
    let mut candidates = Vec::new();
    for (os_ref, hash, media_type, size) in state
        .library_page(conditions.admits(Class::Originals, true), NEED_BYTES_MAX)
        .map_err(plane_error)?
    {
        let names: Vec<Name> = state
            .blob_chunks(&hash, Class::Originals)
            .map_err(plane_error)?
            .iter()
            .map(|r| r.name)
            .collect();
        candidates.push((os_ref, hash, media_type, size, names));
    }
    let listed: BTreeSet<Name> = candidates
        .iter()
        .flat_map(|(_, _, _, _, names)| names.iter().copied())
        .chain(staging.names().map_err(plane_error)?)
        .collect();
    let mut held_somewhere = BTreeSet::new();
    for reached in &fleet.reached {
        let names: Vec<Name> = listed.iter().copied().collect();
        for batch in names.chunks(NAMES_PER_CALL) {
            if let Ok(missing) = reached.store.exists(batch) {
                let missing: BTreeSet<Name> = missing.into_iter().collect();
                held_somewhere.extend(batch.iter().copied().filter(|name| !missing.contains(name)));
            }
        }
    }
    for name in staging.names().map_err(plane_error)? {
        if held_somewhere.contains(&name) {
            staging.release(&name).map_err(plane_error)?;
            state.unstage(&name).map_err(plane_error)?;
        }
    }
    if let Some((last, ..)) = candidates.last() {
        state.advance_library(last).map_err(plane_error)?;
    }
    for (os_ref, hash, media_type, size, names) in candidates {
        let owed: Option<BTreeSet<Name>> = if names.is_empty() {
            None
        } else {
            let owed: BTreeSet<Name> = names
                .iter()
                .copied()
                .filter(|name| !held_somewhere.contains(name))
                .filter(|name| !staging.contains(name))
                .collect();
            if owed.is_empty() {
                continue;
            }
            Some(owed)
        };
        plan.insert(
            os_ref.clone(),
            Planned {
                h: hash,
                len: size,
                owed,
            },
        );
        need.push(wire::NeedBytes {
            content_hash: hash.as_bytes().to_vec(),
            os_ref,
            media_type,
            size,
        });
    }
    Ok((need, plan))
}
