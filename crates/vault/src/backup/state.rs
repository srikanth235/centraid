mod capture;
pub(crate) mod walk;
pub use capture::*;
pub(crate) mod send;
mod sync;
pub use sync::*;
pub(crate) use sync::{capture_commit_delta, install_commit_capture};

use std::collections::BTreeSet;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use centraid_media::sealed::{Name, PlaintextHash};

pub const MAX_DISCOVERY_SLOTS: u8 = 1;
use rusqlite::{Connection, OptionalExtension as _, params};

use super::tree::NodeSource;
use super::{Result, invariant};
use crate::migrations::{Migration, run_rungs};

pub const STATE_APPLICATION_ID: i64 = 0x4342_5333;

pub(crate) const STATE_FOUNDING_SQL: &str = include_str!("state_ladder/001_founding.sql");

pub(crate) const STATE_LADDER: &[Migration] = &[Migration {
    version: 1,
    name: "state baseline",
    sql: STATE_FOUNDING_SQL,
    step: None,
}];

fn state_head_version(ladder: &[Migration]) -> i64 {
    ladder.last().map_or(0, |rung| rung.version)
}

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
    /// When a check last opened the backup or failed to; 0 before one has.
    pub verdict_ms: u64,
    /// The last check that got that far found the newest backup damaged.
    pub verdict_damaged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gateway {
    pub gateway_id: String,
    pub addrs: Vec<String>,
    pub relay_url: Option<String>,
    pub relay_custom: bool,
    pub label: String,
    pub epoch: u64,
    pub generation: u64,
    pub acked_writes: u64,
    pub conf: Option<(Name, u64)>,
    pub reach: Reach,
    pub moved_epoch: Option<u64>,
    pub reach_ms: Option<u64>,
    pub paired_ms: u64,
    pub sample_counter: u64,
    pub scrub_cursor: Option<Name>,
    pub regressed: bool,
    pub notes: GatewayNotesRecord,
    pub discovery_slot: Option<u8>,
    pub discovery_dirty: bool,
    pub discovery_published_ms: Option<i64>,
    pub claim_owed: bool,
    /// A restore on this phone asked for the writer's place here, and nobody has asked the gateway
    /// since whether it got it. Until then nothing may be written to this copy.
    pub claim_sent: bool,
    /// The hash of the token this copy writes with. The shell can hold two: one is saved before a
    /// claim, and a phone stopped there never learnt which of them stands.
    pub writer_token: Option<[u8; 32]>,
    pub checked_ms: Option<i64>,
    pub checked_head: Option<Name>,
    pub checked_bytes: u64,
    pub readback_ms: u64,
}

