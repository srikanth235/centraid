use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;

use centraid_media::sealed::{self, Class, Name, PlaintextHash, RecordsRef as Ref};
use rusqlite::OptionalExtension as _;

use super::engine::{Env, UNDO_KEEP_MS};
use super::store::{NAMES_PER_CALL, SnapshotEntry, Store, StoreError, delete_all};
use super::tree::{self, Node, NodeSource};
use super::{Result, invariant};

/// Daily snapshots kept.
pub const KEEP_DAILY: usize = 7;
/// Weekly snapshots kept.
pub const KEEP_WEEKLY: usize = 4;
/// Monthly snapshots kept.
pub const KEEP_MONTHLY: usize = 6;

const DAY_MS: u64 = 86_400_000;

fn month_of(ms: u64) -> i64 {
    let seconds = i64::try_from(ms / 1000).unwrap_or(0);
    let date = jiff::Timestamp::from_second(seconds)
        .map(|at| at.to_zoned(jiff::tz::TimeZone::UTC).date())
        .unwrap_or_default();
    i64::from(date.year()) * 12 + i64::from(date.month())
}

/// The snapshots to keep: the newest of each of the 7 most recent days that have one, of each of
/// the 4 most recent weeks, of each of the 6 most recent months, and the newest of all. A held
/// snapshot (its delete already in its week) is not a candidate. A snapshot dated after `now_ms`
/// is judged as taken at `now_ms`, and snapshots are ordered by signed `(epoch, generation)`
/// before any clock.
#[must_use]
pub fn keep_at(snapshots: &[SnapshotEntry], now_ms: u64) -> BTreeSet<Name> {
    let mut live: Vec<&SnapshotEntry> = snapshots
        .iter()
        .filter(|snapshot| snapshot.held_at_ms.is_none())
        .collect();
    live.sort_by_key(|snapshot| {
        std::cmp::Reverse((
            snapshot.epoch,
            snapshot.generation,
            snapshot.taken_at_ms.min(now_ms),
            snapshot.name,
        ))
    });
    let mut kept = BTreeSet::new();
    if let Some(newest) = live.first() {
        kept.insert(newest.name);
    }
    let mut buckets: [(BTreeSet<i64>, usize); 3] = [
        (BTreeSet::new(), KEEP_DAILY),
        (BTreeSet::new(), KEEP_WEEKLY),
        (BTreeSet::new(), KEEP_MONTHLY),
    ];
    for snapshot in live {
        let taken = snapshot.taken_at_ms.min(now_ms);
        let day = i64::try_from(taken / DAY_MS).unwrap_or(0);
        let keys = [day, day / 7, month_of(taken)];
        for ((seen, limit), key) in buckets.iter_mut().zip(keys) {
            if seen.len() < *limit && seen.insert(key) {
                kept.insert(snapshot.name);
            }
        }
    }
    kept
}

