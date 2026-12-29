//! Opening and founding a v1 vault file, and the one writable connection.
//!
//! ## The guard is the write path, and it is a type (D-1020-D1-5)
//!
//! v0 learned this the expensive way: capture is per CONNECTION, four canonical
//! call sites simply lacked the commit pair, and every worker subprocess that
//! opened `vault.db` by path had no session watching it at all — silent,
//! permanent replication loss. The answer became `withReplicaCommit` plus a
//! lint rule reading the same invariant off the diff (plane census, honourable
//! mention 1).
//!
//! Here the invariant is the API's shape instead. [`Vault`] does not hand out a
//! writable `Connection`:
//!
//! - [`Vault::commit`] opens `BEGIN IMMEDIATE`, opens the sessions, and hands
//!   the body a [`crate::log::CommitTx`]. That is the only writable connection
//!   in the crate's public surface.
//! - [`Vault::read`] hands out a `&Connection` with `PRAGMA query_only = ON`
//!   set around the closure, so a write through it is refused by SQLite itself
//!   rather than by a reviewer.
//!
//! `tests/log_plane.rs` asserts both halves, and the receipt carries the grep
//! that shows no other public function returns a `Connection`.

pub mod handoff;
pub mod protection;

use std::cell::{Cell, Ref, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroize as _;

use crate::clock::{Clock, ClockIds, Ids, SystemClock};
use crate::error::{Result, VaultError};
use crate::format::{APPLICATION_ID, EARLIER_APPLICATION_ID, INDEX_APPLICATION_ID, SCHEMA_DIGEST};
use crate::migrations::head_version;

/// THE PAGE SIZE, PINNED (#1029 §1).
///
/// Capture ships **pages**, not WAL bytes, and a segment's addresses are page
/// numbers — so the page size is part of the segment format rather than a
/// tuning knob. A file founded at one size and read by a build that assumed
/// another would decode every segment at the wrong offset, and SQLite's
/// compiled default has changed once already (1024 → 4096 in 3.12). 4096 is
/// stated here so the file carries the decision rather than the build.
///
/// It can only be set on an EMPTY database: changing it afterwards needs a
/// `VACUUM`, which this vault never runs (see [`Self::apply_pragmas`]).
pub const PAGE_SIZE: i64 = 4096;

/// How far the WAL is truncated back to after a checkpoint.
///
/// Not a checkpoint trigger — SQLite's automatic checkpoint is — but the
/// ceiling a checkpoint leaves behind, so a vault that took one large import
/// does not keep the sidecar it needed for it for the life of the phone.
/// 64 MiB: large enough that an ordinary session never truncates, small enough
/// that the file is not a surprise in a storage listing.
pub const JOURNAL_SIZE_LIMIT: i64 = 64 * 1024 * 1024;

/// The durability pragmas every connection this crate opens carries, as a list over a target
/// flag so a test on any machine can ask what an Apple build sets. `journal_mode = WAL`,
/// `synchronous = FULL` and `secure_delete = ON` everywhere; on Apple targets also `fullfsync` and
/// `checkpoint_fullfsync` = ON, because there a plain `fsync` does not reach the platter, only
/// `F_FULLFSYNC` does (V18).
#[must_use]
pub fn durability_pragmas(apple: bool) -> Vec<(&'static str, &'static str)> {
    let mut list = vec![
        ("journal_mode", "wal"),
        ("synchronous", "FULL"),
        ("secure_delete", "ON"),
    ];
    if apple {
        list.push(("fullfsync", "ON"));
        list.push(("checkpoint_fullfsync", "ON"));
    }
    list
}

/// Where the attached index file lives: `<stem>.index.db` beside the vault (#1214, A15).
fn index_file_path(path: &Path) -> PathBuf {
    path.with_extension("index.db")
}

/// What is at the index path.
enum IndexFile {
    /// Nothing is there: founded now, and everything is owed to it.
    Missing,
    /// This build's index file, whole.
    Current,
    /// Blank, damaged or from a different rung: derived data, so it is founded again.
    Stale,
    /// A database that is not ours: refused, never overwritten.
    Foreign(i64),
}

/// Run every pending migration rung above `found`, check foreign keys, restore `foreign_keys = ON`,
/// and bump `vault.writes` when upgrading an existing database (`found > 0 && reached > found`).
fn climb_and_record_write(
    connection: &Connection,
    ladder: &[crate::migrations::Migration],
    found: i64,
) -> Result<i64> {
    connection.pragma_update(None, "foreign_keys", "OFF")?;
    let climbed = crate::migrations::run_rungs(connection, ladder, found);
    let broken = match &climbed {
        Ok(_) => crate::migrations::first_foreign_key_violation(connection)?,
        Err(_) => None,
    };
    let fk_on = connection.pragma_update(None, "foreign_keys", "ON");
    let reached = climbed?;
    fk_on?;
    if let Some(violation) = broken {
        return Err(VaultError::Invariant {
            context: format!("a migration left rows that break a foreign key ({violation})"),
        });
    }
    if found > 0 && reached > found {
        // Record the schema climb so the backup engine knows `vault.db` changed and owes a
        // new snapshot; an un-founded file with zero `vault` rows is untouched.
        connection.execute("UPDATE vault SET writes = writes + 1", [])?;
    }
    Ok(reached)
}

/// Refuse a current-rung file whose schema differs from this build's.
fn check_schema_connection(connection: &Connection, path: &Path) -> Result<()> {
    let found = crate::format::schema_digest(connection)?;
    if found == SCHEMA_DIGEST {
        return Ok(());
    }
    Err(VaultError::SchemaMismatch {
        path: path.to_path_buf(),
        found,
        expected: SCHEMA_DIGEST.to_owned(),
    })
}

#[derive(Clone)]
pub(crate) struct DbKey(pub(crate) [u8; 32]);

impl Drop for DbKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

static SNAPSHOT_KEYS: Mutex<BTreeMap<String, DbKey>> = Mutex::new(BTreeMap::new());

struct RegisteredSnapshotKey(Option<String>);

impl Drop for RegisteredSnapshotKey {
    fn drop(&mut self) {
        if let Some(key) = self.0.take() {
            SNAPSHOT_KEYS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&key);
        }
    }
}

fn format_raw_hex_key(key: &[u8; 32]) -> String {
    let mut out = String::with_capacity(2 + 64 + 1);
    out.push_str("x'");
    out.push_str(&hex::encode(key));
    out.push('\'');
    out
}

fn attach_index(
    connection: &Connection,
    index: &str,
    key: Option<&[u8; 32]>,
) -> rusqlite::Result<()> {
    if let Some(key) = key {
        let hex = zeroize::Zeroizing::new(format_raw_hex_key(key));
        connection.execute("ATTACH DATABASE ?1 AS ix KEY ?2", [index, hex.as_str()])?;
    } else {
        connection.execute("ATTACH DATABASE ?1 AS ix KEY ''", [index])?;
    }
    Ok(())
}

pub(crate) fn apply_db_key_sqlite(
    connection: &Connection,
    key: Option<&[u8; 32]>,
) -> std::result::Result<(), rusqlite::Error> {
    let Some(key) = key else {
        return Ok(());
    };
    connection.query_row("PRAGMA cipher_version", [], |_| Ok(()))?;
    let mut hex_key = format_raw_hex_key(key);
    let result = connection.pragma_update(None, "key", &hex_key);
    hex_key.zeroize();
    result
}

pub(crate) fn apply_db_key(connection: &Connection, key: Option<&[u8; 32]>) -> Result<()> {
    apply_db_key_sqlite(connection, key)?;
    Ok(())
}

pub(crate) fn query_page_size(
    connection: &Connection,
) -> std::result::Result<i64, rusqlite::Error> {
    connection.query_row("PRAGMA page_size", [], |row| match row.get_ref(0)? {
        rusqlite::types::ValueRef::Integer(n) => Ok(n),
        rusqlite::types::ValueRef::Text(bytes) => {
            let text = std::str::from_utf8(bytes).map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(err),
                )
            })?;
            text.trim().parse::<i64>().map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(err),
                )
            })
        }
        other => Err(rusqlite::Error::InvalidColumnType(
            0,
            "page_size".to_owned(),
            other.data_type(),
        )),
    })
}