impl Gateway {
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
            acked_writes: 0,
            conf: None,
            reach: Reach::Ok,
            moved_epoch: None,
            reach_ms: None,
            paired_ms: now_ms,
            sample_counter: 0,
            scrub_cursor: None,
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
                verdict_ms: 0,
                verdict_damaged: false,
            },
            discovery_slot: None,
            discovery_dirty: true,
            discovery_published_ms: None,
            claim_owed: false,
            claim_sent: false,
            writer_token: None,
            checked_ms: None,
            checked_head: None,
            checked_bytes: 0,
            readback_ms: 0,
        }
    }

    /// The epoch another phone took this vault over at. While this phone's own claim is unsettled,
    /// a takeover the gateway spoke of may be that claim, so it names nobody.
    #[must_use]
    pub const fn superseded(&self) -> Option<u64> {
        if self.claim_sent {
            None
        } else {
            self.moved_epoch
        }
    }

    /// Whether this phone knows itself to be the vault's writer here.
    #[must_use]
    pub const fn is_writer(&self) -> bool {
        !self.claim_sent && self.moved_epoch.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalSource {
    Os,
    Store,
}

impl LocalSource {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalBytes {
    pub hash: PlaintextHash,
    pub source: LocalSource,
    pub os_ref: Option<String>,
    pub edited: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    pub newest: Option<(Name, u64)>,
}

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
    scrub_cursor: Option<Vec<u8>>,
    checked_head: Option<Vec<u8>>,
}

const GATEWAY_COLUMNS: &str = "gateway_id, addrs, relay_url, relay_custom, label, epoch, generation, conf, conf_ms, \
     reach, moved_epoch, reach_ms, paired_ms, sample_counter, \
     scrub_cursor, regressed, collected_ms, held_count, held_purge_at_ms, \
     refusal_code, damaged_flag, sample_checked, sample_of, manifest_unreadable, \
     discovery_slot, discovery_dirty, discovery_published_ms, claim_owed, claim_sent, writer_token, \
     checked_ms, checked_head, checked_bytes, acked_writes, readback_ms, verdict_ms, \
     verdict_damaged";

pub(crate) fn has_state_header(connection: &Connection) -> Result<bool> {
    let head = state_head_version(STATE_LADDER);
    let header: (i64, i64) = connection.query_row(
        "SELECT application_id, user_version FROM pragma_application_id, pragma_user_version",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    match header {
        (STATE_APPLICATION_ID, version) if version == head => Ok(true),
        (0, 0) => Ok(false),
        _ => Err(invariant("unsupported backup device state format")),
    }
}

#[cfg(feature = "backup-test-support")]
thread_local! {
    static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static COMMITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "backup-test-support")]
#[must_use]
pub fn commits_on_this_thread() -> usize {
    COMMITS.with(std::cell::Cell::get)
}

#[cfg(feature = "backup-test-support")]
#[must_use]
pub fn opens_on_this_thread() -> usize {
    OPENS.with(std::cell::Cell::get)
}

const IDLE_LEDGERS: usize = 2;

const ASIDE: &str = "damaged";

/// The file itself first: SQLite drops a log it finds beside no database.
fn sidecars(path: &Path) -> [PathBuf; 4] {
    ["", "-wal", "-shm", "-journal"].map(|suffix| {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        PathBuf::from(file)
    })
}

#[derive(Clone, Debug)]
pub struct LedgerPool(Arc<Mutex<Idle>>);

#[derive(Debug)]
struct Idle {
    path: PathBuf,
    held: Vec<(Option<(u64, u64)>, DeviceState)>,
    generation: u64,
    retired: usize,
}

pub struct Ledger {
    state: Option<DeviceState>,
    file: Option<(u64, u64)>,
    generation: u64,
    pool: LedgerPool,
}

pub struct LedgersRetired(LedgerPool);

#[cfg(unix)]
fn file_of(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_of(_path: &Path) -> Option<(u64, u64)> {
    None
}

impl LedgerPool {
    #[must_use]
    pub fn beside(vault_path: &Path) -> Self {
        Self(Arc::new(Mutex::new(Idle {
            path: DeviceState::path_for(vault_path),
            held: Vec::new(),
            generation: 0,
            retired: 0,
        })))
    }

    fn idle(&self) -> MutexGuard<'_, Idle> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn take(&self) -> Result<Ledger> {
        let (path, generation, held) = {
            let mut idle = self.idle();
            let file = file_of(&idle.path);
            idle.held
                .retain(|(held, _)| file.is_some() && *held == file);
            (idle.path.clone(), idle.generation, idle.held.pop())
        };
        let (file, state) = match held {
            Some(held) => held,
            None => {
                let state = DeviceState::open(&path)?;
                (file_of(&path), state)
            }
        };
        Ok(Ledger {
            state: Some(state),
            file,
            generation,
            pool: self.clone(),
        })
    }

    #[must_use]
    pub fn retire(&self) -> LedgersRetired {
        let closing = {
            let mut idle = self.idle();
            idle.generation += 1;
            idle.retired += 1;
            std::mem::take(&mut idle.held)
        };
        drop(closing);
        LedgersRetired(self.clone())
    }
}

impl Drop for LedgersRetired {
    fn drop(&mut self) {
        let mut idle = self.0.idle();
        idle.retired -= 1;
    }
}

impl Deref for Ledger {
    type Target = DeviceState;

    fn deref(&self) -> &DeviceState {
        self.state
            .as_ref()
            .expect("a ledger is held until it drops")
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        let Some(state) = self.state.take() else {
            return;
        };
        if !state.connection.is_autocommit() {
            return;
        }
        let mut idle = self.pool.idle();
        if idle.retired == 0 && idle.generation == self.generation && idle.held.len() < IDLE_LEDGERS
        {
            idle.held.push((self.file, state));
        }
    }
}

impl DeviceState {
    pub fn grouped<T, E>(
        &self,
        failed: fn(super::PlaneError) -> E,
        run: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        if !self.connection.is_autocommit() {
            return run();
        }
        let sql = |sql: &str| {
            self.connection
                .execute_batch(sql)
                .map_err(|error| failed(error.into()))
        };
        sql("BEGIN IMMEDIATE")?;
        let value = run().and_then(|value| sql("COMMIT").map(|()| value));
        if value.is_err() {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
        value
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        #[cfg(feature = "backup-test-support")]
        OPENS.with(|opens| opens.set(opens.get() + 1));
        let state = Self::open_with_ladder(path, STATE_LADDER)?;
        #[cfg(feature = "backup-test-support")]
        let state = {
            let mut state = state;
            state.connection.commit_hook(Some(|| {
                COMMITS.with(|commits| commits.set(commits.get() + 1));
                false
            }))?;
            state
        };
        Ok(state)
    }

    pub(crate) fn open_with_ladder(path: impl AsRef<Path>, ladder: &[Migration]) -> Result<Self> {
        let head = state_head_version(ladder);
        let key = crate::file::protection::key_for(path.as_ref())?;
        let connection = Connection::open(path.as_ref())?;
        crate::file::apply_db_key_sqlite(&connection, key.as_ref().map(|k| &k.0))?;
        let (app_id, version): (i64, i64) = connection.query_row(
            "SELECT application_id, user_version FROM pragma_application_id, pragma_user_version",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        match (app_id, version) {
            (0, 0) => {
                let populated: bool = connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema)",
                    [],
                    |row| row.get(0),
                )?;
                if populated {
                    return Err(invariant("this file is not a backup device state"));
                }
                connection.pragma_update(None, "application_id", STATE_APPLICATION_ID)?;
                run_rungs(&connection, ladder, 0).map_err(|error| invariant(error.to_string()))?;
            }
            (STATE_APPLICATION_ID, v) if v == head => {}
            (STATE_APPLICATION_ID, v) if v > 0 && v < head => {
                connection.pragma_update(None, "foreign_keys", "OFF")?;
                let climbed =
                    run_rungs(&connection, ladder, v).map_err(|error| invariant(error.to_string()));
                let fk_on = connection.pragma_update(None, "foreign_keys", "ON");
                climbed?;
                fk_on?;
            }
            (STATE_APPLICATION_ID, v) if v > head => {
                return Err(invariant(format!(
                    "backup device state version {v} is newer than this build ({head})"
                )));
            }
            _ => return Err(invariant("unsupported backup device state format")),
        }
        connection.pragma_update(None, "journal_mode", "wal")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.pragma_update(None, "cache_size", -256)?;
        connection.pragma_update(None, "temp_store", "FILE")?;
        connection.pragma_update(Some("temp"), "cache_size", -256)?;
        Ok(Self {
            connection,
            path: path.as_ref().to_owned(),
        })
    }

    #[must_use]
    pub fn path_for(vault_path: &Path) -> PathBuf {
        vault_path.with_extension("state.db")
    }

    pub fn open_beside(vault_path: &Path) -> Result<Self> {
        Self::open(Self::path_for(vault_path))
    }

    /// Whether the record at `path` is broken for good. A file that is busy, locked by the phone
    /// or on a full disk is not.
    #[must_use]
    pub fn is_damaged(path: &Path) -> bool {
        if !path.exists() {
            return false;
        }
        let checked = Self::open(path)
            .and_then(|state| Ok(crate::file::quick_check(&state.connection)?))
            .err();
        matches!(
            checked,
            Some(super::PlaneError::Vault(
                crate::error::VaultError::Damaged { .. }
            ))
        )
    }

    /// Give the record at `path` a name of its own, so a new one can start. Nothing is deleted
    /// and no earlier one is overwritten.
    ///
    /// # Errors
    /// The filesystem's refusal.
    pub fn set_aside(path: &Path) -> Result<()> {
        let taken = |aside: &Path| {
            sidecars(aside)
                .iter()
                .any(|file| file.symlink_metadata().is_ok())
        };
        let mut aside = path.with_added_extension(ASIDE);
        let mut next = 2_u32;
        while taken(&aside) {
            aside = path.with_added_extension(format!("{ASIDE}{next}"));
            next += 1;
        }
        for (from, to) in sidecars(path).iter().zip(sidecars(&aside)) {
            match std::fs::rename(from, to) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Delete what [`Self::set_aside`] kept beside `path`.
    ///
    /// # Errors
    /// The filesystem's refusal.
    pub fn drop_asides(path: &Path) -> Result<()> {
        let Some((dir, name)) = path.parent().zip(path.file_name()) else {
            return Ok(());
        };
        let kept = format!("{}.{ASIDE}", name.to_string_lossy());
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(&kept) {
                std::fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn connection(&self) -> &Connection {
        &self.connection
    }

    pub fn add_gateway(&self, gateway: &Gateway) -> Result<()> {
        self.transaction(|state| state.add_gateway_inner(gateway))
    }

    fn add_gateway_inner(&self, gateway: &Gateway) -> Result<()> {
        let previous_epoch = self.gateway(&gateway.gateway_id)?.map(|g| g.epoch);
        let addrs = serde_json::to_string(&gateway.addrs)
            .map_err(|error| invariant(format!("the addresses: {error}")))?;
        let slot = match gateway.discovery_slot {
            Some(s) => Some(i64::from(s)),
            None => {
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
            "INSERT INTO gateway (gateway_id, addrs, relay_url, relay_custom, label, epoch, paired_ms, discovery_slot, discovery_dirty, claim_owed, reach_ms, claim_sent, writer_token)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?10, ?11, ?12)
             ON CONFLICT (gateway_id) DO UPDATE SET
               addrs = excluded.addrs,
               relay_url = excluded.relay_url,
               relay_custom = excluded.relay_custom,
               label = excluded.label,
               discovery_slot = COALESCE(excluded.discovery_slot, gateway.discovery_slot),
               discovery_dirty = 1,
               claim_owed = excluded.claim_owed,
               claim_sent = excluded.claim_sent,
               writer_token = excluded.writer_token,
               reach_ms = COALESCE(excluded.reach_ms, gateway.reach_ms),
               acked_writes = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.acked_writes ELSE 0 END,
               readback_ms = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.readback_ms ELSE 0 END,
               conf = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.conf END,
               conf_ms = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.conf_ms END,
               generation = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.generation ELSE 0 END,
               regressed = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.regressed ELSE 0 END,
               verdict_ms = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.verdict_ms ELSE 0 END,
               verdict_damaged = CASE WHEN gateway.epoch = excluded.epoch THEN gateway.verdict_damaged ELSE 0 END,
               epoch = excluded.epoch",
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
                gateway.reach_ms.map(signed),
                i64::from(gateway.claim_sent),
                gateway.writer_token,
            ],
        )?;
        if previous_epoch != Some(gateway.epoch) {
            self.unconfirm_blobs()?;
        }
        Ok(())
    }

    fn unconfirm_blobs(&self) -> Result<()> {
        self.connection.execute(
            "UPDATE blob_state SET gateway_confirmed=0,
             restore_pending=CASE WHEN wait_reason=5 AND must_backup=0 THEN 1 ELSE restore_pending END,
             attempts=attempts*must_backup,
             wait_reason=CASE WHEN wait_reason=5 THEN 0 ELSE wait_reason END",
            [],
        )?;
        Ok(())
    }

    fn gateway_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Gateway, GatewayRaw)> {
        let gateway = Gateway {
            gateway_id: row.get("gateway_id")?,
            addrs: Vec::new(),
            relay_url: row.get("relay_url")?,
            relay_custom: row.get("relay_custom")?,
            label: row.get("label")?,
            epoch: unsigned(row.get("epoch")?),
            generation: unsigned(row.get("generation")?),
            acked_writes: unsigned(row.get("acked_writes")?),
            conf: None,
            reach: Reach::Ok,
            moved_epoch: row.get::<_, Option<i64>>("moved_epoch")?.map(unsigned),
            reach_ms: row.get::<_, Option<i64>>("reach_ms")?.map(unsigned),
            paired_ms: unsigned(row.get("paired_ms")?),
            sample_counter: unsigned(row.get("sample_counter")?),
            scrub_cursor: None,
            regressed: row.get("regressed")?,
            notes: GatewayNotesRecord {
                collected_ms: unsigned(row.get("collected_ms")?),
                held_count: unsigned(row.get("held_count")?),
                held_purge_at_ms: row.get("held_purge_at_ms")?,
                refusal_code: row.get("refusal_code")?,
                damaged: row.get("damaged_flag")?,
                sample_checked: unsigned(row.get("sample_checked")?),
                sample_of: unsigned(row.get("sample_of")?),
                manifest_unreadable: row.get("manifest_unreadable")?,
                verdict_ms: unsigned(row.get("verdict_ms")?),
                verdict_damaged: row.get("verdict_damaged")?,
            },
            discovery_slot: row.get("discovery_slot")?,
            discovery_dirty: row.get("discovery_dirty")?,
            discovery_published_ms: row.get("discovery_published_ms")?,
            claim_owed: row.get("claim_owed")?,
            claim_sent: row.get("claim_sent")?,
            writer_token: row.get("writer_token")?,
            checked_ms: row.get("checked_ms")?,
            checked_head: None,
            checked_bytes: unsigned(row.get("checked_bytes")?),
            readback_ms: unsigned(row.get("readback_ms")?),
        };
        let raw = GatewayRaw {
            addrs: row.get("addrs")?,
            reach: row.get("reach")?,
            conf: row.get("conf")?,
            conf_ms: row.get("conf_ms")?,
            scrub_cursor: row.get("scrub_cursor")?,
            checked_head: row.get("checked_head")?,
        };
        Ok((gateway, raw))
    }

    fn finish_gateway((mut gateway, raw): (Gateway, GatewayRaw)) -> Result<Gateway> {
        gateway.addrs = serde_json::from_str(&raw.addrs)
            .map_err(|error| invariant(format!("the addresses: {error}")))?;
        gateway.reach = Reach::parse(&raw.reach)?;
        gateway.conf = pair_of(raw.conf, raw.conf_ms)?;
        gateway.scrub_cursor = optional_name(raw.scrub_cursor)?;
        gateway.checked_head = optional_name(raw.checked_head)?;
        Ok(gateway)
    }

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

    pub fn paired_gateway(&self) -> Result<Option<Gateway>> {
        self.connection
            .query_row(
                &format!("SELECT {GATEWAY_COLUMNS} FROM gateway"),
                [],
                Self::gateway_from,
            )
            .optional()?
            .map(Self::finish_gateway)
            .transpose()
    }

    pub fn remove_gateway(&self, gateway_id: &str) -> Result<()> {
        self.transaction(|state| {
            state
                .connection
                .execute("DELETE FROM gateway WHERE gateway_id=?1", [gateway_id])?;
            state.unconfirm_blobs()
        })
    }

    pub fn forget_gateway(&self, gateway_id: &str) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("INSERT INTO discovery_removal(slot,gateway_id) SELECT discovery_slot,gateway_id FROM gateway WHERE gateway_id=?1 AND discovery_slot IS NOT NULL ON CONFLICT(slot) DO UPDATE SET gateway_id=excluded.gateway_id",[gateway_id])?;
        tx.execute(
            "INSERT INTO forgotten_gateway(slot,label,last_ack_ms) SELECT 0,label,conf_ms FROM gateway WHERE gateway_id=?1
             ON CONFLICT(slot) DO UPDATE SET label=excluded.label,last_ack_ms=excluded.last_ack_ms",
            [gateway_id],
        )?;
        tx.execute("DELETE FROM gateway WHERE gateway_id=?1", [gateway_id])?;
        tx.commit()?;
        Ok(())
    }

    /// The gateway last forgotten: its name and when it last acknowledged a backup.
    pub fn forgotten_gateway(&self) -> Result<Option<(String, Option<i64>)>> {
        Ok(self
            .connection
            .query_row(
                "SELECT label,last_ack_ms FROM forgotten_gateway",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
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

    pub fn set_regressed(&self, gateway_id: &str, regressed: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET regressed = ?2 WHERE gateway_id = ?1",
            params![gateway_id, i64::from(regressed)],
        )?;
        Ok(())
    }

    pub fn withdraw(&self, gateway_id: &str) -> Result<()> {
        self.transaction(|state| {
            state.connection.execute(
                "UPDATE gateway SET conf=NULL,conf_ms=NULL,acked_writes=0,checked_ms=NULL,checked_head=NULL,checked_bytes=0 WHERE gateway_id=?1",
                [gateway_id],
            )?;
            state.unconfirm_blobs()
        })
    }

    pub fn set_reach(
        &self,
        gateway_id: &str,
        reach: Reach,
        moved_epoch: Option<u64>,
        now_ms: u64,
    ) -> Result<()> {
        self.connection.execute(
            // A GATEWAY THAT DID NOT ANSWER WAS NOT REACHED: `reach_ms` stays the last time one did, which
            // the phone shows as "Reached 5 days ago" and the stale notice counts from (#1273).
            "UPDATE gateway SET reach = ?2, moved_epoch = ?3,
                    reach_ms = CASE WHEN ?2 = 'unreachable' THEN reach_ms ELSE ?4 END
              WHERE gateway_id = ?1",
            params![
                gateway_id,
                reach.as_str(),
                moved_epoch.map(signed),
                signed(now_ms)
            ],
        )?;
        Ok(())
    }

    pub fn set_claim_sent(&self, gateway_id: &str, sent: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET claim_sent = ?2 WHERE gateway_id = ?1",
            params![gateway_id, i64::from(sent)],
        )?;
        Ok(())
    }

    pub fn set_generation(&self, gateway_id: &str, generation: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET generation = ?2 WHERE gateway_id = ?1",
            params![gateway_id, signed(generation)],
        )?;
        Ok(())
    }

    pub fn set_sample_counter(&self, gateway_id: &str, counter: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET sample_counter = ?2 WHERE gateway_id = ?1",
            params![gateway_id, signed(counter)],
        )?;
        Ok(())
    }

    pub fn set_scrub_cursor(&self, gateway_id: &str, cursor: Option<&Name>) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET scrub_cursor = ?2 WHERE gateway_id = ?1",
            params![gateway_id, cursor.map(|name| name.as_bytes().as_slice())],
        )?;
        Ok(())
    }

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

    pub fn check_read_snapshot(&self) -> Result<rusqlite::Transaction<'_>> {
        Ok(self.connection.unchecked_transaction()?)
    }

    pub fn clear_check(&self, gateway_id: &str) -> Result<()> {
        self.transaction(|state| {
            let changed = state.connection.execute(
                "UPDATE gateway SET checked_ms=NULL, checked_head=NULL, checked_bytes=0 WHERE gateway_id=?1",
                [gateway_id],
            )?;
            if changed != 0 {
                state.connection.execute("DELETE FROM checked_blob", [])?;
            }
            Ok(())
        })
    }

    pub fn record_checked_blobs(&self, hashes: &[PlaintextHash]) -> Result<()> {
        self.transaction(|state| {
            let mut insert = state
                .connection
                .prepare("INSERT OR IGNORE INTO checked_blob(hash) VALUES(?1)")?;
            for hash in hashes {
                insert.execute([hash.as_bytes().as_slice()])?;
            }
            Ok(())
        })
    }

    pub fn blob_was_checked(&self, hash: &PlaintextHash) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM checked_blob WHERE hash=?1)",
            [hash.as_bytes().as_slice()],
            |row| row.get(0),
        )?)
    }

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

    pub fn pin_checkpoint(&self, gateway_id: &str, root: &Name, now_ms: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO pinned_checkpoint (gateway_id, root_name, noted_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT (gateway_id, root_name) DO UPDATE SET noted_ms = excluded.noted_ms",
            params![gateway_id, root.as_bytes().as_slice(), now_ms],
        )?;
        Ok(())
    }

    /// Let go of the checkpoint a pairing found at the gateway ([`Gateway::paired_ms`]).
    pub fn unpin_paired(&self, gateway_id: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM pinned_checkpoint WHERE gateway_id = ?1
             AND noted_ms = (SELECT paired_ms FROM gateway WHERE gateway_id = ?1)",
            [gateway_id],
        )?;
        Ok(())
    }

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

    pub fn update_gateway_notes(
        &self,
        gateway_id: &str,
        change: impl FnOnce(&mut GatewayNotesRecord),
    ) -> Result<()> {
        self.transaction(|state| {
            let mut notes = state
                .gateway(gateway_id)?
                .ok_or_else(|| invariant("cannot update notes for an unpaired gateway"))?
                .notes;
            change(&mut notes);
            state.set_gateway_notes(gateway_id, &notes)
        })
    }

    fn set_gateway_notes(&self, gateway_id: &str, notes: &GatewayNotesRecord) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET
                collected_ms = ?2,
                held_count = ?3,
                held_purge_at_ms = ?4,
                refusal_code = ?5,
                damaged_flag = ?6,
                sample_checked = ?7,
                sample_of = ?8,
                manifest_unreadable = ?9,
                verdict_ms = ?10,
                verdict_damaged = ?11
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
                signed(notes.verdict_ms),
                i64::from(notes.verdict_damaged),
            ],
        )?;
        Ok(())
    }

    pub fn put_node(&self, name: &Name, plaintext: &[u8]) -> Result<()> {
        self.connection.execute(
            "INSERT INTO node (name, plaintext) VALUES (?1, ?2) ON CONFLICT (name) DO NOTHING",
            params![name.as_bytes().as_slice(), plaintext],
        )?;
        Ok(())
    }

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

    pub fn get_node(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        let row:Option<Option<Vec<u8>>>=self.connection.query_row(
            "SELECT CASE WHEN length(plaintext)<=131072 THEN plaintext ELSE NULL END FROM node WHERE name=?1",
            [name.as_bytes().as_slice()],|row|row.get(0),
        ).optional()?;
        match row {
            None => Ok(None),
            Some(Some(plaintext)) => Ok(Some(plaintext)),
            Some(None) => Err(invariant("a cached tree node exceeds its plaintext bound")),
        }
    }

    pub fn node_count(&self) -> Result<u64> {
        Ok(unsigned(self.connection.query_row(
            "SELECT count(*) FROM node",
            [],
            |row| row.get(0),
        )?))
    }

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

    pub fn device(&self) -> Result<Device> {
        let (root, at): (Option<Vec<u8>>, i64) = self.connection.query_row(
            "SELECT newest_root,newest_taken_at_ms FROM sync_meta WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Device {
            newest: root
                .as_deref()
                .map(name_from_bytes)
                .transpose()?
                .map(|root| (root, unsigned(at))),
        })
    }

    pub fn set_device(&self, device: &Device) -> Result<()> {
        self.connection.execute(
            "UPDATE sync_meta SET newest_root=?1,newest_taken_at_ms=?2 WHERE id=1",
            params![
                device.newest.as_ref().map(|v| v.0.as_bytes().as_slice()),
                signed(device.newest.map(|v| v.1).unwrap_or(0))
            ],
        )?;
        Ok(())
    }

    pub fn disk_mark(&self) -> Result<Option<[u8; 32]>> {
        let bytes: Option<Vec<u8>> = self.connection.query_row(
            "SELECT saved_disk_mark FROM sync_meta WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        bytes
            .map(|raw| {
                <[u8; 32]>::try_from(raw.as_slice())
                    .map_err(|_| invariant("the stored disk_mark is not 32 bytes"))
            })
            .transpose()
    }

    pub fn set_disk_mark(&self, mark: Option<&[u8; 32]>) -> Result<()> {
        self.connection.execute(
            "UPDATE sync_meta SET saved_disk_mark = ?1 WHERE id = 1",
            params![mark.map(<[u8; 32]>::as_slice)],
        )?;
        Ok(())
    }

    pub fn exclude_videos(&self) -> Result<bool> {
        let flag: i64 = self.connection.query_row(
            "SELECT exclude_videos FROM sync_meta WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        Ok(flag != 0)
    }

    pub fn set_exclude_videos(&self, exclude: bool) -> Result<()> {
        if self.exclude_videos()? == exclude {
            return Ok(());
        }
        self.transaction(|state| {
            state.connection.execute(
                "UPDATE sync_meta SET exclude_videos=?1 WHERE id=1",
                [exclude],
            )?;
            state.refresh_exclusion_policy()
        })
    }

    pub fn put_local(&self, local: &LocalBytes) -> Result<()> {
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
        self.transaction(|state| state.put_local_inner(local, ref_key))
    }

    fn put_local_inner(&self, local: &LocalBytes, ref_key: &str) -> Result<()> {
        let transaction = &self.connection;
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
        transaction.execute("UPDATE blob_state SET source_kind=CASE WHEN EXISTS(SELECT 1 FROM local_bytes WHERE hash=?1 AND source='store') THEN 0 ELSE 1 END,os_locator=(SELECT ref FROM local_bytes WHERE hash=?1 AND source='os' ORDER BY seq DESC LIMIT 1),wait_reason=CASE WHEN source_kind=2 AND wait_reason IN (3,5) THEN 0 ELSE wait_reason END WHERE hash=?1",[local.hash.as_bytes().as_slice()])?;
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

    pub fn local(&self, hash: &PlaintextHash) -> Result<Option<LocalBytes>> {
        let stored=self.connection.query_row("SELECT hash,source,ref,edited FROM local_bytes WHERE hash=?1 AND source='store' AND ref=''",[hash.as_bytes().as_slice()],Self::local_from).optional()?;
        if stored.is_some() {
            return Ok(stored);
        }
        Ok(self.connection.query_row("SELECT hash,source,ref,edited FROM local_bytes WHERE hash=?1 ORDER BY seq DESC LIMIT 1",[hash.as_bytes().as_slice()],Self::local_from).optional()?)
    }

    pub fn local_all(&self, hash: &PlaintextHash) -> Result<Vec<LocalBytes>> {
        let mut statement = self.connection.prepare(
            "SELECT hash, source, ref, edited FROM local_bytes WHERE hash = ?1 ORDER BY source = 'store' DESC, seq DESC",
        )?;
        let rows = statement.query_map([hash.as_bytes().as_slice()], Self::local_from)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn locals(&self) -> Result<Vec<LocalBytes>> {
        let mut statement = self
            .connection
            .prepare("SELECT hash, source, ref, edited FROM local_bytes ORDER BY seq")?;
        let rows = statement.query_map([], Self::local_from)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn forget_local_ref(
        &self,
        hash: &PlaintextHash,
        source: LocalSource,
        os_ref: Option<&str>,
    ) -> Result<bool> {
        self.transaction(|state| {
            let changed = state.connection.execute(
                "DELETE FROM local_bytes WHERE hash=?1 AND source=?2 AND ref=?3",
                params![
                    hash.as_bytes().as_slice(),
                    source.as_str(),
                    os_ref.unwrap_or("")
                ],
            )? != 0;
            state.refresh_local_source(hash)?;
            Ok(changed)
        })
    }

    pub fn forget_local(&self, hash: &PlaintextHash) -> Result<()> {
        self.transaction(|state| {
            state.connection.execute(
                "DELETE FROM local_bytes WHERE hash=?1",
                [hash.as_bytes().as_slice()],
            )?;
            state.refresh_local_source(hash)
        })
    }

    pub fn dirty_ranges(&self) -> Result<BTreeSet<u64>> {
        let mut statement = self
            .connection
            .prepare("SELECT range_index FROM dirty_range ORDER BY range_index")?;
        let rows = statement
            .query_map([], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().map(unsigned).collect())
    }

    pub fn add_dirty_ranges(
        &self,
        ranges: impl IntoIterator<Item = u64>,
        now_ms: u64,
    ) -> Result<()> {
        self.transaction(|state| {
        for range in ranges {
            state.connection.execute(
                "INSERT INTO dirty_range (range_index, noted_ms) VALUES (?1, ?2)
                 ON CONFLICT (range_index) DO UPDATE SET noted_ms = MAX(dirty_range.noted_ms + 1, excluded.noted_ms)",
                params![signed(range), signed(now_ms)],
            )?;
        }
        Ok(())
        })
    }

    pub fn clear_dirty_ranges(&self) -> Result<()> {
        self.connection.execute("DELETE FROM dirty_range", [])?;
        Ok(())
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_db_climbs_forward_only_ladder_and_preserves_existing_rows() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("vault.state.db");
        let v1 = DeviceState::open_with_ladder(&path, STATE_LADDER).expect("opens v1");
        v1.add_dirty_ranges([7, 42], 1_700_000_000_000)
            .expect("writes dirty ranges");
        drop(v1);

        let v2_ladder = [
            STATE_LADDER[0],
            Migration {
                version: 2,
                name: "add companion note column",
                sql: "ALTER TABLE undone ADD COLUMN reason TEXT;",
                step: Some(|c| {
                    c.execute("UPDATE undone SET reason = 'migrated'", [])?;
                    Ok(())
                }),
            },
        ];
        let v2 = DeviceState::open_with_ladder(&path, &v2_ladder).expect("climbs to v2");
        let version: i64 = v2
            .connection()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("reads user_version");
        assert_eq!(version, 2);
        assert_eq!(
            v2.dirty_ranges().expect("reads ranges"),
            BTreeSet::from([7, 42])
        );
        let has_col: bool = v2
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('undone') WHERE name = 'reason')",
                [],
                |row| row.get(0),
            )
            .expect("checks column");
        assert!(has_col);
    }

    #[test]
    fn state_db_refuses_file_from_newer_build() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("vault.state.db");
        let v1 = DeviceState::open(&path).expect("opens v1");
        v1.connection()
            .pragma_update(None, "user_version", 99)
            .expect("bumps version");
        drop(v1);

        let err = match DeviceState::open(&path) {
            Ok(_) => panic!("newer build version must be refused"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("newer than this build"), "{err}");
    }
}
