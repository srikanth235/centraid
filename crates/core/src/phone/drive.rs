use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::client::ClientError;
use centraid_gateway::rules::code::Refusal;
pub use centraid_media::sealed::Class;
use centraid_media::sealed::Name;
use centraid_vault::Vault;
use centraid_vault::backup::PlaneError;
use centraid_vault::backup::engine::{self, Env, GatewayPass, Link, Policy, Stop};
use centraid_vault::backup::retention;
use centraid_vault::backup::snapshot::{self, Options};
use centraid_vault::backup::state::{DeviceState, Gateway, Reach};
use centraid_vault::backup::store::Store as _;
use centraid_vault::backup::tree;

use super::link::{self, ConnectionFailure, ConnectionOutcome};
use super::{Keyring, Plane, plane_error, status};
use crate::error::{CoreError, Result};
use crate::handle::{Cancellation, HandleState as Handle};
use crate::stage::Planned;

/// How long a gateway goes between two retention collections. Collecting lists every name the
/// gateway holds, so it is not worth doing on every pass.
pub const COLLECT_EVERY_MS: u64 = 6 * 60 * 60 * 1000;

/// The most library items one pass asks the shell to stream.
pub const NEED_BYTES_MAX: usize = 64;

/// The most originals a restore's third phase brings back in one pass.
pub const ORIGINALS_PER_PASS: usize = 32;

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

    #[must_use]
    pub const fn policy(&self) -> Policy {
        let photos_on_cellular = matches!(self.rule, wire::TransferRule::WifiAndCellularPhotos);
        Policy {
            manual: matches!(self.rule, wire::TransferRule::Manual),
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

/// A checkpoint is due when records changed, a capture was deferred, the gateway regressed,
/// or the local checkpoint metadata is missing.
fn snapshot_due(
    plane: &Plane,
    state: &DeviceState,
    vault: &Vault,
    keyring: &Keyring,
) -> Result<bool> {
    let Some(gateway) = state.paired_gateway().map_err(plane_error)? else {
        return Ok(false);
    };
    let device = state.device().map_err(plane_error)?;
    let Some((name, _)) = device.newest else {
        return Ok(true);
    };

    if plane.snapshot_owed() || (gateway.is_writer() && gateway.regressed) {
        return Ok(true);
    }
    let reference = status::node_ref(state, &keyring.backup, &name);
    let Some(root) = reference.and_then(|reference| tree::root_of(state, &reference).ok()) else {
        // The newest snapshot's node is gone from the cache: only a new one can be listed.
        return Ok(true);
    };
    Ok(history(vault)?.writes != root.writes)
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
            Stop::PairAgain | Stop::Full | Stop::Refused(_) => wire::DrainStop::Refused,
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

fn flush_stop(error: CoreError) -> Result<Stop> {
    use centraid_vault::backup::store::Refusal;
    match error {
        CoreError::Unavailable { .. } => Ok(Stop::Unreachable),
        CoreError::GatewayRefused { reason } if reason == Refusal::DiskFull.code() => {
            Ok(Stop::Full)
        }
        CoreError::GatewayRefused { reason } if reason == Refusal::Frozen.code() => {
            Ok(Stop::Frozen)
        }
        CoreError::GatewayRefused { reason } if reason == Refusal::Busy.code() => Ok(Stop::Busy),
        CoreError::GatewayRefused { reason } => Ok(Stop::Refused(reason)),
        other => Err(other),
    }
}

fn stop_of_refusal(refusal: &centraid_vault::backup::store::Refusal) -> Stop {
    use centraid_vault::backup::store::Refusal;
    match refusal {
        Refusal::DiskFull => Stop::Full,
        Refusal::Frozen => Stop::Frozen,
        Refusal::Busy => Stop::Busy,
        other => Stop::Refused(other.code().to_owned()),
    }
}

fn note_refusal(state: &DeviceState, gateway: &str, stop: Option<&Stop>) -> Result<()> {
    // A GATEWAY ITS OPERATOR FROZE, OR ONE TOO BUSY, REFUSES A WRITE: that is how it stands, not a
    // refusal of what was sent (#1273). Its row says "Paused", never "Refusing the backup".
    let paused = match stop {
        Some(Stop::Frozen) => Some(centraid_vault::backup::state::Reach::Frozen),
        Some(Stop::Busy) => Some(centraid_vault::backup::state::Reach::Busy),
        _ => None,
    };
    if let Some(reach) = paused {
        state
            .set_reach(gateway, reach, None, super::now_ms())
            .map_err(plane_error)?;
        return state
            .update_gateway_notes(gateway, |notes| notes.refusal_code = None)
            .map_err(plane_error);
    }
    let refusal = match stop {
        Some(Stop::Full) => Some(wire::WaitReason::Refused),
        Some(Stop::Refused(code)) if code == "TOO_LARGE" => Some(wire::WaitReason::TooLarge),
        Some(Stop::Refused(_)) => Some(wire::WaitReason::RefusedOther),
        _ => None,
    };
    state
        .update_gateway_notes(gateway, |notes| {
            notes.refusal_code = refusal.map(|r| r as i32)
        })
        .map_err(plane_error)
}

fn native_precedes_store(state: &DeviceState, conditions: &Conditions) -> Result<bool> {
    for tier in 0..2 {
        if state
            .ready_blobs(tier, false, 32)
            .map_err(plane_error)?
            .iter()
            .any(|row| {
                row.source_kind == 0
                    && conditions.policy().allows(
                        if tier == 0 {
                            Class::Thumbnails
                        } else {
                            Class::Originals
                        },
                        row.forbid_metered,
                    )
            })
        {
            return Ok(false);
        }
    }
    let oldest = state.library_schedule().map_err(plane_error)?.oldest;
    let mut native = state
        .discovery_candidates_ordered(oldest, 1)
        .map_err(plane_error)?
        .first()
        .map(|candidate| candidate.taken_at_ms);
    for row in state
        .ready_os_blobs_ordered(oldest, 32)
        .map_err(plane_error)?
    {
        if !conditions
            .policy()
            .allows(Class::Originals, row.forbid_metered)
        {
            continue;
        }
        if row.tier < 2 {
            return Ok(true);
        }
        native = Some(native.map_or(row.priority_ts_ms, |prior| {
            if oldest {
                prior.min(row.priority_ts_ms)
            } else {
                prior.max(row.priority_ts_ms)
            }
        }));
    }
    let Some(native) = native else {
        return Ok(false);
    };
    let local = state
        .ready_blobs(2, oldest, 32)
        .map_err(plane_error)?
        .into_iter()
        .find(|row| {
            row.source_kind == 0
                && conditions
                    .policy()
                    .allows(Class::Originals, row.forbid_metered)
        });
    Ok(local.is_none_or(|row| {
        if oldest {
            native <= row.priority_ts_ms
        } else {
            native >= row.priority_ts_ms
        }
    }))
}

fn newest_root(state: &DeviceState, keyring: &Keyring) -> Result<Option<(Name, tree::Root)>> {
    Ok(state
        .device()
        .map_err(plane_error)?
        .newest
        .and_then(|(name, _)| {
            let reference = status::node_ref(state, &keyring.backup, &name)?;
            let root = tree::root_of(state, &reference).ok()?;
            Some((name, root))
        }))
}

/// The end of a claim a restore on this phone sent and never finished with. The copy it was to
/// replace is back, and writes again only when the claim standing at the gateway was made with the
/// token this phone saved for it, and the head there is one this copy already has. Anything else
/// the gateway says leaves what it said before to stand; no answer leaves the claim unsettled.
fn settle_claim(
    plane: &Plane,
    state: &DeviceState,
    keyring: &Keyring,
    runtime: &tokio::runtime::Handle,
    mut row: Gateway,
    outcome: ConnectionOutcome,
) -> Result<ConnectionOutcome> {
    let id = row.gateway_id.clone();
    let identity = keyring.vault.identity.signing();
    let Some(token) = plane
        .pending_token(&id)
        .or_else(|| plane.tokens().get(&id).copied())
    else {
        state.set_claim_sent(&id, false).map_err(plane_error)?;
        return Ok(outcome);
    };
    let store = link::GatewayStore::for_gateway(&row, token, identity, runtime)?;
    let standing = match runtime.block_on(
        store
            .client()
            .head_state(store.vault(), &link::gateway_of(&id)?),
    ) {
        Ok(standing) => Some(standing),
        Err(ClientError::Refused(Refusal::Unauthorized | Refusal::Moved { .. })) => None,
        Err(error) => {
            tracing::debug!(%error, "the gateway did not say whose claim stands");
            return Ok(Err(ConnectionFailure::Silent));
        }
    };
    let Some(standing) = standing
        .filter(|standing| standing.writer == Some(token.hash()) && standing.epoch > row.epoch)
    else {
        state.set_claim_sent(&id, false).map_err(plane_error)?;
        return Ok(outcome);
    };
    let newest = newest_root(state, keyring)?;
    let lacks_nothing = standing.head.is_none_or(|head| {
        let head = Name::from_bytes(*head.name.as_bytes());
        newest
            .as_ref()
            .is_some_and(|(name, root)| *name == head || root.has_ancestor(&head))
    });
    if !lacks_nothing {
        state
            .transaction(|ledger| {
                ledger.set_claim_sent(&id, false)?;
                ledger.set_reach(&id, Reach::Moved, Some(standing.epoch), super::now_ms())
            })
            .map_err(plane_error)?;
        return Ok(Err(ConnectionFailure::Moved));
    }
    row.epoch = standing.epoch;
    row.claim_sent = false;
    row.writer_token = Some(*token.hash().as_bytes());
    state
        .transaction(|ledger| {
            ledger.add_gateway(&row)?;
            ledger.set_reach(&id, Reach::Ok, None, super::now_ms())
        })
        .map_err(plane_error)?;
    plane.write_with(&id, token);
    link::reach(state, &plane.tokens(), plane.contact(), identity, runtime)
}

/// For the reachable gateway with an outstanding claim, inspect its head first,
/// durably pin its checkpoint if incomparable with or ahead of our lineage,
/// then claim the writer epoch and clear `claim_owed` before any upload runs.
fn resolve_owed_claim(
    token: centraid_gateway::rules::ids::Token,
    state: &DeviceState,
    keyring: &Keyring,
    reached: &mut link::Reached,
    now_ms: u64,
    runtime: &tokio::runtime::Handle,
) -> Result<()> {
    let local_newest = newest_root(state, keyring)?;

    let gw_hex = reached.gateway.gateway_id.clone();
    let gw_id = link::gateway_of(&gw_hex)?;
    let read_grant = super::pair::read_grant(reached.store.client(), keyring, &gw_id, runtime)?
        .ok_or_else(|| CoreError::GatewayRefused {
            reason: "read grant refused".to_owned(),
        })?;
    reached.store.client().set_token(read_grant.token);
    let (epoch, head) = reached.store.head_and_epoch().map_err(super::store_error)?;
    if let Some(remote_head) = &head {
        let mut bytes = Vec::new();
        if let Err(error) = reached.store.get(&remote_head.name, &mut bytes) {
            return match error {
                centraid_vault::backup::store::StoreError::Missing(_)
                | centraid_vault::backup::store::StoreError::Damaged(_) => {
                    tracing::warn!(
                        "cannot claim writer position: gateway checkpoint is missing or damaged"
                    );
                    Err(CoreError::GatewayRefused {
                        reason: "unreadable checkpoint".to_owned(),
                    })
                }
                other => Err(super::store_error(other)),
            };
        }
        let remote_root = centraid_media::sealed::open_checked(
            &keyring.backup,
            &remote_head.name,
            Class::Records,
            None,
            None,
            &bytes,
        )
        .ok()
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
            (_, None) => {
                tracing::warn!(
                    "cannot claim writer position: gateway checkpoint failed authentication or decoding"
                );
                return Err(CoreError::GatewayRefused {
                    reason: "unreadable checkpoint".to_owned(),
                });
            }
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
    let super::pair::ClaimAnswer::Claimed(granted) = super::pair::try_claim(
        reached.store.client(),
        token,
        keyring,
        &gw_id,
        epoch.saturating_add(1),
        head_wire,
        runtime,
    )?
    else {
        return Err(CoreError::GatewayRefused {
            reason: "writer claim conflicted with a newer checkpoint".to_owned(),
        });
    };
    let Some(mut row) = state.gateway(&gw_hex).map_err(plane_error)? else {
        return Err(CoreError::Unpaired);
    };
    row.epoch = granted.epoch;
    row.claim_owed = false;
    state
        .transaction(|ledger| {
            ledger.add_gateway(&row)?;
            ledger.update_gateway_notes(&gw_hex, |notes| notes.refusal_code = None)
        })
        .map_err(plane_error)?;
    reached.store.claimed(granted.token, granted.epoch);
    reached.gateway = row;
    Ok(())
}

fn connection_stop(outcome: &ConnectionOutcome) -> wire::DrainStop {
    match outcome {
        Ok(_) => wire::DrainStop::Empty,
        Err(ConnectionFailure::TooOld) => wire::DrainStop::TooOld,
        Err(ConnectionFailure::Untrusted) => wire::DrainStop::Untrusted,
        Err(
            ConnectionFailure::PairAgain | ConnectionFailure::Moved | ConnectionFailure::Refused,
        ) => wire::DrainStop::Refused,
        Err(ConnectionFailure::Silent) => wire::DrainStop::Unreachable,
    }
}

pub(crate) fn flush_records(
    handle: &Handle,
    keyring: &Keyring,
    state: &DeviceState,
    store: &dyn centraid_vault::backup::store::Store,
    now_ms: u64,
    conditions: Conditions,
    cancellation: Option<&Cancellation>,
) -> Result<()> {
    if !conditions.admits(Class::Records, false) {
        handle.plane().set_snapshot_owed(true);
        return Ok(());
    }
    flush_records_force(
        handle,
        keyring,
        state,
        store,
        Options {
            exclude_videos: conditions.exclude_videos,
            ..Options::at(now_ms)
        },
        cancellation,
    )
}

fn flush_records_force(
    handle: &Handle,
    keyring: &Keyring,
    state: &DeviceState,
    store: &dyn centraid_vault::backup::store::Store,
    options: Options<'_>,
    cancellation: Option<&Cancellation>,
) -> Result<()> {
    let _guard = handle
        .plane()
        .begin_snapshot(&|| cancellation.map_or(Ok(()), Cancellation::check))?;
    let now_ms = options.now_ms;
    handle.plane().set_snapshot_owed(false);
    let mut core_error = None;
    let preflight = if state
        .incarnation_checkpoint(store.gateway_id())
        .map_err(plane_error)?
        .is_some()
    {
        store
            .head()
            .map_err(PlaneError::from)
            .and_then(|head| state.observe_incarnation_head(store.gateway_id(), head.as_ref()))
    } else {
        Ok(())
    };
    let taken = match preflight {
        Ok(()) => loop {
            let taken = snapshot::take_streaming_with_vault_slot(
                &keyring.backup,
                state,
                store,
                options,
                |step| {
                    handle
                        .with_vault(|vault| Ok(step(vault)?))
                        .map_err(|error| {
                            core_error = Some(error);
                            centraid_vault::VaultError::Invariant {
                                context: "the snapshot could not access its vault".to_owned(),
                            }
                        })
                },
            );
            if matches!(taken, Err(PlaneError::SnapshotRestart)) {
                continue;
            }
            break taken;
        },
        Err(error) => Err(error),
    };
    if let Some(error) = core_error {
        handle.plane().set_snapshot_owed(true);
        return Err(error);
    }
    if let Err(PlaneError::Store(centraid_vault::backup::store::StoreError::Refused(refusal))) =
        &taken
    {
        let stop = stop_of_refusal(refusal);
        note_refusal(state, store.gateway_id(), Some(&stop))?;
    }
    if let Err(PlaneError::Store(centraid_vault::backup::store::StoreError::Moved { epoch })) =
        &taken
    {
        state
            .set_reach(
                store.gateway_id(),
                centraid_vault::backup::state::Reach::Moved,
                Some(*epoch),
                now_ms,
            )
            .map_err(plane_error)?;
    }
    let taken = taken
        .inspect_err(|_| handle.plane().set_snapshot_owed(true))
        .map_err(plane_error)?;
    handle.note_walk(taken.ranges_read);
    let path = handle.with_vault(|vault| Ok(vault.path().to_owned()))?;
    let bytes = handle.bytes();
    let env = Env::from_sources(
        &path,
        bytes
            .as_ref()
            .map(|bytes| bytes as &dyn centraid_vault::bytes::BlobStore),
        &keyring.backup,
        state,
        Policy::WIFI,
        now_ms,
    );
    let mut pass = GatewayPass::new(&env, store).map_err(plane_error)?;
    while pass.next_class() == Some(Class::Records) && !pass.is_over() {
        pass.step().map_err(plane_error)?;
    }
    if let Some(stop) = pass.stop_reason() {
        note_refusal(state, store.gateway_id(), Some(stop))?;
        if let Stop::Moved { epoch } = stop {
            return Err(CoreError::VaultMoved {
                current_epoch: *epoch,
                moved_at_ms: 0,
            });
        }
        return Err(CoreError::GatewayRefused {
            reason: match stop {
                Stop::Full => centraid_vault::backup::store::Refusal::DiskFull
                    .code()
                    .to_owned(),
                Stop::Refused(code) => code.clone(),
                Stop::Frozen => centraid_vault::backup::store::Refusal::Frozen
                    .code()
                    .to_owned(),
                Stop::Busy => centraid_vault::backup::store::Refusal::Busy
                    .code()
                    .to_owned(),
                other => format!("{other:?}"),
            },
        });
    }
    if pass.stats.heads_set > 0 || pass.stats.bundles > 0 || taken.ranges_new > 0 {
        note_refusal(state, store.gateway_id(), None)?;
    }
    Ok(())
}

pub(crate) fn flush_priority_blobs(
    handle: &Handle,
    state: &DeviceState,
    store: &dyn centraid_vault::backup::store::Store,
    asked: bool,
) -> Result<()> {
    if handle.media_pass_running() {
        return Ok(());
    }
    if state
        .ready_blobs(0, false, 1)
        .map_err(plane_error)?
        .is_empty()
        && state
            .ready_blobs(1, false, 1)
            .map_err(plane_error)?
            .is_empty()
    {
        return Ok(());
    }
    let Some(keys) = handle.backup_keyring() else {
        return Ok(());
    };
    let path = handle.with_vault(|vault| Ok(vault.path().to_owned()))?;
    let now = handle.with_vault(|vault| Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0)))?;
    let bytes = handle.bytes();
    let policy = Conditions::remembered(handle.plane(), asked).policy();
    let env = Env::from_sources(
        &path,
        bytes
            .as_ref()
            .map(|bytes| bytes as &dyn centraid_vault::bytes::BlobStore),
        &keys.backup,
        state,
        policy,
        now,
    );
    let result = engine::sync_priority_blobs(&env, store);
    handle.note_blob_source_bytes(env.source_bytes());
    result.map_err(plane_error)?;
    Ok(())
}

fn connect(
    plane: &Plane,
    state: &DeviceState,
    keyring: &Keyring,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<&Cancellation>,
    now_ms: u64,
) -> Result<ConnectionOutcome> {
    let tokens = plane.tokens();
    let mut outcome = link::reach(
        state,
        &tokens,
        plane.contact(),
        keyring.vault.identity.signing(),
        runtime,
    )?;
    if matches!(
        outcome,
        Ok(_) | Err(ConnectionFailure::PairAgain | ConnectionFailure::Moved)
    ) && let Some(row) = state
        .paired_gateway()
        .map_err(plane_error)?
        .filter(|row| row.claim_sent)
    {
        outcome = settle_claim(plane, state, keyring, runtime, row, outcome)?;
    }
    if let Some(epoch) = super::moved_epoch(state)? {
        return Err(CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        });
    }
    let mut reached = match outcome {
        Ok(reached) => reached,
        Err(reason) => {
            if let Some(gateway) = state.paired_gateway().map_err(plane_error)?
                && gateway.notes.refusal_code.is_some()
            {
                note_refusal(state, &gateway.gateway_id, None)?;
            }
            return Ok(Err(reason));
        }
    };
    reached.store.set_cancellation(cancellation.cloned());
    if reached.gateway.claim_owed {
        let id = reached.gateway.gateway_id.clone();
        let Some(token) = tokens.get(&id).copied() else {
            return Ok(Err(ConnectionFailure::PairAgain));
        };
        match resolve_owed_claim(token, state, keyring, &mut reached, now_ms, runtime) {
            Ok(()) => {}
            Err(CoreError::GatewayRefused { reason }) => {
                note_refusal(state, &id, Some(&Stop::Refused(reason)))?;
                return Ok(Err(ConnectionFailure::Refused));
            }
            Err(CoreError::Unavailable { .. }) => return Ok(Err(ConnectionFailure::Silent)),
            Err(error) => return Err(error),
        }
    }
    Ok(Ok(reached))
}

pub(crate) fn flush_now(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::DrainRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<Cancellation>,
) -> Result<wire::DrainResponse> {
    if request.wants_snapshot {
        handle.plane().set_snapshot_owed(true);
    }
    let conditions = Conditions::of(request);
    handle.plane().remember(conditions);
    if request.reach_now {
        handle.plane().with_contact(link::Contact::try_now);
    }
    note_repair(handle.plane(), request)?;
    let state = handle.plane().state()?;
    if let Some(cancellation) = &cancellation {
        cancellation.check()?;
    }
    let now_ms =
        handle.with_vault(|vault| Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0)))?;
    let outcome = connect(
        handle.plane(),
        &state,
        keyring,
        runtime,
        cancellation.as_ref(),
        now_ms,
    )?;
    let mut stops = Vec::new();
    if let Ok(reached) = &outcome {
        let due = request.wants_snapshot
            || handle.with_vault(|vault| {
                if snapshot_due(handle.plane(), &state, vault, keyring)?
                    || !snapshot::has_trusted_disk_mark(vault, &state).map_err(plane_error)?
                {
                    return Ok(true);
                }
                let writes = history(vault)?.writes;
                Ok(state
                    .gateway(&reached.gateway.gateway_id)
                    .map_err(plane_error)?
                    .is_some_and(|gateway| gateway.conf.is_none() || gateway.acked_writes < writes))
            })?;
        if due
            && let Err(error) = flush_records(
                handle,
                keyring,
                &state,
                &reached.store,
                now_ms,
                conditions,
                cancellation.as_ref(),
            )
        {
            stops.push(flush_stop(error)?);
        }
    }
    let status = status_of(handle, keyring)?;
    Ok(wire::DrainResponse {
        pending_bytes: status.pending_bytes,
        stopped: stop_of(&stops).unwrap_or_else(|| connection_stop(&outcome)) as i32,
        acked_at_ms: status.acked_at_ms,
        classes: status.classes,
        retry_after_ms: retry_after_ms(handle.plane(), &stops),
        ..Default::default()
    })
}