pub(crate) fn apply_snapshot_key_for_path(
    snapshot: &Connection,
    db_path: &str,
) -> std::result::Result<(), rusqlite::Error> {
    let key = SNAPSHOT_KEYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(db_path)
        .map(|k| k.0);
    if let Some(mut key) = key {
        let res = apply_db_key_sqlite(snapshot, Some(&key));
        key.zeroize();
        res?;
    }
    Ok(())
}

/// Look at the file at the index path WITHOUT changing it (it is opened read-only): a database that
/// is not this build's index file is left exactly as it was found.
/// `self_id` is the vault's own person (`None` before the vault is founded). A file whose
/// `index_state` names another vault, or another tokenizer version, is derived data of the wrong
/// kind and is founded again.
fn inspect_index(
    index: &Path,
    self_id: Option<&str>,
    db_key: Option<&[u8; 32]>,
) -> Result<IndexFile> {
    if !index.exists() {
        return Ok(IndexFile::Missing);
    }
    let Ok(connection) = Connection::open_with_flags(
        index,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Ok(IndexFile::Stale);
    };
    if apply_db_key_sqlite(&connection, db_key).is_err() {
        return Ok(IndexFile::Stale);
    }
    let Ok(application_id) =
        connection.query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))
    else {
        return Ok(IndexFile::Stale);
    };
    if application_id == 0 {
        return Ok(IndexFile::Stale);
    }
    if application_id != INDEX_APPLICATION_ID {
        return Ok(IndexFile::Foreign(application_id));
    }
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap_or(-1);
    if version != crate::migrations::index_head_version()
        || quick_check(&connection).is_err()
        || !crate::index::state_is_current(&connection, self_id)
    {
        return Ok(IndexFile::Stale);
    }
    Ok(IndexFile::Current)
}

/// Found the index file beside a vault from its own ladder, atomically (a side file, flushed,
/// renamed), replacing whatever derived file was there.
fn found_index_file(vault_path: &Path, db_key: Option<&[u8; 32]>) -> Result<()> {
    let index = index_file_path(vault_path);
    remove_founding_leftovers(&index);
    let side = founding_path(&index);
    remove_founding_leftovers(&side);
    {
        let connection = Connection::open(&side)?;
        apply_db_key(&connection, db_key)?;
        connection.pragma_update(None, "page_size", PAGE_SIZE)?;
        connection.pragma_update(None, "auto_vacuum", "NONE")?;
        for (name, value) in durability_pragmas(cfg!(target_vendor = "apple")) {
            connection.pragma_update(None, name, value)?;
        }
        connection.pragma_update(None, "application_id", INDEX_APPLICATION_ID)?;
        crate::migrations::run_index_from(&connection, 0)?;
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        connection
            .close()
            .map_err(|(_, error)| VaultError::from(error))?;
    }
    sync_file(&side)?;
    std::fs::rename(&side, &index)?;
    sync_directory(&index)?;
    Ok(())
}

/// Where a founding is built before it takes its name.
fn founding_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_default();
    name.push(".founding");
    path.with_file_name(name)
}

/// The paths this process is founding right now. An `open` of the same path must not remove the
/// side file a founding on another thread is still building.
static FOUNDING_NOW: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Held for the length of one founding; dropping it says the founding is over (done or failed).
struct Founding(PathBuf);

impl Founding {
    fn begin(path: &Path) -> Self {
        FOUNDING_NOW
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(path.to_path_buf());
        Self(path.to_path_buf())
    }

    fn is_under_way(path: &Path) -> bool {
        FOUNDING_NOW
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|held| held == path)
    }
}

impl Drop for Founding {
    fn drop(&mut self) {
        let mut held = FOUNDING_NOW
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = held.iter().position(|path| *path == self.0) {
            held.swap_remove(at);
        }
    }
}

/// Remove a founding's file and the sidecars SQLite made for it. Best effort: none may exist.
fn remove_founding_leftovers(side: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = side
            .file_name()
            .map(std::ffi::OsString::from)
            .unwrap_or_default();
        name.push(suffix);
        let _ = std::fs::remove_file(side.with_file_name(name));
    }
}

/// Abandoned migration snapshots contain the entire plaintext vault, including Locker keys.
fn remove_pre_migration_copies(path: &Path) {
    let Some(dir) = path.parent().map(|parent| parent.join("snapshots")) else {
        return;
    };
    let warn = |error: std::io::Error| {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(kind = ?error.kind(), "could not clean up a plaintext migration snapshot");
        }
    };
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) => return warn(error),
    };
    for entry in entries {
        let result = entry.and_then(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("snapshot-") && name.ends_with(".db.gz")
                || name.starts_with("snapshot.building")
            {
                std::fs::remove_file(entry.path())?;
            }
            Ok(())
        });
        if let Err(error) = result {
            warn(error);
        }
    }
    if let Err(error) = std::fs::remove_dir(&dir)
        && error.kind() != std::io::ErrorKind::DirectoryNotEmpty
    {
        warn(error);
    }
}

/// Flush a file's contents and length to the disk.
fn sync_file(path: &Path) -> Result<()> {
    std::fs::File::open(path)?.sync_all()?;
    Ok(())
}

/// Flush the directory entry of `path`, so a rename into it survives a power cut.
pub(crate) fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        std::fs::File::open(parent.unwrap_or_else(|| Path::new(".")))?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// **THE QUICK CHECK** (#1191, V21): SQLite's `PRAGMA quick_check` reads every page of the file
/// once and every index entry against its row's existence, and answers `ok` or a list of what is
/// wrong. A vault that fails it is [`VaultError::Damaged`]: it is not written to, not backed up
/// and not restored over a good copy. The check costs one sequential read of the file.
pub(crate) fn quick_check(connection: &Connection) -> Result<()> {
    let mut statement = connection
        .prepare("PRAGMA quick_check")
        .map_err(VaultError::from)?;
    let mut rows = statement.query([]).map_err(VaultError::from)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next().map_err(VaultError::from)? {
        let line: String = row.get(0).map_err(VaultError::from)?;
        if line != "ok" {
            found.push(line);
            if found.len() == 3 {
                break;
            }
        }
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(VaultError::Damaged {
            detail: found.join("; "),
        })
    }
}

/// How a vault file was opened.
pub struct Vault {
    /// Lazily opened read-only WAL connection seeing the last committed state (exact pre-commit
    /// snapshot while `connection` holds an uncommitted write transaction). Declared before
    /// `connection` so Rust always drops it first.
    snapshot: RefCell<Option<Connection>>,
    connection: Held,
    pub(crate) ledgers: crate::backup::state::LedgerPool,
    path: PathBuf,
    schema_version: i64,
    clock: Box<dyn Clock>,
    ids: Box<dyn Ids>,
    /// Commit-guard depth. A nested `commit` is a deliberate no-op: the inner
    /// body runs inside the outer pair, and one pair is one transaction.
    pub(crate) depth: Cell<u32>,
    pub(crate) pending: RefCell<crate::log::guard::Pending>,
    /// Read depth, so a nested read does not clear `query_only` early.
    read_depth: Cell<u32>,
    /// The index's words, read through a cache that checks itself against the
    /// table ([`crate::words`]).
    words: crate::words::Words,
    /// THE LOCAL CONTENT STORE, where bytes that are not text go.
    ///
    /// `core_content_item.content_uri` is `blob:blake3-<hex>` for anything
    /// binary, and the bytes themselves live here — a vault file is rows, and
    /// a photograph in a row is a photograph in the file. See
    /// [`Vault::with_blobs`].
    blobs: Option<Box<dyn crate::bytes::BlobStore + Send + Sync>>,
    /// The content store's directory, listed once for the whole of a sweep of unclaimed files
    /// ([`Vault::sweep_unclaimed_files`]): the batches of a pass resume from it by name, and it
    /// is dropped when the pass ends, so no batch lists the library again.
    pub(crate) sweep_listing: RefCell<Option<Vec<String>>>,
    db_key: Option<DbKey>,
    _snapshot_key: RegisteredSnapshotKey,
}

