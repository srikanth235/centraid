use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use centraid_media::sealed::{self, BackupKeys, RecordsRef as Ref};

use super::state::{CaptureBlobSource, Device, DeviceState};
use super::store::{FrameAnswer, Outgoing, Refusal, Store, StoreError};
use super::tree::{self, Header, Root};
use super::{Result, invariant};
use crate::file::Vault;
use crate::pagesource::PinnedPages;

pub const WAL_FOLD_FRAMES: usize = 4_096;
pub const MAX_PIN_WAL_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct Options<'a> {
    pub now_ms: u64,
    pub force_full: bool,
    pub exclude_videos: bool,
    pub bugs: super::engine::Bugs,
    pub on_pin: Option<&'a dyn Fn()>,
}
impl Options<'_> {
    #[must_use]
    pub fn at(now_ms: u64) -> Self {
        Self {
            now_ms,
            force_full: false,
            exclude_videos: false,
            bugs: super::engine::Bugs::none(),
            on_pin: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Taken {
    pub root: Ref,
    pub full: bool,
    pub ranges_read: u64,
    pub range_leaves_read: u64,
    pub ranges_new: usize,
    pub entries_new: usize,
    pub blobs_reused: bool,
    pub writes: u64,
}

fn previous(state: &DeviceState, keys: &BackupKeys) -> Result<Option<(Ref, Root)>> {
    let Some((name, _)) = state.device()?.newest else {
        return Ok(None);
    };
    let Some(bytes) = state.get_node(&name)? else {
        return Ok(None);
    };
    let reference = sealed::records_ref(keys, &name, &bytes)?.try_into()?;
    Ok(Some((reference, tree::root_of(state, &reference)?)))
}

fn disk_mark(path: &Path) -> Result<Option<[u8; 32]>> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    if meta.len() < 4096 {
        return Ok(None);
    }
    let mut h = blake3::Hasher::new();
    h.update(&meta.len().to_le_bytes());
    h.update(
        &meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos())
            .to_le_bytes(),
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        h.update(&meta.dev().to_le_bytes());
        h.update(&meta.ino().to_le_bytes());
        h.update(&meta.ctime().to_le_bytes());
        h.update(&meta.ctime_nsec().to_le_bytes());
    }
    let mut first = [0_u8; 4096];
    file.read_exact(&mut first)?;
    h.update(&first);
    Ok(Some(*h.finalize().as_bytes()))
}

pub fn has_trusted_disk_mark(vault: &Vault, state: &DeviceState) -> Result<bool> {
    let Some(saved) = state.disk_mark()? else {
        return Ok(false);
    };
    Ok(disk_mark(vault.path())? == Some(saved))
}

pub(crate) fn matches_disk_mark(path: &Path) -> bool {
    let Ok(Some(mark)) = disk_mark(path) else {
        return false;
    };
    let Ok(state) = rusqlite::Connection::open_with_flags(
        DeviceState::path_for(path),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return false;
    };
    if crate::file::protection::unlock_reader(&state, &DeviceState::path_for(path)).is_err() {
        return false;
    }
    if state.pragma_update(None, "wal_autocheckpoint", 0).is_err() {
        return false;
    }
    if !super::state::has_state_header(&state).unwrap_or(false) {
        return false;
    }
    let stored = state.query_row(
        "SELECT saved_disk_mark FROM sync_meta WHERE id=1",
        [],
        |row| row.get::<_, Option<Vec<u8>>>(0),
    );
    matches!(stored,Ok(Some(bytes)) if bytes.as_slice()==mark)
}

pub fn record_restored_disk_mark(path: &Path, state: &DeviceState) -> Result<()> {
    let (name, _) = state
        .device()?
        .newest
        .ok_or_else(|| invariant("restored ledger has no checkpoint"))?;
    let bytes = state
        .get_node(&name)?
        .ok_or_else(|| invariant("restored ledger has no root"))?;
    let tree::Node::Root(root) = tree::Node::decode(&bytes)? else {
        return Err(invariant("restored ledger root is invalid"));
    };
    let (count,first,last):(i64,Option<i64>,Option<i64>)=state.connection().query_row("SELECT count(*),min(range_index),max(range_index) FROM range_state WHERE range_ref IS NOT NULL AND range_tag IS NOT NULL",[],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?)))?;
    if u64::try_from(count).ok() != Some(root.range_count())
        || first != Some(0)
        || last.and_then(|value| u64::try_from(value).ok()) != Some(root.range_count() - 1)
        || state.db_accumulator()? != root.db_accumulator
        || !state.has_blob_baseline(&name)?
    {
        return Err(invariant("restored ledger baseline is incomplete"));
    }
    let mark =
        disk_mark(path)?.ok_or_else(|| invariant("restored vault has no complete header page"))?;
    state.transaction(|s| {
        s.set_disk_mark(Some(&mark))?;
        s.set_wal_position(None)
    })
}

