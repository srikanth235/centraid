use std::collections::BTreeSet;
use std::io::Write as _;

use centraid_media::sealed::{BlobManifest, PlaintextHash, Ref};
use rusqlite::{Connection, OptionalExtension as _, params};

use super::{DeviceState, name_from_bytes, signed, unsigned};
use crate::backup::files::BlobOwner;
use crate::backup::tree::BlobSetItem;
use crate::backup::{Result, invariant};
use crate::file::Vault;

pub const CHECKED_OS_ITEMS_SQL: &str = "SELECT substr(ref,1,instr(ref||'#','#')-1) AS item
    FROM local_bytes AS l
    WHERE source='os' AND substr(ref,1,instr(ref||'#','#')-1)>?1
    GROUP BY item
    HAVING max(edited)=0 AND min(EXISTS(
        SELECT 1 FROM checked_blob WHERE hash=l.hash
    ))=1
    ORDER BY item LIMIT ?2";
pub const READY_SMALL_SQL: &str = "SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason=0 AND tier=?1 AND size<=4194304 ORDER BY priority_ts_ms DESC,hash ASC LIMIT ?2";
pub const READY_LARGE_SQL: &str = "SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason=0 AND tier=?1 AND size>4194304 ORDER BY priority_ts_ms DESC,hash ASC LIMIT ?2";
pub const READY_LIBRARY_NEWEST_SQL: &str = "SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason=0 AND tier=?1 ORDER BY priority_ts_ms DESC,hash ASC LIMIT ?2";
pub const READY_LIBRARY_OLDEST_SQL: &str = "SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason=0 AND tier=?1 ORDER BY priority_ts_ms ASC,hash DESC LIMIT ?2";

#[derive(Debug, Clone, Default)]
pub struct CommitBackupDelta {
    pub writes: u64,
    pub blobs_added: Vec<(PlaintextHash, u64)>,
    pub blobs_removed: Vec<PlaintextHash>,
    pub touched_entities: Vec<[u8; 16]>,
    pub refreshed_hashes: Vec<PlaintextHash>,
    pub owners: Vec<BlobOwner>,
}