impl Vault {
    /// Found a new v1 vault: run the ladder from nothing, stamp the two
    /// pragmas, seed the replica plane.
    ///
    /// Refuses an existing file. A `create` that opened one would be an `open`
    /// with a different name, and the one thing a caller needs to know here is
    /// whether they just made a vault or found one.
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        // RANDOM BY DEFAULT, AND MINTED OFF THE CLOCK. `SeededIds` used to be
        // the default here and its counter starts at zero per instance, so the
        // first write after any reopen collided with the first write of the
        // session before it — reproduced through the C ABI as
        // `Refused(code=63, entity id is already held by another kind)`
        // (#1020 wave 3, lane E finding 1). `SeededIds` is for the simulation
        // and the golden fixtures, both of which inject it.
        Self::create_with_key(
            path,
            Box::new(SystemClock),
            Box::new(ClockIds::system()),
            None,
        )
    }

    /// Found a new SQLCipher-encrypted vault keyed with `db_key`.
    pub fn create_encrypted(path: impl AsRef<Path>, db_key: [u8; 32]) -> Result<Self> {
        Self::create_with_key(
            path,
            Box::new(SystemClock),
            Box::new(ClockIds::system()),
            Some(db_key),
        )
    }

    /// Found a vault against an injected clock and id source.
    pub fn create_with(
        path: impl AsRef<Path>,
        clock: Box<dyn Clock>,
        ids: Box<dyn Ids>,
    ) -> Result<Self> {
        Self::create_with_key(path, clock, ids, None)
    }

    /// Found a vault against an injected clock, id source, and optional SQLCipher key.
    ///
    /// **Founding is atomic** (#1191, V17). The file is made beside its final name
    /// (`<name>.founding`), run through the whole ladder, checkpointed into one file and
    /// closed, flushed to disk, and only then renamed to its name, the directory flushed. A
    /// process killed at any point leaves either no vault at the path (and a leftover the next
    /// founding or open removes) or a complete one; there is no half-founded file that can be
    /// neither created over nor opened.
    pub fn create_with_key(
        path: impl AsRef<Path>,
        clock: Box<dyn Clock>,
        ids: Box<dyn Ids>,
        db_key: Option<[u8; 32]>,
    ) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mounted = protection::key_for(&path)?;
        let db_key = db_key.or_else(|| mounted.as_ref().map(|key| key.0));
        if path.exists() {
            return Err(VaultError::Invariant {
                context: format!("{} already exists; open it instead", path.display()),
            });
        }
        let side = founding_path(&path);
        let _founding = Founding::begin(&path);
        remove_founding_leftovers(&side);
        // A founding that fails (the disk is full, say) leaves no side file behind; one that is
        // killed leaves it for the next founding or open to remove.
        let laid = (|| -> Result<()> {
            {
                let connection = Connection::open(&side)?;
                apply_db_key(&connection, db_key.as_ref())?;
                // THE HEADER PRAGMAS, AND ONLY HERE. `page_size` and `auto_vacuum` are
                // both recorded in the file header and both are silently ignored once a
                // page exists — and `journal_mode = wal` writes one. Founding is the
                // only moment either can be stated, which is why they are not in
                // [`Self::apply_pragmas`] with the rest: a pragma that can only be set
                // once must not sit in a function every open calls, where its failure
                // to take would look like success.
                connection.pragma_update(None, "page_size", PAGE_SIZE)?;
                // NO AUTO-VACUUM, AND `VACUUM` NEVER RUNS (#1029 §1, #1080). A vacuum
                // renumbers pages, and a backup snapshot is the file cut into 64 KiB
                // ranges named by their bytes: every range would read as changed, no
                // name would match one the gateway holds, and the next backup would be
                // a full copy of the vault. The space a vacuum reclaims is worth less
                // than that.
                connection.pragma_update(None, "auto_vacuum", "NONE")?;
                Self::apply_pragmas(&connection)?;
                connection.pragma_update(None, "application_id", APPLICATION_ID)?;
                // OFF for the ladder: the baseline's tables point at each other (the
                // vault row at its owner, a kind row at its entity), SQLite resolves a
                // foreign key's target lazily, and the seeds are written in the order
                // that reads best rather than the order that satisfies a check.
                connection.pragma_update(None, "foreign_keys", "OFF")?;
                crate::migrations::run_from(&connection, 0)?;
                crate::stage::reached(crate::stage::Stage::FoundingLaidDown)?;
                // Everything in the one file: no `-wal` is left to rename away from it.
                connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
                connection
                    .close()
                    .map_err(|(_, error)| VaultError::from(error))?;
            }
            crate::stage::reached(crate::stage::Stage::FoundingCheckpointed)?;
            sync_file(&side)?;
            crate::stage::reached(crate::stage::Stage::FoundingFlushed)?;
            std::fs::rename(&side, &path)?;
            crate::stage::reached(crate::stage::Stage::FoundingRenamed)?;
            sync_directory(&path)?;
            Ok(())
        })();
        if let Err(error) = laid {
            if !path.exists() {
                remove_founding_leftovers(&side);
            }
            return Err(error);
        }
        // The derived index is founded by `attach_index` after the vault has its name. A founding
        // killed between the two leaves a vault with no index, which the next open founds and owes
        // every entity; creating it here as well would immediately make `attach_index` replace it
        // because its initial `index_state` does not yet name this vault.
        let connection = Connection::open(&path)?;
        apply_db_key(&connection, db_key.as_ref())?;
        Self::apply_pragmas(&connection)?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        let vault = Self::wrap(connection, path, head_version(), clock, ids, db_key)?;
        vault.attach_index()?;
        // What founding seeded (the seeded containers) is in the new index file now, and nothing is
        // owed: a fresh file is the whole of a fresh vault, small by construction.
        crate::index::rebuild(&vault.connection(), vault.clock().now_ms())?;
        Ok(vault)
    }

    pub(crate) fn open_template_copy(
        path: impl AsRef<Path>,
        clock: Box<dyn Clock>,
        ids: Box<dyn Ids>,
    ) -> Result<Self> {
        if protection::key_for(path.as_ref())?.is_some() {
            return Self::create_with(path, clock, ids);
        }
        struct TemplateSnapshot {
            vault_bytes: Vec<u8>,
            index_bytes: Vec<u8>,
        }
        static EMPTY_TEMPLATE: std::sync::OnceLock<TemplateSnapshot> = std::sync::OnceLock::new();

        let snap = EMPTY_TEMPLATE.get_or_init(|| {
            let dir = centraid_ontology::scratch::scratch_dir();
            std::fs::create_dir_all(&dir).expect("create template scratch dir");
            let vault_path = dir.join("vault.db");
            let vault = Self::create_with(
                &vault_path,
                Box::new(crate::clock::FixedClock::frozen()),
                Box::new(crate::clock::SeededIds::new("template")),
            )
            .expect("create template vault");
            let _ = vault
                .connection()
                .query_row("PRAGMA ix.wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
            vault.finish().expect("finish template vault");
            let vault_bytes = std::fs::read(&vault_path).expect("read template vault bytes");
            let index_bytes =
                std::fs::read(index_file_path(&vault_path)).expect("read template index bytes");
            let _ = std::fs::remove_dir_all(&dir);
            TemplateSnapshot {
                vault_bytes,
                index_bytes,
            }
        });

        let path = path.as_ref().to_path_buf();
        if path.exists() {
            return Err(VaultError::Invariant {
                context: format!("{} already exists; open it instead", path.display()),
            });
        }
        let index = index_file_path(&path);
        std::fs::write(&path, &snap.vault_bytes)?;
        std::fs::write(&index, &snap.index_bytes)?;

        let connection = Connection::open(&path)?;
        Self::apply_pragmas_mode(&connection, true)?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        let vault = Self::wrap_mode(connection, path, head_version(), clock, ids, None, true)?;
        vault.connection().execute(
            "ATTACH DATABASE ?1 AS ix",
            [index.to_string_lossy().as_ref()],
        )?;
        let _ = vault
            .connection()
            .pragma_update(Some("ix"), "synchronous", "OFF");
        Ok(vault)
    }

    /// Open an existing v1 vault, migrating it forward if it is behind.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        // See `create`: a seeded default restarts its sequence on every open.
        Self::open_with_key(
            path,
            Box::new(SystemClock),
            Box::new(ClockIds::system()),
            None,
        )
    }

    /// Open an existing SQLCipher-encrypted vault keyed with `db_key`.
    pub fn open_encrypted(path: impl AsRef<Path>, db_key: [u8; 32]) -> Result<Self> {
        Self::open_with_key(
            path,
            Box::new(SystemClock),
            Box::new(ClockIds::system()),
            Some(db_key),
        )
    }

    /// Open against an injected clock and id source.
    pub fn open_with(
        path: impl AsRef<Path>,
        clock: Box<dyn Clock>,
        ids: Box<dyn Ids>,
    ) -> Result<Self> {
        Self::open_with_key(path, clock, ids, None)
    }

    /// Open against an injected clock, id source, and optional SQLCipher key.
    ///
    /// A founding that was killed leaves a `.founding` file beside the path; it is not a vault
    /// and is removed here. A file that SQLite calls malformed, or that fails the quick check,
    /// is [`VaultError::Damaged`]: it is not opened.
    pub fn open_with_key(
        path: impl AsRef<Path>,
        clock: Box<dyn Clock>,
        ids: Box<dyn Ids>,
        db_key: Option<[u8; 32]>,
    ) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mounted = protection::key_for(&path)?;
        let db_key = db_key.or_else(|| mounted.as_ref().map(|key| key.0));
        if !Founding::is_under_way(&path) {
            remove_founding_leftovers(&founding_path(&path));
        }
        if !path.exists() {
            return Err(VaultError::Missing { path });
        }
        let connection = Connection::open(&path)?;
        apply_db_key(&connection, db_key.as_ref())?;

        // The tag first: `user_version` on a file that is not ours means
        // nothing, and "your file is at version 42" is a worse message than
        // "this is not a Centraid vault".
        let application_id: i64 = connection
            .query_row("PRAGMA application_id", [], |row| row.get(0))
            .map_err(VaultError::from)?;
        if application_id == EARLIER_APPLICATION_ID {
            return Err(VaultError::EarlierModel { path });
        }
        if application_id != APPLICATION_ID {
            return Err(VaultError::NotAVault {
                path,
                found: application_id,
                expected: APPLICATION_ID,
            });
        }

        let found: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if found > head_version() {
            return Err(VaultError::DowngradeRefused {
                path,
                found,
                expected: head_version(),
            });
        }

        // A file claiming to be at this rung must have this build's schema
        // before any pragma or quick check asks SQLite to resolve current
        // foreign-key table names. In particular, a released older layout can
        // otherwise fail as an opaque `no such table` instead of the explicit
        // schema-mismatch refusal. This read is schema-only and never changes
        // the candidate file.
        if found == head_version() {
            check_schema_connection(&connection, &path)?;
        }

        Self::apply_pragmas(&connection)?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        if !crate::backup::snapshot::matches_disk_mark(&path) {
            #[cfg(feature = "backup-test-support")]
            crate::testdoor::record_backup_open_quick_check(&path);
            quick_check(&connection)?;
        }
        crate::stage::reached(crate::stage::Stage::QuickChecked)?;

        if found < head_version() {
            // A MIGRATION RUNS ON THE OPENED CONNECTION AND THEN IS WRAPPED ONCE (#1191, V15, V16).
            // The file is the vault's only copy: there is no plaintext safety copy beside it (it held
            // every Locker table and was never used), and the ladder runs each rung in a
            // transaction of its own. Wrapping after the ladder installs the history and census
            // triggers against the migrated schema, and keeps the injected clock and id source and
            // the foreign keys the connection was opened with.
            let reached = climb_and_record_write(&connection, crate::migrations::LADDER, found)?;
            let vault = Self::wrap(connection, path, reached, clock, ids, db_key)?;
            vault.check_schema()?;
            vault.attach_index()?;
            remove_pre_migration_copies(vault.path());
            return Ok(vault);
        }

        let vault = Self::wrap(connection, path, found, clock, ids, db_key)?;
        vault.check_schema()?;
        vault.attach_index()?;
        remove_pre_migration_copies(vault.path());
        Ok(vault)
    }

    /// A connection that can only read the vault at `path`, for a process of this phone that is not
    /// its writer.
    ///
    /// # Errors
    /// SQLite's refusal, or storage that is not open.
    pub fn read_only(path: impl AsRef<Path>) -> Result<Connection> {
        let path = path.as_ref();
        let connection = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        protection::unlock_reader(&connection, path)?;
        connection.pragma_update(None, "query_only", "ON")?;
        Ok(connection)
    }

    /// Lightweight read-only shelf probe: verifies the SQLite header, Centraid `application_id`,
    /// schema `user_version`, and `vault.self_id` without running `quick_check`, migrations,
    /// index attachment, or `PRAGMA optimize`.
    ///
    /// # Errors
    /// Returns [`VaultError::Damaged`] if the file header or `vault` root is corrupt, or other
    /// opener refusals (`NotAVault`, `EarlierModel`, `DowngradeRefused`).
    pub fn probe_shelf_entry(path: impl AsRef<Path>) -> Result<Option<String>> {
        let path = path.as_ref().to_path_buf();
        if !path.exists() {
            return Err(VaultError::Missing { path });
        }
        let connection = Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        protection::unlock_reader(&connection, &path)?;
        let application_id: i64 = connection
            .query_row("PRAGMA application_id", [], |row| row.get(0))
            .map_err(VaultError::from)?;
        if application_id == EARLIER_APPLICATION_ID {
            return Err(VaultError::EarlierModel { path });
        }
        if application_id != APPLICATION_ID {
            return Err(VaultError::NotAVault {
                path,
                found: application_id,
                expected: APPLICATION_ID,
            });
        }
        let found: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if found > head_version() {
            return Err(VaultError::DowngradeRefused {
                path,
                found,
                expected: head_version(),
            });
        }
        if found == 0 {
            return Ok(None);
        }
        let self_id: Option<String> = connection
            .query_row("SELECT self_id FROM vault WHERE id = 1", [], |row| {
                crate::id::get_id(row, 0)
            })
            .optional()
            .map_err(VaultError::from)?;
        Ok(self_id)
    }

    /// ATTACH THE INDEX FILE (#1214, A15), `<stem>.index.db`, as schema `ix`: the search indexes, the
    /// alerts and the spatial index live there, and their names resolve unqualified because the vault
    /// holds none of them.
    ///
    /// It is derived data. One that is missing, blank, damaged or from an older rung is founded
    /// again (a foreign database at that path is refused, never overwritten), and a vault that
    /// had data owes the new file every entity: `search_owed` is written in the vault's own file
    /// and the idle pass drains it, so a restore (which brings back only `vault.db`) rebuilds
    /// the index the same way. Done AFTER the schema check, so a file this build refuses gains no
    /// sibling.
    fn attach_index(&self) -> Result<()> {
        let index = index_file_path(&self.path);
        let self_id: Option<String> = self
            .connection()
            .query_row("SELECT self_id FROM vault", [], |row| {
                crate::id::get_id(row, 0)
            })
            .optional()?;
        match inspect_index(&index, self_id.as_deref(), self.db_key())? {
            IndexFile::Current => {}
            IndexFile::Missing | IndexFile::Stale => {
                // THE QUEUE FIRST, THE FILE SECOND. The rows are owed in `vault.db` before the new
                // file takes its name, so a kill between the two finds the old (or no) file again and
                // owes the same rows again (a row owed twice is one row).
                crate::index::owe_everything(&self.connection())?;
                found_index_file(&self.path, self.db_key())?;
            }
            IndexFile::Foreign(found) => {
                return Err(VaultError::NotAVault {
                    path: index,
                    found,
                    expected: INDEX_APPLICATION_ID,
                });
            }
        }
        attach_index(&self.connection(), &index.to_string_lossy(), self.db_key())?;
        Ok(())
    }

    /// THE FILE'S TABLES ARE THIS BUILD'S ([`crate::format`], #1146). A file at the head of the
    /// ladder whose schema digest is not [`SCHEMA_DIGEST`] was changed by something other than
    /// this build, and is refused rather than read.
    fn check_schema(&self) -> Result<()> {
        check_schema_connection(&self.connection(), &self.path)
    }

    /// THE PRAGMA SET, IN ONE PLACE, ON EVERY CONNECTION THIS CRATE OPENS
    /// (#1029 §1).
    ///
    /// Stated rather than inherited. Everything below except `journal_mode` was
    /// previously left at whatever the linked SQLite was compiled with, which
    /// means the vault's durability was a property of the build and not of the
    /// product — and `synchronous` in particular defaults to `NORMAL` under WAL,
    /// which is the one setting F11 forbids.
    ///
    /// - **`journal_mode = WAL`** — readers and the one writer do not block
    ///   each other, and the snapshot's online backup copies a consistent file
    ///   while the member keeps writing.
    /// - **`synchronous = FULL`, explicitly (F11).** Under `NORMAL` a commit is
    ///   acknowledged before its WAL frames reach the disk, so a crash between
    ///   the acknowledgement and the fsync loses a commit the member was told
    ///   had landed — and a snapshot taken in that window is a backup ahead of
    ///   the device it backs up. There is no correct recovery from that, so it
    ///   is not allowed to happen.
    /// - **The core owns checkpoints** (#1209, R5). `wal_autocheckpoint = 0` on every connection
    ///   to the file: the `-wal` grows until the core checkpoints it after a snapshot, so the
    ///   frames in it are the pages written since the last one and a snapshot reads only the
    ///   ranges they fall in (`backup::wal`). A last close still checkpoints the WAL away; a
    ///   checkpoint made behind the core's back is what the periodic full read catches.
    /// - **`journal_size_limit`** — see [`JOURNAL_SIZE_LIMIT`].
    /// - **`secure_delete = ON`** (#1191, owner ruling 4). "Deleted for ever" has to erase from
    ///   this phone: SQLite overwrites the content of a deleted row with zeros as it frees the
    ///   cell, so the text of a purged item is not left in the free pages of the file or of its
    ///   WAL. (The search index keeps words in segments a delete only marks; a purge merges them,
    ///   [`crate::index::merge`].) It dirties a few more ranges for the next snapshot to
    ///   upload; that is the price of the promise.
    ///
    /// `page_size` and `auto_vacuum` are NOT here: both are header properties
    /// that only take on an empty file, so they are stated once in
    /// [`Self::create_with`] where the statement can actually succeed.
    fn apply_pragmas(connection: &Connection) -> Result<()> {
        Self::apply_pragmas_mode(connection, false)
    }

    fn apply_pragmas_mode(connection: &Connection, fast_test: bool) -> Result<()> {
        // DEFENSIVE: `sqlite_dbpage`, which the snapshot reads pages through (#1191 B11), is writable
        // by design, and a write to it skips every check SQLite makes. This is the one connection
        // that writes the vault, so a raw page write through it is refused at the engine.
        connection.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
        if fast_test {
            connection.pragma_update(None, "journal_mode", "wal")?;
            connection.pragma_update(None, "synchronous", "OFF")?;
            connection.pragma_update(None, "secure_delete", "ON")?;
            if cfg!(target_vendor = "apple") {
                connection.pragma_update(None, "fullfsync", "OFF")?;
                connection.pragma_update(None, "checkpoint_fullfsync", "OFF")?;
            }
        } else {
            for (name, value) in durability_pragmas(cfg!(target_vendor = "apple")) {
                connection.pragma_update(None, name, value)?;
            }
        }
        connection.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT)?;
        // R5: the core owns checkpoints. Nothing folds the WAL into the file but the core, after
        // a snapshot, so the frames in it are exactly the pages written since (`backup::wal`).
        connection.pragma_update(None, "wal_autocheckpoint", 0)?;
        // The busy timeout has to be set on every connection or a second writer
        // fails instantly instead of waiting.
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(())
    }

    fn wrap(
        connection: Connection,
        path: PathBuf,
        schema_version: i64,
        clock: Box<dyn Clock>,
        ids: Box<dyn Ids>,
        db_key: Option<[u8; 32]>,
    ) -> Result<Self> {
        Self::wrap_mode(connection, path, schema_version, clock, ids, db_key, false)
    }

    fn wrap_mode(
        mut connection: Connection,
        path: PathBuf,
        schema_version: i64,
        clock: Box<dyn Clock>,
        ids: Box<dyn Ids>,
        db_key: Option<[u8; 32]>,
        fast_test: bool,
    ) -> Result<Self> {
        // ONE OPENER, ONE PRAGMA SET, ONE CONNECTION PER VAULT — and this is the
        // funnel all three meet in (#1029 §1). Every `Vault` in the process
        // comes through here, so a connection that reached a caller without the
        // set below is a connection that was never wrapped.
        //
        // **The one connection is SQLite's single writer** (D-1020-D2-9): reads
        // are `query_only` toggled on this same connection ([`Self::read`])
        // rather than served from a pool, and nothing else in the process
        // opens the file for writing. (The snapshot plane opens it READ-ONLY, on a reader of its
        // own, to read its pages without holding this one: `pagesource`.)
        Self::apply_pragmas_mode(&connection, fast_test)?;
        crate::log::guard::install_without_rowid_census(&connection)?;
        // The lookup tables are fixed from here on: a migration ran on this connection before it
        // was wrapped, and nothing after it may write one (K2).
        crate::lookups::install(&mut connection)?;
        crate::index::install(&connection)?;
        let snapshot_key = match (db_key, connection.path()) {
            (Some(key), Some(conn_path)) if !conn_path.is_empty() => {
                SNAPSHOT_KEYS
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(conn_path.to_owned(), DbKey(key));
                RegisteredSnapshotKey(Some(conn_path.to_owned()))
            }
            _ => RegisteredSnapshotKey(None),
        };
        Ok(Self {
            snapshot: RefCell::new(None),
            connection: Held(RefCell::new(Some(connection))),
            ledgers: crate::backup::state::LedgerPool::beside(&path),
            path,
            schema_version,
            clock,
            ids,
            depth: Cell::new(0),
            pending: RefCell::default(),
            read_depth: Cell::new(0),
            words: crate::words::Words::default(),
            blobs: None,
            sweep_listing: RefCell::new(None),
            db_key: db_key.map(DbKey),
            _snapshot_key: snapshot_key,
        })
    }

    /// ATTACH THE LOCAL CONTENT STORE. Without one, this vault can hold text
    /// and nothing else.
    ///
    /// A vault file is rows. Text bodies stay in the row — the FTS triggers
    /// decode them in-transaction and cannot do I/O — and every other kind of
    /// byte spills here, with the row keeping only `blob:blake3-<hex>`.
    ///
    /// **Optional, and honestly so.** A vault with no store refuses binary
    /// inline bytes rather than writing a `core_content_item` whose
    /// `content_uri` names bytes nothing kept — a library of rows with no
    /// photographs in it. `pre_inline_bytes_are_storable` is that refusal and
    /// it now asks THIS.
    ///
    /// It is the OPENER's decision where the store lives, because only the
    /// opener knows the layout it is opening into. Every opener hands over the
    /// device's ONE content store for this vault (D-1025-S3-1) —
    /// `<vault>.bytes`, behind `centraid_blobs::ContentBytes` — so a photograph
    /// this door spills is a photograph every read of this vault can locate,
    /// and an original the operating system's library holds is located there
    /// through the same door (#1080 ruling 6).
    #[must_use]
    pub fn with_blobs(mut self, blobs: Box<dyn crate::bytes::BlobStore + Send + Sync>) -> Self {
        self.blobs = Some(blobs);
        self
    }

    /// The local content store, if one was attached.
    #[must_use]
    pub fn blobs(&self) -> Option<&(dyn crate::bytes::BlobStore + Send + Sync)> {
        self.blobs.as_deref()
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn db_key(&self) -> Option<&[u8; 32]> {
        self.db_key.as_ref().map(|k| &k.0)
    }

    /// The `user_version` this file carries — v1's own axis, counting v1's
    /// migrations, never a v0 rung number (D-1020-D1-2).
    #[must_use]
    pub const fn schema_version(&self) -> i64 {
        self.schema_version
    }

    #[must_use]
    pub fn clock(&self) -> &dyn Clock {
        self.clock.as_ref()
    }

    #[must_use]
    pub fn ids(&self) -> &dyn Ids {
        self.ids.as_ref()
    }

    /// Run a READ against the file.
    ///
    /// `PRAGMA query_only = ON` is set for the duration, so this connection
    /// cannot be the one a write escapes through. Nested reads are counted, so
    /// an inner read does not clear the pragma while an outer one is still
    /// running.
    pub fn read<T>(&self, body: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let scope = self.enter_read()?;
        let outcome = body(&self.connection.get());
        scope.leave()?;
        outcome
    }

    /// Open a read: `query_only` goes on for the outermost one. Inside a commit the
    /// connection is deliberately writable and turning `query_only` on would break the
    /// enclosing commit's writes, so there it is a scope that does nothing.
    ///
    /// The scope ends in [`ReadScope::leave`], which reports a failure to clear the pragma;
    /// dropping it any other way (an early return, a panic) clears it on a best-effort basis.
    pub(crate) fn enter_read(&self) -> Result<ReadScope<'_>> {
        if self.depth.get() > 0 {
            return Ok(ReadScope {
                vault: self,
                outermost: false,
                open: false,
            });
        }
        let outermost = self.read_depth.get() == 0;
        if outermost {
            self.connection
                .get()
                .pragma_update(None, "query_only", "ON")?;
        }
        self.read_depth.set(self.read_depth.get() + 1);
        Ok(ReadScope {
            vault: self,
            outermost,
            open: true,
        })
    }

    /// The words the index holds, as a list kept in memory and checked against
    /// the table on every use. Read it inside [`Self::read`]:
    /// `vault.read(|connection| Ok(vault.words().current(connection)?.to_vec()))`.
    #[must_use]
    pub const fn words(&self) -> &crate::words::Words {
        &self.words
    }

    /// The connection, for this crate's own internals only.
    ///
    /// A shared borrow of the one connection, so keep it short: a hook goes in or out only when
    /// nothing holds one ([`Held::with_exclusive`]).
    pub(crate) fn connection(&self) -> Ref<'_, Connection> {
        self.connection.get()
    }

    /// The one place the connection is borrowed exclusively: to put a hook in or take it out
    /// (rusqlite 0.41 takes those on `&mut Connection`). Hold no [`Self::connection`] borrow
    /// across it; if one is held this is an error, not a race.
    pub(crate) fn with_exclusive_connection<T>(
        &self,
        body: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> Result<T> {
        self.connection.with_exclusive(body)
    }

    /// Borrow (lazily opening on first commit that touches a tracked table) the read-only WAL
    /// connection that sees the last committed database state.
    pub(crate) fn snapshot_connection(&self) -> Result<Ref<'_, Connection>> {
        if self.snapshot.borrow().is_none() {
            let conn = Connection::open_with_flags(
                &self.path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            apply_db_key(&conn, self.db_key())?;
            conn.pragma_update(None, "query_only", "ON")?;
            conn.busy_timeout(std::time::Duration::from_secs(5))?;
            *self.snapshot.borrow_mut() = Some(conn);
        }
        Ok(Ref::map(self.snapshot.borrow(), |slot| {
            slot.as_ref().expect("snapshot connection just initialized")
        }))
    }

    /// Close the file, surfacing a failure to close rather than swallowing it.
    pub fn close(self) -> Result<()> {
        drop(self.snapshot.into_inner());
        self.connection.close().map_err(VaultError::Sqlite)
    }

    /// CHECKPOINT AND CLOSE, so the `.db` **alone** is the whole vault, and a
    /// checkpoint that fails is an error rather than a `-wal` quietly left
    /// behind.
    ///
    /// A caller distributing the database alone must know if checkpointing
    /// failed. Otherwise the copy can silently omit commits still in the WAL.
    pub fn finish(self) -> Result<()> {
        drop(self.snapshot.borrow_mut().take());
        // The statistics first: the checkpoint folds what `PRAGMA optimize` wrote
        // into the file, so the `.db` alone carries them.
        self.connection.optimize();
        self.connection
            .get()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(|error| VaultError::from_sqlite("checkpointing the log to finish", error))?;
        self.close()
    }
}