fn is_whole(status: &wire::BackupStatusResponse) -> bool {
    status.acked_at_ms.is_some()
        && status
            .destinations
            .first()
            .is_some_and(|gateway| !gateway.records_behind && gateway.behind_files == 0)
}

fn status_of(handle: &Handle, keyring: &Keyring) -> Result<wire::BackupStatusResponse> {
    handle.with_vault(|vault| {
        status::backup_status(handle.plane(), Some(vault), Some(keyring), &|state| {
            handle.photo_library_unread(state)
        })
    })
}

fn retry_after_ms(plane: &Plane, stops: &[Stop]) -> u64 {
    let held = stops
        .iter()
        .any(|stop| matches!(stop, Stop::Frozen | Stop::Busy));
    plane
        .with_contact(|contact| {
            contact.ended(held);
            contact.retry_after()
        })
        .map_or(0, |wait| {
            u64::try_from(wait.as_millis()).unwrap_or(u64::MAX).max(1)
        })
}

/// One pass. Photographs waiting to come in are asked for at once while the gateway is not known to
/// answer: the records flush beside this pass finds that out, and no photograph waits for it.
pub(crate) fn run_cancellable(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::DrainRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<Cancellation>,
) -> Result<wire::DrainResponse> {
    let plane = handle.plane();
    if request.reach_now {
        plane.with_contact(link::Contact::try_now);
    }
    note_repair(plane, request)?;
    let photos_first = !plane.with_contact(|contact| contact.answers())
        && !plane
            .state()?
            .discovery_candidates_ordered(false, 1)
            .map_err(plane_error)?
            .is_empty();
    if photos_first {
        let answer = pass(
            handle,
            keyring,
            request,
            runtime,
            cancellation.clone(),
            false,
        )?;
        if !answer.need_bytes.is_empty() {
            return Ok(answer);
        }
    }
    let answer = pass(
        handle,
        keyring,
        request,
        runtime,
        cancellation.clone(),
        true,
    )?;
    let sent = answer.stopped == wire::DrainStop::Empty as i32
        && answer.need_bytes.is_empty()
        && !answer.restore_more;
    if sent && plane.repair_owed().swap(false, Ordering::SeqCst) {
        // The check stops at records that do not open, and only a later one reads the files.
        for _ in 0..REPAIR_ROUNDS {
            repair(handle, keyring, request, runtime, cancellation.as_ref())?;
            if !newest_damaged(plane)? {
                break;
            }
            pass(
                handle,
                keyring,
                request,
                runtime,
                cancellation.clone(),
                true,
            )?;
        }
    }
    Ok(answer)
}

