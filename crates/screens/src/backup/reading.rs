//! WHAT THE CORE SAYS ABOUT ONE VAULT'S BACKUP (`backup-status`), as the screens
//! use it.
//!
//! The core's own ledger, read without dialling anyone: drawing a line must not
//! depend on somebody else's network. **Every time that is a gateway's is the
//! GATEWAY's clock** ([`Reading::last_ack_ms`], [`Destination::last_ack_ms`]),
//! because "backed up" is an acknowledgement and this phone's clock acknowledges
//! nothing (#1080 ruling 7). Only `now_ms` is this phone's, and it is for the
//! wording ("2 minutes ago") alone.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use wire::app_query_response::Answer;

use crate::catalog;
use crate::kit::read::{Reading as Read, read};
use crate::screen::Ctx;

/// One class's standing, from the core's `ClassStatus` (#1209, §6.6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClassRow {
    pub class: i32,
    /// Every device the row speaks for holds the class whole.
    pub backed_up: bool,
    /// Objects still owed in the class.
    pub owed: u64,
    /// Files the class covers and files held of them (zero for records).
    pub total: u64,
    pub held: u64,
    /// Why the class's files that are not backed up wait: `(reason, count)`, aggregate only.
    pub waiting: Vec<(i32, u64)>,
}

impl ClassRow {
    fn from_wire(row: &wire::ClassStatus) -> Self {
        Self {
            class: row.class,
            backed_up: row.backed_up,
            owed: row.owed,
            total: row.total,
            held: row.held,
            waiting: row
                .waiting
                .iter()
                .map(|waiting| (waiting.reason, waiting.count))
                .collect(),
        }
    }
}

/// One paired gateway, as the ledger remembers it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Destination {
    pub gateway_id: String,
    pub label: String,
    pub addrs: Vec<String>,
    /// When it last answered, gateway clock; `None` when never (zero on the wire).
    pub last_seen_ms: Option<i64>,
    /// When it last acknowledged anything, gateway clock; `None` when never.
    pub last_ack_ms: Option<i64>,
    /// It answered `UNAUTHORIZED` to this phone's token: it lost its store, or
    /// its operator revoked the token, so every acknowledgement this phone still
    /// holds for it describes a gateway that is gone. Pair it again.
    pub pair_again: bool,
    /// The bytes it acknowledged, as this phone recorded them (#1144).
    pub held_bytes: u64,
    /// HOW IT STANDS AGAINST THE VAULT (#1188, NB1): files it has not acknowledged whole, and
    /// the plaintext bytes of those.
    pub behind_files: u64,
    /// Photos it holds whole, of all there are ([`Reading::photos_total`]).
    pub photos_held: u64,
    pub photos_total: u64,
    pub behind_bytes: u64,
    /// Its head names no snapshot, or an older one than this phone took.
    pub records_behind: bool,
    /// Why it is behind, by the core's `WaitReason` number; zero when it answered.
    pub reach: i32,
    /// Its head went backwards: it holds an older backup than this phone sent (B4).
    pub rolled_back: bool,
    /// When this phone paired with it, phone clock; `None` when the core did not say.
    pub paired_at_ms: Option<i64>,
    /// What it holds, per class: records, thumbnails, originals (#1209, §6.6).
    pub classes: Vec<ClassRow>,
    /// ANOTHER PHONE TOOK OVER HERE (#1191, E4): this device answered with a claim, verified by the
    /// core, above the epoch this phone holds. Only this device's pass stops.
    pub moved: bool,
    /// Whoever runs it paused it (`FROZEN`, E6). The phone asks again next pass.
    pub paused: bool,
    /// It runs a protocol older than this phone needs (E13).
    pub too_old: bool,
    /// A restore here claimed the vault and never finished, and it has not said whose it is (#1301).
    pub unsettled: bool,
    /// One kept old backup there cannot be read, so collection there is stopped (E9).
    pub unreadable_backup: bool,
    /// Read-back found a stored piece damaged; it is queued to be sent again (E10).
    pub damage_found: bool,
    /// Files this phone deleted there that it holds for a week, and when the first goes, on that
    /// device's clock (E6). Zero and `None` with none held.
    pub held_files: u64,
    pub held_until_ms: Option<i64>,
    /// How many of those the member may undo (every hold is signed by the vault key, so all).
    pub held_undoable: u64,
    /// When a check last opened the backup there or failed to; `None` before one did.
    pub checked_at_ms: Option<i64>,
    /// That check found the newest backup damaged. It stands until a later check opens it.
    pub newest_damaged: bool,
}

/// Where one backup device stands, best first: the order is the ranking, so the greatest is the worst (#1188, NB1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Footing {
    /// Everything this phone sent is held.
    Current,
    /// Something it should hold is not there yet (silent, or still catching up).
    Behind,
    /// It refused for lack of room.
    Full,
    /// It refused a part as over its size limit.
    TooLarge,
    /// It refused a write for another reason (a code this build does not know).
    Refusing,
    /// It no longer knows this phone's token: nothing it acknowledged before counts.
    PairAgain,
    /// It holds an older backup than this phone sent.
    RolledBack,
    /// Whoever runs it paused it (#1191).
    Paused,
    /// It runs an older version than this phone needs (#1191).
    TooOld,
    /// A restore here claimed the vault and never finished, and it has not said whose the vault
    /// is: this phone is read-only until it does (#1301).
    Unsettled,
    /// Another phone took over there (#1191).
    Moved,
}

