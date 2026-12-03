//! `<stem>.state.db`: the device state of a phone's backup
//! (spec §6.1, [#1209](https://github.com/srikanth235/centraid/issues/1209)).
//!
//! It lives beside the vault and never inside it, so a snapshot never carries
//! the state of its own upload. It is derived: a reset is a re-pair and a
//! re-ask. **There is no outbox**: what a gateway is owed is the difference
//! between the newest tree and the one it confirmed (`conf`, `troot`,
//! `oroot`), computed from the node cache.
//!
//! The file carries `application_id = CBS2` ([`STATE_APPLICATION_ID`]) and the
//! schema version of the device state.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use centraid_media::sealed::{Class, Digest, EncodingProfile, Name, PlaintextHash, Ref};

/// Maximum paired gateways discoverable via 24-word Pkarr slots (`0..8`).
pub const MAX_DISCOVERY_SLOTS: u8 = 8;
use rusqlite::{Connection, OptionalExtension as _, params};

use super::tree::NodeSource;
use super::{Result, invariant};

/// `CBS2`: this file is a backup device state.
pub const STATE_APPLICATION_ID: i64 = 0x4342_5332;

const STATE_VERSION: i64 = 6;

pub(super) mod walk;
mod work;

/// Whether a gateway can be reached, as the last pass found it (spec §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Ok,
    Unreachable,
    Untrusted,
    TooOld,
    PairAgain,
    Moved,
    Frozen,
    Busy,
}

impl Reach {
    /// The word the column holds.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unreachable => "unreachable",
            Self::Untrusted => "untrusted",
            Self::TooOld => "too_old",
            Self::PairAgain => "pair_again",
            Self::Moved => "moved",
            Self::Frozen => "frozen",
            Self::Busy => "busy",
        }
    }

    fn parse(word: &str) -> Result<Self> {
        Ok(match word {
            "ok" => Self::Ok,
            "unreachable" => Self::Unreachable,
            "untrusted" => Self::Untrusted,
            "too_old" => Self::TooOld,
            "pair_again" => Self::PairAgain,
            "moved" => Self::Moved,
            "frozen" => Self::Frozen,
            "busy" => Self::Busy,
            other => return Err(invariant(format!("an unknown reach `{other}`"))),
        })
    }
}

/// Persistent per-gateway housekeeping and health notes (spec §6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GatewayNotesRecord {
    pub collected_ms: u64,
    pub held_count: u64,
    pub held_purge_at_ms: Option<i64>,
    pub refusal_code: Option<i32>,
    pub damaged: bool,
    pub sample_checked: u64,
    pub sample_of: u64,
    pub manifest_unreadable: bool,
}

/// One paired gateway, as the phone keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gateway {
    pub gateway_id: String,
    pub addrs: Vec<String>,
    pub relay_url: Option<String>,
    pub relay_custom: bool,
    pub label: String,
    pub epoch: u64,
    pub generation: u64,
    /// The head this phone last confirmed there, and when.
    pub conf: Option<(Name, u64)>,
    /// The root whose thumbnails are confirmed whole there, and when.
    pub troot: Option<(Name, u64)>,
    /// The root whose originals are confirmed whole there, and when.
    pub oroot: Option<(Name, u64)>,
    pub reach: Reach,
    pub moved_epoch: Option<u64>,
    pub reach_ms: Option<u64>,
    pub paired_ms: u64,
    pub sample_counter: u64,
    pub scrub_cursor: Option<Name>,
    pub directory_dirty: bool,
    /// The last head that was not `conf` had gone backwards; cleared when a new head is confirmed.
    pub regressed: bool,
    /// Persistent housekeeping and health notes for this gateway.
    pub notes: GatewayNotesRecord,
    /// Assigned 24-word Pkarr discovery slot (`0..MAX_DISCOVERY_SLOTS`).
    pub discovery_slot: Option<u8>,
    /// Whether this gateway's Pkarr discovery slot packet needs publishing.
    pub discovery_dirty: bool,
    /// When this gateway's Pkarr discovery slot was last published and verified.
    pub discovery_published_ms: Option<i64>,
    /// Whether this gateway still owes a writer-authority claim after restore.
    pub claim_owed: bool,
    /// When "Check my backup" last verified this gateway's checkpoint.
    pub checked_ms: Option<i64>,
    /// The checkpoint root name covered by the last backup check.
    pub checked_head: Option<Name>,
    /// Total original bytes read back and verified in the last backup check.
    pub checked_bytes: u64,
}

impl Gateway {
    /// A gateway just paired.
    #[must_use]
    pub const fn paired(
        gateway_id: String,
        addrs: Vec<String>,
        relay_url: Option<String>,
        relay_custom: bool,
        label: String,
        epoch: u64,
        now_ms: u64,
    ) -> Self {
        Self {
            gateway_id,
            addrs,
            relay_url,
            relay_custom,
            label,
            epoch,
            generation: 0,
            conf: None,
            troot: None,
            oroot: None,
            reach: Reach::Ok,
            moved_epoch: None,
            reach_ms: None,
            paired_ms: now_ms,
            sample_counter: 0,
            scrub_cursor: None,
            directory_dirty: true,
            regressed: false,
            notes: GatewayNotesRecord {
                collected_ms: 0,
                held_count: 0,
                held_purge_at_ms: None,
                refusal_code: None,
                damaged: false,
                sample_checked: 0,
                sample_of: 0,
                manifest_unreadable: false,
            },
            discovery_slot: None,
            discovery_dirty: true,
            discovery_published_ms: None,
            claim_owed: false,
            checked_ms: None,
            checked_head: None,
            checked_bytes: 0,
        }
    }
}

/// Where a hash's bytes are kept on this device (`local_bytes.source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalSource {
    /// The operating system's library, under [`LocalBytes::os_ref`].
    Os,
    /// The app's own content store.
    Store,
}

impl LocalSource {
    /// The word the column holds.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Os => "os",
            Self::Store => "store",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "os" => Self::Os,
            "store" => Self::Store,
            _ => return None,
        })
    }
}

/// One row of `local_bytes`: where a hash's bytes are on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalBytes {
    pub hash: PlaintextHash,
    pub source: LocalSource,
    /// The library's own identifier for the item, for [`LocalSource::Os`] only: the shell
    /// resolves it, and it means nothing on another phone.
    pub os_ref: Option<String>,
    /// The member edited the item in the library: the rendition backed up is its current one.
    pub edited: bool,
}

/// The one `device` row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    pub newest: Option<(Name, u64)>,
    pub since_full: u64,
    pub full_ms: Option<u64>,
    /// Pages written during the last pin, as page numbers.
    pub carry: Vec<u32>,
}

/// A file in staging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    pub name: Name,
    pub path: String,
    pub size: u64,
}