const REPAIR_ROUNDS: usize = 3;

fn newest_damaged(plane: &Plane) -> Result<bool> {
    Ok(plane
        .state()?
        .paired_gateway()
        .map_err(plane_error)?
        .is_some_and(|gateway| gateway.notes.verdict_damaged))
}

fn note_repair(plane: &Plane, request: &wire::DrainRequest) -> Result<()> {
    if request.asked && request.reach_now && newest_damaged(plane)? {
        plane.repair_owed().store(true, Ordering::SeqCst);
    }
    Ok(())
}

/// Replaces a backup a check found damaged: every record is sealed again, what the gateway no
/// longer holds is sent, and the new copy is checked. Only that check says the damage is gone.
fn repair(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::DrainRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<&Cancellation>,
) -> Result<()> {
    let state = handle.plane().state()?;
    let now_ms =
        handle.with_vault(|vault| Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0)))?;
    let Ok(reached) = connect(
        handle.plane(),
        &state,
        keyring,
        runtime,
        cancellation,
        now_ms,
    )?
    else {
        return Ok(());
    };
    if let Err(error) = flush_records_force(
        handle,
        keyring,
        &state,
        &reached.store,
        Options {
            exclude_videos: request.exclude_videos,
            force_full: true,
            ..Options::at(now_ms)
        },
        cancellation,
    ) {
        return flush_stop(error).map(|_| ());
    }
    let Some(cancellation) = cancellation else {
        return Ok(());
    };
    handle.check_fresh_copy(
        keyring,
        &wire::CheckBackupRequest {
            rule: request.rule,
            metered: request.metered,
            exclude_videos: request.exclude_videos,
            ..Default::default()
        },
        runtime,
        cancellation,
    )
}