pub(crate) fn prepare_close(connection: &rusqlite::Connection) -> Result<()> {
    let Some(path) = connection.path().map(Path::new) else {
        return Ok(());
    };
    if !connection.is_autocommit() || !DeviceState::path_for(path).is_file() {
        return Ok(());
    }
    let state = DeviceState::open_beside(path)?;
    let saved_mark = state.disk_mark()?;
    let trusted_mark = saved_mark.is_some() && saved_mark == disk_mark(path)?;
    let tail = super::wal::frames_after(path, state.wal_position()?)?;
    if tail.invalid_tail {
        state.set_disk_mark(None)?;
        return Ok(());
    }
    state.transaction(|s| {
        s.add_dirty_ranges(tail.ranges.iter(), 0)?;
        s.set_wal_position(tail.position())?;
        s.set_disk_mark(None)
    })?;
    connection.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| r.get::<_, i64>(0))?;
    let mark = if trusted_mark { disk_mark(path)? } else { None };
    state.transaction(|s| {
        s.set_disk_mark(mark.as_ref())?;
        s.set_wal_position(tail.position())
    })
}

pub fn fold_wal_if_needed(
    vault: &Vault,
    state: &DeviceState,
    now_ms: u64,
    threshold_frames: usize,
) -> Result<bool> {
    if vault.depth.get() > 0 {
        return Err(invariant("checkpoint requested during a commit"));
    }
    let tail = super::wal::frames_after(vault.path(), state.wal_position()?)?;
    if tail.invalid_tail {
        state.set_disk_mark(None)?;
        return Ok(false);
    }
    if tail.consumed_frames < threshold_frames as u64 {
        return Ok(false);
    }
    let saved_mark = state.disk_mark()?;
    let trusted_mark = saved_mark.is_some() && saved_mark == disk_mark(vault.path())?;
    state.transaction(|s| {
        s.add_dirty_ranges(tail.ranges.iter(), now_ms)?;
        s.set_wal_position(tail.position())
    })?;
    let mut busy = true;
    vault.with_exclusive_connection(|c| {
        c.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
            row.get::<_, i64>(0)
        })?;
        busy = truncate_if_idle(c)?;
        Ok(())
    })?;
    let mark = if trusted_mark {
        disk_mark(vault.path())?
    } else {
        None
    };
    state.transaction(|s| {
        s.set_wal_position(if busy { tail.position() } else { None })?;
        s.set_disk_mark(mark.as_ref())
    })?;
    Ok(true)
}

fn truncate_if_idle(connection: &rusqlite::Connection) -> rusqlite::Result<bool> {
    let timeout: i64 = connection.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
    connection.pragma_update(None, "busy_timeout", 0)?;
    let result = connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            row.get::<_, i64>(0)
        })
        .map(|busy| busy != 0);
    connection.pragma_update(None, "busy_timeout", timeout)?;
    result
}

const RECORD_BUNDLE_BYTES: u64 = 384 * 1024;