/// The device state database.
#[derive(Debug)]
pub struct DeviceState {
    connection: Connection,
    path: PathBuf,
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn name_from_bytes(bytes: &[u8]) -> Result<Name> {
    <[u8; 32]>::try_from(bytes)
        .map(Name::from_bytes)
        .map_err(|_| invariant("a stored name is not 32 bytes"))
}

fn digest_from_bytes(bytes: &[u8]) -> Result<Digest> {
    <[u8; 32]>::try_from(bytes)
        .map(Digest::from_bytes)
        .map_err(|_| invariant("a stored digest is not 32 bytes"))
}

fn optional_name(bytes: Option<Vec<u8>>) -> Result<Option<Name>> {
    bytes.as_deref().map(name_from_bytes).transpose()
}

fn pair_of(name: Option<Vec<u8>>, ms: Option<i64>) -> Result<Option<(Name, u64)>> {
    match (optional_name(name)?, ms) {
        (Some(name), Some(ms)) => Ok(Some((name, unsigned(ms)))),
        (None, None) => Ok(None),
        _ => Err(invariant("a confirmation without its time")),
    }
}

struct GatewayRaw {
    addrs: String,
    reach: String,
    conf: Option<Vec<u8>>,
    conf_ms: Option<i64>,
    troot: Option<Vec<u8>>,
    troot_ms: Option<i64>,
    oroot: Option<Vec<u8>>,
    oroot_ms: Option<i64>,
    scrub_cursor: Option<Vec<u8>>,
    checked_head: Option<Vec<u8>>,
}

const GATEWAY_COLUMNS: &str = "gateway_id, addrs, relay_url, relay_custom, label, epoch, generation, conf, conf_ms, \
     troot, troot_ms, oroot, oroot_ms, reach, moved_epoch, reach_ms, paired_ms, sample_counter, \
     scrub_cursor, directory_dirty, regressed, collected_ms, held_count, held_purge_at_ms, \
     refusal_code, damaged_flag, sample_checked, sample_of, manifest_unreadable, \
     discovery_slot, discovery_dirty, discovery_published_ms, claim_owed, \
     checked_ms, checked_head, checked_bytes";

fn has_state_header(connection: &Connection) -> Result<bool> {
    let header: (i64, i64) = connection.query_row(
        "SELECT application_id, user_version FROM pragma_application_id, pragma_user_version",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    match header {
        (STATE_APPLICATION_ID, 3 | 4 | 5 | STATE_VERSION) => Ok(true),
        (0, 0) => Ok(false),
        _ => Err(invariant("unsupported backup device state format")),
    }
}

impl DeviceState {
    /// Open (founding when new) the state at `path`.
    ///
    /// # Errors
    /// SQLite's refusal, or a file that is not a backup device state.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut connection = Connection::open(path.as_ref())?;
        if !has_state_header(&connection)? {
            let tx =
                connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if !has_state_header(&tx)? {
                let populated: bool =
                    tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |row| {
                        row.get(0)
                    })?;
                if populated {
                    return Err(invariant("this file is not a backup device state"));
                }
                tx.execute_batch(include_str!("state_ladder/003_baseline.sql"))?;
                tx.pragma_update(None, "application_id", STATE_APPLICATION_ID)?;
                tx.pragma_update(None, "user_version", 3)?;
            }
            tx.commit()?;
        }
        if connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?
            < STATE_VERSION
        {
            let tx =
                connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? == 3 {
                tx.execute_batch(include_str!("state_ladder/004_progress.sql"))?;
                tx.pragma_update(None, "user_version", 4)?;
            }
            if tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? == 4 {
                tx.execute_batch(include_str!("state_ladder/005_work.sql"))?;
                tx.pragma_update(None, "user_version", 5)?;
            }
            if tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? == 5 {
                tx.execute_batch(include_str!("state_ladder/006_partial.sql"))?;
                tx.pragma_update(None, "user_version", STATE_VERSION)?;
            }
            tx.commit()?;
        }
        connection.pragma_update(None, "journal_mode", "wal")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        Ok(Self {
            connection,
            path: path.as_ref().to_owned(),
        })
    }

    /// `<stem>.state.db` beside the vault file.
    #[must_use]
    pub fn path_for(vault_path: &Path) -> PathBuf {
        vault_path.with_extension("state.db")
    }