fn pass(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::DrainRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<Cancellation>,
    reach: bool,
) -> Result<wire::DrainResponse> {
    let plane = handle.plane();
    let conditions = Conditions::of(request);
    let prior = plane.remembered();
    let retry_cloud = prior.is_some_and(|prior| {
        prior.metered && !conditions.metered
            || prior.rule != conditions.rule
            || prior.exclude_videos && !conditions.exclude_videos
    });
    plane.remember(conditions);
    let state = plane.state()?;
    state
        .set_exclude_videos(conditions.exclude_videos)
        .map_err(plane_error)?;
    if let Some(epoch) = super::moved_epoch(&state)? {
        return Err(CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        });
    }
    let started = Instant::now();
    let deadline = (request.deadline_ms > 0).then(|| Duration::from_millis(request.deadline_ms));
    let check = || cancellation.as_ref().map_or(Ok(()), Cancellation::check);
    check()?;
    let now_ms =
        handle.with_vault(|vault| Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0)))?;
    let outcome = if reach {
        connect(
            plane,
            &state,
            keyring,
            runtime,
            cancellation.as_ref(),
            now_ms,
        )?
    } else {
        Err(ConnectionFailure::Silent)
    };
    let path = handle.with_vault(|vault| Ok(vault.path().to_owned()))?;
    let bytes = handle.bytes();
    let blobs = bytes
        .as_ref()
        .map(|bytes| bytes as &dyn centraid_vault::bytes::BlobStore);
    let mut stats = engine::PassStats::default();
    let mut stops = Vec::new();
    let mut deadline_hit = false;
    if let Ok(reached) = &outcome {
        let due = handle.with_vault(|vault| snapshot_due(plane, &state, vault, keyring))?;
        if due
            && let Err(error) = flush_records(
                handle,
                keyring,
                &state,
                &reached.store,
                now_ms,
                conditions,
                cancellation.as_ref(),
            )
        {
            stops.push(flush_stop(error)?);
        }
        if stops.is_empty() && state.device().map_err(plane_error)?.newest.is_some() {
            let env = Env::from_sources(
                &path,
                blobs,
                &keyring.backup,
                &state,
                conditions.policy(),
                now_ms,
            );
            let mut pass = GatewayPass::new(&env, &reached.store).map_err(plane_error)?;
            while !pass.is_over() {
                check()?;
                if deadline.is_some_and(|limit| started.elapsed() >= limit) {
                    deadline_hit = true;
                    break;
                }
                if plane.snapshot_owed() {
                    let current = handle.with_vault(|vault| {
                        Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0))
                    })?;
                    if let Err(error) = flush_records(
                        handle,
                        keyring,
                        &state,
                        &reached.store,
                        current,
                        conditions,
                        cancellation.as_ref(),
                    ) {
                        stops.push(flush_stop(error)?);
                        break;
                    }
                    pass.recheck_head().map_err(plane_error)?;
                }
                let bundles_before = pass.stats.bundles;
                let stored_before = pass.stats.stored;
                match pass.step() {
                    Err(PlaneError::SnapshotRestart) => {
                        if let Err(error) = flush_records_force(
                            handle,
                            keyring,
                            &state,
                            &reached.store,
                            Options {
                                exclude_videos: conditions.exclude_videos,
                                force_full: true,
                                ..Options::at(now_ms)
                            },
                            cancellation.as_ref(),
                        ) {
                            stops.push(flush_stop(error)?);
                            break;
                        }
                        pass.recheck_head().map_err(plane_error)?;
                    }
                    outcome => {
                        outcome.map_err(plane_error)?;
                    }
                }
                if stored_before == 0 && pass.stats.stored > 0 && pass.stop_reason().is_none() {
                    note_refusal(&state, &reached.gateway.gateway_id, None)?;
                }
                if pass.stats.bundles > bundles_before
                    && pass.current_tier().is_some()
                    && native_precedes_store(&state, &conditions)?
                {
                    pass.yield_after_bundle().map_err(plane_error)?;
                    break;
                }
            }
            stats = pass.stats;
            if let Some(stop) = pass.stop_reason() {
                if let Stop::Moved { epoch } = stop {
                    return Err(CoreError::VaultMoved {
                        current_epoch: *epoch,
                        moved_at_ms: 0,
                    });
                }
                stops.push(stop.clone());
            }
            if !stops.is_empty() || stats.bundles > 0 {
                note_refusal(&state, &reached.gateway.gateway_id, stops.last())?;
            }
            drop(pass);
            handle.note_blob_source_bytes(env.source_bytes());
            let (readback_ms, notes) = state
                .gateway(&reached.gateway.gateway_id)
                .map_err(plane_error)?
                .map(|gateway| (gateway.readback_ms, gateway.notes))
                .unwrap_or_default();
            if !deadline_hit
                && stops.is_empty()
                && !handle.native_backup_stream_active()
                && state
                    .restore_blob_page(None, 1)
                    .map_err(plane_error)?
                    .is_empty()
                && (notes.damaged
                    || readback_ms == 0
                    || now_ms.saturating_sub(readback_ms) >= COLLECT_EVERY_MS)
                && (!conditions.metered
                    || conditions.rule == wire::TransferRule::WifiAndCellularPhotos)
                && let Ok(report) = engine::read_back(&env, &reached.store)
                && !report.deferred
            {
                state
                    .set_readback_ms(&reached.gateway.gateway_id, now_ms)
                    .map_err(plane_error)?;
                state
                    .update_gateway_notes(&reached.gateway.gateway_id, |notes| {
                        notes.sample_checked = report.drawn;
                        notes.sample_of = report.population;
                        notes.damaged = !report.damaged.is_empty();
                    })
                    .map_err(plane_error)?;
            }
            let last = notes.collected_ms;
            if !deadline_hit
                && !conditions.metered
                && last > 0
                && now_ms.saturating_sub(last) >= COLLECT_EVERY_MS
            {
                match retention::collect(&env, &reached.store).map_err(plane_error)? {
                    retention::Collected::Done { .. } => {
                        engine::housekeeping(&env, &[]).map_err(plane_error)?;
                        let held = super::held_entries(&reached.store).ok();
                        state
                            .update_gateway_notes(&reached.gateway.gateway_id, |notes| {
                                notes.collected_ms = now_ms;
                                notes.manifest_unreadable = false;
                                if let Some(held) = held {
                                    notes.held_count = held.len() as u64;
                                    notes.held_purge_at_ms = held
                                        .iter()
                                        .filter_map(|entry| {
                                            i64::try_from(entry.purge_after_ms).ok()
                                        })
                                        .min();
                                }
                            })
                            .map_err(plane_error)?;
                    }
                    retention::Collected::Pending { .. } => {}
                    retention::Collected::Doubt(_) => {
                        state
                            .update_gateway_notes(&reached.gateway.gateway_id, |notes| {
                                notes.collected_ms = now_ms;
                                notes.manifest_unreadable = true;
                            })
                            .map_err(plane_error)?;
                    }
                }
            } else if last == 0 {
                state
                    .update_gateway_notes(&reached.gateway.gateway_id, |notes| {
                        notes.collected_ms = now_ms
                    })
                    .map_err(plane_error)?;
            }
        }
    } else {
        handle.with_vault(|vault| {
            snapshot::fold_wal_if_needed(vault, &state, now_ms, snapshot::WAL_FOLD_FRAMES)
                .map_err(plane_error)
        })?;
    }
    if !deadline_hit && reach {
        super::sync_dirty_discovery_slots(plane, keyring, &state, runtime);
    }
    let restore_more = if !deadline_hit && outcome.is_ok() {
        super::fetch::bring_originals(
            handle,
            keyring,
            runtime,
            cancellation.clone(),
            &|video| conditions.policy().allows(Class::Originals, video),
            &|| deadline.is_some_and(|limit| started.elapsed() >= limit),
            ORIGINALS_PER_PASS,
        )? | super::fetch::ask_about_excluded(
            handle,
            keyring,
            &state,
            runtime,
            cancellation.clone(),
        )?
    } else {
        false
    };
    let restore_waiting = !restore_more
        && !state
            .eligible_restore_blobs(
                conditions.policy().allows(Class::Originals, false),
                conditions.policy().allows(Class::Originals, true),
                1,
            )
            .map_err(plane_error)?
            .is_empty();
    state
        .retry_discovery_candidates(now_ms, retry_cloud)
        .map_err(plane_error)?;
    let can_upload = outcome.is_ok() && stops.is_empty() && !deadline_hit;
    let (need, plan) = need_bytes(handle, &state, &conditions, can_upload)?;
    handle.plan_library(plan);
    let status = status_of(handle, keyring)?;
    if let Ok(reached) = &outcome
        && is_whole(&status)
        && !handle.photo_library_unread(&state)?
    {
        super::pair::let_go(plane, &state, &reached.gateway.gateway_id)?;
    }
    let stopped = if deadline_hit {
        wire::DrainStop::Deadline
    } else if let Some(stop) = stop_of(&stops) {
        stop
    } else {
        connection_stop(&outcome)
    };
    Ok(wire::DrainResponse {
        pending_bytes: status.pending_bytes,
        stopped: stopped as i32,
        acked_at_ms: status.acked_at_ms,
        confirmed_parts: u32::try_from(stats.stored + stats.there + stats.held).unwrap_or(u32::MAX),
        waiting_bytes_parts: u32::try_from(need.len()).unwrap_or(u32::MAX),
        need_bytes: need,
        classes: status.classes,
        restore_more,
        restore_waiting,
        retry_after_ms: retry_after_ms(plane, &stops),
    })
}