/// One open read: the `query_only` pragma and the read depth it counts, undone when it ends.
pub(crate) struct ReadScope<'a> {
    vault: &'a Vault,
    outermost: bool,
    open: bool,
}

impl ReadScope<'_> {
    /// End the read, clearing `query_only` if this was the outermost one.
    pub(crate) fn leave(mut self) -> Result<()> {
        self.close()
    }

    fn close(&mut self) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        let vault = self.vault;
        vault.read_depth.set(vault.read_depth.get() - 1);
        if self.outermost {
            vault
                .connection
                .get()
                .pragma_update(None, "query_only", "OFF")?;
        }
        Ok(())
    }
}

impl Drop for ReadScope<'_> {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// The vault's one connection, which learns the file's statistics before it goes.
///
/// `PRAGMA optimize` re-analyses only the tables whose shape changed enough
/// since they were last analysed, so a connection that runs it when it closes
/// leaves the planner what it needs to prefer an index over a scan without any
/// caller having to remember. It is the vault that closes a file, whether by
/// [`Vault::close`], [`Vault::finish`] or by being dropped, and every way goes
/// through here.
///
/// **It is a `RefCell` because rusqlite 0.41 made `update_hook` and `authorizer` take
/// `&mut Connection`** (a hook can re-enter the connection, so installing one claims it
/// exclusively). The vault's API is `&self` and its readers hold `&Connection` for the length
/// of a body, so the exclusive claim is taken only where a hook goes in or out
/// ([`Self::with_exclusive`]), and it is a runtime check: it fails with an error, never a
/// race, if a reader is still holding the connection. Everything else borrows it shared
/// ([`Self::get`]).
struct Held(RefCell<Option<Connection>>);