    /// Open the state beside `vault_path`, creating it when absent.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn open_beside(vault_path: &Path) -> Result<Self> {
        Self::open(Self::path_for(vault_path))
    }

    /// The file this state is in.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The connection, for a test that writes the bad row with raw SQL.
    #[doc(hidden)]
    #[must_use]
    pub const fn connection(&self) -> &Connection {
        &self.connection
    }

    // ── gateways ──

    /// Pair a gateway, or refresh the pairing of one already here (addresses,
    /// relay URL, label and epoch; what it confirmed is kept, unless the
    /// epoch moved, which is a new writer and a new ask).
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn add_gateway(&self, gateway: &Gateway) -> Result<()> {
        let addrs = serde_json::to_string(&gateway.addrs)
            .map_err(|error| invariant(format!("the addresses: {error}")))?;
        let slot = match gateway.discovery_slot {
            Some(s) => Some(i64::from(s)),
            None => {
                // Keep existing slot if already paired; otherwise allocate the lowest free slot in 0..MAX_DISCOVERY_SLOTS.
                let existing: Option<Option<i64>> = self
                    .connection
                    .query_row(
                        "SELECT discovery_slot FROM gateway WHERE gateway_id = ?1",
                        [&gateway.gateway_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                match existing {
                    Some(Some(s)) => Some(s),
                    _ => {
                        let used: std::collections::BTreeSet<i64> = self
                            .connection
                            .prepare("SELECT discovery_slot FROM gateway WHERE discovery_slot IS NOT NULL")?
                            .query_map([], |row| row.get(0))?
                            .collect::<rusqlite::Result<_>>()?;
                        (0..i64::from(MAX_DISCOVERY_SLOTS)).find(|s| !used.contains(s))
                    }
                }
            }
        };
        self.connection.execute(
            "INSERT INTO gateway (gateway_id, addrs, relay_url, relay_custom, label, epoch, paired_ms, discovery_slot, discovery_dirty, claim_owed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9)
             ON CONFLICT (gateway_id) DO UPDATE SET
               addrs = excluded.addrs,
               relay_url = excluded.relay_url,
               relay_custom = excluded.relay_custom,
               label = excluded.label,
               discovery_slot = COALESCE(excluded.discovery_slot, gateway.discovery_slot),
               discovery_dirty = 1,
               claim_owed = excluded.claim_owed,
               conf = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.conf END,
               conf_ms = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.conf_ms END,
               troot = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.troot END,
               troot_ms = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.troot_ms END,
               oroot = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.oroot END,
               oroot_ms = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.oroot_ms END,
               generation = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.generation ELSE 0 END,
               regressed = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.regressed ELSE 0 END,
               epoch = excluded.epoch, directory_dirty = 1",
            params![
                gateway.gateway_id,
                addrs,
                gateway.relay_url,
                i64::from(gateway.relay_custom),
                gateway.label,
                signed(gateway.epoch),
                signed(gateway.paired_ms),
                slot,
                i64::from(gateway.claim_owed),
            ],
        )?;
        Ok(())
    }

    fn gateway_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Gateway, GatewayRaw)> {
        let gateway = Gateway {
            gateway_id: row.get(0)?,
            addrs: Vec::new(),
            relay_url: row.get(2)?,
            relay_custom: row.get::<_, i64>(3)? != 0,
            label: row.get(4)?,
            epoch: unsigned(row.get(5)?),
            generation: unsigned(row.get(6)?),
            conf: None,
            troot: None,
            oroot: None,
            reach: Reach::Ok,
            moved_epoch: row.get::<_, Option<i64>>(14)?.map(unsigned),
            reach_ms: row.get::<_, Option<i64>>(15)?.map(unsigned),
            paired_ms: unsigned(row.get(16)?),
            sample_counter: unsigned(row.get(17)?),
            scrub_cursor: None,
            directory_dirty: row.get::<_, i64>(19)? != 0,
            regressed: row.get::<_, i64>(20)? != 0,
            notes: GatewayNotesRecord {
                collected_ms: unsigned(row.get(21)?),
                held_count: unsigned(row.get(22)?),
                held_purge_at_ms: row.get(23)?,
                refusal_code: row
                    .get::<_, Option<i64>>(24)?
                    .map(|code| i32::try_from(code).unwrap_or(i32::MAX)),
                damaged: row.get::<_, i64>(25)? != 0,
                sample_checked: unsigned(row.get(26)?),
                sample_of: unsigned(row.get(27)?),
                manifest_unreadable: row.get::<_, i64>(28)? != 0,
            },
            discovery_slot: row
                .get::<_, Option<i64>>(29)?
                .and_then(|v| u8::try_from(v).ok()),
            discovery_dirty: row.get::<_, i64>(30)? != 0,
            discovery_published_ms: row.get(31)?,
            claim_owed: row.get::<_, i64>(32)? != 0,
            checked_ms: row.get(33)?,
            checked_head: None,
            checked_bytes: unsigned(row.get(35)?),
        };
        let raw = GatewayRaw {
            addrs: row.get(1)?,
            reach: row.get(13)?,
            conf: row.get(7)?,
            conf_ms: row.get(8)?,
            troot: row.get(9)?,
            troot_ms: row.get(10)?,
            oroot: row.get(11)?,
            oroot_ms: row.get(12)?,
            scrub_cursor: row.get(18)?,
            checked_head: row.get(34)?,
        };
        Ok((gateway, raw))
    }

    fn finish_gateway((mut gateway, raw): (Gateway, GatewayRaw)) -> Result<Gateway> {
        gateway.addrs = serde_json::from_str(&raw.addrs)
            .map_err(|error| invariant(format!("the addresses: {error}")))?;
        gateway.reach = Reach::parse(&raw.reach)?;
        gateway.conf = pair_of(raw.conf, raw.conf_ms)?;
        gateway.troot = pair_of(raw.troot, raw.troot_ms)?;
        gateway.oroot = pair_of(raw.oroot, raw.oroot_ms)?;
        gateway.scrub_cursor = optional_name(raw.scrub_cursor)?;
        gateway.checked_head = optional_name(raw.checked_head)?;
        Ok(gateway)
    }

    /// One gateway.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn gateway(&self, gateway_id: &str) -> Result<Option<Gateway>> {
        let row = self
            .connection
            .query_row(
                &format!("SELECT {GATEWAY_COLUMNS} FROM gateway WHERE gateway_id = ?1"),
                [gateway_id],
                Self::gateway_from,
            )
            .optional()?;
        row.map(Self::finish_gateway).transpose()
    }

    /// Every gateway, by id.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn gateways(&self) -> Result<Vec<Gateway>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT {GATEWAY_COLUMNS} FROM gateway ORDER BY gateway_id"
        ))?;
        let rows = statement
            .query_map([], Self::gateway_from)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(Self::finish_gateway).collect()
    }

    /// Unpair a gateway, with what it confirmed.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn remove_gateway(&self, gateway_id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM gateway WHERE gateway_id = ?1", [gateway_id])?;
        Ok(())
    }

    /// Forget membership and queue its discovery removal in the same transaction.
    pub fn forget_gateway(&self, gateway_id: &str) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("INSERT OR REPLACE INTO discovery_removal(slot, gateway_id) SELECT discovery_slot, gateway_id FROM gateway WHERE gateway_id=?1 AND discovery_slot IS NOT NULL",[gateway_id])?;
        tx.execute("DELETE FROM gateway WHERE gateway_id=?1", [gateway_id])?;
        tx.execute("UPDATE gateway SET directory_dirty=1", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn discovery_removals(&self) -> Result<Vec<(u8, String)>> {
        Ok(self.connection.prepare("SELECT slot,gateway_id FROM discovery_removal WHERE slot NOT IN (SELECT discovery_slot FROM gateway WHERE discovery_slot IS NOT NULL) ORDER BY slot")?.query_map([],|row| Ok((row.get(0)?,row.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn finish_discovery_removal(&self, slot: u8, gateway: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM discovery_removal WHERE slot=?1 AND gateway_id=?2",
            params![slot, gateway],
        )?;
        Ok(())
    }

    /// Records are held whole at `head`: `conf`.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn confirm_records(&self, gateway_id: &str, head: &Name, now_ms: u64) -> Result<()> {
        self.advance_records(gateway_id, head, now_ms, None, &[])
    }

    pub(crate) fn advance_records(
        &self,
        gateway_id: &str,
        head: &Name,
        now_ms: u64,
        previous: Option<&Name>,
        changed: &[PlaintextHash],
    ) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        let current = self.gateway(gateway_id)?.and_then(|g| g.conf.map(|p| p.0));
        if current != Some(*head) {
            if previous.is_some() && previous == current.as_ref() {
                let mut remove =
                    tx.prepare("DELETE FROM media_receipt WHERE gateway_id=?1 AND hash=?2")?;
                let mut partial =
                    tx.prepare("DELETE FROM partial_receipt WHERE gateway_id=?1 AND hash=?2")?;
                for hash in changed {
                    partial.execute(params![gateway_id, hash.as_bytes().as_slice()])?;
                    remove.execute(params![gateway_id, hash.as_bytes().as_slice()])?;
                }
            } else {
                tx.execute(
                    "DELETE FROM partial_receipt WHERE gateway_id=?1",
                    [gateway_id],
                )?;
                tx.execute(
                    "DELETE FROM media_receipt WHERE gateway_id=?1",
                    [gateway_id],
                )?;
            }
        }
        self.connection.execute(
            "UPDATE gateway SET conf = ?2, conf_ms = ?3, regressed = 0 WHERE gateway_id = ?1",
            params![gateway_id, head.as_bytes().as_slice(), signed(now_ms)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Record whether the head last read at a gateway, which was not `conf`, had gone backwards.
    /// Cleared by [`Self::confirm_records`], not by a pass that finds nothing to compare.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_regressed(&self, gateway_id: &str, regressed: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET regressed = ?2 WHERE gateway_id = ?1",
            params![gateway_id, i64::from(regressed)],
        )?;
        Ok(())
    }

    /// Thumbnails are held whole for the tree at `root`: `troot`.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn confirm_thumbnails(&self, gateway_id: &str, root: &Name, now_ms: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET troot = ?2, troot_ms = ?3 WHERE gateway_id = ?1",
            params![gateway_id, root.as_bytes().as_slice(), signed(now_ms)],
        )?;
        Ok(())
    }

    /// Originals are held whole for the tree at `root`: `oroot`.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn confirm_originals(&self, gateway_id: &str, root: &Name, now_ms: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET oroot = ?2, oroot_ms = ?3 WHERE gateway_id = ?1",
            params![gateway_id, root.as_bytes().as_slice(), signed(now_ms)],
        )?;
        Ok(())
    }

    /// Drop `conf`, `troot` and `oroot` (and so every status claim) for a
    /// gateway: the next pass is a recovery pass.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn withdraw(&self, gateway_id: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM media_receipt WHERE gateway_id = ?1",
            [gateway_id],
        )?;
        self.connection.execute(
            "UPDATE gateway SET conf = NULL, conf_ms = NULL, troot = NULL, troot_ms = NULL,
                    oroot = NULL, oroot_ms = NULL WHERE gateway_id = ?1",
            [gateway_id],
        )?;
        Ok(())
    }

    /// Record how a gateway answered.
    ///
    /// # Errors
    /// SQLite's refusal; `moved_epoch` must be given exactly with `Reach::Moved`.
    pub fn set_reach(
        &self,
        gateway_id: &str,
        reach: Reach,
        moved_epoch: Option<u64>,
        now_ms: u64,
    ) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET reach = ?2, moved_epoch = ?3, reach_ms = ?4 WHERE gateway_id = ?1",
            params![
                gateway_id,
                reach.as_str(),
                moved_epoch.map(signed),
                signed(now_ms)
            ],
        )?;
        Ok(())
    }

    /// The signed generation counter this phone last used there.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_generation(&self, gateway_id: &str, generation: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET generation = ?2 WHERE gateway_id = ?1",
            params![gateway_id, signed(generation)],
        )?;
        Ok(())
    }

    /// Advance the read-back draw counter, which a pass's result records in
    /// the same transaction.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_sample_counter(&self, gateway_id: &str, counter: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET sample_counter = ?2 WHERE gateway_id = ?1",
            params![gateway_id, signed(counter)],
        )?;
        Ok(())
    }

    /// Where the read-back's ordered walk of names stands.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_scrub_cursor(&self, gateway_id: &str, cursor: Option<&Name>) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET scrub_cursor = ?2 WHERE gateway_id = ?1",
            params![gateway_id, cursor.map(|name| name.as_bytes().as_slice())],
        )?;
        Ok(())
    }

    /// Whether the directory the head names is out of date for this gateway.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_directory_dirty(&self, gateway_id: &str, dirty: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET directory_dirty = ?2 WHERE gateway_id = ?1",
            params![gateway_id, i64::from(dirty)],
        )?;
        Ok(())
    }

    /// Record that this gateway's Pkarr discovery slot packet was published and verified.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_discovery_published(&self, gateway_id: &str, now_ms: i64) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute(
            "UPDATE gateway SET discovery_dirty = 0, discovery_published_ms = ?2 WHERE gateway_id = ?1",
            params![gateway_id, now_ms],
        )?;
        tx.execute("DELETE FROM discovery_removal WHERE slot=(SELECT discovery_slot FROM gateway WHERE gateway_id=?1)",[gateway_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Record verified backup-check evidence bound to a checkpoint and byte count.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_checked(
        &self,
        gateway_id: &str,
        head: &Name,
        checked_bytes: u64,
        now_ms: i64,
    ) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET checked_ms = ?2, checked_head = ?3, checked_bytes = ?4 WHERE gateway_id = ?1",
            params![
                gateway_id,
                now_ms,
                head.as_bytes().as_slice(),
                signed(checked_bytes)
            ],
        )?;
        Ok(())
    }

    /// Durably pin a divergent checkpoint root for `gateway_id` so retention preserves it.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn pin_checkpoint(&self, gateway_id: &str, root: &Name, now_ms: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO pinned_checkpoint (gateway_id, root_name, noted_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT (gateway_id, root_name) DO UPDATE SET noted_ms = excluded.noted_ms",
            params![gateway_id, root.as_bytes().as_slice(), now_ms],
        )?;
        Ok(())
    }

    /// All pinned divergent checkpoint roots for `gateway_id`.
    ///
    /// # Errors
    /// SQLite's refusal or malformed name bytes.
    pub fn pinned_checkpoints(&self, gateway_id: &str) -> Result<Vec<Name>> {
        let mut stmt = self.connection.prepare(
            "SELECT root_name FROM pinned_checkpoint WHERE gateway_id = ?1 ORDER BY noted_ms, root_name",
        )?;
        let rows = stmt.query_map([gateway_id], |row| row.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(name_from_bytes(&row?)?);
        }
        Ok(out)
    }

    /// All pinned divergent checkpoints across every gateway.
    ///
    /// # Errors
    /// SQLite's refusal or malformed name bytes.
    pub fn all_pinned_checkpoints(&self) -> Result<Vec<(String, Name, i64)>> {
        let mut stmt = self.connection.prepare(
            "SELECT gateway_id, root_name, noted_ms FROM pinned_checkpoint ORDER BY noted_ms, gateway_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (gw, bytes, noted_ms) = row?;
            out.push((gw, name_from_bytes(&bytes)?, noted_ms));
        }
        Ok(out)
    }

    /// Persistent notes for `gateway_id`; returns defaults when the gateway is not paired.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn gateway_notes(&self, gateway_id: &str) -> Result<GatewayNotesRecord> {
        let row = self
            .connection
            .query_row(
                "SELECT collected_ms, held_count, held_purge_at_ms, refusal_code, damaged_flag,
                        sample_checked, sample_of, manifest_unreadable
                 FROM gateway WHERE gateway_id = ?1",
                [gateway_id],
                |row| {
                    Ok(GatewayNotesRecord {
                        collected_ms: unsigned(row.get(0)?),
                        held_count: unsigned(row.get(1)?),
                        held_purge_at_ms: row.get(2)?,
                        refusal_code: row
                            .get::<_, Option<i64>>(3)?
                            .map(|code| i32::try_from(code).unwrap_or(i32::MAX)),
                        damaged: row.get::<_, i64>(4)? != 0,
                        sample_checked: unsigned(row.get(5)?),
                        sample_of: unsigned(row.get(6)?),
                        manifest_unreadable: row.get::<_, i64>(7)? != 0,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    /// Persist `notes` on `gateway_id`.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_gateway_notes(&self, gateway_id: &str, notes: &GatewayNotesRecord) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET
                collected_ms = ?2,
                held_count = ?3,
                held_purge_at_ms = ?4,
                refusal_code = ?5,
                damaged_flag = ?6,
                sample_checked = ?7,
                sample_of = ?8,
                manifest_unreadable = ?9
             WHERE gateway_id = ?1",
            params![
                gateway_id,
                signed(notes.collected_ms),
                signed(notes.held_count),
                notes.held_purge_at_ms,
                notes.refusal_code.map(i64::from),
                i64::from(notes.damaged),
                signed(notes.sample_checked),
                signed(notes.sample_of),
                i64::from(notes.manifest_unreadable),
            ],
        )?;
        Ok(())
    }

    // ── the node cache ──

    /// Keep a tree node's plaintext. Idempotent.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn put_node(&self, name: &Name, plaintext: &[u8]) -> Result<()> {
        self.connection.execute(
            "INSERT INTO node (name, plaintext) VALUES (?1, ?2) ON CONFLICT (name) DO NOTHING",
            params![name.as_bytes().as_slice(), plaintext],
        )?;
        Ok(())
    }

    /// Keep a batch of tree nodes' plaintexts in one transaction. Idempotent.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn put_nodes<'a>(
        &self,
        nodes: impl IntoIterator<Item = (&'a Name, &'a [u8])>,
    ) -> Result<()> {
        self.connection.execute_batch("BEGIN IMMEDIATE")?;
        let outcome = (|| -> rusqlite::Result<()> {
            let mut statement = self.connection.prepare_cached(
                "INSERT INTO node (name, plaintext) VALUES (?1, ?2) ON CONFLICT (name) DO NOTHING",
            )?;
            for (name, plaintext) in nodes {
                statement.execute(params![name.as_bytes().as_slice(), plaintext])?;
            }
            Ok(())
        })();
        match outcome {
            Ok(()) => {
                self.connection.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(error) => {
                let _ = self.connection.execute_batch("ROLLBACK");
                Err(error.into())
            }
        }
    }

    /// A node's plaintext.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn get_node(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        Ok(self
            .connection
            .query_row(
                "SELECT plaintext FROM node WHERE name = ?1",
                [name.as_bytes().as_slice()],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// How many nodes are cached.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn node_count(&self) -> Result<u64> {
        Ok(unsigned(self.connection.query_row(
            "SELECT count(*) FROM node",
            [],
            |row| row.get(0),
        )?))
    }

    /// Forget every cached node not in `keep`; how many went.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn forget_nodes_except(&self, keep: &BTreeSet<Name>) -> Result<usize> {
        let held: Vec<Vec<u8>> = {
            let mut statement = self.connection.prepare("SELECT name FROM node")?;
            statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut gone = 0;
        for name in held {
            if !keep.contains(&name_from_bytes(&name)?) {
                self.connection
                    .execute("DELETE FROM node WHERE name = ?1", [name.as_slice()])?;
                gone += 1;
            }
        }
        Ok(gone)
    }

    // ── staging rows ──

    /// Record a file that reached its name in staging.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn stage(&self, name: &Name, path: &str, size: u64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO staged (name, path, size) VALUES (?1, ?2, ?3)
             ON CONFLICT (name) DO UPDATE SET path = excluded.path, size = excluded.size",
            params![name.as_bytes().as_slice(), path, signed(size)],
        )?;
        Ok(())
    }

    /// One staged file.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn staged(&self, name: &Name) -> Result<Option<Staged>> {
        self.connection
            .query_row(
                "SELECT path, size FROM staged WHERE name = ?1",
                [name.as_bytes().as_slice()],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?
            .map(|(path, size)| {
                Ok(Staged {
                    name: *name,
                    path,
                    size: unsigned(size),
                })
            })
            .transpose()
    }

    /// Every staged file.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn staged_all(&self) -> Result<Vec<Staged>> {
        let mut statement = self
            .connection
            .prepare("SELECT name, path, size FROM staged ORDER BY name")?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(name, path, size)| {
                Ok(Staged {
                    name: name_from_bytes(&name)?,
                    path,
                    size: unsigned(size),
                })
            })
            .collect()
    }

    /// Forget a staged file's row.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn unstage(&self, name: &Name) -> Result<()> {
        self.connection.execute(
            "DELETE FROM staged WHERE name = ?1",
            [name.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    pub fn unstage_many(&self, names: &[Name]) -> Result<()> {
        if names.is_empty() {
            return Ok(());
        }
        let tx = self.connection.unchecked_transaction()?;
        {
            let mut delete = tx.prepare("DELETE FROM staged WHERE name = ?1")?;
            for name in names {
                delete.execute([name.as_bytes().as_slice()])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn sampled_ms(&self, id: &str) -> Result<u64> {
        Ok(unsigned(self.connection.query_row(
            "SELECT sampled_ms FROM gateway WHERE gateway_id=?1",
            [id],
            |r| r.get(0),
        )?))
    }

    pub fn sampled(&self, id: &str, now: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET sampled_ms=?2 WHERE gateway_id=?1",
            params![id, signed(now)],
        )?;
        Ok(())
    }

    pub fn pruned_ms(&self) -> Result<u64> {
        Ok(unsigned(self.connection.query_row(
            "SELECT pruned_ms FROM device WHERE id=1",
            [],
            |r| r.get(0),
        )?))
    }

    pub fn pruned(&self, now: u64) -> Result<()> {
        self.connection
            .execute("UPDATE device SET pruned_ms=?1 WHERE id=1", [signed(now)])?;
        Ok(())
    }

    pub fn coverage_revision(&self) -> Result<i64> {
        Ok(self.connection.query_row(
            "SELECT coverage_revision FROM device WHERE id=1",
            [],
            |row| row.get(0),
        )?)
    }

    pub(super) fn index_files(&self, entries: &[super::tree::Entry]) -> Result<()> {
        use super::tree::EntryKind;
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("UPDATE device SET listed_generation=-1 WHERE id=1", [])?;
        tx.execute("DELETE FROM pending_content", [])?;
        {
            let mut put = tx.prepare("INSERT INTO pending_content(hash,class,size,media_type,video,prepare) VALUES (?1,?2,?3,?4,?5,?6)")?;
            for entry in entries {
                let class = match entry.kind {
                    EntryKind::Original => Class::Originals,
                    EntryKind::Thumbnail => Class::Thumbnails,
                    EntryKind::ExcludedOriginal => continue,
                };
                put.execute(params![
                    entry.h.as_bytes().as_slice(),
                    class.byte(),
                    signed(entry.size),
                    entry.media_type,
                    entry
                        .media_type
                        .trim()
                        .to_ascii_lowercase()
                        .starts_with("video/"),
                    entry.is_unheld()
                ])?;
            }
        }
        tx.execute(
            "UPDATE device SET coverage_revision=coverage_revision+1 WHERE id=1",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn to_prepare(
        &self,
        photos: bool,
        videos: bool,
        thumbnails: bool,
        limit: usize,
    ) -> Result<Vec<(PlaintextHash, Class, u64)>> {
        let mut query = self.connection.prepare("SELECT p.hash,p.class,p.size FROM pending_content p
            WHERE p.prepare=1 AND ((p.class=2 AND ?1) OR (p.class=3 AND ((p.video=0 AND ?2) OR (p.video=1 AND ?3))))
            AND NOT EXISTS (SELECT 1 FROM local_bytes l WHERE l.hash=p.hash AND l.source='os')
            ORDER BY p.class,p.video,p.hash LIMIT ?4")?;
        let rows = query.query_map(
            params![thumbnails, photos, videos, signed(limit as u64)],
            |row| {
                let hash: [u8; 32] = row.get(0)?;
                Ok((
                    PlaintextHash::from_bytes(hash),
                    if row.get::<_, u8>(1)? == Class::Originals.byte() {
                        Class::Originals
                    } else {
                        Class::Thumbnails
                    },
                    unsigned(row.get(2)?),
                ))
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn prepared(&self, hashes: &[PlaintextHash]) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        {
            let mut update = tx.prepare("UPDATE pending_content SET prepare=0 WHERE hash=?1")?;
            for hash in hashes {
                update.execute([hash.as_bytes().as_slice()])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn library_page(
        &self,
        videos: bool,
        limit: usize,
    ) -> Result<Vec<(String, PlaintextHash, String, u64)>> {
        let cursor = self.library_cursor()?;
        let mut out = Vec::new();
        for (lo, hi) in [(cursor.as_str(), None), ("", Some(cursor.as_str()))] {
            let mut query=self.connection.prepare("SELECT l.ref,p.hash,p.media_type,p.size
                FROM local_bytes l CROSS JOIN pending_content p ON p.hash=l.hash
                WHERE l.source='os' AND l.ref>?1 AND (?2 IS NULL OR l.ref<=?2) AND p.class=3 AND (?3 OR p.video=0)
                AND EXISTS (SELECT 1 FROM gateway g WHERE g.moved_epoch IS NULL AND
                    (g.oroot IS NULL OR g.oroot IS NOT (SELECT newest FROM device WHERE id=1)) AND
                    NOT EXISTS (SELECT 1 FROM media_receipt m WHERE m.gateway_id=g.gateway_id AND g.conf IS NOT NULL AND m.class=p.class AND m.hash=p.hash))
                ORDER BY l.ref,p.hash LIMIT ?4")?;
            let rows = query.query_map(
                params![lo, hi, videos, signed((limit - out.len()) as u64)],
                |row| {
                    let hash: [u8; 32] = row.get(1)?;
                    Ok((
                        row.get(0)?,
                        PlaintextHash::from_bytes(hash),
                        row.get(2)?,
                        unsigned(row.get(3)?),
                    ))
                },
            )?;
            out.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
            if out.len() == limit {
                break;
            }
        }
        Ok(out)
    }

    pub fn media_generation(&self) -> Result<(i64, i64)> {
        Ok(self.connection.query_row(
            "SELECT media_generation, listed_generation FROM device WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub(super) fn changed_content(&self, through: i64) -> Result<Vec<PlaintextHash>> {
        let mut query = self
            .connection
            .prepare("SELECT hash FROM changed_content WHERE generation<=?1")?;
        let rows = query.query_map([through], |row| Ok(PlaintextHash::from_bytes(row.get(0)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn listed_generation(&self, generation: i64) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM changed_content WHERE generation<=?1",
            [generation],
        )?;
        tx.execute(
            "UPDATE device SET listed_generation=?1 WHERE id=1",
            [generation],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn library_cursor(&self) -> Result<String> {
        Ok(self
            .connection
            .query_row("SELECT library_cursor FROM device WHERE id=1", [], |r| {
                r.get(0)
            })?)
    }

    pub fn advance_library(&self, after: &str) -> Result<()> {
        self.connection
            .execute("UPDATE device SET library_cursor=?1 WHERE id=1", [after])?;
        Ok(())
    }

    pub fn attempted_records(&self, gateway: &str) -> Result<Option<Name>> {
        let previous = self
            .connection
            .query_row(
                "SELECT target FROM record_attempt WHERE gateway_id = ?1",
                [gateway],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        previous.map(|bytes| name_from_bytes(&bytes)).transpose()
    }

    pub fn begin_records(&self, gateway: &str, target: &Name) -> Result<Option<Name>> {
        let previous = self.attempted_records(gateway)?;
        self.connection.execute("INSERT INTO record_attempt(gateway_id, target) VALUES (?1, ?2) ON CONFLICT(gateway_id) DO UPDATE SET target = excluded.target", params![gateway, target.as_bytes().as_slice()])?;
        Ok(previous)
    }

    pub(crate) fn partial_media(
        &self,
        gateway: &str,
        root: &Name,
        class: Class,
    ) -> Result<BTreeSet<(PlaintextHash, Name)>> {
        let mut q = self.connection.prepare(
            "SELECT hash,name FROM partial_receipt JOIN gateway USING(gateway_id)
             WHERE gateway_id=?1 AND conf=?2 AND class=?3",
        )?;
        let rows = q.query_map(params![gateway, root.as_bytes(), class.byte()], |row| {
            Ok((
                PlaintextHash::from_bytes(row.get(0)?),
                Name::from_bytes(row.get(1)?),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn confirm_media_page(
        &self,
        gateway: &str,
        root: &Name,
        class: Class,
        partial: &[(PlaintextHash, Name)],
        whole: &BTreeSet<PlaintextHash>,
    ) -> Result<()> {
        if partial.is_empty() && whole.is_empty() {
            return Ok(());
        }
        let tx = self.connection.unchecked_transaction()?;
        if self.gateway(gateway)?.and_then(|g| g.conf.map(|p| p.0)) != Some(*root) {
            return Ok(());
        }
        {
            let mut part =
                tx.prepare("INSERT OR IGNORE INTO partial_receipt VALUES(?1,?2,?3,?4)")?;
            for (hash, name) in partial {
                if !whole.contains(hash) {
                    part.execute(params![
                        gateway,
                        hash.as_bytes(),
                        class.byte(),
                        name.as_bytes()
                    ])?;
                }
            }
            let mut complete = tx.prepare(
                "INSERT OR IGNORE INTO media_receipt(gateway_id,hash,class) VALUES(?1,?2,?3)",
            )?;
            let mut clear = tx.prepare(
                "DELETE FROM partial_receipt WHERE gateway_id=?1 AND hash=?2 AND class=?3",
            )?;
            for hash in whole {
                let args = params![gateway, hash.as_bytes(), class.byte()];
                complete.execute(args)?;
                clear.execute(args)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn confirmed_media(
        &self,
        gateway: &str,
        root: &Name,
        class: Class,
    ) -> Result<BTreeSet<PlaintextHash>> {
        let mut statement = self.connection.prepare(
            "SELECT hash FROM media_receipt JOIN gateway USING(gateway_id) WHERE gateway_id = ?1 AND conf = ?2 AND class = ?3",
        )?;
        let rows = statement.query_map(
            params![gateway, root.as_bytes().as_slice(), i64::from(class.byte())],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        rows.map(|row| {
            let raw: [u8; 32] = row?
                .try_into()
                .map_err(|_| invariant("a media receipt hash has the wrong length"))?;
            Ok(PlaintextHash::from_bytes(raw))
        })
        .collect()
    }

    // ── the device row ──

    /// The device row.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn device(&self) -> Result<Device> {
        struct DeviceRaw {
            newest: Option<Vec<u8>>,
            newest_ms: Option<i64>,
            since_full: i64,
            full_ms: Option<i64>,
            carry: Vec<u8>,
        }
        let raw = self.connection.query_row(
            "SELECT newest, newest_ms, since_full, full_ms, carry FROM device WHERE id = 1",
            [],
            |row| {
                Ok(DeviceRaw {
                    newest: row.get(0)?,
                    newest_ms: row.get(1)?,
                    since_full: row.get(2)?,
                    full_ms: row.get(3)?,
                    carry: row.get(4)?,
                })
            },
        )?;
        Ok(Device {
            newest: pair_of(raw.newest, raw.newest_ms)?,
            since_full: unsigned(raw.since_full),
            full_ms: raw.full_ms.map(unsigned),
            carry: raw
                .carry
                .chunks_exact(4)
                .map(|chunk| u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
                .collect(),
        })
    }

    /// Write the device row. Clears `disk_mark` until the caller records the post-checkpoint
    /// fingerprint via [`Self::set_disk_mark`].
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_device(&self, device: &Device) -> Result<()> {
        let carry: Vec<u8> = device
            .carry
            .iter()
            .flat_map(|page| page.to_be_bytes())
            .collect();
        self.connection.execute(
            "UPDATE device SET newest = ?1, newest_ms = ?2, since_full = ?3, full_ms = ?4, carry = ?5,
                    disk_mark = NULL
              WHERE id = 1",
            params![
                device
                    .newest
                    .as_ref()
                    .map(|(name, _)| name.as_bytes().as_slice()),
                device.newest.map(|(_, ms)| signed(ms)),
                signed(device.since_full),
                device.full_ms.map(signed),
                carry
            ],
        )?;
        Ok(())
    }

    /// The fingerprint of the main vault file after the last checkpoint, or `None` when none has
    /// been recorded yet (or a checkpoint did not complete).
    ///
    /// # Errors
    /// SQLite's refusal, or a stored mark that is not 32 bytes.
    pub fn disk_mark(&self) -> Result<Option<[u8; 32]>> {
        let bytes: Option<Vec<u8>> =
            self.connection
                .query_row("SELECT disk_mark FROM device WHERE id = 1", [], |row| {
                    row.get(0)
                })?;
        bytes
            .map(|raw| {
                <[u8; 32]>::try_from(raw.as_slice())
                    .map_err(|_| invariant("the stored disk_mark is not 32 bytes"))
            })
            .transpose()
    }

    /// Record the fingerprint of the main vault file after a checkpoint.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_disk_mark(&self, mark: Option<&[u8; 32]>) -> Result<()> {
        self.connection.execute(
            "UPDATE device SET disk_mark = ?1 WHERE id = 1",
            params![mark.map(<[u8; 32]>::as_slice)],
        )?;
        Ok(())
    }

    /// Whether the newest snapshot left video originals out of the originals class.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn exclude_videos(&self) -> Result<bool> {
        let flag: i64 = self.connection.query_row(
            "SELECT exclude_videos FROM device WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        Ok(flag != 0)
    }

    /// Record whether the newest snapshot left video originals out of the originals class.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn set_exclude_videos(&self, exclude: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE device SET exclude_videos = ?1 WHERE id = 1",
            params![i64::from(exclude)],
        )?;
        Ok(())
    }

    // ── where bytes are ──

    /// Record where a hash's bytes are on this device. Multiple locators per hash (e.g.
    /// two identical OS photo assets, or an OS asset alongside `ByteStore`) coexist so removing
    /// one leaves the remaining locator(s) available.
    ///
    /// # Errors
    /// A row that breaks those, or SQLite's refusal.
    pub fn put_local(&self, local: &LocalBytes) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        Self::record_local(&tx, local)?;
        tx.commit()?;
        Ok(())
    }

    fn record_local(transaction: &Connection, local: &LocalBytes) -> Result<()> {
        let identified = local.os_ref.as_deref().is_some_and(|text| !text.is_empty());
        if (local.edited && local.source != LocalSource::Os)
            || identified != (local.source == LocalSource::Os)
        {
            return Err(invariant(format!(
                "a `{}` row for {} is not a valid local bytes row",
                local.source.as_str(),
                local.hash
            )));
        }
        let ref_key = local.os_ref.as_deref().unwrap_or("");
        // RECORDED LAST IS RECORDED NEWEST: re-recording the exact locator refreshes its order
        // without erasing sibling locators for the same content hash.
        transaction.execute(
            "DELETE FROM local_bytes WHERE hash = ?1 AND source = ?2 AND ref = ?3",
            params![
                local.hash.as_bytes().as_slice(),
                local.source.as_str(),
                ref_key,
            ],
        )?;
        transaction.execute(
            "INSERT INTO local_bytes (hash, source, ref, edited) VALUES (?1, ?2, ?3, ?4)",
            params![
                local.hash.as_bytes().as_slice(),
                local.source.as_str(),
                ref_key,
                i64::from(local.edited)
            ],
        )?;
        Ok(())
    }

    fn local_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<LocalBytes> {
        let hash: Vec<u8> = row.get(0)?;
        let source: String = row.get(1)?;
        let raw_ref: String = row.get(2)?;
        let bad_blob = |what: &str| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Blob,
                what.to_owned().into(),
            )
        };
        let bad_text = |what: &str| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                what.to_owned().into(),
            )
        };
        let hash_bytes: [u8; 32] = hash
            .as_slice()
            .try_into()
            .map_err(|_| bad_blob("a local hash"))?;
        Ok(LocalBytes {
            hash: PlaintextHash::from_bytes(hash_bytes),
            source: LocalSource::parse(&source).ok_or_else(|| bad_text("a local source"))?,
            os_ref: (!raw_ref.is_empty()).then_some(raw_ref),
            edited: row.get::<_, i64>(3)? != 0,
        })
    }

    /// Where a hash's bytes are, returning the most recently recorded locator. `None` is no record.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn local(&self, hash: &PlaintextHash) -> Result<Option<LocalBytes>> {
        Ok(self
            .connection
            .query_row(
                "SELECT hash, source, ref, edited FROM local_bytes WHERE hash = ?1 ORDER BY seq DESC LIMIT 1",
                [hash.as_bytes().as_slice()],
                Self::local_from,
            )
            .optional()?)
    }

    /// All recorded local byte locators for `hash`, newest first.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn local_all(&self, hash: &PlaintextHash) -> Result<Vec<LocalBytes>> {
        let mut statement = self.connection.prepare(
            "SELECT hash, source, ref, edited FROM local_bytes WHERE hash = ?1 ORDER BY seq DESC",
        )?;
        let rows = statement.query_map([hash.as_bytes().as_slice()], Self::local_from)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every recorded locator, oldest record first.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn locals(&self) -> Result<Vec<LocalBytes>> {
        let mut statement = self
            .connection
            .prepare("SELECT hash, source, ref, edited FROM local_bytes ORDER BY seq")?;
        let rows = statement.query_map([], Self::local_from)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Forget one specific locator for `hash`, leaving any other locators intact.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn forget_local_ref(
        &self,
        hash: &PlaintextHash,
        source: LocalSource,
        os_ref: Option<&str>,
    ) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM local_bytes WHERE hash = ?1 AND source = ?2 AND ref = ?3",
            params![
                hash.as_bytes().as_slice(),
                source.as_str(),
                os_ref.unwrap_or("")
            ],
        )? != 0)
    }

    /// All bytes for `hash` left this device: forget every locator for it.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn forget_local(&self, hash: &PlaintextHash) -> Result<()> {
        self.connection.execute(
            "DELETE FROM local_bytes WHERE hash = ?1",
            [hash.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    // ── sealed chunk refs per blob and class ──

    /// Record the sealed chunks of `hash` under `class` (`Class::Thumbnails` or `Class::Originals`),
    /// in order. Replaces any earlier record for `(hash, class)`.
    ///
    /// # Errors
    /// `Class::Records` (which is not a content blob class), or SQLite's refusal.
    pub fn put_blob_chunks(&self, hash: &PlaintextHash, class: Class, refs: &[Ref]) -> Result<()> {
        self.write_chunks(hash, class, refs, &[], true, None)
    }

    pub fn stage_library(
        &self,
        local: &LocalBytes,
        refs: &[Ref],
        staged: &[(Name, String, u64)],
    ) -> Result<()> {
        self.write_chunks(
            &local.hash,
            Class::Originals,
            refs,
            staged,
            true,
            Some(local),
        )
    }

    pub(super) fn cache_chunks(
        &self,
        hash: &PlaintextHash,
        class: Class,
        refs: &[Ref],
    ) -> Result<()> {
        self.write_chunks(hash, class, refs, &[], false, None)
    }

    fn write_chunks(
        &self,
        hash: &PlaintextHash,
        class: Class,
        refs: &[Ref],
        staged: &[(Name, String, u64)],
        notify: bool,
        local: Option<&LocalBytes>,
    ) -> Result<()> {
        if class == Class::Records {
            return Err(invariant(
                "blob_chunk stores only thumbnails and originals, not records",
            ));
        }
        let hash_bytes = hash.as_bytes().as_slice();
        let class_byte = i64::from(class.byte());
        let transaction = self.connection.unchecked_transaction()?;
        if let Some(local) = local {
            Self::record_local(&transaction, local)?;
        }
        if notify && !refs.is_empty() && self.blob_chunks(hash, class)? == refs {
            for (name, path, size) in staged {
                self.stage(name, path, *size)?;
            }
            transaction.commit()?;
            return Ok(());
        }
        transaction.execute(
            "DELETE FROM blob_chunk WHERE hash = ?1 AND class = ?2",
            params![hash_bytes, class_byte],
        )?;
        for (index, reference) in refs.iter().enumerate() {
            transaction.execute(
                "INSERT INTO blob_chunk (hash, class, idx, name, digest, len, profile)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    hash_bytes,
                    class_byte,
                    signed(index as u64),
                    reference.name.as_bytes().as_slice(),
                    reference.digest.as_bytes().as_slice(),
                    i64::from(reference.len),
                    i64::from(reference.profile.byte()),
                ],
            )?;
        }
        for (name, path, size) in staged {
            self.stage(name, path, *size)?;
        }
        if notify {
            transaction.execute(
                "UPDATE device SET media_generation=media_generation+1 WHERE id=1",
                [],
            )?;
            transaction.execute("INSERT OR REPLACE INTO changed_content(hash,generation) SELECT ?1,media_generation FROM device WHERE id=1",[hash_bytes])?;
            transaction.execute(
                "UPDATE pending_content SET prepare=0 WHERE hash=?1 AND class=?2",
                params![hash_bytes, class_byte],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// The recorded chunks of `hash` under `class`, in order; empty when none were recorded or
    /// when `class` is `Class::Records`.
    ///
    /// # Errors
    /// SQLite's refusal, or a row that will not read back.
    pub fn blob_chunks(&self, hash: &PlaintextHash, class: Class) -> Result<Vec<Ref>> {
        if class == Class::Records {
            return Ok(Vec::new());
        }
        #[cfg(feature = "backup-measurements")]
        super::files::measurements::CHUNK_QUERIES
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut statement = self.connection.prepare(
            "SELECT name, digest, len, profile FROM blob_chunk WHERE hash = ?1 AND class = ?2 ORDER BY idx",
        )?;
        let rows = statement.query_map(
            params![hash.as_bytes().as_slice(), i64::from(class.byte())],
            |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            let (name, digest, len, profile_raw) = row?;
            let bad = || invariant("a blob_chunk row does not read back");
            let profile = u8::try_from(profile_raw)
                .ok()
                .and_then(EncodingProfile::from_byte)
                .ok_or_else(bad)?;
            out.push(Ref {
                name: name_from_bytes(&name).map_err(|_| bad())?,
                digest: digest_from_bytes(&digest).map_err(|_| bad())?,
                len: u32::try_from(len).map_err(|_| bad())?,
                class,
                profile,
            });
        }
        Ok(out)
    }

    /// Remove every recorded chunk ref for `hash` across all classes.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn remove_blob_chunks(&self, hash: &PlaintextHash) -> Result<()> {
        self.connection.execute(
            "DELETE FROM blob_chunk WHERE hash = ?1",
            [hash.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    // ── folded WAL dirty ranges ──

    /// Every 64 KiB range index folded from an oversized WAL and awaiting the next snapshot.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn dirty_ranges(&self) -> Result<BTreeSet<u64>> {
        let mut statement = self
            .connection
            .prepare("SELECT range_index FROM dirty_range ORDER BY range_index")?;
        let rows = statement
            .query_map([], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().map(unsigned).collect())
    }

    /// Every 64 KiB range index folded from an oversized WAL, paired with its `noted_ms` stamp.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn dirty_ranges_with_stamp(&self) -> Result<Vec<(u64, u64)>> {
        let mut statement = self
            .connection
            .prepare("SELECT range_index, noted_ms FROM dirty_range ORDER BY range_index")?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .map(|(range, noted_ms)| (unsigned(range), unsigned(noted_ms)))
            .collect())
    }

    /// Persist `ranges` folded from the WAL at `now_ms` so the next snapshot still reads them.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn add_dirty_ranges(
        &self,
        ranges: impl IntoIterator<Item = u64>,
        now_ms: u64,
    ) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        for range in ranges {
            transaction.execute(
                "INSERT INTO dirty_range (range_index, noted_ms) VALUES (?1, ?2)
                 ON CONFLICT (range_index) DO UPDATE SET noted_ms = MAX(dirty_range.noted_ms + 1, excluded.noted_ms)",
                params![signed(range), signed(now_ms)],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Clear folded dirty ranges once a snapshot has recorded them.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn clear_dirty_ranges(&self) -> Result<()> {
        self.connection.execute("DELETE FROM dirty_range", [])?;
        Ok(())
    }

    /// Clear only the folded dirty ranges whose `(range_index, noted_ms)` stamp matches what a
    /// snapshot read, preserving rows added or updated concurrently afterwards.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn clear_dirty_ranges_matching(&self, consumed: &[(u64, u64)]) -> Result<()> {
        if consumed.is_empty() {
            return Ok(());
        }
        let transaction = self.connection.unchecked_transaction()?;
        for &(range_index, noted_ms) in consumed {
            transaction.execute(
                "DELETE FROM dirty_range WHERE range_index = ?1 AND noted_ms = ?2",
                params![signed(range_index), signed(noted_ms)],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    // ── undo ──

    /// Names an Undo lifted the hold on, kept from deletion until `until_ms`.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn undone_add(&self, gateway_id: &str, names: &[Name], until_ms: u64) -> Result<()> {
        for name in names {
            self.connection.execute(
                "INSERT INTO undone (gateway_id, name, until_ms) VALUES (?1, ?2, ?3)
                 ON CONFLICT (gateway_id, name) DO UPDATE SET until_ms = excluded.until_ms",
                params![gateway_id, name.as_bytes().as_slice(), signed(until_ms)],
            )?;
        }
        Ok(())
    }

    /// The names still kept from deletion at `now_ms`; the lapsed rows go.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn undone_names(&self, gateway_id: &str, now_ms: u64) -> Result<BTreeSet<Name>> {
        self.connection.execute(
            "DELETE FROM undone WHERE gateway_id = ?1 AND until_ms <= ?2",
            params![gateway_id, signed(now_ms)],
        )?;
        let mut statement = self
            .connection
            .prepare("SELECT name FROM undone WHERE gateway_id = ?1")?;
        let names = statement
            .query_map([gateway_id], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        names.iter().map(|name| name_from_bytes(name)).collect()
    }
}

impl NodeSource for DeviceState {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        self.get_node(name)
    }
}