fn add_resume(state: &DeviceState, need: &mut wire::NeedBytes, partial_key: &str) -> Result<()> {
    if let Some(partial) = state
        .partial_ingest_hint(partial_key)
        .map_err(plane_error)?
        && partial.version_token == need.version_token
        && partial.declared_size == need.size
    {
        need.resume_offset = partial.confirmed_chunks * centraid_media::sealed::CHUNK_BYTES as u64;
        need.prefix_hash = partial
            .first_64k_hash
            .map(|hash| hash.to_vec())
            .unwrap_or_default();
        need.boundary_hash = partial
            .boundary_64k_hash
            .map(|hash| hash.to_vec())
            .unwrap_or_default();
    }
    Ok(())
}

fn need_bytes(
    handle: &Handle,
    state: &DeviceState,
    conditions: &Conditions,
    can_upload: bool,
) -> Result<(Vec<wire::NeedBytes>, BTreeMap<String, Planned>)> {
    if can_upload && !native_precedes_store(state, conditions)? {
        return Ok((Vec::new(), BTreeMap::new()));
    }
    let mut newest = match candidate_needs(handle, state, conditions, false, can_upload)? {
        Wanted::Previews(need) => return Ok((vec![need], BTreeMap::new())),
        Wanted::Originals(works) => works,
    };
    let mut oldest = match candidate_needs(handle, state, conditions, true, can_upload)? {
        Wanted::Previews(need) => return Ok((vec![need], BTreeMap::new())),
        Wanted::Originals(works) => works,
    };
    newest.sort_by(|a, b| {
        b.age
            .cmp(&a.age)
            .then_with(|| a.need.os_ref.cmp(&b.need.os_ref))
    });
    oldest.sort_by(|a, b| {
        a.age
            .cmp(&b.age)
            .then_with(|| a.need.os_ref.cmp(&b.need.os_ref))
    });
    let mut drr = handle
        .native_drr
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    drr.schedule(state.library_schedule().map_err(plane_error)?);
    let mut aborted = Vec::new();
    for need in drr.retained() {
        let valid = if need.source_key.is_empty() {
            let hash = super::hash_of(&need.content_hash)?;
            can_upload
                && state
                    .blob_row(&hash)
                    .map_err(plane_error)?
                    .is_some_and(|row| {
                        !row.gateway_confirmed
                            && row.source_kind == 1
                            && conditions
                                .policy()
                                .allows(Class::Originals, row.forbid_metered)
                    })
        } else {
            state
                .candidate_by_source_key(&need.source_key)
                .map_err(plane_error)?
                .is_some_and(|candidate| {
                    candidate.state == 0
                        && candidate.version_token == need.version_token
                        && candidate.wait_reason == 0
                })
        };
        if !valid {
            aborted.extend(drr.discard(&need));
        }
    }
    let selected = drr.select_batch(&newest, &oldest, super::import::GROUP_ITEMS);
    aborted.extend(drr.take_displaced());
    drop(drr);
    for session in aborted {
        handle.abort_library_session(&session);
    }
    let mut needs = Vec::with_capacity(selected.len());
    let mut plans = BTreeMap::new();
    for mut work in selected {
        let video = if work.plan.unknown {
            state
                .candidate_by_source_key(&work.need.source_key)
                .map_err(plane_error)?
                .is_some_and(|candidate| candidate.is_video)
        } else {
            state
                .blob_row(&work.plan.h)
                .map_err(plane_error)?
                .is_some_and(|row| row.forbid_metered)
        };
        work.need.allow_network = if work.plan.unknown {
            conditions.admits(Class::Originals, video)
        } else {
            conditions.policy().allows(Class::Originals, video)
        };
        work.plan.asked = conditions.asked;
        let partial_key = if work.need.source_key.is_empty() {
            format!("os:{}", work.need.os_ref)
        } else {
            format!("{}#{}", work.need.source_key, work.need.paired_role)
        };
        add_resume(state, &mut work.need, &partial_key)?;
        plans.insert(work.need.os_ref.clone(), work.plan);
        needs.push(work.need);
    }
    Ok((needs, plans))
}