impl Destination {
    #[must_use]
    pub fn footing(&self) -> Footing {
        if self.moved {
            Footing::Moved
        } else if self.too_old {
            Footing::TooOld
        } else if self.unsettled {
            Footing::Unsettled
        } else if self.paused {
            Footing::Paused
        } else if self.rolled_back {
            Footing::RolledBack
        } else if self.pair_again || self.reach == wire::WaitReason::PairAgain as i32 {
            Footing::PairAgain
        } else if self.reach == wire::WaitReason::Refused as i32 {
            Footing::Full
        } else if self.reach == wire::WaitReason::TooLarge as i32 {
            Footing::TooLarge
        } else if self.reach == wire::WaitReason::RefusedOther as i32 {
            Footing::Refusing
        } else if self.behind_files > 0 || self.records_behind || self.reach != 0 {
            Footing::Behind
        } else {
            Footing::Current
        }
    }
}

/// The ledger's reading of one vault's backup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub destinations: Vec<Destination>,
    /// When the latest snapshot a gateway holds was taken, phone clock.
    pub last_snapshot_ms: Option<i64>,
    /// When a gateway last acknowledged the head, gateway clock; `None` when never.
    pub last_ack_ms: Option<i64>,
    /// Content hashes the vault knows, originals and derivatives.
    pub content_total: u64,
    pub content_confirmed: u64,
    pub pending_writes: u64,
    pub discovery_pending: u64,
    pub discovery_unreadable: u64,
    /// Every photo once, those still to come in from the camera roll among them, and of those the
    /// ones the backup device holds.
    pub photos_total: u64,
    pub photos_held: u64,
    /// The backup device last forgotten, and when it last acknowledged a backup; only while none is
    /// paired.
    pub forgotten: Option<(String, Option<i64>)>,
    /// Sealed bytes waiting to move.
    pub pending_bytes: u64,
    /// What the spool holds on this phone right now.
    pub spool_bytes: u64,
    /// Why the unconfirmed wait, by the core's `WaitReason` number; a reason
    /// with no items is absent.
    pub waiting: BTreeMap<i32, u64>,
    /// When the oldest item still unconfirmed was first queued, on this phone's clock; `None`
    /// when nothing waits or the core does not say. The core clamps it to no earlier than the
    /// first pairing.
    pub oldest_waiting_ms: Option<i64>,
    /// When the member's first item was added, on this phone's clock; `None` before one.
    pub first_item_ms: Option<i64>,
    /// The vault moved to another phone; this one is read-only.
    pub frozen: bool,
    /// WHAT IS BACKED UP, PER CLASS (#1209): records, thumbnails, originals, with the counts and
    /// the reasons the core gives. Backed up here means every paired device holds the class.
    pub classes: Vec<ClassRow>,
    /// How many times the backup device has been asked and the outcome learned.
    pub gateway_tries: u64,
    /// The check in hand: parts read, and parts to read.
    pub checking: Option<(u64, u64)>,
    /// WHAT A RESTORE STILL HAS TO BRING BACK (#1209, R3), while one is owed.
    pub restoring: Option<wire::RestoreProgress>,
    /// Every app's bytes, the videos left out not among them, and of those
    /// what a gateway acknowledged.
    pub total_bytes: u64,
    pub confirmed_bytes: u64,
    /// The videos the member left out, and their bytes.
    pub left_out_items: u64,
    pub left_out_bytes: u64,
    /// Originals no copy exists of, in no other count here: photos, videos and files.
    pub absent_photos: u64,
    pub absent_videos: u64,
    pub absent_files: u64,
    pub record_damaged: bool,
    /// THIS PHONE'S VAULT IS DAMAGED (#1191, V21): the quick check at open or before a head found
    /// it, so no new backup is made and the restore door is offered.
    pub damaged: bool,
}

impl Reading {
    /// Items no gateway has acknowledged yet.
    #[must_use]
    pub fn unconfirmed(&self) -> u64 {
        self.content_total
            .saturating_sub(self.content_confirmed)
            .saturating_sub(self.left_out_items)
            .saturating_add(self.discovery_pending)
    }

    /// Whether every paired device holds the vault's records as of the newest snapshot, in a copy
    /// no check found damaged. A core that names no classes says nothing against it.
    #[must_use]
    pub fn records_held(&self) -> bool {
        self.pending_writes == 0
            && !self.newest_damaged()
            && self
                .class(wire::BackupClass::Records)
                .is_none_or(|class| class.backed_up)
    }

    /// Whether the last check found the newest backup damaged.
    #[must_use]
    pub fn newest_damaged(&self) -> bool {
        self.destinations.iter().any(|d| d.newest_damaged)
    }

    /// One class's aggregate row, when the core sent it.
    #[must_use]
    pub fn class(&self, class: wire::BackupClass) -> Option<&ClassRow> {
        self.classes.iter().find(|row| row.class == class as i32)
    }