/// [`keep_at`] without a clock bound, for callers that do not pass `now_ms`.
#[must_use]
pub fn keep(snapshots: &[SnapshotEntry]) -> BTreeSet<Name> {
    keep_at(snapshots, u64::MAX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Collected {
    Pending {
        processed: usize,
    },
    Done {
        listed: usize,
        kept: usize,
        deleted: usize,
    },
    Doubt(String),
}

const GC_WORK: usize = 32;

fn keep_name(state: &super::state::DeviceState, name: &Name) -> Result<()> {
    state.connection().execute(
        "INSERT INTO gc_keep(name) VALUES(?1) ON CONFLICT(name) DO NOTHING",
        [name.as_bytes().as_slice()],
    )?;
    Ok(())
}

fn enqueue(state: &super::state::DeviceState, reference: &Ref) -> Result<()> {
    keep_name(state, &reference.name)?;
    state.connection().execute(
        "INSERT INTO gc_queue(name,reference) VALUES(?1,?2) ON CONFLICT(name) DO NOTHING",
        rusqlite::params![
            reference.name.as_bytes().as_slice(),
            reference.encode().as_slice()
        ],
    )?;
    Ok(())
}

fn root_reference(
    env: &Env<'_>,
    store: &dyn Store,
    name: &Name,
    memory: &std::sync::Arc<super::content::MemoryPool>,
) -> Result<Ref> {
    if let Some(plaintext) = env.state.get_node(name)? {
        return Ok(sealed::records_ref(env.keys, name, &plaintext)?.try_into()?);
    }
    let _memory = memory.acquire(2 * sealed::MAX_OBJECT_BYTES)?;
    let object = store.get_owned(name)?;
    let plaintext = sealed::open_checked(env.keys, name, Class::Records, None, None, &object)?;
    let reference = sealed::records_ref(env.keys, name, &plaintext)?.try_into()?;
    env.state.put_node(name, &plaintext)?;
    Ok(reference)
}

fn keep_partial(env: &Env<'_>) -> Result<()> {
    env.state.connection().execute("INSERT INTO gc_keep(name) SELECT name FROM ingest_pending_name WHERE 1 ON CONFLICT(name) DO NOTHING",[])?;
    env.state.connection().execute("INSERT INTO gc_keep(name) SELECT substr(range_ref,1,32) FROM snapshot_range WHERE 1 ON CONFLICT(name) DO NOTHING",[])?;
    env.state.connection().execute("INSERT INTO gc_keep(name) SELECT name FROM undone WHERE until_ms>?1 ON CONFLICT(name) DO NOTHING",[i64::try_from(env.now_ms).unwrap_or(i64::MAX)])?;
    for table in ["partial_ingest", "native_pause"] {
        let mut statement = env.state.connection().prepare(&format!(
            "SELECT rowid,length(chunk_hashes) FROM {table} ORDER BY rowid"
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let rowid: i64 = row.get(0)?;
            let bytes: i64 = row.get(1)?;
            let bytes = usize::try_from(bytes)
                .map_err(|_| invariant("an ingest hash length is negative"))?;
            if !bytes.is_multiple_of(32) || bytes > sealed::MAX_MANIFEST_CHUNKS * 32 {
                return Err(invariant("an ingest hash roster is malformed"));
            }
            let mut blob = env.state.connection().blob_open(
                rusqlite::MAIN_DB,
                table,
                "chunk_hashes",
                rowid,
                true,
            )?;
            let mut window = [0_u8; 64 * 1024];
            let mut remaining = bytes;
            while remaining > 0 {
                let count = remaining.min(window.len());
                blob.read_exact(&mut window[..count])?;
                for bytes in window[..count].chunks_exact(32) {
                    let hash = centraid_media::sealed::PlaintextHash::from_bytes(
                        bytes
                            .try_into()
                            .map_err(|_| invariant("an ingest hash is malformed"))?,
                    );
                    keep_name(env.state, &sealed::chunk_name(env.keys, &hash))?;
                }
                remaining -= count;
            }
        }
    }
    Ok(())
}

fn keep_manifest(env: &Env<'_>, name: &Name, manifest: sealed::BlobManifest) -> Result<()> {
    env.state.transaction(|state| {
        for hash in manifest.chunk_hashes {
            keep_name(state, &sealed::chunk_name(env.keys, &hash))?;
        }
        state.connection().execute(
            "UPDATE gc_queue SET done=1,local_frontier=NULL WHERE name=?1",
            [name.as_bytes().as_slice()],
        )?;
        Ok(())
    })
}

fn keep_excluded_local_chunk(
    env: &Env<'_>,
    name: &Name,
    hash: &PlaintextHash,
    size: u64,
) -> Result<Collected> {
    use super::content::frontier::Frontier;
    let saved: Option<Vec<u8>> = env.state.connection().query_row(
        "SELECT local_frontier FROM gc_queue WHERE name=?1",
        [name.as_bytes().as_slice()],
        |row| row.get(0),
    )?;
    let mut frontier = saved
        .as_deref()
        .map(Frontier::decode)
        .transpose()?
        .unwrap_or_default();
    let chunk_bytes = sealed::CHUNK_BYTES as u64;
    let remaining = size.saturating_sub(frontier.len());
    let Some(chunk) = env
        .read_local_chunk(hash, frontier.len() / chunk_bytes)?
        .filter(|chunk| chunk.len() as u64 == remaining.min(chunk_bytes) && remaining != 0)
    else {
        return Ok(Collected::Doubt(
            "a kept file has no readable copy".to_owned(),
        ));
    };
    let chunk_hash = frontier.push_chunk(&chunk)?;
    let done = frontier.len() == size;
    if done && frontier.finalize() != *hash.as_bytes() {
        env.state.connection().execute(
            "UPDATE gc_queue SET local_frontier=NULL WHERE name=?1",
            [name.as_bytes().as_slice()],
        )?;
        return Ok(Collected::Doubt(
            "a kept file no longer matches its hash".to_owned(),
        ));
    }
    env.state.transaction(|state| {
        keep_name(state, &sealed::chunk_name(env.keys, &chunk_hash))?;
        state.connection().execute(
            "UPDATE gc_queue SET done=?2,local_frontier=?3 WHERE name=?1",
            rusqlite::params![
                name.as_bytes().as_slice(),
                done,
                if done { None } else { Some(frontier.encode()?) }
            ],
        )?;
        Ok(())
    })?;
    Ok(Collected::Pending { processed: 1 })
}

pub fn collect(env: &Env<'_>, store: &dyn Store) -> Result<Collected> {
    let Some(gateway) = env.state.gateway(store.gateway_id())? else {
        return Err(invariant("collecting an unpaired gateway"));
    };
    let Some(head) = store.head()? else {
        return Ok(Collected::Doubt("the gateway has no head".into()));
    };
    let Some(memory) = super::content::MemoryPool::try_new(8 * 1024 * 1024 + 768 * 1024)? else {
        return Ok(Collected::Pending { processed: 0 });
    };
    let _io_memory = memory.acquire(576 * 1024)?;
    let target: Option<(Vec<u8>, u8)> = env
        .state
        .connection()
        .query_row("SELECT target,phase FROM gc_meta WHERE id=1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    if target.as_ref().is_none_or(|(target, phase)| {
        target.as_slice() != head.name.as_bytes().as_slice() || *phase == 2
    }) {
        let mut roots = keep_at(&store.snapshots()?, env.now_ms);
        roots.insert(head.name);
        if let Some((name, _)) = gateway.conf {
            roots.insert(name);
        }
        if let Some((name, _)) = env.state.device()?.newest {
            roots.insert(name);
        }
        roots.extend(env.state.pinned_checkpoints(store.gateway_id())?);
        let references = roots
            .iter()
            .map(|name| root_reference(env, store, name, &memory))
            .collect::<Result<Vec<_>>>();
        let references = match references {
            Ok(refs) => refs,
            Err(error) => return Ok(Collected::Doubt(error.to_string())),
        };
        env.state.transaction(|state| {
            state
                .connection()
                .execute_batch("DELETE FROM gc_queue;DELETE FROM gc_keep;DELETE FROM gc_meta;")?;
            state.connection().execute(
                "INSERT INTO gc_meta(id,target,phase) VALUES(1,?1,0)",
                [head.name.as_bytes().as_slice()],
            )?;
            for reference in references {
                enqueue(state, &reference)?;
            }
            for name in state.undone_names(store.gateway_id(), env.now_ms)? {
                keep_name(state, &name)?;
            }
            Ok(())
        })?;
    }
    let phase: u8 =
        env.state
            .connection()
            .query_row("SELECT phase FROM gc_meta WHERE id=1", [], |r| r.get(0))?;
    if phase == 2 {
        env.state.connection().execute("DELETE FROM gc_meta", [])?;
        return collect(env, store);
    }
    if phase == 0 {
        type Pending = (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>, Option<i64>);
        let work: Vec<Pending> = {
            let mut statement=env.state.connection().prepare("SELECT name,reference,blob_hash,blob_size FROM gc_queue WHERE done=0 ORDER BY name LIMIT ?1")?;
            statement
                .query_map([GC_WORK as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?
        };
        if work.is_empty() {
            env.state.transaction(|state| {
                keep_partial(env)?;
                state
                    .connection()
                    .execute("UPDATE gc_meta SET phase=1 WHERE id=1", [])?;
                Ok(())
            })?;
            return Ok(Collected::Pending { processed: 0 });
        }
        let processed = work.len();
        for (name, reference, hash, size) in work {
            let name = Name::from_bytes(
                name.try_into()
                    .map_err(|_| invariant("a collection name is malformed"))?,
            );
            if let Some(reference) = reference {
                let reference = Ref::decode(&reference)?;
                let cached = env.state.get_node(&name)?;
                let _memory = memory.acquire(if cached.is_some() {
                    768 * 1024
                } else {
                    2 * sealed::MAX_OBJECT_BYTES
                })?;
                let plaintext = match cached {
                    Some(plaintext) => {
                        if plaintext.len() > tree::MAX_NODE_PLAINTEXT_BYTES {
                            return Ok(Collected::Doubt(
                                "a cached tree node exceeds its bound".into(),
                            ));
                        }
                        let rebuilt: Ref = match sealed::records_ref(env.keys, &name, &plaintext)
                            .and_then(Ref::try_from)
                        {
                            Ok(reference) => reference,
                            Err(error) => return Ok(Collected::Doubt(error.to_string())),
                        };
                        if rebuilt != reference {
                            return Ok(Collected::Doubt(
                                "a cached tree node disagrees with its reference".into(),
                            ));
                        }
                        plaintext
                    }
                    None => {
                        let object = match store.get_owned(&name) {
                            Ok(object) => object,
                            Err(error) => return Ok(Collected::Doubt(error.to_string())),
                        };
                        match sealed::open_records(env.keys, &reference, &object) {
                            Ok(plaintext) => plaintext,
                            Err(error) => return Ok(Collected::Doubt(error.to_string())),
                        }
                    }
                };
                let node = match Node::decode(&plaintext) {
                    Ok(node) => node,
                    Err(error) => return Ok(Collected::Doubt(error.to_string())),
                };
                env.state.transaction(|state| {
                    match node {
                        Node::Root(root)=> {enqueue(state,&root.range_root)?;enqueue(state,&root.blob_set_root)?;},
                        Node::Branch(branch)=>for leaf in branch.leaves {enqueue(state,&leaf)?;},
                        Node::Leaf(leaf)=>for range in leaf.ranges {keep_name(state,&range.name)?;},
                        Node::BlobSet(node)=>match node.body {
                            tree::BlobSetBody::Children(children)=>for(_,child)in children {enqueue(state,&child)?;},
                            tree::BlobSetBody::Entries(entries)=>for blob in entries {
                                if blob.size<=sealed::CHUNK_BYTES as u64 {keep_name(state,&sealed::chunk_name(env.keys,&blob.h))?;}
                                else {
                                    let name=sealed::manifest_name(env.keys,&blob.h);keep_name(state,&name)?;
                                    state.connection().execute("INSERT INTO gc_queue(name,blob_hash,blob_size) VALUES(?1,?2,?3) ON CONFLICT(name) DO NOTHING",rusqlite::params![name.as_bytes().as_slice(),blob.h.as_bytes().as_slice(),i64::try_from(blob.size).map_err(|_|invariant("a blob is too large"))?])?;
                                }
                            },
                        },
                    }
                    state.connection().execute("UPDATE gc_queue SET done=1 WHERE name=?1",[name.as_bytes().as_slice()])?;
                    Ok(())
                })?;
            } else if let (Some(hash), Some(size)) = (hash, size) {
                let _memory = memory.acquire(2 * sealed::MAX_OBJECT_BYTES)?;
                let hash = centraid_media::sealed::PlaintextHash::from_bytes(
                    hash.try_into()
                        .map_err(|_| invariant("a collection blob hash is malformed"))?,
                );
                let size = u64::try_from(size).map_err(|_| invariant("a blob size is negative"))?;
                let manifest = match store.get_owned(&name) {
                    Ok(object) => {
                        match sealed::open_blob_manifest_owned(env.keys, &hash, size, object) {
                            Ok(manifest) => manifest,
                            Err(error) => return Ok(Collected::Doubt(error.to_string())),
                        }
                    }
                    Err(StoreError::Missing(_)) => {
                        if let Some(manifest) = env
                            .state
                            .blob_manifest(&hash)?
                            .filter(|m| m.total_size == size)
                        {
                            manifest
                        } else if env
                            .state
                            .blob_row(&hash)?
                            .is_some_and(|row| !row.must_backup && row.size == size)
                        {
                            // Protect every possible chunk before sweeping, even when the manifest never arrived.
                            return keep_excluded_local_chunk(env, &name, &hash, size);
                        } else {
                            return Ok(Collected::Doubt(
                                "a kept large blob has no authenticated manifest".into(),
                            ));
                        }
                    }
                    Err(StoreError::Damaged(_)) => {
                        return Ok(Collected::Doubt(
                            "a kept large blob has a damaged manifest".into(),
                        ));
                    }
                    Err(error) => return Err(error.into()),
                };
                keep_manifest(env, &name, manifest)?;
            }
        }
        return Ok(Collected::Pending { processed });
    }
    keep_partial(env)?;
    let cursor: Option<Vec<u8>> = env.state.connection().query_row(
        "SELECT object_cursor FROM gc_meta WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    let cursor = cursor
        .map(|v| {
            v.try_into()
                .map(Name::from_bytes)
                .map_err(|_| invariant("a collection cursor is malformed"))
        })
        .transpose()?;
    let listing = store.list(cursor.as_ref(), NAMES_PER_CALL)?;
    if listing.is_empty() {
        let (listed, deleted): (i64, i64) = env.state.connection().query_row(
            "SELECT listed,deleted FROM gc_meta WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let kept: i64 =
            env.state
                .connection()
                .query_row("SELECT count(*) FROM gc_keep", [], |r| r.get(0))?;
        env.state
            .connection()
            .execute("UPDATE gc_meta SET phase=2 WHERE id=1", [])?;
        return Ok(Collected::Done {
            listed: listed as usize,
            kept: kept as usize,
            deleted: deleted as usize,
        });
    }
    let mut garbage = Vec::new();
    for entry in &listing {
        if env.now_ms.saturating_sub(entry.created_at_ms) < 86_400_000 {
            continue;
        }
        let kept: bool = env.state.connection().query_row(
            "SELECT EXISTS(SELECT 1 FROM gc_keep WHERE name=?1)",
            [entry.name.as_bytes().as_slice()],
            |r| r.get(0),
        )?;
        if !kept {
            garbage.push(entry.name);
        }
    }
    let bound = if env.bugs.unbound_delete() {
        store.head()?.map(|head| head.name)
    } else {
        Some(head.name)
    };
    let deleted = match delete_all(store, &garbage, bound.as_ref()) {
        Ok(deleted) => deleted.deleted.len() + deleted.freed.len(),
        Err(StoreError::HeadConflict { .. }) => {
            return Ok(Collected::Doubt("the head moved while collecting".into()));
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(last) = listing.last() {
        env.state.connection().execute(
            "UPDATE gc_meta SET object_cursor=?1,listed=listed+?2,deleted=deleted+?3 WHERE id=1",
            rusqlite::params![
                last.name.as_bytes().as_slice(),
                listing.len() as i64,
                deleted as i64
            ],
        )?;
    }
    Ok(Collected::Pending {
        processed: listing.len(),
    })
}

/// Names an Undo lifted: kept from collection for a week.
///
/// # Errors
/// The state's refusal, or the gateway's.
pub fn undo(env: &Env<'_>, store: &dyn Store, names: &[Name]) -> Result<u64> {
    let lifted = store.undo(Some(names))?;
    env.state
        .undone_add(store.gateway_id(), names, env.now_ms + UNDO_KEEP_MS)?;
    Ok(lifted)
}

/// The refs of a kept set, for tests that look at what survives.
///
/// # Errors
/// A missing node.
pub fn reachable(source: &dyn NodeSource, roots: &[Ref]) -> Result<BTreeMap<Name, ()>> {
    let mut names = BTreeSet::new();
    for root in roots {
        tree::collect_everything_into(source, root, &mut names)?;
    }
    Ok(names.into_iter().map(|name| (name, ())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(id: u8, epoch: u64, generation: u64, taken_at_ms: u64) -> SnapshotEntry {
        SnapshotEntry {
            name: Name::from_bytes([id; 32]),
            taken_at_ms,
            registered_at_ms: taken_at_ms,
            epoch,
            generation,
            held_at_ms: None,
            purge_after_ms: None,
        }
    }

    #[test]
    fn future_dated_snapshots_are_clamped_to_now_and_signed_order_wins() {
        let now = 1_750_000_000_000_u64;
        // Ten distinct days in the past (days 0..9 before now).
        let mut entries: Vec<SnapshotEntry> = (1..=10_u8)
            .map(|d| snap(d, 1, u64::from(11 - d), now - u64::from(d) * DAY_MS))
            .collect();
        // A snapshot from an older generation with a clock set far into the future,
        // and a newer generation taken at `now`.
        let future_old = snap(200, 1, 11, now + 365 * DAY_MS);
        let current = snap(201, 1, 12, now);
        entries.push(future_old);
        entries.push(current);

        let kept = keep_at(&entries, now);
        assert!(
            kept.contains(&current.name),
            "highest (epoch, generation) is newest and kept"
        );
        // Both `future_old` (clamped to `now`) and `current` (at `now`) fall in the same day/week/month
        // bucket, and `current` wins the bucket because its signed (epoch, generation) is greater.
        assert!(
            !kept.contains(&future_old.name),
            "future-dated older generation is clamped to now and loses the bucket to current"
        );
    }

    #[test]
    fn higher_epoch_orders_ahead_of_higher_generation_and_later_clock() {
        let now = 1_750_000_000_000_u64;
        let old_epoch = snap(1, 1, 99, now);
        let new_epoch = snap(2, 2, 1, now - 10_000);
        let kept = keep_at(&[old_epoch, new_epoch], now);
        // Same UTC day/week/month, so only the first in signed order is kept.
        assert_eq!(kept, BTreeSet::from([new_epoch.name]));
    }
}
