use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use centraid_media::sealed::{self, BackupKeys, Name, PlaintextHash, RecordsRef};
use rusqlite::OptionalExtension;

use super::store::{Store, StoreError};
use super::tree::{self, BlobSetItem, Node, NodeSource, RANGE_BYTES, RangeBranch, Root};
use super::{PlaneError, Result, invariant};
use crate::migrations::{LADDER, Migration};

const RANGE_BATCH_SIZE: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    #[error(
        "this backup was made by a newer version (schema rung {found}; this version reads up to {supported}): update to restore it"
    )]
    NewerBuild { found: i64, supported: i64 },
    #[error("the restored file's tables are not rung {rung}'s: found {found}, expected {expected}")]
    SchemaMismatch {
        rung: i64,
        found: String,
        expected: String,
    },
    #[error("this backup is of an earlier model of the vault, which this version does not read")]
    EarlierModel,
    #[error(transparent)]
    Plane(#[from] PlaneError),
}
impl From<StoreError> for RestoreError {
    fn from(e: StoreError) -> Self {
        Self::Plane(e.into())
    }
}
impl From<rusqlite::Error> for RestoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Plane(e.into())
    }
}
impl From<std::io::Error> for RestoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Plane(e.into())
    }
}
fn rung_file(
    ladder: &[Migration],
    version: i64,
) -> std::result::Result<rusqlite::Connection, RestoreError> {
    let c = rusqlite::Connection::open_in_memory()?;
    let mut reached = 0;
    for rung in ladder.iter().filter(|r| r.version <= version) {
        c.execute_batch(rung.sql)?;
        if let Some(step) = rung.step {
            step(&c).map_err(|error| {
                RestoreError::Plane(invariant(format!(
                    "migration {} `{}` step failed: {error}",
                    rung.version, rung.name
                )))
            })?;
        }
        reached = rung.version;
    }
    if reached != version || version < 1 {
        return Err(RestoreError::SchemaMismatch {
            rung: version,
            found: version.to_string(),
            expected: "a supported schema rung".into(),
        });
    }
    Ok(c)
}
fn rung_digest(ladder: &[Migration], version: i64) -> std::result::Result<String, RestoreError> {
    Ok(crate::format::schema_digest(&rung_file(ladder, version)?)?)
}