    /// Items waiting for `reason`.
    #[must_use]
    pub fn waiting_for(&self, reason: wire::WaitReason) -> u64 {
        self.waiting.get(&(reason as i32)).copied().unwrap_or(0)
    }

    /// The core's reading, turned into what the screens decide over.
    #[must_use]
    pub fn from_wire(status: &wire::BackupStatusResponse) -> Self {
        let mut waiting = BTreeMap::new();
        for row in &status.waiting {
            if row.reason != wire::WaitReason::Unspecified as i32 && row.count > 0 {
                *waiting.entry(row.reason).or_insert(0) += row.count;
            }
        }
        Self {
            destinations: status
                .destinations
                .iter()
                .take(1)
                .map(|destination| Destination {
                    gateway_id: destination.gateway_id.clone(),
                    label: destination.label.clone(),
                    addrs: destination.addrs.clone(),
                    // ZERO IS "NEVER" on the wire, and never a time.
                    last_seen_ms: Some(destination.last_seen_ms).filter(|at| *at > 0),
                    last_ack_ms: Some(destination.last_ack_ms).filter(|at| *at > 0),
                    pair_again: destination.pair_again,
                    held_bytes: destination.held_bytes,
                    behind_files: destination.behind_files,
                    photos_held: status.photos_held,
                    photos_total: status.photos_total,
                    behind_bytes: destination.behind_bytes,
                    records_behind: destination.records_behind,
                    reach: destination.reach,
                    rolled_back: destination.rolled_back,
                    paired_at_ms: Some(destination.paired_at_ms).filter(|at| *at > 0),
                    classes: destination
                        .classes
                        .iter()
                        .map(ClassRow::from_wire)
                        .collect(),
                    // HOW IT STANDS, in the core's one word (#1191, B16). Each of these is
                    // a device's own state and stops only that device's pass.
                    moved: destination.reach_state == wire::DestinationReach::Moved as i32,
                    paused: destination.reach_state == wire::DestinationReach::Frozen as i32,
                    too_old: destination.reach_state == wire::DestinationReach::GatewayOld as i32,
                    unsettled: destination.reach_state == wire::DestinationReach::Unsettled as i32,
                    damage_found: destination.reach_state
                        == wire::DestinationReach::Repairing as i32,
                    unreadable_backup: destination.manifest_unreadable,
                    held_files: u64::from(destination.held_count),
                    held_until_ms: Some(destination.held_purge_at_ms).filter(|at| *at > 0),
                    held_undoable: u64::from(destination.held_undoable),
                    checked_at_ms: Some(destination.checked_at_ms).filter(|at| *at > 0),
                    newest_damaged: destination.newest_damaged,
                })
                .collect(),
            last_snapshot_ms: status.last_snapshot_ms,
            // `acked_at_ms` IS THE HEAD'S ACKNOWLEDGEMENT, on the gateway's clock.
            last_ack_ms: status.acked_at_ms,
            content_total: status.content_total,
            content_confirmed: status.content_confirmed,
            pending_writes: status.pending_writes,
            discovery_pending: status.discovery_pending,
            discovery_unreadable: status.discovery_unreadable,
            photos_total: status.photos_total,
            photos_held: status.photos_held,
            forgotten: status
                .forgotten
                .as_ref()
                .map(|gateway| (gateway.label.clone(), gateway.last_ack_ms)),
            pending_bytes: status.pending_bytes,
            spool_bytes: status.spool_bytes,
            waiting,
            oldest_waiting_ms: status.oldest_waiting_ms.filter(|at| *at > 0),
            first_item_ms: status.first_item_ms.filter(|at| *at > 0),
            frozen: status.frozen,
            classes: status.classes.iter().map(ClassRow::from_wire).collect(),
            gateway_tries: status.gateway_tries,
            checking: status
                .checking
                .as_ref()
                .map(|check| (check.done, check.total)),
            restoring: status.restoring,
            total_bytes: status.total_bytes,
            confirmed_bytes: status.confirmed_bytes,
            left_out_items: status.left_out_items,
            left_out_bytes: status.left_out_bytes,
            absent_photos: status.absent_photos,
            absent_videos: status.absent_videos,
            absent_files: status.absent_files,
            record_damaged: status.record_damaged,
            // A DAMAGED VAULT IS NOT IN THE STATUS: it is the open error `VAULT_DAMAGED`, and the
            // vault does not open, so no reading is made of it.
            damaged: false,
        }
    }
}

/// The reading and this phone's clock when it was taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub reading: Reading,
    pub now_ms: i64,
}

/// Load the shell's `backup-status` query: the one read the Backup screen and
/// Home's line are made from. A failed read is `Reading::Failed`, never an empty
/// reading.
pub fn load(ctx: &Ctx) -> Read<Standing> {
    read(ctx, catalog::load::shell::BackupStatus {}, |answer| {
        let Answer::ShellBackupStatus(answer) = answer else {
            return None;
        };
        Some(Standing {
            reading: Reading::from_wire(&answer.status?),
            now_ms: answer.now_ms,
        })
    })
}