impl Held {
    /// Borrow the connection for reading and writing through its `&self` API.
    fn get(&self) -> Ref<'_, Connection> {
        Ref::map(self.0.borrow(), |slot| {
            // `None` only after `close` took it, and `close` consumed the holder.
            slot.as_ref()
                .expect("the connection is held until the vault closes")
        })
    }

    /// Borrow the connection exclusively, for the one call that needs `&mut`.
    ///
    /// Callers install or remove a hook and nothing else, and must hold no [`Self::get`]
    /// borrow while they do.
    fn with_exclusive<T>(
        &self,
        body: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> Result<T> {
        let mut slot = self.0.try_borrow_mut().map_err(|_| VaultError::Invariant {
            context: "a hook was changed while the connection was in use".to_owned(),
        })?;
        let connection = slot
            .as_mut()
            .expect("the connection is held until the vault closes");
        Ok(body(connection)?)
    }

    /// Learn the statistics. **Its failure is ignored, on purpose.** It is
    /// advisory (a plan without statistics is a slower plan, never a wrong
    /// answer), it runs on the way out of a file that may already be failing (a
    /// full disk, a connection dropped by a panic mid-commit), and the one thing
    /// a close must not do is fail for the sake of an optimisation.
    fn optimize(&self) {
        if let Ok(slot) = self.0.try_borrow()
            && let Some(connection) = slot.as_ref()
        {
            crate::index::optimize(connection);
            // A failed advisory close leaves an older mark, so the next capture verifies the file.
            let _ = crate::backup::snapshot::prepare_close(connection);
        }
    }

    fn close(mut self) -> std::result::Result<(), rusqlite::Error> {
        self.optimize();
        match self.0.get_mut().take() {
            Some(connection) => connection.close().map_err(|(_, error)| error),
            None => Ok(()),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.optimize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{FixedClock, SeededIds};

    fn scratch() -> PathBuf {
        centraid_ontology::scratch::scratch_dir()
    }

    #[test]
    fn a_founded_vault_carries_both_pragmas_and_the_head_version() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let vault = Vault::create_with(
            dir.join("vault.db"),
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("test")),
        )
        .expect("a vault is founded");
        assert_eq!(vault.schema_version(), head_version());
        let application_id: i64 = vault
            .read(|connection| {
                Ok(connection.query_row("PRAGMA application_id", [], |row| row.get(0))?)
            })
            .expect("the pragma reads");
        assert_eq!(application_id, APPLICATION_ID);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every pragma #1029 §1 names, asserted on a FRESHLY OPENED vault.
    ///
    /// Read off the connection rather than off the source: the point of stating
    /// them is that the file and the connection carry the decision, and a test
    /// that re-read the constants would pass against a build that set none of
    /// them.
    #[test]
    fn a_founded_vault_carries_the_whole_pragma_set() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        let vault = Vault::create_with(
            &path,
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("test")),
        )
        .expect("a vault is founded");
        assert_eq!(pragma_text(&vault, "journal_mode"), "wal");
        // FULL is 2. Explicit, never the compiled default — under WAL that
        // default is NORMAL, which is the one setting F11 forbids.
        assert_eq!(pragma_int(&vault, "synchronous"), 2, "synchronous = FULL");
        // R5 (#1209): the core owns checkpoints, SQLite never runs one on its own.
        assert_eq!(
            pragma_int(&vault, "wal_autocheckpoint"),
            0,
            "the core owns checkpoints"
        );
        assert_eq!(pragma_int(&vault, "journal_size_limit"), JOURNAL_SIZE_LIMIT);
        assert_eq!(pragma_int(&vault, "page_size"), PAGE_SIZE);
        assert_eq!(pragma_int(&vault, "auto_vacuum"), 0, "auto_vacuum = NONE");
        // ON: a deleted row's content is zeroed as its cell is freed (#1191, V14).
        assert_eq!(pragma_int(&vault, "secure_delete"), 1, "secure_delete = ON");
        // On Apple targets a flush must reach the platter (V18). Not run on Linux CI: unverified
        // until a macOS or device run.
        #[cfg(target_vendor = "apple")]
        {
            assert_eq!(pragma_int(&vault, "fullfsync"), 1, "fullfsync");
            assert_eq!(
                pragma_int(&vault, "checkpoint_fullfsync"),
                1,
                "checkpoint_fullfsync"
            );
        }
        assert!(
            !vault
                .connection()
                .db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                .expect("the db config reads"),
            "a last close checkpoints: nothing waits on the `-wal` any more"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A SECOND OPEN CHANGES NOTHING SILENTLY. Every connection comes through
    /// `wrap`, so every connection carries the same set — `synchronous = FULL`
    /// above all, which is a connection setting and not a header one — and
    /// the header pragmas survive because they are in the file.
    #[test]
    fn a_second_open_carries_the_same_pragma_set_and_changes_no_header() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        let founded = Vault::create_with(
            &path,
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("test")),
        )
        .expect("a vault is founded");
        founded.close().expect("the founding connection closes");

        let reopened = Vault::open(&path).expect("the vault opens again");
        assert_eq!(pragma_text(&reopened, "journal_mode"), "wal");
        assert_eq!(pragma_int(&reopened, "synchronous"), 2);
        assert_eq!(pragma_int(&reopened, "wal_autocheckpoint"), 0);
        assert_eq!(
            pragma_int(&reopened, "journal_size_limit"),
            JOURNAL_SIZE_LIMIT
        );
        assert_eq!(pragma_int(&reopened, "page_size"), PAGE_SIZE);
        assert_eq!(pragma_int(&reopened, "auto_vacuum"), 0);
        assert_eq!(pragma_int(&reopened, "secure_delete"), 1);
        assert!(
            !reopened
                .connection()
                .db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                .expect("the db config reads")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_last_close_folds_the_wal_into_the_file() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        let vault = Vault::create_with(
            &path,
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("test")),
        )
        .expect("a vault is founded");
        vault.found("Durable", "Owner").expect("founded");
        vault.close().expect("the last connection closes");

        let wal = dir.join("vault.db-wal");
        assert!(
            !wal.exists() || std::fs::metadata(&wal).expect("the wal stats").len() == 0,
            "a last close checkpoints the WAL away"
        );
        let copy = dir.join("copy");
        std::fs::create_dir_all(&copy).expect("the copy dir is made");
        std::fs::copy(&path, copy.join("vault.db")).expect("the file alone copies");
        let reopened = Vault::open(copy.join("vault.db")).expect("the copy opens");
        let name: String = reopened
            .read(|connection| {
                Ok(connection.query_row("SELECT name FROM vault", [], |row| row.get(0))?)
            })
            .expect("the vault row reads");
        assert_eq!(name, "Durable", "the `.db` alone carries the founding");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn pragma_int(vault: &Vault, name: &str) -> i64 {
        vault
            .connection()
            .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
            .unwrap_or_else(|error| panic!("PRAGMA {name} reads: {error}"))
    }

    fn pragma_text(vault: &Vault, name: &str) -> String {
        vault
            .connection()
            .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
            .unwrap_or_else(|error| panic!("PRAGMA {name} reads: {error}"))
    }

    #[test]
    fn a_read_connection_refuses_a_write() {
        // THE INVARIANT AS A TYPE (D-1020-D1-5). Not "no caller writes here" —
        // SQLite itself refuses.
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let vault = Vault::create_with(
            dir.join("vault.db"),
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("test")),
        )
        .expect("a vault is founded");
        let outcome = vault.read(|connection| {
            connection
                .execute("UPDATE vault SET name = 'x'", [])
                .map_err(VaultError::Sqlite)
        });
        let error = outcome.expect_err("a write through a read connection must be refused");
        assert!(
            error.to_string().contains("readonly") || error.to_string().contains("read-only"),
            "SQLite refused with `{error}`, which does not name the reason"
        );
        // And the pragma is back off afterwards, or the next commit would fail.
        let restored: i64 = vault
            .read(|connection| Ok(connection.query_row("PRAGMA query_only", [], |row| row.get(0))?))
            .expect("the pragma reads");
        assert_eq!(restored, 1, "inside a read it is ON");
        let outside: i64 = vault
            .connection()
            .query_row("PRAGMA query_only", [], |row| row.get(0))
            .expect("the pragma reads");
        assert_eq!(outside, 0, "outside a read it is OFF again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_is_not_ours_is_refused_before_its_version_is_read() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("other.db");
        let connection = Connection::open(&path).expect("a plain database opens");
        connection
            .pragma_update(None, "user_version", 99)
            .expect("the stamp writes");
        drop(connection);
        match Vault::open(&path) {
            Err(VaultError::NotAVault {
                found, expected, ..
            }) => {
                assert_eq!(found, 0);
                assert_eq!(expected, APPLICATION_ID);
            }
            other => panic!("expected NotAVault, got {other:?}", other = other.err()),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_a_newer_build_wrote_is_refused_as_a_downgrade() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        let vault = Vault::create_with(
            &path,
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("test")),
        )
        .expect("a vault is founded");
        vault.close().expect("it closes");
        let connection = Connection::open(&path).expect("it reopens");
        let ahead = head_version() + 1;
        connection
            .pragma_update(None, "user_version", ahead)
            .expect("the stamp writes");
        drop(connection);
        match Vault::open(&path) {
            Err(VaultError::DowngradeRefused {
                found, expected, ..
            }) => {
                assert_eq!(found, ahead);
                assert_eq!(expected, head_version());
            }
            other => panic!("expected DowngradeRefused, got {:?}", other.err()),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// THE REOPEN COLLISION (#1020 wave 3, lane E finding 1).
    ///
    /// `Vault::open` and `Vault::create` defaulted to `SeededIds::new("v1")`,
    /// whose counter starts at zero per INSTANCE — so the first write after any
    /// reopen asked for an id the first session had already used. Lane E
    /// reproduced it from Kotlin through the real C ABI:
    ///
    /// ```text
    /// Refused(code=63, detail=entity id is already held by another kind: core_party (#916))
    /// ```
    ///
    /// A gateway that restarts fails its next write, which is the whole shape
    /// of the bug: nothing is wrong with the file and nothing is wrong with the
    /// request. Every test in this crate founded a FRESH file, so none of them
    /// could see it.
    #[test]
    fn the_first_write_after_a_reopen_does_not_collide_with_the_first_session() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");

        // Session one: found the vault (one minted id — the self person) and close the file.
        let vault = Vault::create(&path).expect("a founded vault");
        vault.found("Test", "Test Owner").expect("it founds");
        vault.close().expect("it closes");

        // Session two: the same file, a fresh source of ids. A per-instance
        // counter would hand out the id founding already used for the self person.
        let vault = Vault::open(&path).expect("it reopens");
        let now = vault.clock().now_text();
        for label in ["after-reopen-1", "after-reopen-2"] {
            let id = vault.ids().next();
            vault
                .commit(|tx| {
                    tx.set_producer("test.reopen");
                    let id_bytes = crate::id::parse_id_bytes(&id)?;
                    tx.insert_entity(&id, crate::model::Kind::Person, label, &now)?;
                    tx.connection()
                        .execute("INSERT INTO person (id) VALUES (?1)", [id_bytes])?;
                    Ok(())
                })
                .unwrap_or_else(|error| {
                    panic!("the write `{label}` after a reopen was refused: {error}")
                });
        }

        // And the ids really are fresh rather than merely accepted.
        let parties: i64 = vault
            .read(|connection| {
                Ok(connection.query_row("SELECT count(*) FROM person", [], |row| row.get(0))?)
            })
            .expect("the count reads");
        assert_eq!(
            parties, 3,
            "the owner plus the two written after the reopen"
        );
        vault.close().expect("it closes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn creating_over_an_existing_file_is_refused() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        Vault::create(&path)
            .expect("the first founding works")
            .close()
            .expect("it closes");
        assert!(Vault::create(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file BELOW the head (here the lowest rung, a tagged file with no tables) is migrated by
    /// `open_with`, and the vault that comes back keeps what it was opened with: foreign keys on,
    /// the injected clock and the injected ids (#1191, V15). And no copy of it is made: the
    /// directory holds the vault and its sidecars only (V16).
    #[test]
    fn a_migrated_vault_reopens_with_foreign_keys_its_clock_and_its_ids_and_leaves_no_copy() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        {
            let lower = Connection::open(&path).expect("a file");
            lower
                .pragma_update(None, "application_id", APPLICATION_ID)
                .expect("tagged");
            lower
                .pragma_update(None, "journal_mode", "wal")
                .expect("wal");
            let rung: i64 = lower
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .expect("a version");
            assert_eq!(rung, 0, "below the head");
        }

        let clock = std::sync::Arc::new(FixedClock::at(1_800_000_000_000));
        let vault = Vault::open_with(
            &path,
            Box::new(std::sync::Arc::clone(&clock)),
            Box::new(SeededIds::new("rung")),
        )
        .expect("the lower file opens, migrated");
        assert_eq!(vault.schema_version(), head_version());
        assert_eq!(pragma_int(&vault, "foreign_keys"), 1, "foreign keys are on");
        // A write is stamped by the injected clock and the injected id source.
        let founded = vault.found("Home", "Ada").expect("founds");
        assert_eq!(
            founded.self_id,
            SeededIds::new("rung").next(),
            "the first id is the injected source's"
        );
        let stamped: i64 = vault
            .read(|connection| {
                Ok(connection.query_row("SELECT created_at FROM vault", [], |row| row.get(0))?)
            })
            .expect("a stamp");
        assert_eq!(
            crate::clock::format_iso_ms(stamped),
            clock.now_text(),
            "the injected clock stamped the write"
        );
        // Foreign keys do refuse: a person row naming no entity is not taken.
        let refused = vault.commit(|tx| {
            tx.connection()
                .execute("INSERT INTO person (id) VALUES ('nobody')", [])?;
            Ok(())
        });
        assert!(
            refused.is_err(),
            "foreign keys are enforced on the migrated vault"
        );
        vault.close().expect("it closes");

        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .expect("the directory lists")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        let state_path = crate::backup::state::DeviceState::path_for(&path);
        let state_name = state_path
            .file_name()
            .expect("state file name")
            .to_string_lossy();
        let state =
            Connection::open_with_flags(&state_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("derived state");
        state
            .pragma_update(None, "wal_autocheckpoint", 0)
            .expect("manual checkpoint");
        assert_eq!(
            state
                .query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))
                .expect("state identity"),
            crate::backup::state::STATE_APPLICATION_ID
        );
        assert_eq!(state.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN('vault','entity','note','locker_item','locker_item_field','revision')",[],|row|row.get::<_,i64>(0)).expect("state tables"),0,"the ledger is not a plaintext vault copy");
        assert!(
            names.iter().all(|name| name.starts_with("vault.db")
                || name.starts_with("vault.index.db")
                || ["", "-wal", "-shm", "-journal"]
                    .iter()
                    .any(|suffix| name == &format!("{state_name}{suffix}"))),
            "unexpected migration copy: {names:?}"
        );
        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A founding that was killed leaves its side file; the next open and the next founding
    /// remove it, and neither mistakes it for a vault.
    #[test]
    fn a_leftover_founding_is_removed_by_open_and_by_the_next_founding() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        let side = founding_path(&path);
        std::fs::write(&side, b"half a founding").expect("a leftover");
        assert!(matches!(
            Vault::open(&path),
            Err(VaultError::Missing { .. })
        ));
        assert!(!side.exists(), "open removed it");
        std::fs::write(&side, b"half a founding").expect("a leftover");
        Vault::create(&path)
            .expect("founds over it")
            .close()
            .expect("closes");
        assert!(!side.exists());
        assert!(Vault::open(&path).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A page of the file really damaged: `open` answers `Damaged` and does not open it.
    #[test]
    fn a_damaged_page_is_refused_at_open_as_damaged() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        let vault = Vault::create(&path).expect("founds");
        vault.found("Home", "Ada").expect("founds");
        vault.close().expect("closes");
        // Overwrite a page in the middle of the file (page 5 of a founded file is table content).
        let mut bytes = std::fs::read(&path).expect("reads");
        let page = usize::try_from(PAGE_SIZE).expect("a size");
        assert!(
            bytes.len() > 6 * page,
            "the founded file has pages to damage"
        );
        for byte in &mut bytes[4 * page..5 * page] {
            *byte = 0xA5;
        }
        std::fs::write(&path, bytes).expect("writes");
        match Vault::open(&path) {
            Err(VaultError::Damaged { .. }) => {}
            Err(other) => panic!("expected Damaged, got {other}"),
            Ok(_) => panic!("a damaged vault opened"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn climbing_from_a_founded_version_bumps_vault_writes_once() {
        let dir = scratch();
        std::fs::create_dir_all(&dir).expect("the scratch dir is made");
        let path = dir.join("vault.db");
        let vault = Vault::create(&path).expect("founds");
        vault.found("Home", "Ada").expect("founds");
        vault.close().expect("closes");

        let connection = Connection::open(&path).expect("opens");
        let before: i64 = connection
            .query_row("SELECT writes FROM vault", [], |row| row.get(0))
            .expect("reads writes");
        let ladder = [
            crate::migrations::LADDER[0],
            crate::migrations::Migration {
                version: 2,
                name: "bump test rung",
                sql: "CREATE TABLE climb_write_test (id TEXT PRIMARY KEY) STRICT;",
                step: None,
            },
        ];
        let reached = climb_and_record_write(&connection, &ladder, 1).expect("climbs");
        assert_eq!(reached, 2);
        let after: i64 = connection
            .query_row("SELECT writes FROM vault", [], |row| row.get(0))
            .expect("reads writes after");
        assert_eq!(after, before + 1);
        drop(connection);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