struct RecordsBatch<'a> {
    store: &'a dyn Store,
    memory: Arc<super::content::MemoryBudget>,
    parts: Vec<(Outgoing, bool)>,
    bytes: u64,
    ranges_sent: usize,
}
impl<'a> RecordsBatch<'a> {
    fn new(store: &'a dyn Store) -> Result<Self> {
        Ok(Self {
            store,
            memory: Arc::new(super::content::MemoryBudget::acquire_records(
                tree::RECORD_MEMORY_BYTES,
            )?),
            parts: Vec::new(),
            bytes: 0,
            ranges_sent: 0,
        })
    }
    fn push(&mut self, sealed: sealed::Sealed, range: bool) -> Result<()> {
        let size = sealed.object.len() as u64 + super::store::FRAME_HEADER_BYTES;
        if size > RECORD_BUNDLE_BYTES {
            return Err(invariant("records object exceeds the bounded bundle"));
        }
        if self.parts.len() == 32 || self.bytes + size > RECORD_BUNDLE_BYTES {
            self.flush()?;
        }
        if self.parts.iter().any(|(p, _)| p.name == sealed.name) {
            return Ok(());
        }
        self.bytes += size;
        self.parts.push((
            Outgoing::with_shared_memory(sealed.name, sealed.object, Arc::clone(&self.memory)),
            range,
        ));
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.parts.is_empty() {
            return Ok(());
        }
        let names = self.parts.iter().map(|(p, _)| p.name).collect::<Vec<_>>();
        let missing = self
            .store
            .exists(&names)?
            .into_iter()
            .collect::<BTreeSet<_>>();
        let owed = self
            .parts
            .iter()
            .filter(|(p, _)| missing.contains(&p.name))
            .map(|(p, _)| p.clone())
            .collect::<Vec<_>>();
        if !owed.is_empty() {
            let answers = self.store.bundle(&owed)?;
            if answers.len() != owed.len() {
                return Err(invariant("gateway did not acknowledge a records bundle"));
            }
            for ((name, answer), part) in answers.into_iter().zip(&owed) {
                if name != part.name {
                    return Err(invariant("gateway answered another records bundle"));
                }
                let refusal = match answer {
                    FrameAnswer::Stored | FrameAnswer::There | FrameAnswer::Held => continue,
                    FrameAnswer::Taken { digest, .. } if digest == part.digest => continue,
                    FrameAnswer::Taken { digest, state } => Refusal::NameTaken {
                        held: digest,
                        state,
                    },
                    FrameAnswer::Full => Refusal::DiskFull,
                    FrameAnswer::TooLarge => Refusal::TooLarge,
                    FrameAnswer::Refused(reason) => reason,
                };
                return Err(StoreError::Refused(refusal).into());
            }
            self.ranges_sent += self
                .parts
                .iter()
                .filter(|(p, r)| *r && missing.contains(&p.name))
                .count();
        }
        self.parts.clear();
        self.bytes = 0;
        Ok(())
    }
}
fn stash_node(
    keys: &BackupKeys,
    state: &DeviceState,
    batch: &mut RecordsBatch<'_>,
    node: tree::Node,
) -> Result<Ref> {
    let plaintext = node.encode();
    let sealed = tree::seal_node_plaintext(keys, &plaintext)?;
    let reference = sealed.records_reference()?;
    batch.push(sealed, false)?;
    state.put_node(&reference.name, &plaintext)?;
    Ok(reference)
}

struct Capture {
    path: PathBuf,
    pinned: PinnedPages,
    full: bool,
    blob_full: bool,
    blob_changes: u64,
    prior: Option<(Ref, Root)>,
    tail: super::wal::WalTail,
    mark: Option<[u8; 32]>,
    wal_length: u64,
}

pub fn take_streaming(
    vault: &Vault,
    keys: &BackupKeys,
    state: &DeviceState,
    store: &dyn Store,
    options: Options<'_>,
) -> Result<Taken> {
    take_streaming_with_vault_slot(keys, state, store, options, |read| read(vault))
}