#[derive(Debug, Clone, Default)]
pub struct BlobDelta {
    pub added: Vec<BlobSetItem>,
    pub removed: Vec<PlaintextHash>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalPosition {
    pub salt1: u32,
    pub salt2: u32,
    pub consumed_frames: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TierStatus {
    pub total: u64,
    pub held: u64,
    pub total_bytes: u64,
    pub held_bytes: u64,
    pub photos: u64,
    pub photos_held: u64,
    pub oldest_pending_ms: Option<i64>,
    pub forbid_metered: u64,
    pub os_pending: u64,
    pub local_count: u64,
    pub waiting_wifi: u64,
    pub waiting_direct: u64,
    pub waiting_cloud: u64,
    pub waiting_unreadable: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibrarySchedule {
    pub oldest: bool,
    pub newest_credit: i64,
    pub oldest_credit: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlobStatus {
    pub tiers: [TierStatus; 3],
    pub excluded_count: u64,
    pub excluded_bytes: u64,
    pub discovery_pending: u64,
    pub discovery_cloud: u64,
    pub discovery_unreadable: u64,
    /// What no copy exists of: the gateway was asked and this phone has none. Counted in `tiers`,
    /// or in what is excluded.
    pub absent: Absent,
}

/// How much of the phone's photo library this ledger has read. The place in the library is kept in
/// the vault, which outlives the ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryRead {
    Never = 0,
    Begun = 1,
    Whole = 2,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Absent {
    pub tiers: [AbsentTier; 3],
    pub excluded_count: u64,
    pub excluded_bytes: u64,
    pub photos: u64,
    pub videos: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AbsentTier {
    pub total: u64,
    pub bytes: u64,
    pub photos: u64,
    pub forbid_metered: u64,
}

impl BlobStatus {
    /// The same counts for what can still be backed up.
    #[must_use]
    pub fn without_absent(mut self) -> Self {
        for (tier, absent) in self.tiers.iter_mut().zip(&self.absent.tiers) {
            tier.total = tier.total.saturating_sub(absent.total);
            tier.total_bytes = tier.total_bytes.saturating_sub(absent.bytes);
            tier.photos = tier.photos.saturating_sub(absent.photos);
            tier.forbid_metered = tier.forbid_metered.saturating_sub(absent.forbid_metered);
        }
        self.excluded_count = self
            .excluded_count
            .saturating_sub(self.absent.excluded_count);
        self.excluded_bytes = self
            .excluded_bytes
            .saturating_sub(self.absent.excluded_bytes);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobRow {
    pub hash: PlaintextHash,
    pub size: u64,
    pub tier: u8,
    pub must_backup: bool,
    pub forbid_metered: bool,
    pub priority_ts_ms: i64,
    pub gateway_confirmed: bool,
    pub source_kind: u8,
    pub os_locator: Option<String>,
    pub wait_reason: u8,
    pub retry_after_ms: u64,
    pub attempts: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryCandidate {
    pub origin_id: [u8; 16],
    pub external_id: String,
    pub version_token: String,
    pub media_type: String,
    pub is_video: bool,
    pub size_hint: Option<u64>,
    pub taken_at_ms: i64,
    pub cloud_only: bool,
    pub paired_roles: String,
    pub metadata_json: String,
    pub state: u8,
    pub wait_reason: u8,
    pub retry_after_ms: u64,
    pub attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeHint {
    pub version_token: String,
    pub declared_size: u64,
    pub confirmed_chunks: u64,
    pub first_64k_hash: Option<[u8; 32]>,
    pub boundary_64k_hash: Option<[u8; 32]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartialIngest {
    pub source_key: String,
    pub version_token: String,
    pub declared_size: u64,
    pub confirmed_chunks: u64,
    pub chunk_hashes: Vec<PlaintextHash>,
    pub first_64k_hash: Option<[u8; 32]>,
    pub boundary_64k_hash: Option<[u8; 32]>,
    pub blake3_frontier: Vec<u8>,
    pub updated_at_ms: i64,
}

type CheckpointWitness = ([u8; 32], [u8; 32], [u8; 32]);
static CHECKPOINT_WITNESSES: std::sync::Mutex<std::collections::VecDeque<CheckpointWitness>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

fn witness_scope(path: &std::path::Path) -> [u8; 32] {
    *blake3::hash(path.as_os_str().as_encoded_bytes()).as_bytes()
}

fn witness_key(path: &std::path::Path, source_key: &str) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(b"centraid local checkpoint witness key v1");
    let path = path.as_os_str().as_encoded_bytes();
    hash.update(&(path.len() as u64).to_be_bytes());
    hash.update(path);
    hash.update(source_key.as_bytes());
    *hash.finalize().as_bytes()
}

fn witness_body(partial: &PartialIngest, hashes: &[PlaintextHash]) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(b"centraid local checkpoint witness body v1");
    hash.update(&(partial.version_token.len() as u64).to_be_bytes());
    hash.update(partial.version_token.as_bytes());
    hash.update(&partial.declared_size.to_be_bytes());
    hash.update(&partial.confirmed_chunks.to_be_bytes());
    for window in [partial.first_64k_hash, partial.boundary_64k_hash] {
        hash.update(&[u8::from(window.is_some())]);
        if let Some(window) = window {
            hash.update(&window);
        }
    }
    hash.update(&(partial.blake3_frontier.len() as u64).to_be_bytes());
    hash.update(&partial.blake3_frontier);
    hash.update(&(hashes.len() as u64).to_be_bytes());
    for chunk in hashes {
        hash.update(chunk.as_bytes());
    }
    *hash.finalize().as_bytes()
}

fn hashes_from(bytes: &[u8]) -> Result<Vec<PlaintextHash>> {
    if !bytes.len().is_multiple_of(32)
        || bytes.len() > centraid_media::sealed::MAX_MANIFEST_CHUNKS * 32
    {
        return Err(invariant("a chunk hash list is malformed"));
    }
    let mut hashes = Vec::with_capacity(bytes.len() / 32);
    for bytes in bytes.chunks_exact(32) {
        hashes.push(PlaintextHash::from_bytes(
            bytes
                .try_into()
                .map_err(|_| invariant("a chunk hash is malformed"))?,
        ));
    }
    Ok(hashes)
}

fn hash_column(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<PlaintextHash> {
    let bytes: Vec<u8> = row.get(column)?;
    let hash = bytes.as_slice().try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(column, "hash".into(), rusqlite::types::Type::Blob)
    })?;
    Ok(PlaintextHash::from_bytes(hash))
}

fn owner_insert(connection: &Connection, owner: &BlobOwner) -> Result<()> {
    connection.execute(
        "INSERT INTO blob_owner(owner_id,slot,hash,owner_kind,media_type,is_video,is_sealed,priority_ts_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(owner_id,slot,hash) DO UPDATE SET owner_kind=excluded.owner_kind,
          media_type=excluded.media_type,is_video=excluded.is_video,is_sealed=excluded.is_sealed,
          priority_ts_ms=excluded.priority_ts_ms",
        params![owner.owner_id.as_slice(),owner.slot,owner.hash.as_bytes().as_slice(),owner.owner_kind,
            owner.media_type,owner.is_video,owner.is_sealed,owner.priority_ts_ms],
    )?;
    Ok(())
}

fn manifest_integrity(
    keys: &centraid_media::sealed::BackupKeys,
    blob_hash: &PlaintextHash,
    size: u64,
    chunks: &[PlaintextHash],
) -> centraid_media::sealed::Name {
    let mut hash = blake3::Hasher::new();
    hash.update(b"centraid verified manifest cache v1");
    hash.update(blob_hash.as_bytes());
    hash.update(&size.to_be_bytes());
    for chunk in chunks {
        hash.update(chunk.as_bytes());
    }
    centraid_media::sealed::chunk_name(
        keys,
        &PlaintextHash::from_bytes(*hash.finalize().as_bytes()),
    )
}

fn refresh_policy(connection: &Connection, hash: &PlaintextHash) -> Result<()> {
    connection.execute(
        "UPDATE blob_state SET
          tier=COALESCE((SELECT min(CASE WHEN owner_kind=7 THEN 0 WHEN owner_kind=2 THEN 2 ELSE 1 END)
                         FROM blob_owner WHERE hash=?1),1),
          must_backup=CASE WHEN (SELECT exclude_videos FROM sync_meta WHERE id=1)=0 THEN 1
                       ELSE NOT EXISTS(SELECT 1 FROM blob_owner WHERE hash=?1)
                         OR EXISTS(SELECT 1 FROM blob_owner WHERE hash=?1 AND (is_video=0 OR is_sealed=1 OR owner_kind<>2)) END,
          forbid_metered=EXISTS(SELECT 1 FROM blob_owner WHERE hash=?1 AND is_video=1 AND is_sealed=0),
          photos=(SELECT count(*) FROM blob_owner WHERE hash=?1 AND owner_kind=2 AND slot='blob'),
          priority_ts_ms=COALESCE((SELECT max(priority_ts_ms) FROM blob_owner WHERE hash=?1),0)
         WHERE hash=?1",
        [hash.as_bytes().as_slice()],
    )?;
    Ok(())
}

fn refresh_source(connection: &Connection, hash: &PlaintextHash) -> Result<()> {
    connection.execute("UPDATE blob_state SET source_kind=CASE WHEN EXISTS(SELECT 1 FROM local_bytes WHERE hash=?1 AND source='store') THEN 0 WHEN EXISTS(SELECT 1 FROM local_bytes WHERE hash=?1 AND source='os') THEN 1 ELSE 2 END,os_locator=(SELECT ref FROM local_bytes WHERE hash=?1 AND source='os' ORDER BY seq DESC LIMIT 1) WHERE hash=?1",[hash.as_bytes().as_slice()])?;
    Ok(())
}

fn clear_store_ingest(connection: &Connection, hash: &PlaintextHash) -> Result<()> {
    connection.execute(
        "DELETE FROM local_bytes WHERE hash=?1 AND source='store'",
        [hash.as_bytes().as_slice()],
    )?;
    let source = format!("store:{hash}");
    for table in ["partial_ingest", "native_pause", "ingest_pending_name"] {
        connection.execute(
            &format!("DELETE FROM {table} WHERE source_key=?1"),
            [&source],
        )?;
    }
    Ok(())
}

fn store_source_exists(connection: &Connection, source: &str) -> Result<bool> {
    let Some(hash) = source.strip_prefix("store:") else {
        return Ok(true);
    };
    let hash = PlaintextHash::from_hex(hash)
        .map_err(|_| invariant("a store source has an invalid hash"))?;
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM blob_state WHERE hash=?1)",
        [hash.as_bytes().as_slice()],
        |r| r.get(0),
    )?)
}

impl DeviceState {
    pub fn transaction<T>(&self, run: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        if !self.connection.is_autocommit() {
            return run(self);
        }
        self.connection.execute_batch("BEGIN IMMEDIATE")?;
        match run(self) {
            Ok(value) => {
                if let Err(error) = self.connection.execute_batch("COMMIT") {
                    let _ = self.connection.execute_batch("ROLLBACK");
                    return Err(error.into());
                }
                Ok(value)
            }
            Err(error) => {
                self.connection.execute_batch("ROLLBACK")?;
                Err(error)
            }
        }
    }

    pub fn applied_vault_writes(&self) -> Result<u64> {
        Ok(unsigned(self.connection.query_row(
            "SELECT applied_vault_writes FROM sync_meta WHERE id=1",
            [],
            |r| r.get(0),
        )?))
    }

    /// How many items carry changes written after write `since`, up to the vault's `vault_writes`
    /// commits: the entities this ledger saw touched by a later commit. `None` when the ledger
    /// cannot itemize that span: it has not caught up with the vault, a reconcile since then lost
    /// which items changed, or the items it names do not account for the later commits.
    pub fn items_changed_since(&self, since: u64, vault_writes: u64) -> Result<Option<u64>> {
        let (applied, floor): (i64, i64) = self.connection.query_row(
            "SELECT applied_vault_writes, reconciled_writes_floor FROM sync_meta WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if unsigned(applied) != vault_writes || unsigned(floor) > since || vault_writes <= since {
            return Ok(None);
        }
        let items: i64 = self.connection.query_row(
            "SELECT count(*) FROM entity_backup_edit WHERE writes > ?1",
            [signed(since)],
            |r| r.get(0),
        )?;
        Ok((items > 0).then(|| unsigned(items)))
    }

    pub fn apply_backup_delta(&self, delta: &CommitBackupDelta) -> Result<()> {
        self.apply_backup_delta_with_store(delta, None)
    }

    pub(crate) fn apply_backup_delta_with_store(
        &self,
        delta: &CommitBackupDelta,
        store: Option<&(dyn crate::bytes::BlobStore + Send + Sync)>,
    ) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        let applied: i64 = tx.query_row(
            "SELECT applied_vault_writes FROM sync_meta WHERE id=1",
            [],
            |r| r.get(0),
        )?;
        if unsigned(applied) >= delta.writes {
            return Ok(());
        }
        if unsigned(applied).saturating_add(1) != delta.writes {
            return Err(invariant("the backup ledger needs reconciliation"));
        }
        for hash in &delta.blobs_removed {
            clear_store_ingest(&tx, hash)?;
            tx.execute(
                "DELETE FROM blob_owner WHERE hash=?1",
                [hash.as_bytes().as_slice()],
            )?;
            tx.execute(
                "DELETE FROM blob_state WHERE hash=?1",
                [hash.as_bytes().as_slice()],
            )?;
            tx.execute(
                "DELETE FROM blob_manifest_cache WHERE hash=?1",
                [hash.as_bytes().as_slice()],
            )?;
            tx.execute(
                "INSERT INTO blob_set_delta(hash,size,writes) VALUES(?1,NULL,?2)
                        ON CONFLICT(hash) DO UPDATE SET size=NULL,writes=excluded.writes",
                params![hash.as_bytes().as_slice(), signed(delta.writes)],
            )?;
        }
        for (hash, size) in &delta.blobs_added {
            tx.execute(
                "INSERT INTO blob_state(hash,size,tier,must_backup,forbid_metered,priority_ts_ms)
                        VALUES(?1,?2,1,1,0,0) ON CONFLICT(hash) DO UPDATE SET size=excluded.size",
                params![hash.as_bytes().as_slice(), signed(*size)],
            )?;
            tx.execute(
                "INSERT INTO blob_set_delta(hash,size,writes) VALUES(?1,?2,?3)
                        ON CONFLICT(hash) DO UPDATE SET size=excluded.size,writes=excluded.writes",
                params![
                    hash.as_bytes().as_slice(),
                    signed(*size),
                    signed(delta.writes)
                ],
            )?;
        }
        for (hash, _) in &delta.blobs_added {
            if store.is_some_and(|store| store.has(&hash.to_hex()).unwrap_or(false)) {
                tx.execute(
                    "INSERT INTO local_bytes(hash,source) VALUES(?1,'store') ON CONFLICT DO NOTHING",
                    [hash.as_bytes().as_slice()],
                )?;
            }
            refresh_source(&tx, hash)?;
        }
        for hash in &delta.refreshed_hashes {
            tx.execute(
                "DELETE FROM blob_owner WHERE hash=?1",
                [hash.as_bytes().as_slice()],
            )?;
        }
        for owner in &delta.owners {
            owner_insert(&tx, owner)?;
        }
        for hash in delta
            .refreshed_hashes
            .iter()
            .chain(delta.blobs_added.iter().map(|v| &v.0))
        {
            refresh_policy(&tx, hash)?;
        }
        for owner in &delta.touched_entities {
            tx.execute(
                "INSERT INTO entity_backup_edit(owner_id,writes) VALUES(?1,?2)
                         ON CONFLICT(owner_id) DO UPDATE SET writes=excluded.writes",
                params![owner.as_slice(), signed(delta.writes)],
            )?;
        }
        tx.execute(
            "UPDATE sync_meta SET applied_vault_writes=?1 WHERE id=1",
            [signed(delta.writes)],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn reconcile_from_vault(&self, vault: &Vault) -> Result<bool> {
        vault.read(|connection| Ok(self.reconcile_on(connection)))?
    }

    pub fn reconcile_on(&self, connection: &Connection) -> Result<bool> {
        self.reconcile_on_force(connection, false)
    }

    pub fn reconcile_on_force(&self, connection: &Connection, force: bool) -> Result<bool> {
        let writes = connection
            .query_row("SELECT writes FROM vault WHERE id=1", [], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .map(unsigned)
            .unwrap_or(0);
        let previous_writes = self.applied_vault_writes()?;
        if !force && previous_writes == writes {
            return Ok(false);
        }
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("DELETE FROM blob_owner", [])?;
        tx.execute(
            "CREATE TEMP TABLE IF NOT EXISTS reconcile_seen(hash BLOB PRIMARY KEY) WITHOUT ROWID",
            [],
        )?;
        tx.execute("DELETE FROM temp.reconcile_seen", [])?;
        {
            let mut statement = connection.prepare("SELECT hash,size FROM blob ORDER BY hash")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let hash = hash_column(row, 0)?;
                let size: i64 = row.get(1)?;
                tx.execute(
                    "INSERT INTO temp.reconcile_seen(hash) VALUES(?1)",
                    [hash.as_bytes().as_slice()],
                )?;
                let prior: Option<i64> = tx
                    .query_row(
                        "SELECT size FROM blob_state WHERE hash=?1",
                        [hash.as_bytes().as_slice()],
                        |r| r.get(0),
                    )
                    .optional()?;
                tx.execute("INSERT INTO blob_state(hash,size,tier,must_backup,forbid_metered,priority_ts_ms)
                            VALUES(?1,?2,1,1,0,0) ON CONFLICT(hash) DO UPDATE SET size=excluded.size",params![hash.as_bytes().as_slice(),size])?;
                if prior != Some(size) {
                    tx.execute("INSERT INTO blob_set_delta(hash,size,writes) VALUES(?1,?2,?3)
                                ON CONFLICT(hash) DO UPDATE SET size=excluded.size,writes=excluded.writes",params![hash.as_bytes().as_slice(),size,signed(writes)])?;
                }
            }
        }
        tx.execute("INSERT INTO blob_set_delta(hash,size,writes)
                     SELECT hash,NULL,?1 FROM blob_state WHERE hash NOT IN(SELECT hash FROM temp.reconcile_seen)
                     ON CONFLICT(hash) DO UPDATE SET size=NULL,writes=excluded.writes",[signed(writes)])?;
        {
            let mut statement=tx.prepare("SELECT hash FROM blob_state WHERE hash NOT IN(SELECT hash FROM temp.reconcile_seen)")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                clear_store_ingest(&tx, &hash_column(row, 0)?)?;
            }
        }
        tx.execute(
            "DELETE FROM blob_state WHERE hash NOT IN(SELECT hash FROM temp.reconcile_seen)",
            [],
        )?;
        crate::backup::files::visit_owners(connection, |owner| owner_insert(&tx, &owner))?;
        {
            let mut statement = tx.prepare("SELECT hash FROM blob_state ORDER BY hash")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let hash = hash_column(row, 0)?;
                refresh_policy(&tx, &hash)?;
                refresh_source(&tx, &hash)?;
            }
        }
        tx.execute(
            "UPDATE sync_meta SET applied_vault_writes=?1,reconciled_writes_floor=CASE WHEN ?2 THEN max(reconciled_writes_floor,?1) ELSE reconciled_writes_floor END WHERE id=1",
            params![signed(writes),previous_writes != writes],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn blob_delta(&self) -> Result<BlobDelta> {
        let mut statement = self
            .connection
            .prepare("SELECT hash,size FROM blob_set_delta ORDER BY hash")?;
        let mut rows = statement.query([])?;
        let mut out = BlobDelta::default();
        while let Some(row) = rows.next()? {
            let h = hash_column(row, 0)?;
            match row.get::<_, Option<i64>>(1)? {
                Some(size) => out.added.push(BlobSetItem {
                    h,
                    size: unsigned(size),
                }),
                None => out.removed.push(h),
            }
        }
        Ok(out)
    }

    pub fn ack_blob_delta(&self, writes: u64) -> Result<()> {
        self.connection.execute(
            "DELETE FROM blob_set_delta WHERE writes<=?1",
            [signed(writes)],
        )?;
        self.connection.execute(
            "UPDATE sync_meta SET newest_writes=?1 WHERE id=1",
            [signed(writes)],
        )?;
        Ok(())
    }

    pub fn ledger_blob_set(&self) -> Result<Vec<BlobSetItem>> {
        let mut statement = self
            .connection
            .prepare("SELECT hash,size FROM blob_state ORDER BY hash")?;
        Ok(statement
            .query_map([], |r| {
                Ok(BlobSetItem {
                    h: hash_column(r, 0)?,
                    size: unsigned(r.get(1)?),
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn confirm_records_writes(
        &self,
        gateway: &str,
        head: &centraid_media::sealed::Name,
        writes: u64,
        now_ms: u64,
    ) -> Result<()> {
        self.transaction(|state| {
            state.connection.execute(
            "UPDATE gateway SET conf_ms=CASE WHEN conf=?2 AND acked_writes=?4 THEN conf_ms ELSE ?3 END,conf=?2,acked_writes=?4,regressed=0,incarnation_conf=NULL WHERE gateway_id=?1",
            params![
                gateway,
                head.as_bytes().as_slice(),
                signed(now_ms),
                signed(writes)
            ],
        )?;
            state.connection.execute(
                "DELETE FROM ingest_pending_name WHERE vault_writes<=?1",
                [signed(writes)],
            )?;
            Ok(())
        })
    }

    pub fn blob_confirmed(&self, hash: &PlaintextHash) -> Result<bool> {
        Ok(self
            .connection
            .query_row(
                "SELECT gateway_confirmed FROM blob_state WHERE hash=?1",
                [hash.as_bytes().as_slice()],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    pub fn originals_not_back(&self, hashes: &[PlaintextHash]) -> Result<Vec<PlaintextHash>> {
        let mut statement = self.connection.prepare(
            "SELECT 1 FROM blob_state WHERE hash=?1 AND tier>0 AND must_backup=1 AND source_kind=2 AND restore_pending=1 AND NOT (gateway_confirmed=0 AND wait_reason=5)",
        )?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for hash in hashes {
            if seen.insert(*hash) && statement.exists([hash.as_bytes().as_slice()])? {
                out.push(*hash);
            }
        }
        Ok(out)
    }

    /// Those of `hashes` that are on neither side: the gateway was asked and this phone has none.
    pub fn originals_absent(&self, hashes: &[PlaintextHash]) -> Result<Vec<PlaintextHash>> {
        let mut statement = self.connection.prepare(
            "SELECT 1 FROM blob_state WHERE hash=?1 AND tier>0 AND gateway_confirmed=0 AND source_kind=2 AND wait_reason=5",
        )?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for hash in hashes {
            if seen.insert(*hash) && statement.exists([hash.as_bytes().as_slice()])? {
                out.push(*hash);
            }
        }
        Ok(out)
    }

    fn absent(&self) -> Result<Absent> {
        let mut absent = Absent::default();
        let mut statement = self.connection.prepare(ABSENT_TIERS_SQL)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let tier = absent
                .tiers
                .get_mut(usize::from(row.get::<_, u8>(0)?))
                .ok_or_else(|| invariant("an invalid backup tier"))?;
            *tier = AbsentTier {
                total: unsigned(row.get(1)?),
                bytes: unsigned(row.get(2)?),
                photos: unsigned(row.get(3)?),
                forbid_metered: unsigned(row.get(4)?),
            };
            absent.excluded_count += unsigned(row.get(5)?);
            absent.excluded_bytes += unsigned(row.get(6)?);
        }
        if absent.excluded_count > 0 || absent.tiers[1..].iter().any(|tier| tier.total > 0) {
            (absent.photos, absent.videos) =
                self.connection.query_row(ABSENT_PHOTOS_SQL, [], |row| {
                    Ok((unsigned(row.get(0)?), unsigned(row.get(1)?)))
                })?;
            absent.files = unsigned(
                self.connection
                    .query_row(ABSENT_FILES_SQL, [], |row| row.get(0))?,
            );
        }
        Ok(absent)
    }

    /// Originals the backup leaves out and this phone has no copy of, before the gateway was asked.
    pub fn excluded_unasked(&self) -> Result<Vec<(PlaintextHash, u64)>> {
        let mut statement = self.connection.prepare(EXCLUDED_UNASKED_SQL)?;
        Ok(statement
            .query_map([], |row| Ok((hash_column(row, 0)?, unsigned(row.get(1)?))))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// One the gateway has stays owed to the restore, for when the member includes videos again.
    pub fn note_excluded_asked(&self, hash: &PlaintextHash, at_gateway: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE blob_state SET attempts=1,restore_pending=?2,wait_reason=?3 WHERE hash=?1",
            params![
                hash.as_bytes().as_slice(),
                at_gateway,
                if at_gateway { 0 } else { 5 }
            ],
        )?;
        Ok(())
    }

    pub fn library_read(&self) -> Result<LibraryRead> {
        let read: i64 = self.connection.query_row(
            "SELECT library_read FROM sync_meta WHERE id=1",
            [],
            |row| row.get(0),
        )?;
        Ok(match read {
            0 => LibraryRead::Never,
            1 => LibraryRead::Begun,
            _ => LibraryRead::Whole,
        })
    }

    pub fn set_library_read(&self, read: LibraryRead) -> Result<()> {
        self.connection.execute(
            "UPDATE sync_meta SET library_read=?1 WHERE id=1",
            [read as i64],
        )?;
        Ok(())
    }

    pub fn mark_blob_confirmed(&self, hash: &PlaintextHash, confirmed: bool) -> Result<()> {
        self.connection.execute("UPDATE blob_state SET gateway_confirmed=?2,wait_reason=0,retry_after_ms=0,attempts=0 WHERE hash=?1",params![hash.as_bytes().as_slice(),confirmed])?;
        Ok(())
    }

    pub fn confirmed_hashes(&self) -> Result<BTreeSet<PlaintextHash>> {
        let mut statement = self
            .connection
            .prepare("SELECT hash FROM blob_state WHERE gateway_confirmed=1")?;
        Ok(statement
            .query_map([], |r| hash_column(r, 0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn blob_status(&self) -> Result<BlobStatus> {
        let mut out = BlobStatus::default();
        let mut statement=self.connection.prepare("SELECT tier,total,held,total_bytes,held_bytes,forbid_metered,excluded_count,excluded_bytes,os_pending,local_count,waiting_wifi,waiting_direct,waiting_cloud,waiting_unreadable,photos,photos_held FROM sync_stats ORDER BY tier")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let tier = usize::from(row.get::<_, u8>(0)?);
            if tier > 2 {
                return Err(invariant("an invalid backup tier"));
            }
            out.tiers[tier] = TierStatus {
                total: unsigned(row.get(1)?),
                held: unsigned(row.get(2)?),
                total_bytes: unsigned(row.get(3)?),
                held_bytes: unsigned(row.get(4)?),
                forbid_metered: unsigned(row.get(5)?),
                oldest_pending_ms: None,
                os_pending: unsigned(row.get(8)?),
                local_count: unsigned(row.get(9)?),
                waiting_wifi: unsigned(row.get(10)?),
                waiting_direct: unsigned(row.get(11)?),
                waiting_cloud: unsigned(row.get(12)?),
                waiting_unreadable: unsigned(row.get(13)?),
                photos: unsigned(row.get(14)?),
                photos_held: unsigned(row.get(15)?),
            };
            out.excluded_count += unsigned(row.get(6)?);
            out.excluded_bytes += unsigned(row.get(7)?);
            out.tiers[tier].oldest_pending_ms=self.connection.query_row("SELECT priority_ts_ms FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND tier=?1 AND NOT (source_kind=2 AND wait_reason=5) ORDER BY priority_ts_ms,hash LIMIT 1",[tier as i64],|r|r.get(0)).optional()?;
        }
        out.discovery_pending = unsigned(self.connection.query_row(
            "SELECT CASE WHEN exclude_videos=1 THEN discovery_pending-discovery_video_pending ELSE discovery_pending END FROM sync_meta WHERE id=1",
            [],
            |r| r.get(0),
        )?);
        (out.discovery_cloud, out.discovery_unreadable) = self.connection.query_row(
            "SELECT COALESCE(sum(count) FILTER(WHERE wait_reason=2),0),
                    COALESCE(sum(count) FILTER(WHERE wait_reason=1),0)
             FROM discovery_wait_counts WHERE is_video=0 OR (SELECT exclude_videos FROM sync_meta WHERE id=1)=0",
            [], |row| Ok((unsigned(row.get(0)?), unsigned(row.get(1)?))),
        )?;
        out.absent = self.absent()?;
        let pending = out.tiers.iter().any(|t| t.held < t.total);
        if (pending && out.tiers.iter().any(|t| t.photos_held > 0))
            || out.absent.photos > 0
            || out.absent.videos > 0
        {
            // The counters credit each primary still once. Only a photo with
            // an outstanding part can change that answer. A shared still may
            // also belong to other, complete photos.
            let mut parts = self.connection.prepare(INCOMPLETE_PHOTOS_SQL)?;
            let mut rows = parts.query([])?;
            while let Some(row) = rows.next()? {
                let tier = usize::from(row.get::<_, u8>(0)?);
                let Some(counts) = out.tiers.get_mut(tier) else {
                    return Err(invariant("an invalid backup tier"));
                };
                counts.photos_held = counts.photos_held.saturating_sub(unsigned(row.get(1)?));
                out.absent.tiers[tier].photos += unsigned(row.get(2)?);
            }
        }
        Ok(out)
    }

    pub fn checkpoint_follows(
        &self,
        keys: &centraid_media::sealed::BackupKeys,
        checked: &centraid_media::sealed::Name,
        current: &centraid_media::sealed::Name,
    ) -> Result<bool> {
        use crate::backup::tree::{self, LineageOrder, Node};
        if checked == current {
            return Ok(true);
        }
        let Some(_memory) = crate::backup::content::MemoryBudget::try_acquire(768 * 1024)? else {
            return Ok(false);
        };
        let load = |name: &centraid_media::sealed::Name| -> Result<Option<tree::Root>> {
            let Some(plain) = self.get_node(name)? else {
                return Ok(None);
            };
            centraid_media::sealed::records_ref(keys, name, &plain)?;
            Ok(match Node::decode(&plain)? {
                Node::Root(root) => Some(*root),
                _ => None,
            })
        };
        let (Some(prior), Some(root)) = (load(checked)?, load(current)?) else {
            return Ok(false);
        };
        Ok(matches!(
            tree::compare_lineage_with(current, &root, checked, &prior, load)?,
            LineageOrder::Same | LineageOrder::FirstNewer
        ))
    }

    pub fn entity_complete(&self, owner: &[u8; 16]) -> Result<bool> {
        Ok(self.connection.query_row(
          "SELECT EXISTS(SELECT 1 FROM gateway WHERE acked_writes>=max(COALESCE((SELECT writes FROM entity_backup_edit WHERE owner_id=?1),0),(SELECT reconciled_writes_floor FROM sync_meta WHERE id=1)) AND conf IS NOT NULL)
             AND NOT EXISTS(SELECT 1 FROM blob_owner o LEFT JOIN blob_state b ON b.hash=o.hash WHERE o.owner_id=?1 AND (b.hash IS NULL OR b.gateway_confirmed=0))",
          [owner.as_slice()],|r|r.get(0))?)
    }

    pub fn blob_row(&self, hash: &PlaintextHash) -> Result<Option<BlobRow>> {
        Ok(self.connection.query_row("SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE hash=?1",[hash.as_bytes().as_slice()],read_blob_row).optional()?)
    }

    pub fn ready_blobs(&self, tier: u8, oldest: bool, limit: u32) -> Result<Vec<BlobRow>> {
        let limit = limit.min(500);
        if tier == 2 {
            let query = if oldest {
                READY_LIBRARY_OLDEST_SQL
            } else {
                READY_LIBRARY_NEWEST_SQL
            };
            let mut statement = self.connection.prepare(query)?;
            return Ok(statement
                .query_map(params![tier, limit], read_blob_row)?
                .collect::<rusqlite::Result<_>>()?);
        }
        let mut small = self.connection.prepare(READY_SMALL_SQL)?;
        let mut rows = small
            .query_map(params![tier, limit], read_blob_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.len() < limit as usize {
            let mut large = self.connection.prepare(READY_LARGE_SQL)?;
            rows.extend(
                large
                    .query_map(params![tier, limit - rows.len() as u32], read_blob_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?,
            );
        }
        Ok(rows)
    }

    pub fn set_blob_wait(
        &self,
        hash: &PlaintextHash,
        reason: u8,
        retry_after_ms: u64,
    ) -> Result<()> {
        self.connection.execute("UPDATE blob_state SET wait_reason=?2,retry_after_ms=?3,attempts=attempts+1 WHERE hash=?1",params![hash.as_bytes().as_slice(),reason,signed(retry_after_ms)])?;
        Ok(())
    }

    pub fn retry_blobs(&self, now_ms: u64) -> Result<()> {
        self.connection.execute("UPDATE blob_state SET wait_reason=0,retry_after_ms=0 WHERE gateway_confirmed=0 AND must_backup=1 AND retry_after_ms>0 AND retry_after_ms<=?1",[signed(now_ms)])?;
        Ok(())
    }

    pub fn blob_manifest(&self, hash: &PlaintextHash) -> Result<Option<BlobManifest>> {
        let row: Option<(i64, Vec<PlaintextHash>)> = self
            .connection
            .query_row(
                "SELECT total_size,chunk_hashes FROM blob_manifest_cache WHERE hash=?1",
                [hash.as_bytes().as_slice()],
                |r| Ok((r.get(0)?, bounded_hashes(r, 1)?)),
            )
            .optional()?;
        row.map(|(total_size, bytes)| {
            let manifest = BlobManifest {
                blob_hash: *hash,
                total_size: unsigned(total_size),
                chunk_hashes: bytes,
            };
            manifest.validate()?;
            Ok(manifest)
        })
        .transpose()
    }

    pub fn blob_manifest_budgeted(
        &self,
        hash: &PlaintextHash,
    ) -> Result<Option<(BlobManifest, super::super::content::MemoryBudget)>> {
        let tx = self.connection.unchecked_transaction()?;
        let bytes: Option<i64> = tx
            .query_row(
                "SELECT length(chunk_hashes) FROM blob_manifest_cache WHERE hash=?1",
                [hash.as_bytes().as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(bytes) = bytes else {
            tx.commit()?;
            return Ok(None);
        };
        let bytes = usize::try_from(bytes)
            .map_err(|_| invariant("a cached manifest length is negative"))?;
        if bytes > centraid_media::sealed::MAX_MANIFEST_CHUNKS * 32 {
            return Err(invariant("a cached manifest has too many chunk hashes"));
        }
        let mut memory = super::super::content::MemoryBudget::acquire(2 * bytes)?;
        let manifest = self
            .blob_manifest(hash)?
            .ok_or_else(|| invariant("a cached manifest disappeared inside its read snapshot"))?;
        memory.resize(manifest.chunk_hashes.capacity() * 32)?;
        tx.commit()?;
        Ok(Some((manifest, memory)))
    }

    pub fn verified_blob_manifest(
        &self,
        keys: &centraid_media::sealed::BackupKeys,
        hash: &PlaintextHash,
    ) -> Result<Option<BlobManifest>> {
        let Some(manifest) = self.blob_manifest(hash)? else {
            return Ok(None);
        };
        let expected: Option<Vec<u8>> = self.connection.query_row(
            "SELECT integrity_name FROM blob_manifest_cache WHERE hash=?1",
            [hash.as_bytes().as_slice()],
            |r| r.get(0),
        )?;
        Ok(expected
            .filter(|name| {
                name.as_slice()
                    == manifest_integrity(
                        keys,
                        &manifest.blob_hash,
                        manifest.total_size,
                        &manifest.chunk_hashes,
                    )
                    .as_bytes()
            })
            .map(|_| manifest))
    }

    pub fn put_verified_blob_manifest(
        &self,
        keys: &centraid_media::sealed::BackupKeys,
        manifest: &BlobManifest,
    ) -> Result<()> {
        manifest.validate()?;
        self.put_verified_blob_manifest_hashes(
            keys,
            &manifest.blob_hash,
            manifest.total_size,
            &manifest.chunk_hashes,
        )
    }

    pub fn put_verified_blob_manifest_hashes(
        &self,
        keys: &centraid_media::sealed::BackupKeys,
        hash: &PlaintextHash,
        size: u64,
        chunks: &[PlaintextHash],
    ) -> Result<()> {
        let integrity = manifest_integrity(keys, hash, size, chunks);
        self.transaction(|state| {
            state.put_blob_manifest_hashes(hash, size, chunks)?;
            state.connection.execute(
                "UPDATE blob_manifest_cache SET integrity_name=?2 WHERE hash=?1",
                params![hash.as_bytes().as_slice(), integrity.as_bytes().as_slice()],
            )?;
            Ok(())
        })
    }

    pub fn put_blob_manifest(&self, manifest: &BlobManifest) -> Result<()> {
        manifest.validate()?;
        self.put_blob_manifest_hashes(
            &manifest.blob_hash,
            manifest.total_size,
            &manifest.chunk_hashes,
        )
    }

    pub fn put_blob_manifest_hashes(
        &self,
        hash: &PlaintextHash,
        size: u64,
        hashes: &[PlaintextHash],
    ) -> Result<()> {
        if size <= centraid_media::sealed::CHUNK_BYTES as u64
            || hashes.len() > centraid_media::sealed::MAX_MANIFEST_CHUNKS
            || hashes.len() as u64 != super::super::content::chunk_count(size)
        {
            return Err(invariant("a cached manifest has an invalid chunk count"));
        }
        let _memory = super::super::content::MemoryBudget::acquire(METADATA_IO_BYTES)?;
        self.transaction(|state| state.put_manifest_inner(hash, size, hashes))
    }

    fn put_manifest_inner(
        &self,
        hash: &PlaintextHash,
        size: u64,
        hashes: &[PlaintextHash],
    ) -> Result<()> {
        let tx = &self.connection;
        tx.execute("INSERT INTO blob_manifest_cache(hash,total_size,chunk_hashes) VALUES(?1,?2,?3) ON CONFLICT(hash) DO UPDATE SET total_size=excluded.total_size,chunk_hashes=excluded.chunk_hashes,integrity_name=NULL", params![hash.as_bytes().as_slice(),signed(size),rusqlite::blob::ZeroBlob(u64::try_from(hashes.len()*32).map_err(|_| invariant("a manifest length overflows"))?)])?;
        let rowid = tx.query_row(
            "SELECT rowid FROM blob_manifest_cache WHERE hash=?1",
            [hash.as_bytes().as_slice()],
            |row| row.get(0),
        )?;
        write_hashes(tx, "blob_manifest_cache", rowid, hashes)?;
        Ok(())
    }

    pub fn put_discovery_candidates(&self, candidates: &[DiscoveryCandidate]) -> Result<()> {
        if candidates.len() > 500 {
            return Err(invariant("a discovery page has more than 500 candidates"));
        }
        let tx = self.connection.unchecked_transaction()?;
        for candidate in candidates {
            tx.execute("INSERT INTO discovery_candidate(origin_id,external_id,version_token,media_type,is_video,size_hint,taken_at_ms,cloud_only,paired_roles,metadata_json,state,wait_reason,retry_after_ms,attempts)
              VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
              ON CONFLICT(origin_id,external_id) DO UPDATE SET
              state=CASE WHEN version_token=excluded.version_token THEN state ELSE 0 END,
              wait_reason=CASE WHEN version_token=excluded.version_token THEN wait_reason ELSE 0 END,
              retry_after_ms=CASE WHEN version_token=excluded.version_token THEN retry_after_ms ELSE 0 END,
              attempts=CASE WHEN version_token=excluded.version_token THEN attempts ELSE 0 END,
              version_token=excluded.version_token,media_type=excluded.media_type,is_video=excluded.is_video,size_hint=excluded.size_hint,
              taken_at_ms=excluded.taken_at_ms,cloud_only=excluded.cloud_only,paired_roles=excluded.paired_roles,metadata_json=excluded.metadata_json",
              params![candidate.origin_id.as_slice(),candidate.external_id,candidate.version_token,candidate.media_type,candidate.is_video,candidate.size_hint.map(signed),candidate.taken_at_ms,candidate.cloud_only,candidate.paired_roles,candidate.metadata_json,candidate.state,candidate.wait_reason,signed(candidate.retry_after_ms),candidate.attempts])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_discovery_candidates(&self, candidates: &[DiscoveryCandidate]) -> Result<()> {
        self.put_discovery_candidates(candidates)
    }

    pub fn discovery_candidates(&self, limit: u32) -> Result<Vec<DiscoveryCandidate>> {
        self.discovery_candidates_ordered(false, limit)
    }

    pub fn discovery_candidates_ordered(
        &self,
        oldest: bool,
        limit: u32,
    ) -> Result<Vec<DiscoveryCandidate>> {
        let mut statement = self.connection.prepare(if oldest {
            DISCOVERY_READY_OLDEST_SQL
        } else {
            DISCOVERY_READY_NEWEST_SQL
        })?;
        Ok(statement
            .query_map([i64::from(limit.min(500))], |r| {
                let origin: Vec<u8> = r.get(0)?;
                Ok(DiscoveryCandidate {
                    origin_id: origin.as_slice().try_into().map_err(|_| {
                        rusqlite::Error::InvalidColumnType(
                            0,
                            "origin".into(),
                            rusqlite::types::Type::Blob,
                        )
                    })?,
                    external_id: r.get(1)?,
                    version_token: r.get(2)?,
                    media_type: r.get(3)?,
                    is_video: r.get(4)?,
                    size_hint: r.get::<_, Option<i64>>(5)?.map(unsigned),
                    taken_at_ms: r.get(6)?,
                    cloud_only: r.get(7)?,
                    paired_roles: r.get(8)?,
                    metadata_json: r.get(9)?,
                    state: r.get(10)?,
                    wait_reason: r.get(11)?,
                    retry_after_ms: unsigned(r.get(12)?),
                    attempts: r.get(13)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn wait_discovery_candidate(
        &self,
        origin: &[u8; 16],
        external_id: &str,
        reason: u8,
        retry_after_ms: u64,
    ) -> Result<()> {
        self.connection.execute("UPDATE discovery_candidate SET wait_reason=?3,retry_after_ms=?4,attempts=attempts+1 WHERE origin_id=?1 AND external_id=?2",params![origin.as_slice(),external_id,reason,signed(retry_after_ms)])?;
        Ok(())
    }

    pub fn trusted_partial_ingest(&self, partial: &PartialIngest) -> bool {
        let key = witness_key(self.path(), &partial.source_key);
        let value = witness_body(partial, &partial.chunk_hashes);
        CHECKPOINT_WITNESSES.lock().is_ok_and(|witnesses| {
            witnesses
                .iter()
                .any(|entry| entry.1 == key && entry.2 == value)
        })
    }

    pub fn partial_ingest_hint(&self, source_key: &str) -> Result<Option<ResumeHint>> {
        type HintRow = (String, i64, i64, Option<Vec<u8>>, Option<Vec<u8>>);
        let row: Option<HintRow> = self.connection.query_row(
            "SELECT version_token,declared_size,confirmed_chunks,first_64k_hash,boundary_64k_hash FROM partial_ingest WHERE source_key=?1",
            [source_key], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
        ).optional()?;
        row.map(
            |(version_token, declared_size, confirmed_chunks, first, boundary)| {
                let decode = |bytes: Vec<u8>| {
                    bytes
                        .try_into()
                        .map_err(|_| invariant("a resume window hash is malformed"))
                };
                Ok(ResumeHint {
                    version_token,
                    declared_size: unsigned(declared_size),
                    confirmed_chunks: unsigned(confirmed_chunks),
                    first_64k_hash: first.map(decode).transpose()?,
                    boundary_64k_hash: boundary.map(decode).transpose()?,
                })
            },
        )
        .transpose()
    }

    pub fn partial_ingest(&self, source_key: &str) -> Result<Option<PartialIngest>> {
        type Row = (
            String,
            i64,
            i64,
            Vec<PlaintextHash>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Vec<u8>,
            i64,
        );
        let row:Option<Row>=self.connection.query_row("SELECT version_token,declared_size,confirmed_chunks,chunk_hashes,first_64k_hash,boundary_64k_hash,blake3_frontier,updated_at_ms FROM partial_ingest WHERE source_key=?1",[source_key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,bounded_hashes(r,3)?,r.get(4)?,r.get(5)?,bounded_blob(r,6,4096)?,r.get(7)?))).optional()?;
        row.map(|r| {
            Ok(PartialIngest {
                source_key: source_key.to_owned(),
                version_token: r.0,
                declared_size: unsigned(r.1),
                confirmed_chunks: unsigned(r.2),
                chunk_hashes: r.3,
                first_64k_hash: r
                    .4
                    .map(|h| {
                        h.try_into()
                            .map_err(|_| invariant("a resume prefix hash is malformed"))
                    })
                    .transpose()?,
                boundary_64k_hash: r
                    .5
                    .map(|h| {
                        h.try_into()
                            .map_err(|_| invariant("a resume boundary hash is malformed"))
                    })
                    .transpose()?,
                blake3_frontier: r.6,
                updated_at_ms: r.7,
            })
        })
        .transpose()
    }

    pub fn partial_ingest_budgeted(
        &self,
        source_key: &str,
    ) -> Result<Option<(PartialIngest, super::super::content::MemoryBudget)>> {
        let tx = self.connection.unchecked_transaction()?;
        let lengths: Option<(i64,i64)> = tx.query_row("SELECT length(chunk_hashes),length(blake3_frontier) FROM partial_ingest WHERE source_key=?1", [source_key], |row| Ok((row.get(0)?,row.get(1)?))).optional()?;
        let Some((bytes, frontier_bytes)) = lengths else {
            tx.commit()?;
            return Ok(None);
        };
        let bytes =
            usize::try_from(bytes).map_err(|_| invariant("a saved hash length is negative"))?;
        let frontier_bytes = usize::try_from(frontier_bytes)
            .map_err(|_| invariant("a saved frontier length is negative"))?;
        if bytes > centraid_media::sealed::MAX_MANIFEST_CHUNKS * 32 || frontier_bytes > 4096 {
            return Err(invariant("a saved ingest exceeds its metadata bound"));
        }
        let mut memory = super::super::content::MemoryBudget::acquire(2 * bytes + frontier_bytes)?;
        let partial = self
            .partial_ingest(source_key)?
            .ok_or_else(|| invariant("a saved ingest disappeared inside its read snapshot"))?;
        memory.resize(partial.chunk_hashes.capacity() * 32 + partial.blake3_frontier.capacity())?;
        tx.commit()?;
        Ok(Some((partial, memory)))
    }

    pub fn put_partial_ingest(&self, partial: &PartialIngest) -> Result<()> {
        self.put_partial_ingest_hashes(partial, &partial.chunk_hashes)
    }

    pub fn put_partial_ingest_hashes(
        &self,
        partial: &PartialIngest,
        hashes: &[PlaintextHash],
    ) -> Result<()> {
        if !store_source_exists(&self.connection, &partial.source_key)? {
            return Ok(());
        }
        if hashes.len() > centraid_media::sealed::MAX_MANIFEST_CHUNKS {
            return Err(invariant("a saved ingest has too many chunk hashes"));
        }
        let _memory = super::super::content::MemoryBudget::acquire(METADATA_IO_BYTES)?;
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("INSERT INTO partial_ingest(source_key,version_token,declared_size,confirmed_chunks,chunk_hashes,first_64k_hash,boundary_64k_hash,blake3_frontier,updated_at_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
          ON CONFLICT(source_key) DO UPDATE SET version_token=excluded.version_token,declared_size=excluded.declared_size,confirmed_chunks=excluded.confirmed_chunks,chunk_hashes=excluded.chunk_hashes,first_64k_hash=excluded.first_64k_hash,boundary_64k_hash=excluded.boundary_64k_hash,blake3_frontier=excluded.blake3_frontier,updated_at_ms=excluded.updated_at_ms",
          params![partial.source_key,partial.version_token,signed(partial.declared_size),signed(partial.confirmed_chunks),rusqlite::blob::ZeroBlob(u64::try_from(hashes.len()*32).map_err(|_| invariant("a chunk roster length overflows"))?),partial.first_64k_hash.as_ref().map(|h|h.as_slice()),partial.boundary_64k_hash.as_ref().map(|h|h.as_slice()),partial.blake3_frontier,partial.updated_at_ms])?;
        let rowid = tx.query_row(
            "SELECT rowid FROM partial_ingest WHERE source_key=?1",
            [&partial.source_key],
            |row| row.get(0),
        )?;
        write_hashes(&tx, "partial_ingest", rowid, hashes)?;
        tx.execute("DELETE FROM partial_ingest WHERE source_key IN(SELECT source_key FROM partial_ingest ORDER BY updated_at_ms,source_key LIMIT max(0,(SELECT count(*) FROM partial_ingest)-64))",[])?;
        tx.commit()?;
        let key = witness_key(self.path(), &partial.source_key);
        let value = witness_body(partial, hashes);
        if let Ok(mut witnesses) = CHECKPOINT_WITNESSES.lock() {
            witnesses.retain(|entry| entry.1 != key);
            if witnesses.len() == 64 {
                witnesses.pop_front();
            }
            witnesses.push_back((witness_scope(self.path()), key, value));
        }
        Ok(())
    }

    pub fn remove_partial_ingest(&self, source_key: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM partial_ingest WHERE source_key=?1",
            [source_key],
        )?;
        let key = witness_key(self.path(), source_key);
        if let Ok(mut witnesses) = CHECKPOINT_WITNESSES.lock() {
            witnesses.retain(|entry| entry.1 != key);
        }
        Ok(())
    }

    pub fn db_accumulator(&self) -> Result<[u8; 32]> {
        let bytes: Vec<u8> = self.connection.query_row(
            "SELECT db_accumulator FROM sync_meta WHERE id=1",
            [],
            |r| r.get(0),
        )?;
        bytes
            .try_into()
            .map_err(|_| invariant("a database accumulator is malformed"))
    }

    pub fn set_db_accumulator(&self, value: &[u8; 32]) -> Result<()> {
        self.connection.execute(
            "UPDATE sync_meta SET db_accumulator=?1 WHERE id=1",
            [value.as_slice()],
        )?;
        Ok(())
    }

    pub fn wal_position(&self) -> Result<Option<WalPosition>> {
        let (salt1, salt2, frames): (Option<u32>, Option<u32>, i64) = self.connection.query_row(
            "SELECT wal_salt1,wal_salt2,wal_consumed_frames FROM sync_meta WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(salt1.zip(salt2).map(|(salt1, salt2)| WalPosition {
            salt1,
            salt2,
            consumed_frames: unsigned(frames),
        }))
    }

    pub fn set_wal_position(&self, position: Option<WalPosition>) -> Result<()> {
        self.connection.execute(
            "UPDATE sync_meta SET wal_salt1=?1,wal_salt2=?2,wal_consumed_frames=?3 WHERE id=1",
            params![
                position.map(|p| p.salt1),
                position.map(|p| p.salt2),
                signed(position.map(|p| p.consumed_frames).unwrap_or(0))
            ],
        )?;
        Ok(())
    }

    pub fn range_tag(&self, index: u64) -> Result<Option<[u8; 32]>> {
        let bytes: Option<Option<Vec<u8>>> = self
            .connection
            .query_row(
                "SELECT range_tag FROM range_state WHERE range_index=?1",
                [signed(index)],
                |r| r.get(0),
            )
            .optional()?;
        bytes
            .flatten()
            .map(|v| {
                v.try_into()
                    .map_err(|_| invariant("a database range tag is malformed"))
            })
            .transpose()
    }

    pub fn put_range_tag(&self, index: u64, tag: &[u8; 32]) -> Result<()> {
        self.connection.execute("INSERT INTO range_state(range_index,range_tag) VALUES(?1,?2) ON CONFLICT(range_index) DO UPDATE SET range_tag=excluded.range_tag",params![signed(index),tag.as_slice()])?;
        Ok(())
    }

    pub fn range_tags(&self) -> Result<Vec<(u64, [u8; 32])>> {
        let mut statement=self.connection.prepare("SELECT range_index,range_tag FROM range_state WHERE range_tag IS NOT NULL ORDER BY range_index")?;
        let rows =
            statement.query_map([], |r| Ok((unsigned(r.get(0)?), r.get::<_, Vec<u8>>(1)?)))?;
        rows.map(|row| {
            let (index, tag) = row?;
            Ok((
                index,
                tag.try_into()
                    .map_err(|_| invariant("a range tag is malformed"))?,
            ))
        })
        .collect()
    }

    pub fn truncate_range_tags(&self, count: u64) -> Result<()> {
        self.connection.execute(
            "DELETE FROM range_state WHERE range_index>=?1",
            [signed(count)],
        )?;
        Ok(())
    }

    pub fn range_ref(&self, index: u64) -> Result<Option<Ref>> {
        let bytes: Option<Option<Vec<u8>>> = self
            .connection
            .query_row(
                "SELECT range_ref FROM range_state WHERE range_index=?1",
                [signed(index)],
                |r| r.get(0),
            )
            .optional()?;
        bytes
            .flatten()
            .map(|bytes| Ref::decode(&bytes).map_err(Into::into))
            .transpose()
    }

    pub fn put_range_ref(&self, index: u64, reference: &Ref) -> Result<()> {
        self.connection.execute("INSERT INTO range_state(range_index,range_ref) VALUES(?1,?2) ON CONFLICT(range_index) DO UPDATE SET range_ref=excluded.range_ref",params![signed(index),reference.encode().as_slice()])?;
        Ok(())
    }

    pub fn newest_writes(&self) -> Result<u64> {
        Ok(unsigned(self.connection.query_row(
            "SELECT newest_writes FROM sync_meta WHERE id=1",
            [],
            |r| r.get(0),
        )?))
    }

    pub fn newest_root(&self) -> Result<Option<centraid_media::sealed::Name>> {
        let bytes: Option<Vec<u8>> =
            self.connection
                .query_row("SELECT newest_root FROM sync_meta WHERE id=1", [], |r| {
                    r.get(0)
                })?;
        bytes.as_deref().map(name_from_bytes).transpose()
    }
}

fn read_blob_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BlobRow> {
    Ok(BlobRow {
        hash: hash_column(r, 0)?,
        size: unsigned(r.get(1)?),
        tier: r.get(2)?,
        must_backup: r.get(3)?,
        forbid_metered: r.get(4)?,
        priority_ts_ms: r.get(5)?,
        gateway_confirmed: r.get(6)?,
        source_kind: r.get(7)?,
        os_locator: r.get(8)?,
        wait_reason: r.get(9)?,
        retry_after_ms: unsigned(r.get(10)?),
        attempts: r.get(11)?,
    })
}

pub(crate) fn install_commit_capture(connection: &Connection) -> crate::error::Result<()> {
    connection.execute_batch(
      "CREATE TEMP TABLE IF NOT EXISTS backup_blob_delta(hash BLOB PRIMARY KEY,size INTEGER) WITHOUT ROWID;
       CREATE TEMP TABLE IF NOT EXISTS backup_dirty_hash(hash BLOB PRIMARY KEY) WITHOUT ROWID;
       CREATE TEMP TABLE IF NOT EXISTS backup_owner_edit(owner_id BLOB PRIMARY KEY) WITHOUT ROWID;",
    )?;
    for (event, value) in [
        ("INSERT", "new.size"),
        ("UPDATE", "new.size"),
        ("DELETE", "NULL"),
    ] {
        let image = if event == "DELETE" { "old" } else { "new" };
        connection.execute_batch(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS backup_blob_{} AFTER {event} ON main.blob BEGIN
             INSERT INTO backup_blob_delta(hash,size) VALUES({image}.hash,{value})
             ON CONFLICT(hash) DO UPDATE SET size=excluded.size;
             INSERT INTO backup_dirty_hash(hash) VALUES({image}.hash) ON CONFLICT(hash) DO NOTHING;
           END;",
            event.to_ascii_lowercase(),
        ))?;
    }
    for (table, column, owner) in crate::backup::files::RENTERS {
        for event in ["INSERT", "UPDATE", "DELETE"] {
            let images = match event {
                "INSERT" => vec!["new"],
                "DELETE" => vec!["old"],
                _ => vec!["old", "new"],
            };
            let body=images.iter().map(|image|format!(
              "INSERT INTO backup_dirty_hash(hash) SELECT {image}.\"{column}\" WHERE {image}.\"{column}\" IS NOT NULL ON CONFLICT(hash) DO NOTHING;
               INSERT INTO backup_owner_edit(owner_id) VALUES({image}.\"{owner}\") ON CONFLICT(owner_id) DO NOTHING;"
            )).collect::<String>();
            connection.execute_batch(&format!("CREATE TEMP TRIGGER IF NOT EXISTS backup_renter_{}_{}_{} AFTER {event} ON main.\"{table}\" BEGIN {body} END;",table,column,event.to_ascii_lowercase()))?;
        }
    }
    for event in ["INSERT", "UPDATE", "DELETE"] {
        let image = if event == "DELETE" { "old" } else { "new" };
        connection.execute_batch(&format!(
          "CREATE TEMP TRIGGER IF NOT EXISTS backup_entity_{} AFTER {event} ON main.entity BEGIN
             INSERT INTO backup_owner_edit(owner_id) VALUES({image}.id) ON CONFLICT(owner_id) DO NOTHING;
           END;",event.to_ascii_lowercase()))?;
        let images = match event {
            "INSERT" => vec!["new"],
            "DELETE" => vec!["old"],
            _ => vec!["old", "new"],
        };
        let body=images.iter().map(|image|format!("INSERT INTO backup_dirty_hash(hash) SELECT {image}.out WHERE {image}.out IS NOT NULL ON CONFLICT(hash) DO NOTHING;")).collect::<String>();
        connection.execute_batch(&format!("CREATE TEMP TRIGGER IF NOT EXISTS backup_derivative_{} AFTER {event} ON main.derivative BEGIN {body} END;",event.to_ascii_lowercase()))?;
    }
    Ok(())
}

pub(crate) fn capture_commit_delta(
    connection: &Connection,
) -> crate::error::Result<CommitBackupDelta> {
    let capture = || -> Result<CommitBackupDelta> {
        let writes = connection
            .query_row("SELECT writes FROM vault WHERE id=1", [], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .map(unsigned)
            .unwrap_or(0);
        let mut out = CommitBackupDelta {
            writes,
            ..CommitBackupDelta::default()
        };
        {
            let mut statement =
                connection.prepare("SELECT hash,size FROM temp.backup_blob_delta ORDER BY hash")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let hash = hash_column(row, 0)?;
                match row.get::<_, Option<i64>>(1)? {
                    Some(size) => out.blobs_added.push((hash, unsigned(size))),
                    None => out.blobs_removed.push(hash),
                }
            }
        }
        {
            let mut statement =
                connection.prepare("SELECT hash FROM temp.backup_dirty_hash ORDER BY hash")?;
            let hashes = statement
                .query_map([], |r| hash_column(r, 0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for hash in hashes {
                out.owners
                    .extend(crate::backup::files::owners_for_hash(connection, &hash)?);
                out.refreshed_hashes.push(hash);
            }
        }
        {
            let mut statement = connection
                .prepare("SELECT owner_id FROM temp.backup_owner_edit ORDER BY owner_id")?;
            let rows = statement.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
            for row in rows {
                out.touched_entities.push(
                    row?.try_into()
                        .map_err(|_| invariant("a changed owner identity is malformed"))?,
                );
            }
        }
        connection.execute_batch("DELETE FROM temp.backup_blob_delta; DELETE FROM temp.backup_dirty_hash; DELETE FROM temp.backup_owner_edit;")?;
        Ok(out)
    };
    capture().map_err(|error| crate::error::VaultError::Invariant {
        context: format!("recording backup changes: {error}"),
    })
}

impl DeviceState {
    pub fn restore_blob_page(
        &self,
        after: Option<(u8, i64, PlaintextHash)>,
        limit: u32,
    ) -> Result<Vec<BlobRow>> {
        let columns = "hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts";
        let mut out = Vec::new();
        if let Some((tier, ts, hash)) = after {
            let mut statement=self.connection.prepare(&format!("SELECT {columns} FROM blob_state WHERE source_kind=2 AND must_backup=1 AND restore_pending=1 AND (tier,-priority_ts_ms,hash)>(?1,?2,?3) ORDER BY tier,-priority_ts_ms,hash LIMIT ?4"))?;
            for row in statement.query_map(
                params![tier, -ts, hash.as_bytes().as_slice(), limit.min(500)],
                read_blob_row,
            )? {
                out.push(row?);
            }
        } else {
            let mut statement=self.connection.prepare(&format!("SELECT {columns} FROM blob_state WHERE source_kind=2 AND must_backup=1 AND restore_pending=1 ORDER BY tier,-priority_ts_ms,hash LIMIT ?1"))?;
            for row in statement.query_map([limit.min(500)], read_blob_row)? {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn eligible_restore_blobs(
        &self,
        photos: bool,
        videos: bool,
        limit: u32,
    ) -> Result<Vec<BlobRow>> {
        let eligibility = match (photos, videos) {
            (_, true) => "",
            (true, false) => "AND (tier=0 OR forbid_metered=0)",
            (false, false) => "AND tier=0",
        };
        let mut stmt = self.connection.prepare(&format!(
            "SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts
             FROM blob_state WHERE source_kind=2 AND must_backup=1 AND restore_pending=1 {eligibility}
             ORDER BY tier,-priority_ts_ms,hash LIMIT ?1",
        ))?;
        Ok(stmt
            .query_map([limit.min(500)], read_blob_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn mark_restore_sources(&self) -> Result<()> {
        self.transaction(|state| {
            state.connection.execute(
                "UPDATE blob_state SET source_kind=2,os_locator=NULL,restore_pending=1",
                [],
            )?;
            state.connection.execute("DELETE FROM local_bytes", [])?;
            Ok(())
        })
    }

    pub fn finish_restore_blob(&self, hash: &PlaintextHash) -> Result<()> {
        self.connection.execute(
            "UPDATE blob_state SET restore_pending=0 WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    pub fn candidate_by_source_key(&self, source_key: &str) -> Result<Option<DiscoveryCandidate>> {
        let Some((origin, external_id)) = source_key.split_once(':') else {
            return Ok(None);
        };
        let Some(bytes) =
            crate::blob::decode_hash(&format!("{origin}00000000000000000000000000000000"))
        else {
            return Ok(None);
        };
        let origin: &[u8] = &bytes[..16];
        let mut statement=self.connection.prepare("SELECT origin_id,external_id,version_token,media_type,is_video,size_hint,taken_at_ms,cloud_only,paired_roles,metadata_json,state,wait_reason,retry_after_ms,attempts FROM discovery_candidate WHERE origin_id=?1 AND external_id=?2")?;
        Ok(statement
            .query_row(params![origin, external_id], read_candidate)
            .optional()?)
    }

    pub fn finish_discovery_part(
        &self,
        source_key: &str,
        version_token: &str,
        role: &str,
        hash: &PlaintextHash,
        len: u64,
    ) -> Result<()> {
        self.transaction(|state| {
            if state.candidate_by_source_key(source_key)?.is_none_or(|candidate|candidate.state!=0||candidate.version_token!=version_token) {return Ok(());}
            state.connection.execute("INSERT INTO discovery_part(source_key,version_token,role,hash,size) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(source_key,version_token,role) DO UPDATE SET hash=excluded.hash,size=excluded.size",params![source_key,version_token,role,hash.as_bytes().as_slice(),signed(len)])?;
            Ok(())
        })
    }

    pub fn discovery_parts(
        &self,
        source_key: &str,
        version_token: &str,
    ) -> Result<Vec<(String, PlaintextHash, u64)>> {
        let mut statement=self.connection.prepare("SELECT role,hash,size FROM discovery_part WHERE source_key=?1 AND version_token=?2 ORDER BY role")?;
        Ok(statement
            .query_map(params![source_key, version_token], |r| {
                Ok((r.get(0)?, hash_column(r, 1)?, unsigned(r.get(2)?)))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn mark_blob_uploaded(&self, hash: &PlaintextHash, size: u64) -> Result<()> {
        self.connection.execute("INSERT INTO blob_state(hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed) VALUES(?1,?2,2,1,0,0,1) ON CONFLICT(hash) DO UPDATE SET gateway_confirmed=1,wait_reason=0,retry_after_ms=0,attempts=0",params![hash.as_bytes().as_slice(),signed(size)])?;
        Ok(())
    }
}

fn read_candidate(r: &rusqlite::Row<'_>) -> rusqlite::Result<DiscoveryCandidate> {
    let origin: Vec<u8> = r.get(0)?;
    Ok(DiscoveryCandidate {
        origin_id: origin.as_slice().try_into().map_err(|_| {
            rusqlite::Error::InvalidColumnType(0, "origin".into(), rusqlite::types::Type::Blob)
        })?,
        external_id: r.get(1)?,
        version_token: r.get(2)?,
        media_type: r.get(3)?,
        is_video: r.get(4)?,
        size_hint: r.get::<_, Option<i64>>(5)?.map(unsigned),
        taken_at_ms: r.get(6)?,
        cloud_only: r.get(7)?,
        paired_roles: r.get(8)?,
        metadata_json: r.get(9)?,
        state: r.get(10)?,
        wait_reason: r.get(11)?,
        retry_after_ms: unsigned(r.get(12)?),
        attempts: r.get(13)?,
    })
}

impl DeviceState {
    pub(super) fn refresh_exclusion_policy(&self) -> Result<()> {
        let hashes: Vec<PlaintextHash> = {
            let mut statement = self
                .connection
                .prepare("SELECT DISTINCT hash FROM blob_owner WHERE is_video=1")?;
            statement
                .query_map([], |r| hash_column(r, 0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for hash in hashes {
            refresh_policy(&self.connection, &hash)?;
        }
        Ok(())
    }

    pub fn discovery_is_edited(&self, source_key: &str, version: &str) -> Result<bool> {
        let Some(candidate) = self.candidate_by_source_key(source_key)? else {
            return Ok(false);
        };
        if candidate.version_token != version {
            return Ok(false);
        }
        let roles: serde_json::Value = serde_json::from_str(&candidate.paired_roles)
            .map_err(|_| invariant("the discovered photo roles are invalid"))?;
        let prefix = format!("{}#r", candidate.external_id);
        Ok(roles.as_array().into_iter().flatten().any(|role| {
            role.get("role").and_then(serde_json::Value::as_str) == Some("camera_original")
                || role
                    .get("os_ref")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|reference| reference.strip_prefix(&prefix))
                    .is_some_and(|stamp| {
                        !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit())
                    })
        }))
    }

    pub fn discovery_sources_for_hash(
        &self,
        hash: &PlaintextHash,
    ) -> Result<Vec<(String, String)>> {
        let mut statement=self.connection.prepare("SELECT source_key,version_token FROM discovery_part WHERE hash=?1 ORDER BY source_key,version_token")?;
        Ok(statement
            .query_map([hash.as_bytes().as_slice()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

impl DeviceState {
    pub fn blob_media_type(&self, hash: &PlaintextHash) -> Result<Option<String>> {
        for predicate in ["AND is_sealed=0 AND owner_kind=7", "AND is_sealed=0", ""] {
            let mut statement = self.connection.prepare(&format!(
                "SELECT media_type FROM blob_owner WHERE hash=?1 {predicate} LIMIT 1"
            ))?;
            if let Some(media_type) = statement
                .query_row([hash.as_bytes().as_slice()], |row| row.get(0))
                .optional()?
            {
                return Ok(Some(media_type));
            }
        }
        Ok(None)
    }

    pub fn ready_os_blobs(&self, limit: u32) -> Result<Vec<BlobRow>> {
        self.ready_os_blobs_ordered(false, limit)
    }

    pub fn ready_os_blobs_ordered(&self, oldest: bool, limit: u32) -> Result<Vec<BlobRow>> {
        let mut statement = self.connection.prepare(if oldest {
            READY_OS_OLDEST_SQL
        } else {
            READY_OS_NEWEST_SQL
        })?;
        Ok(statement
            .query_map([limit.min(500)], read_blob_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn range_index_for_name(&self, name: &centraid_media::sealed::Name) -> Result<Option<u64>> {
        Ok(self.connection.query_row("SELECT range_index FROM range_state WHERE range_ref IS NOT NULL AND substr(range_ref,1,32)=?1 LIMIT 1",[name.as_bytes().as_slice()],|r|r.get::<_,i64>(0)).optional()?.map(unsigned))
    }
}

impl DeviceState {
    pub(super) fn refresh_local_source(&self, hash: &PlaintextHash) -> Result<()> {
        refresh_source(&self.connection, hash)?;
        self.connection.execute(
            "UPDATE blob_state SET wait_reason=0,retry_after_ms=0 WHERE hash=?1",
            [hash.as_bytes().as_slice()],
        )?;
        Ok(())
    }
}

impl DeviceState {
    pub fn confirmed_blob_page(
        &self,
        after: Option<&PlaintextHash>,
        limit: u32,
    ) -> Result<Vec<BlobRow>> {
        let columns = "hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts";
        if let Some(hash) = after {
            let mut statement=self.connection.prepare(&format!("SELECT {columns} FROM blob_state WHERE gateway_confirmed=1 AND hash>?1 ORDER BY hash LIMIT ?2"))?;
            Ok(statement
                .query_map(
                    params![hash.as_bytes().as_slice(), limit.min(500)],
                    read_blob_row,
                )?
                .collect::<rusqlite::Result<_>>()?)
        } else {
            let mut statement = self.connection.prepare(&format!(
                "SELECT {columns} FROM blob_state WHERE gateway_confirmed=1 ORDER BY hash LIMIT ?1"
            ))?;
            Ok(statement
                .query_map([limit.min(500)], read_blob_row)?
                .collect::<rusqlite::Result<_>>()?)
        }
    }

    pub fn confirmed_blob_at_or_after(&self, hash: &PlaintextHash) -> Result<Option<BlobRow>> {
        let mut statement=self.connection.prepare("SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE gateway_confirmed=1 AND hash>=?1 ORDER BY hash LIMIT 1")?;
        Ok(statement
            .query_row([hash.as_bytes().as_slice()], read_blob_row)
            .optional()?)
    }

    pub fn confirmed_object_count(&self) -> Result<u64> {
        Ok(unsigned(self.connection.query_row("SELECT COALESCE(sum(max(1,(size+4194303)/4194304)+(size>4194304)),0) FROM blob_state WHERE gateway_confirmed=1",[],|r|r.get(0))?))
    }
}

impl DeviceState {
    pub fn photo_owner_for_hash(&self, hash: &PlaintextHash) -> Result<Option<[u8; 16]>> {
        let owner:Option<Vec<u8>>=self.connection.query_row("SELECT owner_id FROM blob_owner WHERE hash=?1 AND owner_kind=2 ORDER BY owner_id,slot LIMIT 1",[hash.as_bytes().as_slice()],|r|r.get(0)).optional()?;
        owner
            .map(|v| {
                v.try_into()
                    .map_err(|_| invariant("a photo owner id is malformed"))
            })
            .transpose()
    }

    pub fn owner_blobs(
        &self,
        owner: &[u8; 16],
    ) -> Result<Vec<(PlaintextHash, u64, String, String)>> {
        let mut statement=self.connection.prepare("SELECT o.hash,b.size,o.media_type,o.slot FROM blob_owner o JOIN blob_state b ON b.hash=o.hash WHERE o.owner_id=?1 ORDER BY o.slot,o.hash")?;
        Ok(statement
            .query_map([owner.as_slice()], |r| {
                Ok((
                    hash_column(r, 0)?,
                    unsigned(r.get(1)?),
                    r.get(2)?,
                    r.get(3)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Page native items by the prefix before the first '#' so a Live Photo
    /// and all its versions stay together even across page boundaries.
    pub fn checked_os_items_after(&self, after: &str, limit: u32) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare_cached(CHECKED_OS_ITEMS_SQL)?;
        Ok(statement
            .query_map(params![after, limit.min(500)], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn local_os_item(&self, item: &str) -> Result<Vec<super::LocalBytes>> {
        let start = format!("{item}#");
        let end = format!("{item}$");
        let mut statement = self.connection.prepare("SELECT hash,source,ref,edited FROM local_bytes WHERE source='os' AND ref=?1 UNION ALL SELECT hash,source,ref,edited FROM local_bytes WHERE source='os' AND ref>=?2 AND ref<?3")?;
        Ok(statement
            .query_map(params![item, start, end], Self::local_from)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn os_refs_after(&self, after: &str, limit: u32) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT reference FROM (
                SELECT ref AS reference FROM (SELECT ref FROM local_bytes WHERE source='os' AND ref>?1 ORDER BY ref LIMIT 1)
                UNION ALL
                SELECT external_id FROM (SELECT external_id FROM discovery_candidate
                  WHERE origin_id=?2 AND state=0 AND external_id>?1 ORDER BY external_id LIMIT 1)
             ) ORDER BY reference LIMIT 1",
        )?;
        let origin = blake3::hash(b"camera-roll");
        let origin_id = &origin.as_bytes()[..16];
        let mut refs = Vec::with_capacity(limit.min(500) as usize);
        let mut cursor = after.to_owned();
        for _ in 0..limit.min(500) {
            let next: Option<String> = statement
                .query_row(params![cursor, origin_id], |row| row.get(0))
                .optional()?;
            let Some(next) = next else { break };
            cursor.clone_from(&next);
            refs.push(next);
        }
        Ok(refs)
    }

    pub fn latest_local_for_ref(&self, reference: &str) -> Result<Option<super::LocalBytes>> {
        Ok(self.connection.query_row("SELECT hash,source,ref,edited FROM local_bytes WHERE source='os' AND ref=?1 ORDER BY seq DESC LIMIT 1",[reference],Self::local_from).optional()?)
    }
}

impl DeviceState {
    pub fn retry_discovery_candidates(&self, now_ms: u64, unmetered: bool) -> Result<()> {
        let waiting: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM discovery_candidate WHERE state=0 AND retry_after_ms>0 AND retry_after_ms<=?1)
                 OR (?2 AND EXISTS(SELECT 1 FROM discovery_candidate WHERE state=0 AND wait_reason=2))",
            params![signed(now_ms), unmetered],
            |row| row.get(0),
        )?;
        if !waiting {
            return Ok(());
        }
        self.connection.execute(
            "UPDATE discovery_candidate SET wait_reason=0,retry_after_ms=0
             WHERE state=0 AND retry_after_ms>0 AND retry_after_ms<=?1",
            [signed(now_ms)],
        )?;
        if unmetered {
            self.connection.execute(
                "UPDATE discovery_candidate SET wait_reason=0,retry_after_ms=0 WHERE state=0 AND wait_reason=2",
                [],
            )?;
        }
        Ok(())
    }
}

impl DeviceState {
    pub fn note_pending_ingest_name(
        &self,
        source_key: &str,
        name: &centraid_media::sealed::Name,
        now_ms: i64,
    ) -> Result<()> {
        if !store_source_exists(&self.connection, source_key)? {
            return Ok(());
        }
        self.connection.execute("INSERT INTO ingest_pending_name(name,source_key,updated_at_ms) VALUES(?1,?2,?3) ON CONFLICT(name,source_key) DO UPDATE SET updated_at_ms=excluded.updated_at_ms,vault_writes=NULL",params![name.as_bytes().as_slice(),source_key,now_ms])?;
        Ok(())
    }

    pub fn note_pending_ingest_names(
        &self,
        source_key: &str,
        names: &[centraid_media::sealed::Name],
        now_ms: i64,
    ) -> Result<()> {
        if names.len() > super::super::store::NAMES_PER_CALL {
            return Err(invariant("an ingest-name batch is too large"));
        }
        self.transaction(|state| {
            for name in names {
                state.note_pending_ingest_name(source_key, name, now_ms)?;
            }
            Ok(())
        })
    }

    pub fn clear_pending_ingest_names(&self, source_key: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM ingest_pending_name WHERE source_key=?1",
            [source_key],
        )?;
        Ok(())
    }
}

impl DeviceState {
    pub fn photo_owners_for_hash(&self, hash: &PlaintextHash) -> Result<Vec<[u8; 16]>> {
        let mut statement=self.connection.prepare("SELECT DISTINCT owner_id FROM blob_owner WHERE hash=?1 AND owner_kind=2 ORDER BY owner_id")?;
        let owners = statement
            .query_map([hash.as_bytes().as_slice()], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        owners
            .into_iter()
            .map(|owner| {
                owner
                    .try_into()
                    .map_err(|_| invariant("a photo owner id is malformed"))
            })
            .collect()
    }
}

impl DeviceState {
    pub fn commit_pending_ingest(&self, source_key: &str, writes: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE ingest_pending_name SET vault_writes=?2 WHERE source_key=?1",
            params![source_key, signed(writes)],
        )?;
        Ok(())
    }
}

impl DeviceState {
    pub fn mark_bytestore_missing(&self, hash: &PlaintextHash) -> Result<()> {
        self.transaction(|state| {
            state.connection.execute("DELETE FROM local_bytes WHERE hash=?1 AND source='store'",[hash.as_bytes().as_slice()])?;
            state.refresh_local_source(hash)?;
            state.connection.execute("UPDATE blob_state SET wait_reason=CASE WHEN source_kind=1 THEN 4 ELSE 5 END,retry_after_ms=0 WHERE hash=?1",[hash.as_bytes().as_slice()])?;
            Ok(())
        })
    }
}

impl DeviceState {
    pub fn refresh_transfer_conditions(
        &self,
        policy: crate::backup::engine::Policy,
        public_relay: bool,
    ) -> Result<()> {
        type Conditions = (
            Option<bool>,
            Option<bool>,
            Option<bool>,
            Option<bool>,
            Option<bool>,
        );
        let prior:Conditions=self.connection.query_row("SELECT policy_metered,policy_photos_cellular,policy_public_relay,policy_manual,policy_asked FROM sync_meta WHERE id=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        let metered = policy.link == crate::backup::engine::Link::Metered;
        if prior
            == (
                Some(metered),
                Some(policy.photos_on_cellular),
                Some(public_relay),
                Some(policy.manual),
                Some(policy.asked),
            )
        {
            return Ok(());
        }
        self.transaction(|state| {
            state.connection.execute("UPDATE blob_state SET wait_reason=0,retry_after_ms=0 WHERE wait_reason IN(10,11)",[])?;
            state.connection.execute("UPDATE sync_meta SET policy_metered=?1,policy_photos_cellular=?2,policy_public_relay=?3,policy_manual=?4,policy_asked=?5 WHERE id=1",params![metered,policy.photos_on_cellular,public_relay,policy.manual,policy.asked])?;
            Ok(())
        })
    }
}

impl DeviceState {
    pub fn set_readback_ms(&self, gateway_id: &str, now_ms: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE gateway SET readback_ms=?2 WHERE gateway_id=?1",
            params![gateway_id, signed(now_ms)],
        )?;
        Ok(())
    }
}

impl DeviceState {
    fn discovery_source_keys(&self, origin: &[u8; 16], external_id: &str) -> Result<Vec<String>> {
        let source_key = format!("{}:{external_id}", hex::encode(origin));
        let paired: Option<String> = self.connection.query_row(
            "SELECT paired_roles FROM discovery_candidate WHERE origin_id=?1 AND external_id=?2",
            params![origin.as_slice(), external_id], |row| row.get(0),
        ).optional()?;
        let mut roles = BTreeSet::from(["original".to_owned(), "thumb".to_owned()]);
        if let Some(paired) = paired
            && let Ok(serde_json::Value::Array(paired)) = serde_json::from_str(&paired)
        {
            for part in paired {
                if let Some(role) = part.get("role").and_then(serde_json::Value::as_str) {
                    roles.insert(role.to_owned());
                }
            }
        }
        let mut statement = self
            .connection
            .prepare("SELECT DISTINCT role FROM discovery_part WHERE source_key=?1")?;
        for role in statement.query_map([&source_key], |row| row.get::<_, String>(0))? {
            roles.insert(role?);
        }
        let mut sources = vec![source_key.clone()];
        sources.extend(roles.into_iter().map(|role| format!("{source_key}#{role}")));
        Ok(sources)
    }

    pub fn pending_discovery_ids(&self, origin: &[u8; 16]) -> Result<Vec<String>> {
        let mut stmt = self.connection.prepare(
            "SELECT external_id FROM discovery_candidate WHERE origin_id=?1 AND state=0 ORDER BY external_id LIMIT 500",
        )?;
        Ok(stmt
            .query_map([origin.as_slice()], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn cancel_discovery_candidate(&self, origin: &[u8; 16], external_id: &str) -> Result<()> {
        self.transaction(|state| {
            for source in state.discovery_source_keys(origin, external_id)? {
                state
                    .connection
                    .execute("DELETE FROM partial_ingest WHERE source_key=?1", [&source])?;
                state.connection.execute(
                    "DELETE FROM ingest_pending_name WHERE source_key=?1",
                    [&source],
                )?;
                state
                    .connection
                    .execute("DELETE FROM native_pause WHERE source_key=?1", [&source])?;
            }
            let source_key = format!("{}:{external_id}", hex::encode(origin));
            state.connection.execute(
                "DELETE FROM discovery_part WHERE source_key=?1",
                [&source_key],
            )?;
            state.connection.execute(
                "DELETE FROM discovery_candidate WHERE origin_id=?1 AND external_id=?2",
                params![origin.as_slice(), external_id],
            )?;
            Ok(())
        })
    }

    pub fn commit_discovery_candidate(
        &self,
        origin: &[u8; 16],
        external_id: &str,
        version_token: &str,
        writes: u64,
    ) -> Result<bool> {
        self.transaction(|state| {
            let changed = state.connection.execute(
                "UPDATE discovery_candidate SET state=1,wait_reason=0,retry_after_ms=0 WHERE origin_id=?1 AND external_id=?2 AND version_token=?3 AND state=0",
                params![origin.as_slice(), external_id, version_token],
            )?;
            if changed == 0 { return Ok(false); }
            for source in state.discovery_source_keys(origin, external_id)? {
                state.commit_pending_ingest(&source, writes)?;
            }
            Ok(true)
        })
    }

    pub fn set_discovery_metadata(
        &self,
        origin: &[u8; 16],
        external_id: &str,
        version_token: &str,
        metadata_json: &str,
    ) -> Result<bool> {
        Ok(self.connection.execute(
            "UPDATE discovery_candidate SET metadata_json=?4 WHERE origin_id=?1 AND external_id=?2 AND version_token=?3 AND state=0",
            params![origin.as_slice(), external_id, version_token, metadata_json],
        )? == 1)
    }
}

impl DeviceState {
    pub fn blob_page(&self, after: Option<&PlaintextHash>, limit: u32) -> Result<Vec<BlobRow>> {
        let columns = "hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts";
        if let Some(after) = after {
            let mut statement = self.connection.prepare(&format!(
                "SELECT {columns} FROM blob_state WHERE hash>?1 ORDER BY hash LIMIT ?2"
            ))?;
            Ok(statement
                .query_map(
                    params![after.as_bytes().as_slice(), limit.min(500)],
                    read_blob_row,
                )?
                .collect::<rusqlite::Result<_>>()?)
        } else {
            let mut statement = self.connection.prepare(&format!(
                "SELECT {columns} FROM blob_state ORDER BY hash LIMIT ?1"
            ))?;
            Ok(statement
                .query_map([limit.min(500)], read_blob_row)?
                .collect::<rusqlite::Result<_>>()?)
        }
    }
}

fn bounded_blob(
    row: &rusqlite::Row<'_>,
    index: usize,
    max_bytes: usize,
) -> rusqlite::Result<Vec<u8>> {
    match row.get_ref(index)? {
        rusqlite::types::ValueRef::Blob(bytes) if bytes.len() <= max_bytes => Ok(bytes.to_vec()),
        rusqlite::types::ValueRef::Blob(_) => Err(rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Blob,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "backup metadata exceeds its bound",
            )),
        )),
        value => Err(rusqlite::Error::InvalidColumnType(
            index,
            "backup metadata".into(),
            value.data_type(),
        )),
    }
}

pub const EXCLUDED_UNASKED_SQL: &str = "SELECT hash,size FROM blob_state
 WHERE source_kind=2 AND restore_pending=1 AND must_backup=0 AND gateway_confirmed=0 AND attempts=0 AND tier>0 ORDER BY hash LIMIT 500";
pub const EXCLUDED_UNASKED_PAGE: usize = 500;
// Group the unconfirmed parts before joining their primary so a Live Photo
// with a RAW companion loses one credit even when both parts are missing.
// A missing primary is already in ABSENT_TIERS_SQL.
const INCOMPLETE_PHOTOS_SQL: &str = "SELECT b.tier,
 count(*) FILTER(WHERE b.gateway_confirmed=1),
 count(*) FILTER(WHERE p.absent AND NOT (b.gateway_confirmed=0 AND b.source_kind=2 AND b.wait_reason=5))
 FROM (
  SELECT o.owner_id,max(s.source_kind=2 AND s.wait_reason=5) AS absent
  FROM blob_owner o CROSS JOIN blob_state s ON s.hash=o.hash
  WHERE o.owner_kind=2 AND o.slot IN ('motion','companion')
    AND s.gateway_confirmed=0 AND s.must_backup=1
  GROUP BY o.owner_id
 ) p
 JOIN blob_owner o ON o.owner_id=p.owner_id AND o.slot='blob' AND o.owner_kind=2
 JOIN blob_state b ON b.hash=o.hash AND b.must_backup=1
 GROUP BY b.tier";
pub const ABSENT_TIERS_SQL: &str =
    "SELECT tier,sum(must_backup),sum(size*must_backup),sum(photos*must_backup),sum(forbid_metered*must_backup),
 sum(1-must_backup),sum(size*(1-must_backup)) FROM blob_state
 WHERE gateway_confirmed=0 AND source_kind=2 AND wait_reason=5 GROUP BY tier";
pub const ABSENT_PHOTOS_SQL: &str = "SELECT count(*) FILTER(WHERE video=0),count(*) FILTER(WHERE video=1) FROM
 (SELECT max(o.is_video AND o.slot='blob') video FROM blob_state b JOIN blob_owner o ON o.hash=b.hash AND o.owner_kind=2
  WHERE b.gateway_confirmed=0 AND b.source_kind=2 AND b.wait_reason=5 AND b.tier>0 GROUP BY o.owner_id)";
pub const ABSENT_FILES_SQL: &str = "SELECT count(*) FROM blob_state b
 WHERE b.gateway_confirmed=0 AND b.source_kind=2 AND b.wait_reason=5 AND b.tier>0
 AND NOT EXISTS(SELECT 1 FROM blob_owner o WHERE o.hash=b.hash AND o.owner_kind=2)";
pub const DISCOVERY_READY_NEWEST_SQL: &str = "SELECT origin_id,external_id,version_token,media_type,is_video,size_hint,taken_at_ms,cloud_only,paired_roles,metadata_json,state,wait_reason,retry_after_ms,attempts FROM discovery_candidate WHERE state=0 AND wait_reason=0 ORDER BY taken_at_ms DESC,origin_id,external_id LIMIT ?1";
pub const DISCOVERY_READY_OLDEST_SQL: &str = "SELECT origin_id,external_id,version_token,media_type,is_video,size_hint,taken_at_ms,cloud_only,paired_roles,metadata_json,state,wait_reason,retry_after_ms,attempts FROM discovery_candidate WHERE state=0 AND wait_reason=0 ORDER BY taken_at_ms ASC,origin_id DESC,external_id DESC LIMIT ?1";
pub const READY_OS_NEWEST_SQL: &str = "SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason IN(0,4) AND source_kind=1 AND (EXISTS(SELECT 1 FROM blob_owner WHERE blob_owner.hash=blob_state.hash) OR NOT EXISTS(SELECT 1 FROM discovery_part WHERE discovery_part.hash=blob_state.hash)) ORDER BY tier,priority_ts_ms DESC,hash LIMIT ?1";
pub const READY_OS_OLDEST_SQL: &str = "SELECT hash,size,tier,must_backup,forbid_metered,priority_ts_ms,gateway_confirmed,source_kind,os_locator,wait_reason,retry_after_ms,attempts FROM blob_state WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason IN(0,4) AND source_kind=1 AND (EXISTS(SELECT 1 FROM blob_owner WHERE blob_owner.hash=blob_state.hash) OR NOT EXISTS(SELECT 1 FROM discovery_part WHERE discovery_part.hash=blob_state.hash)) ORDER BY tier,priority_ts_ms ASC,hash DESC LIMIT ?1";

impl DeviceState {
    pub fn check_inventory(vault: &Vault, exclude_videos: bool) -> Result<Self> {
        let state = Self::open_beside(vault.path())?;
        {
            let connection = vault.connection();
            connection.pragma_update(None, "temp_store", "FILE")?;
            connection.pragma_update(None, "cache_size", -256_i64)?;
            connection.pragma_update(Some("temp"), "cache_size", -128_i64)?;
        }
        state.connection.pragma_update(None, "temp_store", "FILE")?;
        state
            .connection
            .pragma_update(None, "cache_size", -256_i64)?;
        state
            .connection
            .pragma_update(Some("temp"), "cache_size", -128_i64)?;
        state.set_exclude_videos(exclude_videos)?;
        vault.read(|connection| Ok(state.reconcile_on_force(connection, true)))??;
        state
            .connection
            .execute("DROP TABLE temp.reconcile_seen", [])?;
        Ok(state)
    }
}

fn bounded_hashes(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Vec<PlaintextHash>> {
    let value = row.get_ref(index)?;
    let rusqlite::types::ValueRef::Blob(bytes) = value else {
        return Err(rusqlite::Error::InvalidColumnType(
            index,
            "chunk hashes".into(),
            value.data_type(),
        ));
    };
    hashes_from(bytes).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Blob,
            Box::new(error),
        )
    })
}

impl DeviceState {
    pub fn put_native_pause(
        &self,
        source_key: &str,
        version_token: &str,
        hashes: &[PlaintextHash],
        now_ms: i64,
    ) -> Result<()> {
        if hashes.len() > centraid_media::sealed::MAX_MANIFEST_CHUNKS {
            return Err(invariant("a paused source has too many chunk hashes"));
        }
        let _memory = super::super::content::MemoryBudget::acquire(METADATA_IO_BYTES)?;
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("INSERT INTO native_pause(source_key,version_token,chunk_hashes,touched_at_ms) VALUES(?1,?2,?3,?4) ON CONFLICT(source_key,version_token) DO UPDATE SET chunk_hashes=excluded.chunk_hashes,touched_at_ms=excluded.touched_at_ms", params![source_key,version_token,rusqlite::blob::ZeroBlob(u64::try_from(hashes.len()*32).map_err(|_| invariant("a chunk roster length overflows"))?),now_ms])?;
        let rowid = tx.query_row(
            "SELECT rowid FROM native_pause WHERE source_key=?1 AND version_token=?2",
            params![source_key, version_token],
            |row| row.get(0),
        )?;
        write_hashes(&tx, "native_pause", rowid, hashes)?;
        tx.execute("DELETE FROM native_pause WHERE (source_key,version_token) IN(SELECT source_key,version_token FROM native_pause ORDER BY touched_at_ms,source_key,version_token LIMIT max(0,(SELECT count(*) FROM native_pause)-64))", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn native_pause_budgeted(
        &self,
        source_key: &str,
        version_token: &str,
    ) -> Result<Option<(Vec<PlaintextHash>, super::super::content::MemoryBudget)>> {
        let tx = self.connection.unchecked_transaction()?;
        let bytes: Option<i64> = tx.query_row("SELECT length(chunk_hashes) FROM native_pause WHERE source_key=?1 AND version_token=?2", params![source_key,version_token], |row| row.get(0)).optional()?;
        let Some(bytes) = bytes else {
            tx.commit()?;
            return Ok(None);
        };
        let bytes =
            usize::try_from(bytes).map_err(|_| invariant("a paused hash length is negative"))?;
        if bytes > centraid_media::sealed::MAX_MANIFEST_CHUNKS * 32 {
            return Err(invariant("a paused source exceeds its metadata bound"));
        }
        let mut memory = super::super::content::MemoryBudget::acquire(2 * bytes)?;
        let hashes = tx.query_row(
            "SELECT chunk_hashes FROM native_pause WHERE source_key=?1 AND version_token=?2",
            params![source_key, version_token],
            |row| bounded_hashes(row, 0),
        )?;
        memory.resize(hashes.capacity() * 32)?;
        tx.commit()?;
        Ok(Some((hashes, memory)))
    }

    pub fn remove_native_pause(&self, source_key: &str, version_token: &str) -> Result<()> {
        let held: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM native_pause WHERE source_key=?1 AND version_token=?2)",
            params![source_key, version_token],
            |row| row.get(0),
        )?;
        if !held {
            return Ok(());
        }
        self.connection.execute(
            "DELETE FROM native_pause WHERE source_key=?1 AND version_token=?2",
            params![source_key, version_token],
        )?;
        Ok(())
    }
}

const METADATA_WINDOW_BYTES: usize = 64 * 1024;
const METADATA_IO_BYTES: usize = 512 * 1024 + METADATA_WINDOW_BYTES;

fn write_hashes(
    connection: &Connection,
    table: &str,
    rowid: i64,
    hashes: &[PlaintextHash],
) -> Result<()> {
    let mut blob = connection.blob_open(rusqlite::MAIN_DB, table, "chunk_hashes", rowid, false)?;
    let mut bytes = [0_u8; METADATA_WINDOW_BYTES];
    for hashes in hashes.chunks(METADATA_WINDOW_BYTES / 32) {
        for (out, hash) in bytes.chunks_exact_mut(32).zip(hashes) {
            out.copy_from_slice(hash.as_bytes());
        }
        blob.write_all(&bytes[..hashes.len() * 32])?;
    }
    drop(blob);
    Ok(())
}

fn read_library_schedule(connection: &Connection) -> Result<LibrarySchedule> {
    Ok(connection.query_row("SELECT library_oldest,library_newest_credit,library_oldest_credit FROM sync_meta WHERE id=1", [], |row| Ok(LibrarySchedule { oldest:row.get(0)?,newest_credit:row.get(1)?,oldest_credit:row.get(2)? }))?)
}

fn normalize_library_schedule(schedule: &mut LibrarySchedule) {
    for _ in 0..2 {
        let (credit, quantum) = if schedule.oldest {
            (
                &mut schedule.oldest_credit,
                super::super::engine::OLDEST_QUANTUM_BYTES,
            )
        } else {
            (
                &mut schedule.newest_credit,
                super::super::engine::NEWEST_QUANTUM_BYTES,
            )
        };
        if *credit > 0 {
            break;
        }
        *credit = credit.saturating_add(quantum as i64);
        schedule.oldest = !schedule.oldest;
    }
}

fn write_library_schedule(connection: &Connection, schedule: &LibrarySchedule) -> Result<()> {
    connection.execute("UPDATE sync_meta SET library_oldest=?1,library_newest_credit=?2,library_oldest_credit=?3 WHERE id=1", params![schedule.oldest,schedule.newest_credit,schedule.oldest_credit])?;
    Ok(())
}

impl DeviceState {
    pub fn library_schedule(&self) -> Result<LibrarySchedule> {
        let schedule = read_library_schedule(&self.connection)?;
        if if schedule.oldest {
            schedule.oldest_credit > 0
        } else {
            schedule.newest_credit > 0
        } {
            return Ok(schedule);
        }
        self.refill_library()
    }

    pub fn refill_library(&self) -> Result<LibrarySchedule> {
        self.transaction(|state| {
            let mut schedule = read_library_schedule(&state.connection)?;
            normalize_library_schedule(&mut schedule);
            write_library_schedule(&state.connection, &schedule)?;
            Ok(schedule)
        })
    }

    pub fn charge_library(&self, oldest: bool, bytes: u64) -> Result<LibrarySchedule> {
        if bytes > super::super::engine::BUNDLE_TARGET_BYTES {
            return Err(invariant("a library charge exceeds one media bundle"));
        }
        if bytes == 0 {
            return self.library_schedule();
        }
        self.transaction(|state| {
            let mut schedule = read_library_schedule(&state.connection)?;
            let credit = if oldest {
                &mut schedule.oldest_credit
            } else {
                &mut schedule.newest_credit
            };
            *credit = credit.saturating_sub(bytes as i64);
            normalize_library_schedule(&mut schedule);
            write_library_schedule(&state.connection, &schedule)?;
            Ok(schedule)
        })
    }

    pub fn force_fresh_small(&self, bytes: u64) -> Result<LibrarySchedule> {
        if bytes > centraid_media::sealed::CHUNK_BYTES as u64 {
            return Err(invariant("a fresh small library charge exceeds one chunk"));
        }
        self.charge_library(false, bytes)
    }
}

impl DeviceState {
    pub fn pinned_checkpoint_page(
        &self,
        gateway_id: &str,
        after: Option<&centraid_media::sealed::Name>,
        limit: u32,
    ) -> Result<Vec<centraid_media::sealed::Name>> {
        let mut out = Vec::new();
        let mut statement=self.connection.prepare(if after.is_some() {"SELECT root_name FROM pinned_checkpoint WHERE gateway_id=?1 AND root_name>?2 ORDER BY root_name LIMIT ?3"} else {"SELECT root_name FROM pinned_checkpoint WHERE gateway_id=?1 ORDER BY root_name LIMIT ?3"})?;
        let mut rows = statement.query(params![
            gateway_id,
            after.map(|name| name.as_bytes().as_slice()),
            limit.min(500)
        ])?;
        while let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(0)?;
            out.push(name_from_bytes(&bytes)?);
        }
        Ok(out)
    }
}

/// A pass, a photograph on its way out and a records flush each read the catalog, and each read
/// saved by one makes the others ask again.
const CATALOG_READS: usize = 8;

impl DeviceState {
    pub fn observe_gateway_store(
        &self,
        store: &dyn crate::backup::store::Store,
        incarnation: &[u8; 16],
    ) -> Result<bool> {
        for _ in 0..CATALOG_READS {
            if let Some(changed) = self.observe_catalog(store, incarnation)? {
                return Ok(changed);
            }
        }
        Err(invariant("the gateway changed during catalog verification"))
    }

    /// `None` when another reading was saved while this one was asked for: this one is dropped.
    fn observe_catalog(
        &self,
        store: &dyn crate::backup::store::Store,
        incarnation: &[u8; 16],
    ) -> Result<Option<bool>> {
        use centraid_gateway::rules::{
            ids::{Digest, Incarnation},
            wire::CatalogVersion,
        };
        type SavedCatalog = (Option<Vec<u8>>, u64, Option<Vec<u8>>, Option<Vec<u8>>);
        let read_saved = |state: &Self| -> Result<SavedCatalog> {
            Ok(state.connection.query_row(
                "SELECT catalog_id,catalog_sequence,catalog_hash,incarnation FROM gateway WHERE gateway_id=?1",
                [store.gateway_id()],
                |r| Ok((r.get(0)?, unsigned(r.get(1)?), r.get(2)?, r.get(3)?)),
            )?)
        };
        let saved = read_saved(self)?;
        let known = match (&saved.0, saved.1, &saved.2) {
            (Some(id), sequence, Some(hash)) => Some(CatalogVersion {
                id: Incarnation::from_bytes(
                    id.as_slice()
                        .try_into()
                        .map_err(|_| invariant("a saved catalog identity is invalid"))?,
                ),
                sequence,
                hash: Digest::from_bytes(
                    hash.as_slice()
                        .try_into()
                        .map_err(|_| invariant("a saved catalog hash is invalid"))?,
                ),
            }),
            _ => None,
        };
        let Some(view) = store.catalog(known)? else {
            return self
                .observe_gateway_incarnation(store.gateway_id(), incarnation)
                .map(Some);
        };
        self.transaction(|state| {
            if read_saved(state)? != saved {
                return Ok(None);
            }
            let changed=if known.is_some() && view.agrees {
                state.connection.execute("UPDATE gateway SET incarnation=?2 WHERE gateway_id=?1",params![store.gateway_id(),incarnation.as_slice()])?;
                false
            } else {
                let changed=state.observe_gateway_incarnation(store.gateway_id(),incarnation)?;
                if known.is_some() && !view.agrees {
                    state.withdraw(store.gateway_id())?;
                    true
                } else {changed}
            };
            state.connection.execute("UPDATE gateway SET catalog_id=?2,catalog_sequence=?3,catalog_hash=?4 WHERE gateway_id=?1",
                params![store.gateway_id(),view.version.id.as_bytes(),signed(view.version.sequence),view.version.hash.as_bytes()])?;
            Ok(Some(changed))
        })
    }

    pub fn observe_gateway_incarnation(
        &self,
        gateway_id: &str,
        incarnation: &[u8; 16],
    ) -> Result<bool> {
        let changed=self.transaction(|state| {
            let previous:Option<Vec<u8>>=state.connection.query_row("SELECT incarnation FROM gateway WHERE gateway_id=?1",[gateway_id],|row|row.get(0))?;
            let changed=previous.as_deref().is_some_and(|previous|previous!=incarnation.as_slice());
            if changed {
                state.connection.execute("UPDATE gateway SET incarnation_conf=COALESCE(conf,incarnation_conf) WHERE gateway_id=?1",[gateway_id])?;
                state.withdraw(gateway_id)?;
                state.connection.execute("UPDATE gateway SET incarnation=?2,readback_ms=0,collected_ms=0,checked_ms=NULL,checked_head=NULL,checked_bytes=0 WHERE gateway_id=?1",params![gateway_id,incarnation.as_slice()])?;
            } else if previous.is_none() {
                state.connection.execute("UPDATE gateway SET incarnation=?2 WHERE gateway_id=?1",params![gateway_id,incarnation.as_slice()])?;
            }
            Ok(changed)
        })?;
        if changed {
            let scope = witness_scope(self.path());
            if let Ok(mut witnesses) = CHECKPOINT_WITNESSES.lock() {
                witnesses.retain(|entry| entry.0 != scope);
            }
        }
        Ok(changed)
    }
}

impl DeviceState {
    pub fn mark_blob_uploaded_at_incarnation(
        &self,
        gateway_id: &str,
        incarnation: &[u8; 16],
        hash: &PlaintextHash,
        size: u64,
    ) -> Result<bool> {
        self.transaction(|state| {
            let matches = state
                .connection
                .query_row(
                    "SELECT incarnation=?2 FROM gateway WHERE gateway_id=?1",
                    params![gateway_id, incarnation.as_slice()],
                    |row| row.get::<_, Option<bool>>(0),
                )
                .optional()?
                .flatten()
                .unwrap_or(false);
            if !matches {
                return Ok(false);
            }
            state.mark_blob_uploaded(hash, size)?;
            Ok(true)
        })
    }

    pub fn mark_blob_confirmed_at_incarnation(
        &self,
        gateway_id: &str,
        incarnation: &[u8; 16],
        hash: &PlaintextHash,
    ) -> Result<bool> {
        self.transaction(|state| {
            let matches=state.connection.query_row("SELECT incarnation=?2 FROM gateway WHERE gateway_id=?1",params![gateway_id,incarnation.as_slice()],|row|row.get::<_,Option<bool>>(0)).optional()?.flatten().unwrap_or(false);
            if !matches {return Ok(false);}
            Ok(state.connection.execute("UPDATE blob_state SET gateway_confirmed=1,wait_reason=0,retry_after_ms=0,attempts=0 WHERE hash=?1",[hash.as_bytes().as_slice()])?!=0)
        })
    }
}

impl DeviceState {
    pub fn incarnation_checkpoint(
        &self,
        gateway_id: &str,
    ) -> Result<Option<centraid_media::sealed::Name>> {
        let bytes: Option<Vec<u8>> = self
            .connection
            .query_row(
                "SELECT incarnation_conf FROM gateway WHERE gateway_id=?1",
                [gateway_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        bytes.as_deref().map(name_from_bytes).transpose()
    }
}

impl DeviceState {
    pub fn observe_incarnation_head(
        &self,
        gateway_id: &str,
        head: Option<&crate::backup::store::Head>,
    ) -> Result<()> {
        let Some(previous) = self.incarnation_checkpoint(gateway_id)? else {
            return Ok(());
        };
        if head.is_some_and(|head| head.name == previous) {
            return Ok(());
        }
        let gateway = self
            .gateway(gateway_id)?
            .ok_or_else(|| invariant("a restart checkpoint has no paired gateway"))?;
        if head
            .is_none_or(|head| (head.epoch, head.generation) <= (gateway.epoch, gateway.generation))
        {
            self.set_regressed(gateway_id, true)?;
        }
        Ok(())
    }
}