enum Wanted {
    Previews(wire::NeedBytes),
    Originals(Vec<super::native::Work>),
}

fn candidate_needs(
    handle: &Handle,
    state: &DeviceState,
    conditions: &Conditions,
    oldest: bool,
    can_upload: bool,
) -> Result<Wanted> {
    let mut works = Vec::new();
    let mut refs = BTreeSet::new();
    for candidate in state
        .discovery_candidates_ordered(oldest, NEED_BYTES_MAX as u32)
        .map_err(plane_error)?
    {
        let roles: serde_json::Value =
            serde_json::from_str(&candidate.paired_roles).unwrap_or_default();
        let source_key = format!(
            "{}:{}",
            hex::encode(candidate.origin_id),
            candidate.external_id
        );
        let completed = state
            .discovery_parts(&source_key, &candidate.version_token)
            .map_err(plane_error)?;
        // Only a candidate with bytes in can have been left unpublished by a stopped process.
        if !completed.is_empty() {
            handle.finish_camera_candidate(state, &source_key, &candidate.version_token)?;
            if state
                .candidate_by_source_key(&source_key)
                .map_err(plane_error)?
                .is_some_and(|candidate| candidate.state != 0)
            {
                continue;
            }
        }
        for role in roles.as_array().into_iter().flatten() {
            if works.len() >= NEED_BYTES_MAX {
                break;
            }
            let Some(os_ref) = role.get("os_ref").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let paired_role = role
                .get("role")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("original");
            if let Some((_, hash, _)) = completed.iter().find(|(role, _, _)| role == paired_role) {
                let needs_preview = paired_role == "original"
                    && handle
                        .with_vault(|vault| Ok(vault.derivatives_of(&hash.to_hex())?))?
                        .is_empty();
                if needs_preview {
                    return Ok(Wanted::Previews(wire::NeedBytes {
                        content_hash: hash.as_bytes().to_vec(),
                        os_ref: os_ref.to_owned(),
                        source_key: source_key.clone(),
                        version_token: candidate.version_token.clone(),
                        paired_role: paired_role.to_owned(),
                        derivatives_only: true,
                        ..Default::default()
                    }));
                }
                continue;
            }
            let need = wire::NeedBytes {
                content_hash: Vec::new(),
                os_ref: os_ref.to_owned(),
                media_type: role
                    .get("media_type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&candidate.media_type)
                    .to_owned(),
                size: role
                    .get("size_hint")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_else(|| {
                        if paired_role == "original" {
                            candidate.size_hint.unwrap_or(0)
                        } else {
                            0
                        }
                    }),
                source_key: source_key.clone(),
                version_token: candidate.version_token.clone(),
                paired_role: paired_role.to_owned(),
                allow_network: conditions.admits(Class::Originals, candidate.is_video),
                ..Default::default()
            };
            refs.insert(need.os_ref.clone());
            let plan = Planned {
                h: centraid_media::sealed::PlaintextHash::from_bytes([0; 32]),
                len: need.size,
                owed: None,
                unknown: true,
                asked: conditions.asked,
            };
            works.push(super::native::Work::new(
                need,
                plan,
                2,
                candidate.taken_at_ms,
            ));
        }
        if works.len() >= NEED_BYTES_MAX {
            break;
        }
    }
    if !can_upload {
        return Ok(Wanted::Originals(works));
    }
    for row in state
        .ready_os_blobs_ordered(oldest, NEED_BYTES_MAX as u32)
        .map_err(plane_error)?
    {
        let Some(os_ref) = row.os_locator else {
            continue;
        };
        if refs.contains(&os_ref) {
            continue;
        }
        if state
            .latest_local_for_ref(&os_ref)
            .map_err(plane_error)?
            .is_some_and(|local| local.hash != row.hash)
        {
            state
                .forget_local_ref(
                    &row.hash,
                    centraid_vault::backup::state::LocalSource::Os,
                    Some(&os_ref),
                )
                .map_err(plane_error)?;
            continue;
        }
        if !conditions
            .policy()
            .allows(Class::Originals, row.forbid_metered)
        {
            continue;
        }
        refs.insert(os_ref.clone());
        let plan = Planned {
            h: row.hash,
            len: row.size,
            owed: None,
            unknown: false,
            asked: conditions.asked,
        };
        let need = wire::NeedBytes {
            content_hash: row.hash.as_bytes().to_vec(),
            os_ref,
            media_type: state
                .blob_media_type(&row.hash)
                .map_err(plane_error)?
                .unwrap_or_else(|| "application/octet-stream".to_owned()),
            size: row.size,
            allow_network: true,
            ..Default::default()
        };
        works.push(super::native::Work::new(
            need,
            plan,
            row.tier,
            row.priority_ts_ms,
        ));
    }
    Ok(Wanted::Originals(works))
}