pub fn discard_index_file(vault_path: &Path) -> std::result::Result<(), RestoreError> {
    let directory = vault_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    for item in std::fs::read_dir(directory)? {
        let path = item?.path();
        if crate::index::is_index_file(vault_path, &path) {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordsReport {
    pub ranges: u64,
    pub bytes: u64,
    pub checks: Vec<Check>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaReport {
    pub restored: u64,
    pub missing: u64,
    pub damaged: u64,
}

pub struct Restore<'a> {
    keys: &'a BackupKeys,
    store: &'a dyn Store,
    nodes: Mutex<BTreeMap<Name, Vec<u8>>>,
    branch: RangeBranch,
    range_leaf: Mutex<Option<(Name, Vec<u8>)>>,
    media_file: Mutex<Option<PathBuf>>,
    pub root_ref: RecordsRef,
    pub root: Root,
}
impl NodeSource for Restore<'_> {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        if let Some(bytes) = self
            .nodes
            .lock()
            .map_err(|_| invariant("restore node lock poisoned"))?
            .get(name)
            .cloned()
        {
            return Ok(Some(bytes));
        }
        let Some(reference) = self.branch.leaves.iter().find(|r| r.name == *name) else {
            return Ok(None);
        };
        let mut cached = self
            .range_leaf
            .lock()
            .map_err(|_| invariant("restore range leaf lock poisoned"))?;
        if let Some((held, bytes)) = &*cached
            && held == name
        {
            return Ok(Some(bytes.clone()));
        }
        let bytes = self.fetch_open(reference)?;
        *cached = Some((*name, bytes.clone()));
        Ok(Some(bytes))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RestorePartial {
    version: u8,
    root: String,
    total_bytes: u64,
    range_count: u64,
    completed: Vec<u8>,
}
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
#[must_use]
pub fn partial_checkpoint_path(path: &Path) -> PathBuf {
    sibling(path, ".restore-partial.checkpoint")
}
fn load_partial(path: &Path, root: &Name, total: u64, count: u64) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > 1024 * 1024 {
        return None;
    }
    let part: RestorePartial = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if part.version == 1
        && part.root == root.to_hex()
        && part.total_bytes == total
        && part.range_count == count
        && part.completed.len() as u64 == count.div_ceil(8)
        && (count.is_multiple_of(8)
            || part
                .completed
                .last()
                .is_some_and(|bits| bits >> (count % 8) == 0))
    {
        Some(part.completed)
    } else {
        None
    }
}
fn save_partial(
    path: &Path,
    root: &Name,
    total: u64,
    count: u64,
    completed: &[u8],
) -> std::io::Result<()> {
    let part = RestorePartial {
        version: 1,
        root: root.to_hex(),
        total_bytes: total,
        range_count: count,
        completed: completed.to_vec(),
    };
    let tmp = sibling(path, ".tmp");
    let mut f = File::create(&tmp)?;
    serde_json::to_writer(&mut f, &part).map_err(std::io::Error::other)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, path)?;
    sync_parent(path)
}
fn range_completed(completed: &[u8], index: u64) -> bool {
    completed[index as usize / 8] & (1 << (index % 8)) != 0
}
fn restored_bytes(completed: &[u8], count: u64, total: u64) -> u64 {
    let whole = (0..count).filter(|index| range_completed(completed, *index));
    whole
        .map(|index| (total - index * RANGE_BYTES as u64).min(RANGE_BYTES as u64))
        .sum()
}
fn complete_range(completed: &mut [u8], index: u64, complete: bool) {
    let bit = 1 << (index % 8);
    if complete {
        completed[index as usize / 8] |= bit;
    } else {
        completed[index as usize / 8] &= !bit;
    }
}
fn sync_parent(path: &Path) -> std::io::Result<()> {
    File::open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?
    .sync_all()
}
fn failure(name: &'static str, detail: impl std::fmt::Display) -> PlaneError {
    invariant(format!("restore check `{name}` failed: {detail}"))
}
fn fetch_node(keys: &BackupKeys, store: &dyn Store, reference: &RecordsRef) -> Result<Vec<u8>> {
    let limit = super::content::sealed_capacity(tree::MAX_NODE_PLAINTEXT_BYTES);
    let object = store.get_owned_bounded(&reference.name, limit.min(reference.len as usize))?;
    Ok(sealed::open_records_owned_bounded(
        keys,
        reference,
        object,
        tree::MAX_NODE_PLAINTEXT_BYTES,
    )?)
}

impl<'a> Restore<'a> {
    pub fn open(keys: &'a BackupKeys, stores: &[&'a dyn Store], head: &Name) -> Result<Self> {
        let [store] = stores else {
            return Err(invariant("v0 restore needs exactly one gateway"));
        };
        let _memory = super::content::MemoryBudget::acquire_records(512 * 1024)?;
        let object = store.get_owned_bounded(
            head,
            super::content::sealed_capacity(tree::MAX_NODE_PLAINTEXT_BYTES),
        )?;
        let plaintext =
            sealed::open_records_named_owned(keys, head, object, tree::MAX_NODE_PLAINTEXT_BYTES)?;
        let Node::Root(root) = Node::decode(&plaintext)? else {
            return Err(invariant("head does not name a root"));
        };
        let root_ref = sealed::records_ref(keys, head, &plaintext)?.try_into()?;
        let mut loaded = BTreeMap::from([(*head, plaintext)]);
        let branch = fetch_node(keys, *store, &root.range_root)?;
        let Node::Branch(branch_node) = Node::decode(&branch)? else {
            return Err(invariant("range root does not name a branch"));
        };
        if branch_node.leaves.len() as u64 != root.range_count().div_ceil(tree::LEAF_RANGES as u64)
        {
            return Err(invariant("range branch does not cover the database"));
        }
        loaded.insert(root.range_root.name, branch);
        Ok(Self {
            keys,
            store: *store,
            nodes: Mutex::new(loaded),
            branch: branch_node,
            range_leaf: Mutex::new(None),
            media_file: Mutex::new(None),
            root_ref,
            root: *root,
        })
    }
    /// The records and every file the backup names, in bytes, from the two nodes at its top.
    pub fn bytes(&self) -> Result<u64> {
        let node = fetch_node(self.keys, self.store, &self.root.blob_set_root)?;
        let Node::BlobSet(blobs) = Node::decode(&node)? else {
            return Err(invariant("blob root does not name a blob set"));
        };
        Ok(self
            .root
            .page_size
            .saturating_mul(self.root.page_count)
            .saturating_add(blobs.stats.total_bytes))
    }

    pub fn visit_range_batches(
        &self,
        visit: &mut dyn FnMut(u64, &[RecordsRef]) -> Result<()>,
    ) -> Result<()> {
        self.visit_range_leaves(&mut |leaf| {
            for (batch, ranges) in leaf.ranges.chunks(RANGE_BATCH_SIZE).enumerate() {
                visit(leaf.first + (batch * RANGE_BATCH_SIZE) as u64, ranges)?;
            }
            Ok(())
        })
    }
    fn visit_range_leaves(
        &self,
        visit: &mut dyn FnMut(&tree::RangeLeaf) -> Result<()>,
    ) -> Result<()> {
        for (index, reference) in self.branch.leaves.iter().enumerate() {
            let leaf = tree::range_leaf_of(self, reference)?;
            let first = (index * tree::LEAF_RANGES) as u64;
            let want = (self.root.range_count() - first).min(tree::LEAF_RANGES as u64);
            if leaf.first != first || leaf.ranges.len() as u64 != want {
                return Err(invariant("range leaf does not cover the database"));
            }
            visit(&leaf)?;
        }
        Ok(())
    }
    pub fn cache_range_metadata(&self, state: &super::state::DeviceState) -> Result<()> {
        self.cache_header_metadata(state)?;
        self.visit_range_leaves(&mut |leaf| {
            let reference = self.branch.leaves[leaf.first as usize / tree::LEAF_RANGES];
            state.put_node(&reference.name, &Node::Leaf(leaf.clone()).encode())
        })
    }
    fn cache_header_metadata(&self, state: &super::state::DeviceState) -> Result<()> {
        let nodes = self
            .nodes
            .lock()
            .map_err(|_| invariant("restore node lock poisoned"))?;
        for name in [self.root_ref.name, self.root.range_root.name] {
            state.put_node(
                &name,
                nodes
                    .get(&name)
                    .ok_or_else(|| invariant("restore metadata is missing"))?,
            )?;
        }
        Ok(())
    }
    #[cfg(feature = "backup-test-support")]
    pub fn cached_range_metadata_bytes(&self) -> usize {
        let nodes = self.nodes.lock().expect("restore nodes");
        let leaf = self.range_leaf.lock().expect("restore range leaf");
        nodes.values().map(Vec::capacity).sum::<usize>()
            + self.branch.leaves.capacity() * std::mem::size_of::<RecordsRef>()
            + leaf.as_ref().map_or(0, |(_, bytes)| bytes.capacity())
    }
    fn fetch_open(&self, reference: &RecordsRef) -> Result<Vec<u8>> {
        let _memory = super::content::MemoryBudget::acquire_records(512 * 1024)?;
        fetch_node(self.keys, self.store, reference)
    }
    pub fn visit_entries(
        &self,
        visit: &mut dyn FnMut(BlobSetItem) -> Result<()>,
    ) -> Result<tree::BlobSetStats> {
        self.visit_blob_node(&self.root.blob_set_root, &mut Vec::new(), visit)
    }
    fn visit_blob_node(
        &self,
        reference: &RecordsRef,
        prefix: &mut Vec<u8>,
        visit: &mut dyn FnMut(BlobSetItem) -> Result<()>,
    ) -> Result<tree::BlobSetStats> {
        let bytes = self.fetch_open(reference)?;
        let Node::BlobSet(node) = Node::decode(&bytes)? else {
            return Err(invariant("blob set contains another node kind"));
        };
        drop(bytes);
        if node.prefix != *prefix {
            return Err(invariant("blob child has another prefix"));
        }
        match node.body {
            tree::BlobSetBody::Entries(entries) => {
                for entry in entries {
                    visit(entry)?;
                }
                Ok(node.stats)
            }
            tree::BlobSetBody::Children(children) => {
                let mut total = tree::BlobSetStats::default();
                for (byte, child) in children {
                    prefix.push(byte);
                    let stats = self.visit_blob_node(&child, prefix, visit)?;
                    prefix.pop();
                    total.blob_count = total
                        .blob_count
                        .checked_add(stats.blob_count)
                        .ok_or_else(|| invariant("blob count overflow"))?;
                    total.total_bytes = total
                        .total_bytes
                        .checked_add(stats.total_bytes)
                        .ok_or_else(|| invariant("blob bytes overflow"))?;
                }
                if total != node.stats {
                    return Err(invariant("blob branch stats do not match children"));
                }
                Ok(total)
            }
        }
    }
    pub fn entries(&self) -> Result<Vec<BlobSetItem>> {
        let mut entries = Vec::new();
        self.visit_entries(&mut |entry| {
            entries.push(entry);
            Ok(())
        })?;
        Ok(entries)
    }
    pub fn blob_names(&self, entry: &BlobSetItem) -> Result<Vec<Name>> {
        if entry.size <= sealed::CHUNK_BYTES as u64 {
            return Ok(vec![sealed::chunk_name(self.keys, &entry.h)]);
        }
        let name = sealed::manifest_name(self.keys, &entry.h);
        let object = self.store.get_owned(&name)?;
        let manifest = sealed::open_blob_manifest_owned(self.keys, &entry.h, entry.size, object)?;
        let mut names = manifest
            .chunk_hashes
            .iter()
            .map(|h| sealed::chunk_name(self.keys, h))
            .collect::<Vec<_>>();
        names.push(name);
        Ok(names)
    }
    pub fn blob_to(&self, entry: &BlobSetItem, writer: &mut dyn Write) -> Result<()> {
        let hashes = if entry.size <= sealed::CHUNK_BYTES as u64 {
            vec![entry.h]
        } else {
            let name = sealed::manifest_name(self.keys, &entry.h);
            let object = self.store.get_owned(&name)?;
            sealed::open_blob_manifest_owned(self.keys, &entry.h, entry.size, object)?.chunk_hashes
        };
        let mut h = blake3::Hasher::new();
        let mut total = 0_u64;
        let count = hashes.len();
        for (i, hash) in hashes.into_iter().enumerate() {
            let object = self
                .store
                .get_owned(&sealed::chunk_name(self.keys, &hash))?;
            let bytes = sealed::open_blob_chunk_owned(self.keys, &hash, object)?;
            let expected = if i + 1 == count {
                entry
                    .size
                    .saturating_sub(i as u64 * sealed::CHUNK_BYTES as u64)
            } else {
                sealed::CHUNK_BYTES as u64
            };
            if bytes.len() as u64 != expected {
                return Err(invariant("blob chunk has the wrong length"));
            }
            total = total
                .checked_add(bytes.len() as u64)
                .ok_or_else(|| invariant("blob size overflow"))?;
            if total > entry.size {
                return Err(invariant("blob exceeds declared length"));
            }
            h.update(&bytes);
            writer.write_all(&bytes)?;
        }
        if total != entry.size || h.finalize().as_bytes() != entry.h.as_bytes() {
            return Err(invariant("restored blob does not match its hash and size"));
        }
        Ok(())
    }
    pub fn records(&self, path: &Path) -> std::result::Result<RecordsReport, RestoreError> {
        self.records_on(LADDER, path)
    }
    pub fn records_with(
        &self,
        path: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> std::result::Result<RecordsReport, RestoreError> {
        self.records_progress(LADDER, path, progress)
    }
    pub fn records_on(
        &self,
        ladder: &[Migration],
        path: &Path,
    ) -> std::result::Result<RecordsReport, RestoreError> {
        self.records_progress(ladder, path, &mut |_, _| {})
    }
    fn records_progress(
        &self,
        ladder: &[Migration],
        path: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> std::result::Result<RecordsReport, RestoreError> {
        let supported = ladder.last().map_or(0, |r| r.version);
        let found = i64::try_from(self.root.user_version).unwrap_or(i64::MAX);
        if found > supported {
            return Err(RestoreError::NewerBuild { found, supported });
        }
        let expected = rung_digest(ladder, found)?;
        let root_digest = PlaintextHash::from_bytes(self.root.schema_digest).to_hex();
        if expected != root_digest {
            return Err(RestoreError::SchemaMismatch {
                rung: found,
                found: root_digest,
                expected,
            });
        }
        let partial = sibling(path, ".restore-partial");
        let checkpoint = partial_checkpoint_path(path);
        let total = self.root.page_size * self.root.page_count;
        let count = self.root.range_count();
        let mut completed = load_partial(&checkpoint, &self.root_ref.name, total, count)
            .filter(|_| partial.is_file())
            .unwrap_or_else(|| vec![0; count.div_ceil(8) as usize]);
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(completed.iter().all(|bits| *bits == 0))
            .read(true)
            .write(true)
            .open(&partial)?;
        file.set_len(total)?;
        let metadata = super::state::DeviceState::open_beside(path)?;
        self.cache_header_metadata(&metadata)?;
        let mut buffer = vec![0; RANGE_BYTES];
        progress(restored_bytes(&completed, count, total), total);
        self.visit_range_leaves(&mut |leaf| {
            let reference = self.branch.leaves[leaf.first as usize / tree::LEAF_RANGES];
            metadata.put_node(&reference.name, &Node::Leaf(leaf.clone()).encode())?;
            for (batch, ranges) in leaf.ranges.chunks(RANGE_BATCH_SIZE).enumerate() {
                let _memory = super::content::MemoryBudget::acquire_records(768 * 1024)?;
                let first = leaf.first + (batch * RANGE_BATCH_SIZE) as u64;
                let mut owed = Vec::with_capacity(RANGE_BATCH_SIZE);
                for (offset, reference) in ranges.iter().enumerate() {
                    let index = first + offset as u64;
                    if range_completed(&completed, index) {
                        let want =
                            (total - index * RANGE_BYTES as u64).min(RANGE_BYTES as u64) as usize;
                        file.seek(SeekFrom::Start(index * RANGE_BYTES as u64))?;
                        file.read_exact(&mut buffer[..want])?;
                        let actual = sealed::seal_records(self.keys, &buffer[..want])?
                            .records_reference()?;
                        if actual != *reference {
                            complete_range(&mut completed, index, false);
                        }
                    }
                    if !range_completed(&completed, index) {
                        owed.push((index, *reference));
                    }
                }
                if owed.is_empty() {
                    continue;
                }
                let names = owed.iter().map(|(_, r)| r.name).collect::<Vec<_>>();
                let mut failed = None;
                let fetched = self.store.get_many_bounded(
                    &names,
                    super::content::sealed_capacity(RANGE_BYTES),
                    &mut |name, object| {
                        let result = (|| -> Result<()> {
                            let Some((_, reference)) = owed.iter().find(|(_, r)| r.name == *name)
                            else {
                                return Err(failure("ranges", "another range was returned"));
                            };
                            let bytes = sealed::open_records_owned_bounded(
                                self.keys,
                                reference,
                                object.to_vec(),
                                RANGE_BYTES,
                            )?;
                            for (index, candidate) in owed.iter().filter(|(_, r)| r.name == *name) {
                                let expected =
                                    (total - index * RANGE_BYTES as u64).min(RANGE_BYTES as u64);
                                if candidate != reference || bytes.len() as u64 != expected {
                                    return Err(failure(
                                        "ranges",
                                        "range differs from the database dimensions or reference",
                                    ));
                                }
                                file.seek(SeekFrom::Start(index * RANGE_BYTES as u64))?;
                                file.write_all(&bytes)?;
                                complete_range(&mut completed, *index, true);
                            }
                            progress(restored_bytes(&completed, count, total), total);
                            Ok(())
                        })();
                        if let Err(error) = result {
                            failed = Some(error);
                            return Err(std::io::Error::other("restoring a range failed"));
                        }
                        Ok(())
                    },
                );
                if let Some(error) = failed {
                    return Err(error);
                }
                fetched?;
                if owed
                    .iter()
                    .any(|(index, _)| !range_completed(&completed, *index))
                {
                    return Err(failure("ranges", "a range is missing"));
                }
                file.sync_data()?;
                save_partial(&checkpoint, &self.root_ref.name, total, count, &completed)?;
            }
            Ok(())
        })?;
        file.sync_all()?;
        let checked = self.verify_restored_file(&mut file, total, ladder, &partial);
        drop(file);
        let checks = match checked {
            Ok(checks) => checks,
            Err(e) => {
                std::fs::remove_file(&partial)?;
                if checkpoint.exists() {
                    std::fs::remove_file(&checkpoint)?;
                }
                return Err(e);
            }
        };
        discard_index_file(path)?;
        std::fs::rename(&partial, path)?;
        sync_parent(path)?;
        if checkpoint.exists() {
            std::fs::remove_file(checkpoint)?;
        }
        *self
            .media_file
            .lock()
            .map_err(|_| invariant("restore media lock poisoned"))? = Some(path.to_owned());
        Ok(RecordsReport {
            ranges: count,
            bytes: total,
            checks,
        })
    }
    fn verify_restored_file(
        &self,
        file: &mut File,
        total: u64,
        ladder: &[Migration],
        path: &Path,
    ) -> std::result::Result<Vec<Check>, RestoreError> {
        file.seek(SeekFrom::Start(0))?;
        let mut buffer = vec![0; RANGE_BYTES];
        let mut remaining = total;
        let mut accumulator = [0; 32];
        let mut index = 0;
        while remaining > 0 {
            let want = remaining.min(RANGE_BYTES as u64) as usize;
            file.read_exact(&mut buffer[..want])?;
            tree::accumulator_add(&mut accumulator, &tree::range_tag(index, &buffer[..want]));
            remaining -= want as u64;
            index += 1;
        }
        if accumulator != self.root.db_accumulator {
            return Err(failure("db_accumulator", "database ranges do not match the root").into());
        }
        let connection = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        connection.pragma_update(None, "wal_autocheckpoint", 0)?;
        crate::file::quick_check(&connection).map_err(|e| failure("integrity_check", e))?;
        let application_id: i64 =
            connection.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        if application_id != crate::format::APPLICATION_ID {
            return Err(failure("application_id", "this file is not a vault").into());
        }
        let page_size: i64 = crate::file::query_page_size(&connection)?;
        let page_count: i64 = connection.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        if u64::try_from(page_size).ok() != Some(self.root.page_size)
            || u64::try_from(page_count).ok() != Some(self.root.page_count)
        {
            return Err(failure("header", "database dimensions do not match the root").into());
        }
        let version: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if u64::try_from(version).ok() != Some(self.root.user_version) {
            return Err(failure("schema", "database schema version differs from root").into());
        }
        let expected = rung_digest(ladder, version)?;
        let found = crate::format::schema_digest(&connection)?;
        if found != expected {
            return Err(RestoreError::SchemaMismatch {
                rung: version,
                found,
                expected,
            });
        }
        let writes: i64 =
            connection.query_row("SELECT writes FROM vault WHERE id=1", [], |row| row.get(0))?;
        if u64::try_from(writes).ok() != Some(self.root.writes) {
            return Err(failure("writes", "vault write counter differs from root").into());
        }
        verify_entity_host_semantics(&connection)?;
        Ok([
            "ranges",
            "db_accumulator",
            "integrity_check",
            "application_id",
            "header",
            "schema",
            "semantic",
        ]
        .map(|name| Check { name })
        .to_vec())
    }
    fn media_entries(&self, preview: bool) -> Result<Vec<BlobSetItem>> {
        let path = self
            .media_file
            .lock()
            .map_err(|_| invariant("restore media lock poisoned"))?
            .clone();
        let path = path
            .as_ref()
            .ok_or_else(|| invariant("restore records before media"))?;
        let connection = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        connection.pragma_update(None, "wal_autocheckpoint", 0)?;
        let classes = super::files::content_files_on(&connection)?
            .into_iter()
            .map(|f| {
                (
                    f.h,
                    (
                        f.variant.is_some(),
                        crate::clock::parse_iso_ms(&f.created_at).unwrap_or(0),
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut entries = self
            .entries()?
            .into_iter()
            .filter(|e| classes.get(&e.h).is_some_and(|c| c.0 == preview))
            .collect::<Vec<_>>();
        entries.sort_by_key(|e| (std::cmp::Reverse(classes.get(&e.h).map_or(0, |c| c.1)), e.h));
        Ok(entries)
    }
    fn media(
        &self,
        preview: bool,
        sink: &mut dyn FnMut(&BlobSetItem, &[u8]) -> Result<()>,
    ) -> Result<MediaReport> {
        let mut report = MediaReport::default();
        for entry in self.media_entries(preview)? {
            if entry.size > sealed::CHUNK_BYTES as u64 {
                return Err(invariant("large blob restore requires the streaming sink"));
            }
            let mut bytes = Vec::new();
            match self.blob_to(&entry, &mut bytes) {
                Ok(()) => {
                    sink(&entry, &bytes)?;
                    report.restored += 1;
                }
                Err(PlaneError::Store(StoreError::Missing(_))) => report.missing += 1,
                Err(_) => report.damaged += 1,
            }
        }
        Ok(report)
    }
    fn media_streaming(
        &self,
        preview: bool,
        scratch: &Path,
        sink: &mut dyn FnMut(&BlobSetItem, &Path) -> Result<()>,
    ) -> Result<MediaReport> {
        std::fs::create_dir_all(scratch)?;
        let mut report = MediaReport::default();
        for entry in self.media_entries(preview)? {
            let path = scratch.join(format!("{}.part", entry.h.to_hex()));
            let mut file = File::create(&path)?;
            let outcome = self.blob_to(&entry, &mut file);
            file.sync_all()?;
            drop(file);
            match outcome {
                Ok(()) => {
                    let result = sink(&entry, &path);
                    std::fs::remove_file(&path)?;
                    result?;
                    report.restored += 1;
                }
                Err(PlaneError::Store(StoreError::Missing(_))) => {
                    std::fs::remove_file(path)?;
                    report.missing += 1;
                }
                Err(_) => {
                    std::fs::remove_file(path)?;
                    report.damaged += 1;
                }
            }
        }
        Ok(report)
    }
    pub fn thumbnails(
        &self,
        sink: &mut dyn FnMut(&BlobSetItem, &[u8]) -> Result<()>,
    ) -> Result<MediaReport> {
        self.media(true, sink)
    }
    pub fn originals(
        &self,
        sink: &mut dyn FnMut(&BlobSetItem, &[u8]) -> Result<()>,
    ) -> Result<MediaReport> {
        self.media(false, sink)
    }
    pub fn thumbnails_streaming(
        &self,
        scratch: &Path,
        sink: &mut dyn FnMut(&BlobSetItem, &Path) -> Result<()>,
    ) -> Result<MediaReport> {
        self.media_streaming(true, scratch, sink)
    }
    pub fn originals_streaming(
        &self,
        scratch: &Path,
        sink: &mut dyn FnMut(&BlobSetItem, &Path) -> Result<()>,
    ) -> Result<MediaReport> {
        self.media_streaming(false, scratch, sink)
    }
    fn restore_records_and_open(
        &self,
        path: &Path,
        clock: &dyn Fn() -> (Box<dyn crate::clock::Clock>, Box<dyn crate::clock::Ids>),
        opened: &mut dyn FnMut(&Path) -> Result<()>,
    ) -> std::result::Result<RecordsReport, RestoreError> {
        let report = self.records(path)?;
        let (clock, ids) = clock();
        {
            let vault =
                crate::file::Vault::open_with(path, clock, ids).map_err(PlaneError::from)?;
            vault.rebuild_index().map_err(PlaneError::from)?;
        }
        opened(path)?;
        Ok(report)
    }
    pub fn restore_all(
        &self,
        path: &Path,
        opened: &mut dyn FnMut(&Path) -> Result<()>,
        sink: &mut dyn FnMut(&BlobSetItem, &[u8]) -> Result<()>,
    ) -> std::result::Result<(RecordsReport, MediaReport, MediaReport), RestoreError> {
        self.restore_all_with(
            path,
            &|| {
                (
                    Box::new(crate::clock::SystemClock),
                    Box::new(crate::clock::ClockIds::system()),
                )
            },
            opened,
            sink,
        )
    }
    pub fn restore_all_with(
        &self,
        path: &Path,
        clock: &dyn Fn() -> (Box<dyn crate::clock::Clock>, Box<dyn crate::clock::Ids>),
        opened: &mut dyn FnMut(&Path) -> Result<()>,
        sink: &mut dyn FnMut(&BlobSetItem, &[u8]) -> Result<()>,
    ) -> std::result::Result<(RecordsReport, MediaReport, MediaReport), RestoreError> {
        let records = self.restore_records_and_open(path, clock, opened)?;
        let thumbnails = self.thumbnails(sink)?;
        let originals = self.originals(sink)?;
        Ok((records, thumbnails, originals))
    }
    pub fn restore_all_streaming(
        &self,
        path: &Path,
        scratch: &Path,
        opened: &mut dyn FnMut(&Path) -> Result<()>,
        sink: &mut dyn FnMut(&BlobSetItem, &Path) -> Result<()>,
    ) -> std::result::Result<(RecordsReport, MediaReport, MediaReport), RestoreError> {
        self.restore_all_streaming_with(
            path,
            scratch,
            &|| {
                (
                    Box::new(crate::clock::SystemClock),
                    Box::new(crate::clock::ClockIds::system()),
                )
            },
            opened,
            sink,
        )
    }
    pub fn restore_all_streaming_with(
        &self,
        path: &Path,
        scratch: &Path,
        clock: &dyn Fn() -> (Box<dyn crate::clock::Clock>, Box<dyn crate::clock::Ids>),
        opened: &mut dyn FnMut(&Path) -> Result<()>,
        sink: &mut dyn FnMut(&BlobSetItem, &Path) -> Result<()>,
    ) -> std::result::Result<(RecordsReport, MediaReport, MediaReport), RestoreError> {
        let records = self.restore_records_and_open(path, clock, opened)?;
        let thumbnails = self.thumbnails_streaming(scratch, sink)?;
        let originals = self.originals_streaming(scratch, sink)?;
        Ok((records, thumbnails, originals))
    }
}
fn verify_entity_host_semantics(connection: &rusqlite::Connection) -> Result<()> {
    let has_entity: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'entity')",
        [],
        |row| row.get(0),
    )?;
    if !has_entity {
        return Ok(());
    }
    {
        let mut stmt = connection.prepare("SELECT DISTINCT kind FROM entity")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let kind_str: String = row.get(0)?;
            if crate::model::Kind::parse(&kind_str).is_none() {
                return Err(failure(
                    "semantic",
                    format!("entity references unknown kind `{kind_str}`"),
                ));
            }
        }
    }
    let mut host_tables = BTreeSet::new();
    for kind in crate::model::Kind::ALL {
        let host = kind.host();
        host_tables.insert(host);
        let sql = format!(
            "SELECT e.id FROM entity e \
             WHERE e.kind = ?1 \
               AND NOT EXISTS (SELECT 1 FROM {host} h WHERE h.id = e.id AND h.kind = e.kind) \
             LIMIT 1"
        );
        let missing: Option<String> = connection
            .query_row(&sql, [kind.as_str()], |row| crate::id::get_id(row, 0))
            .optional()?;
        if let Some(id) = missing {
            return Err(failure(
                "semantic",
                format!(
                    "entity `{id}` of kind `{}` is missing its `{host}` row",
                    kind.as_str()
                ),
            ));
        }
    }
    for host in host_tables {
        let sql = format!(
            "SELECT h.id FROM {host} h \
             WHERE NOT EXISTS (SELECT 1 FROM entity e WHERE e.id = h.id AND e.kind = h.kind) \
             LIMIT 1"
        );
        let orphan: Option<String> = connection
            .query_row(&sql, [], |row| crate::id::get_id(row, 0))
            .optional()?;
        if let Some(id) = orphan {
            return Err(failure(
                "semantic",
                format!("host table `{host}` row `{id}` has no matching `entity` row"),
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    pub records: RecordsReport,
    pub thumbnails_missing: u64,
    pub originals_missing: u64,
}
pub fn check(
    keys: &BackupKeys,
    store: &dyn Store,
    scratch: &Path,
) -> std::result::Result<CheckReport, RestoreError> {
    let head = store
        .head()?
        .ok_or_else(|| invariant("gateway holds no head"))?;
    let restore = Restore::open(keys, &[store], &head.name)?;
    std::fs::create_dir_all(scratch)?;
    let result = (|| -> std::result::Result<CheckReport, RestoreError> {
        let records = restore.records(&scratch.join("check.db"))?;
        let mut missing = [0_u64; 2];
        for (slot, preview) in [true, false].into_iter().enumerate() {
            for entry in restore.media_entries(preview)? {
                let names = match restore.blob_names(&entry) {
                    Ok(names) => names,
                    Err(PlaneError::Store(StoreError::Missing(_))) => {
                        missing[slot] += 1;
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                let mut absent = false;
                for page in names.chunks(super::store::NAMES_PER_CALL) {
                    absent |= !store.exists(page)?.is_empty();
                }
                if absent {
                    missing[slot] += 1;
                }
            }
        }
        Ok(CheckReport {
            records,
            thumbnails_missing: missing[0],
            originals_missing: missing[1],
        })
    })();
    std::fs::remove_dir_all(scratch)?;
    result
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuralReport {
    /// `PRAGMA integrity_check`.
    pub integrity: String,
    pub foreign_key_violations: Vec<String>,
}

impl StructuralReport {
    /// Clean means: pages sound and keys hold.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.integrity == "ok" && self.foreign_key_violations.is_empty()
    }
}

/// Why the structural check could not run.
#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error("there is no vault file at {0}")]
    Missing(std::path::PathBuf),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// `integrity_check` and `foreign_key_check` over a vault file that is not live. Read-only and
/// lock-free: it never changes the file it judges.
///
/// # Errors
/// A missing file, or SQLite's refusal.
pub fn restore_check(file: &Path) -> std::result::Result<StructuralReport, CheckError> {
    restore_check_with_key(file, None)
}

/// [`restore_check`] with an optional SQLCipher database key.
///
/// # Errors
/// A missing file, wrong/missing key, or SQLite's refusal.
pub fn restore_check_with_key(
    file: &Path,
    db_key: Option<&[u8; 32]>,
) -> std::result::Result<StructuralReport, CheckError> {
    if !file.exists() {
        return Err(CheckError::Missing(file.to_path_buf()));
    }
    let connection = rusqlite::Connection::open_with_flags(
        file,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    crate::file::apply_db_key_sqlite(&connection, db_key)?;
    let integrity: String = connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    let mut violations = Vec::new();
    {
        let mut statement = connection.prepare("PRAGMA foreign_key_check")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let child: String = row.get(0)?;
            let rowid: Option<i64> = row.get(1)?;
            let parent: String = row.get(2)?;
            violations.push(format!(
                "{child} rowid {} references {parent} and the parent row is missing",
                rowid.map_or_else(|| "(none)".to_owned(), |id| id.to_string())
            ));
        }
    }
    Ok(StructuralReport {
        integrity,
        foreign_key_violations: violations,
    })
}

pub fn adopt_baseline(
    keys: &BackupKeys,
    root_ref: &RecordsRef,
    source: &dyn NodeSource,
    state: &super::state::DeviceState,
    path: &Path,
) -> Result<()> {
    let verified = tree::VerifiedSource { keys, source };
    let root = tree::root_of(&verified, root_ref)?;
    let total = root.page_size * root.page_count;
    let mut file = File::open(path)?;
    if file.metadata()?.len() != total {
        return Err(invariant("restored baseline file has the wrong length"));
    }
    state.transaction(|s| {
        s.set_disk_mark(None)?;
        s.connection().execute("DELETE FROM snapshot_range", [])?;
        s.connection()
            .execute("DELETE FROM snapshot_blob_delta", [])?;
        Ok(())
    })?;
    let mut accumulator = [0_u8; 32];
    let mut buffer = vec![0_u8; RANGE_BYTES];
    let mut pending = Vec::with_capacity(RANGE_BATCH_SIZE);
    let branch = tree::range_branch_of(&verified, &root.range_root)?;
    if branch.leaves.len() as u64 != root.range_count().div_ceil(tree::LEAF_RANGES as u64) {
        return Err(invariant(
            "restored baseline branch has incomplete coverage",
        ));
    }
    for (leaf_index, reference) in branch.leaves.iter().enumerate() {
        let leaf = tree::range_leaf_of(&verified, reference)?;
        let first = leaf_index as u64 * tree::LEAF_RANGES as u64;
        if leaf.first != first
            || leaf.ranges.len() as u64
                != (root.range_count() - first).min(tree::LEAF_RANGES as u64)
        {
            return Err(invariant("restored baseline leaf has incomplete coverage"));
        }
        for (offset, reference) in leaf.ranges.into_iter().enumerate() {
            let index = first + offset as u64;
            let want = (total - index * RANGE_BYTES as u64).min(RANGE_BYTES as u64) as usize;
            file.read_exact(&mut buffer[..want])?;
            let tag = tree::range_tag(index, &buffer[..want]);
            tree::accumulator_add(&mut accumulator, &tag);
            pending.push((index, reference, tag));
            if pending.len() == RANGE_BATCH_SIZE {
                state.transaction(|s| {
                    for (index, reference, tag) in &pending {
                        s.stage_range_capture(*index, reference, tag)?;
                    }
                    Ok(())
                })?;
                pending.clear();
            }
        }
    }
    state.transaction(|s| {
        for (index, reference, tag) in &pending {
            s.stage_range_capture(*index, reference, tag)?;
        }
        Ok(())
    })?;
    if accumulator != root.db_accumulator {
        return Err(invariant("restored baseline accumulator does not match"));
    }
    let connection =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    connection.pragma_update(None, "wal_autocheckpoint", 0)?;
    state.reconcile_on_force(&connection, true)?;
    state.transaction(|s| {
        s.connection()
            .execute("DELETE FROM snapshot_blob_set", [])?;
        s.connection().execute(
            "INSERT INTO snapshot_blob_set(hash,size) SELECT hash,size FROM blob_state",
            [],
        )?;
        s.connection()
            .execute("DELETE FROM snapshot_blob_delta", [])?;
        let actual = tree::blob_set_streaming(
            keys,
            &verified,
            &super::state::CaptureBlobSource { state: s },
            None,
            &mut |made| s.put_node(&made.sealed.name, &made.plaintext),
        )?;
        if actual != root.blob_set_root {
            return Err(invariant("restored BlobSet does not match the database"));
        }
        s.put_node(
            &root_ref.name,
            &source
                .plaintext(&root_ref.name)?
                .ok_or_else(|| invariant("restored root is missing"))?,
        )?;
        s.put_node(
            &root.range_root.name,
            &source
                .plaintext(&root.range_root.name)?
                .ok_or_else(|| invariant("restored range branch is missing"))?,
        )?;
        for reference in &branch.leaves {
            s.put_node(
                &reference.name,
                &source
                    .plaintext(&reference.name)?
                    .ok_or_else(|| invariant("restored range leaf is missing"))?,
            )?;
        }
        s.promote_range_capture(root.range_count(), &root_ref.name)?;
        s.set_db_accumulator(&accumulator)?;
        s.set_device(&super::state::Device {
            newest: Some((root_ref.name, root.taken_at_ms)),
        })?;
        s.ack_blob_delta(root.writes)?;
        s.set_wal_position(None)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_maximum_resume_bitmap_is_bounded_and_rejects_incomplete_coverage() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("checkpoint");
        let root = Name::from_bytes([7; 32]);
        let count = (tree::LEAF_RANGES * tree::LEAF_RANGES) as u64;
        let total = count * RANGE_BYTES as u64;
        let completed = vec![255; count.div_ceil(8) as usize];
        assert_eq!(completed.len(), 128 * 1024);
        save_partial(&path, &root, total, count, &completed).expect("checkpoint");
        assert!(std::fs::metadata(&path).expect("metadata").len() < 1024 * 1024);
        assert_eq!(
            load_partial(&path, &root, total, count),
            Some(completed.clone())
        );
        assert!(load_partial(&path, &Name::from_bytes([8; 32]), total, count).is_none());
        save_partial(&path, &root, total, count - 1, &completed).expect("invalid coverage");
        assert!(load_partial(&path, &root, total, count - 1).is_none());
    }
}