pub fn take_streaming_with_vault_slot(
    keys: &BackupKeys,
    state: &DeviceState,
    store: &dyn Store,
    options: Options<'_>,
    mut with_vault: impl FnMut(
        &mut dyn FnMut(&Vault) -> crate::error::Result<()>,
    ) -> crate::error::Result<()>,
) -> Result<Taken> {
    let mut capture = None;
    let mut failure = None;
    with_vault(&mut |vault| {
        let result = (|| -> Result<Capture> {
            if vault.depth.get() > 0 {
                return Err(invariant("a snapshot needs a vault between commits"));
            }
            let prior = previous(state, keys)?;
            let pinned = PinnedPages::begin_with_key(vault.path(), vault.db_key())?;
            let mark = disk_mark(vault.path())?;
            let tail = super::wal::frames_after(vault.path(), state.wal_position()?)?;
            let full = options.force_full
                || prior.is_none()
                || tail.invalid_tail
                || ((state.disk_mark()?.is_none()
                    || state.disk_mark()? != mark
                    || prior
                        .as_ref()
                        .is_some_and(|(_, r)| r.page_size != pinned.page_size()))
                    && !options.bugs.no_full_read());
            pinned.read(|connection| state.reconcile_on_force(connection, full))?;
            state.set_exclude_videos(options.exclude_videos)?;
            let blob_full = match &prior {
                None => true,
                Some((r, _)) => !state.has_blob_baseline(&r.name)?,
            };
            state.transaction(|s| s.begin_range_capture(blob_full))?;
            let blob_changes = state.captured_blob_changes()?;
            let wal_length =
                std::fs::metadata(super::wal::wal_path(vault.path())).map_or(0, |m| m.len());
            Ok(Capture {
                path: vault.path().to_owned(),
                pinned,
                full,
                blob_full,
                blob_changes,
                prior,
                tail,
                mark,
                wal_length,
            })
        })();
        match result {
            Ok(v) => capture = Some(v),
            Err(e) => failure = Some(e),
        }
        Ok(())
    })?;
    if let Some(error) = failure {
        return Err(error);
    }
    let mut capture = capture.ok_or_else(|| invariant("vault slot did not run"))?;
    let mut batch = RecordsBatch::new(store)?;
    if let Some(on_pin) = options.on_pin {
        on_pin();
    }
    let page_size = capture.pinned.page_size();
    let page_count = capture.pinned.page_count();
    let count = capture.pinned.range_count();
    let writes = capture.pinned.history()?.0;
    let user_version = u64::try_from(capture.pinned.user_version()?)
        .map_err(|_| invariant("negative schema version"))?;
    let full = capture.full;
    if count > super::wal::MAX_RANGES {
        return Err(invariant("database exceeds the physical range tree"));
    }
    let mut dirty = std::mem::take(&mut capture.tail.ranges);
    if full {
        dirty = super::wal::RangeSet::default();
    } else {
        state.captured_dirty_ranges(&mut dirty)?;
    }
    if let Some((_, prior)) = &capture.prior
        && prior.page_count != page_count
    {
        for index in prior.range_count().min(count).saturating_sub(1)..count {
            dirty.insert(index)?;
        }
    }
    let mut accumulator = if full {
        [0; 32]
    } else {
        capture
            .prior
            .as_ref()
            .map_or([0; 32], |(_, r)| r.db_accumulator)
    };
    let indices: Box<dyn Iterator<Item = u64>> = if full {
        Box::new(0..count)
    } else {
        Box::new(dirty.into_iter().filter(move |i| *i < count))
    };
    for index in indices {
        let bytes = capture.pinned.range(index)?;
        let tag = tree::range_tag(index, bytes);
        if !full && let Some(old) = state.range_tag(index)? {
            tree::accumulator_sub(&mut accumulator, &old);
        } else if !full
            && capture
                .prior
                .as_ref()
                .is_some_and(|(_, r)| index < r.range_count())
        {
            return Err(invariant(
                "incremental snapshot is missing a prior range tag",
            ));
        }
        tree::accumulator_add(&mut accumulator, &tag);
        let sealed = sealed::seal_records(keys, bytes)?;
        let reference = sealed.records_reference()?;
        batch.push(sealed, true)?;
        state.stage_range_capture(index, &reference, &tag)?;
        if std::fs::metadata(super::wal::wal_path(&capture.path))
            .map_or(0, |m| m.len())
            .saturating_sub(capture.wal_length)
            > MAX_PIN_WAL_BYTES
        {
            capture.pinned.end()?;
            with_vault(&mut |vault| {
                if let Err(e) = fold_wal_if_needed(vault, state, options.now_ms, 0) {
                    failure = Some(e);
                }
                Ok(())
            })?;
            if let Some(error) = failure {
                return Err(error);
            }
            if full {
                state.set_disk_mark(None)?;
            }
            return Err(super::PlaneError::SnapshotRestart);
        }
    }
    if !full
        && let Some((_, prior)) = &capture.prior
        && count < prior.range_count()
    {
        state.visit_range_tags(count, prior.range_count(), &mut |_, tag| {
            tree::accumulator_sub(&mut accumulator, tag);
            Ok(())
        })?;
    }
    if full {
        capture.pinned.quick_check()?;
        if sealed::PlaintextHash::from_bytes(capture.pinned.schema_digest()?).to_hex()
            != crate::format::SCHEMA_DIGEST
        {
            return Err(invariant("vault schema differs from this build"));
        }
    }
    let ranges_read = capture.pinned.reads();
    capture.pinned.end()?;
    let verified = tree::VerifiedSource {
        keys,
        source: state,
    };
    let prior = capture.prior.as_ref().map(|(_, r)| r);
    let old_leaves = prior
        .map(|r| tree::range_branch_of(&verified, &r.range_root))
        .transpose()?
        .map_or(Vec::new(), |b| b.leaves);
    let mut range_leaves_read = 0_u64;
    let mut leaves = Vec::with_capacity(count.div_ceil(tree::LEAF_RANGES as u64) as usize);
    for leaf_index in 0..count.div_ceil(tree::LEAF_RANGES as u64) {
        let first = leaf_index * tree::LEAF_RANGES as u64;
        let len = (count - first).min(tree::LEAF_RANGES as u64) as usize;
        let updates = state
            .captured_range_leaf(first, len)?
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let old = old_leaves.get(leaf_index as usize);
        if updates.is_empty()
            && let Some(r) = old
            && prior.is_some_and(|p| {
                (p.range_count() - first).min(tree::LEAF_RANGES as u64) == len as u64
            })
        {
            leaves.push(*r);
            continue;
        }
        let previous = old
            .map(|r| {
                range_leaves_read += 1;
                tree::range_leaf_of(&verified, r)
            })
            .transpose()?;
        let ranges = (0..len)
            .map(|offset| {
                updates
                    .get(&(first + offset as u64))
                    .copied()
                    .or_else(|| {
                        previous
                            .as_ref()
                            .and_then(|p| p.ranges.get(offset).copied())
                    })
                    .ok_or_else(|| invariant("range capture is incomplete"))
            })
            .collect::<Result<Vec<_>>>()?;
        leaves.push(stash_node(
            keys,
            state,
            &mut batch,
            tree::Node::Leaf(tree::RangeLeaf { first, ranges }),
        )?);
    }
    let range_root = stash_node(
        keys,
        state,
        &mut batch,
        tree::Node::Branch(tree::RangeBranch { leaves }),
    )?;
    let blob_set_root = tree::blob_set_streaming(
        keys,
        &verified,
        &CaptureBlobSource { state },
        if capture.blob_full {
            None
        } else {
            prior.map(|r| &r.blob_set_root)
        },
        &mut |made| {
            let name = made.sealed.name;
            batch.push(made.sealed, false)?;
            state.put_node(&name, &made.plaintext)
        },
    )?;
    let mut nodes = Vec::new();
    let parent_root = capture.prior.as_ref().map(|(r, _)| r.name);
    let ancestors = capture
        .prior
        .as_ref()
        .map_or_else(Vec::new, |(r, p)| tree::ancestors_from_parent(&r.name, p));
    let schema_digest = *crate::format::SCHEMA_DIGEST
        .parse::<sealed::PlaintextHash>()?
        .as_bytes();
    let root = tree::make_root(
        keys,
        Header {
            writes,
            user_version,
            page_size,
            page_count,
            schema_digest,
            taken_at_ms: options.now_ms,
            db_accumulator: accumulator,
            parent_root,
            ancestors,
        },
        range_root,
        blob_set_root,
        &mut nodes,
    )?;
    for made in nodes {
        let name = made.sealed.name;
        batch.push(made.sealed, false)?;
        state.put_node(&name, &made.plaintext)?;
    }
    batch.flush()?;
    let ranges_new = batch.ranges_sent;
    let mut final_failure = None;
    with_vault(&mut |vault| {
        let result = (|| -> Result<()> {
            let main_changed = disk_mark(&capture.path)? != capture.mark;
            let after = super::wal::frames_after(&capture.path, capture.tail.position())?;
            state.transaction(|s| {
                s.promote_range_capture(count, &root.name)?;
                s.set_db_accumulator(&accumulator)?;
                s.set_device(&Device {
                    newest: Some((root.name, options.now_ms)),
                })?;
                s.clear_captured_dirty_ranges()?;
                s.add_dirty_ranges(after.ranges.iter(), options.now_ms)?;
                s.set_wal_position(if after.invalid_tail {
                    None
                } else {
                    after.position()
                })?;
                s.ack_blob_delta(writes)?;
                Ok(())
            })?;
            vault.with_exclusive_connection(|connection| {
                connection.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
                    row.get::<_, i64>(0)
                })?;
                let wal_bytes =
                    std::fs::metadata(super::wal::wal_path(&capture.path)).map_or(0, |m| m.len());
                if wal_bytes >= 16 * 1024 * 1024 {
                    truncate_if_idle(connection)?;
                }
                Ok(())
            })?;
            let saved_mark = if main_changed || after.invalid_tail {
                None
            } else {
                disk_mark(&capture.path)?
            };
            state.set_disk_mark(saved_mark.as_ref())?;
            Ok(())
        })();
        if let Err(error) = result {
            final_failure = Some(error);
        }
        Ok(())
    })?;
    if let Some(error) = final_failure {
        return Err(error);
    }
    Ok(Taken {
        root,
        full,
        ranges_read,
        range_leaves_read,
        ranges_new,
        entries_new: capture.blob_changes as usize,
        blobs_reused: !capture.blob_full && capture.blob_changes == 0,
        writes,
    })
}
