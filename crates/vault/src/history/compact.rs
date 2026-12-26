use std::collections::BTreeSet;

use rusqlite::Connection;

use crate::error::Result;

/// Newest revisions always preserved per entity so recent undo, quiet-save folding, and
/// `expected_rev` remain intact.
pub const DEFAULT_KEEP_RECENT: usize = 20;

/// Older revisions keep one keyframe every `DEFAULT_KEYFRAME_STRIDE` entries (plus the oldest).
pub const DEFAULT_KEYFRAME_STRIDE: usize = 10;

/// Entities inspected per bounded compaction step.
pub const DEFAULT_ENTITY_BATCH: usize = 50;

/// What one bounded keyframe revision compaction step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactedRevisions {
    /// Intermediate `revision` rows deleted in this step.
    pub compacted: usize,
    /// Unreferenced blob hashes collected after cascading `revision_blob` deletes.
    pub released_blobs: Vec<String>,
    /// Opaque entity cursor for the next bounded step, or `None` when the scan reached the end.
    pub next: Option<String>,
}

/// Whether any entity holds more revisions than `keep_recent`.
///
/// # Errors
/// A database error.
pub fn has_compactable(connection: &Connection, keep_recent: usize) -> Result<bool> {
    let keep_recent = i64::try_from(keep_recent.max(1)).unwrap_or(i64::MAX);
    Ok(connection.query_row(
        "SELECT EXISTS (
           SELECT 1 FROM revision
            GROUP BY entity_id
           HAVING COUNT(*) > ?1
         )",
        [keep_recent],
        |row| row.get(0),
    )?)
}

/// Compact redundant intermediate revisions for at most `limit` entities after `after`,
/// preserving the newest `keep_recent` revisions, keyframes every `keyframe_stride`, the oldest
/// revision, explicit `history.keep_version` captures, and any `body IS NOT NULL` row needed by
/// an older kept elided-body note revision.
///
/// # Errors
/// A database error.
pub fn compact_step(
    tx: &crate::log::CommitTx<'_>,
    after: Option<&str>,
    limit: usize,
    keep_recent: usize,
    keyframe_stride: usize,
) -> Result<CompactedRevisions> {
    let connection = tx.connection();
    let limit = limit.max(1);
    let keep_recent = keep_recent.max(1);
    let keyframe_stride = keyframe_stride.max(1);
    let after_bytes: Vec<u8> = match after.filter(|s| !s.is_empty()) {
        Some(id) => crate::id::parse_id_bytes(id)?.to_vec(),
        None => Vec::new(),
    };
    let mut entities: Vec<Vec<u8>> = {
        let mut stmt = connection.prepare_cached(
            "SELECT entity_id
               FROM revision
              WHERE entity_id > ?1
              GROUP BY entity_id
             HAVING COUNT(*) > ?2
              ORDER BY entity_id
              LIMIT ?3",
        )?;
        stmt.query_map(
            rusqlite::params![
                after_bytes.as_slice(),
                i64::try_from(keep_recent).unwrap_or(i64::MAX),
                i64::try_from(limit + 1).unwrap_or(i64::MAX),
            ],
            |row| row.get::<_, Vec<u8>>(0),
        )?
        .collect::<rusqlite::Result<_>>()?
    };
    let has_more = entities.len() > limit;
    entities.truncate(limit);
    let next = if has_more {
        entities
            .last()
            .map(|bytes| crate::id::format_id_bytes(bytes))
            .transpose()?
    } else {
        None
    };

    let mut read_revs = connection.prepare_cached(
        "SELECT seq, cause, body IS NOT NULL
           FROM revision
          WHERE entity_id = ?1
          ORDER BY seq ASC",
    )?;
    let mut read_blobs = connection.prepare_cached(
        "SELECT DISTINCT blob FROM revision_blob WHERE entity_id = ?1 AND seq = ?2",
    )?;
    let mut delete_rev =
        connection.prepare_cached("DELETE FROM revision WHERE entity_id = ?1 AND seq = ?2")?;

    let mut compacted = 0usize;
    let mut candidate_blobs = BTreeSet::new();

    for entity_bytes in &entities {
        let rows: Vec<(i64, String, bool)> = read_revs
            .query_map([entity_bytes.as_slice()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let keep = keyframe_mask(&rows, keep_recent, keyframe_stride);
        for (idx, (seq, _, _)) in rows.iter().enumerate() {
            if keep[idx] {
                continue;
            }
            let blob_rows: Vec<Vec<u8>> = read_blobs
                .query_map(rusqlite::params![entity_bytes.as_slice(), seq], |row| {
                    row.get(0)
                })?
                .collect::<rusqlite::Result<_>>()?;
            for raw in blob_rows {
                candidate_blobs.insert(crate::blob::encode_hash(&raw));
            }
            compacted += delete_rev.execute(rusqlite::params![entity_bytes.as_slice(), seq])?;
        }
    }

    let released_blobs = if candidate_blobs.is_empty() {
        Vec::new()
    } else {
        let hashes: Vec<String> = candidate_blobs.into_iter().collect();
        let collected = crate::blob::collect_hashes(connection, &hashes)?;
        for hash in &collected {
            tx.defer_blob_release(hash);
        }
        collected
    };

    Ok(CompactedRevisions {
        compacted,
        released_blobs,
        next,
    })
}

fn keyframe_mask(
    rows: &[(i64, String, bool)],
    keep_recent: usize,
    keyframe_stride: usize,
) -> Vec<bool> {
    let n = rows.len();
    if n <= keep_recent {
        return vec![true; n];
    }
    let recent_start = n.saturating_sub(keep_recent);
    let mut keep = vec![false; n];
    for slot in &mut keep[recent_start..] {
        *slot = true;
    }
    // The vector shrinks after each pass. Anchor checkpoints to the revision
    // sequence so reopening an unchanged vault never erases a kept version.
    let first = rows[0].0;
    let stride = i64::try_from(keyframe_stride).unwrap_or(i64::MAX);
    for (idx, (seq, cause, _)) in rows[..recent_start].iter().enumerate() {
        if (seq - first) % stride == 0 || cause == "history.keep_version" {
            keep[idx] = true;
        }
    }
    // Preserve the nearest newer revision with a stored `body` whenever an older kept revision
    // elided its `body`, so `read::fill_body` continues to reconstruct identical states.
    let mut need_next_body = false;
    for (idx, (_, _, has_body)) in rows.iter().enumerate() {
        if keep[idx] {
            need_next_body = !*has_body;
        } else if need_next_body && *has_body {
            keep[idx] = true;
            need_next_body = false;
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use crate::bytes::FsBlobStore;
    use crate::clock::{FixedClock, SeededIds};
    use crate::commands::Registry;
    use crate::history::{self, earlier_versions, head, version_state};
    use crate::{Command, CommandStatus, Principal, Vault};

    struct TestVault {
        _dir: tempfile::TempDir,
        vault: Vault,
        clock: Arc<FixedClock>,
        registry: Registry,
    }

    impl TestVault {
        fn new(seed: &str) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let clock = Arc::new(FixedClock::frozen());
            let store = FsBlobStore::open(dir.path().join("blobs")).expect("blob store");
            let vault = Vault::create_with(
                dir.path().join("vault.db"),
                Box::new(Arc::clone(&clock)),
                Box::new(SeededIds::new(seed)),
            )
            .expect("creates vault")
            .with_blobs(Box::new(store));
            vault.found("Home", "Owner").expect("founds");
            let registry = Registry::with_system_commands().expect("registry");
            Self {
                _dir: dir,
                vault,
                clock,
                registry,
            }
        }

        fn ok(&self, name: &str, input: serde_json::Value) -> serde_json::Value {
            self.clock.advance_ms(1_000);
            let out = self
                .vault
                .execute(
                    &self.registry,
                    &Principal::owner("phone"),
                    &Command::new(name, input),
                )
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                out.status,
                CommandStatus::Executed,
                "{name}: {:?}",
                out.detail
            );
            out.output
        }

        fn stage(&self, bytes: &[u8]) -> String {
            let hash = self
                .vault
                .blobs()
                .expect("blobs")
                .put(bytes)
                .expect("stores bytes");
            self.ok("blob.stage", json!({ "hash": hash, "size": bytes.len() }));
            hash
        }
    }

    #[test]
    fn repeated_compaction_keeps_the_same_old_checkpoints_and_the_newest_twenty() {
        let tv = TestVault::new("stable_keyframes");
        let note = tv.ok("note.create", json!({"title":"Journal","body":"Body 0"}))["id"]
            .as_str()
            .unwrap()
            .to_owned();
        for edit in 1..=52 {
            tv.ok(
                "note.edit",
                json!({"id":note,"body":format!("Body {edit}")}),
            );
        }
        let expected: Vec<i64> = (33..=52).rev().chain([31, 21, 11, 1]).collect();
        for expected_pruned in [28, 0, 0] {
            let pass = tv.vault.compact_revisions_step(None, 50).unwrap();
            assert_eq!(pass.compacted, expected_pruned);
            let versions = tv
                .vault
                .read(|db| earlier_versions(db, &note, None, 50))
                .unwrap();
            assert_eq!(
                versions.versions.iter().map(|v| v.seq).collect::<Vec<_>>(),
                expected
            );
        }
        let kept = tv
            .vault
            .read(|db| version_state(db, &note, 21))
            .unwrap()
            .unwrap();
        assert_eq!(kept["note"]["body"], "Body 20");
    }

    #[test]
    fn keyframe_compaction_preserves_window_keyframes_elided_bodies_and_collects_blobs() {
        let tv = TestVault::new("compact_history");

        // 1. A note with an elided-body title edit followed by body edits: ensure `fill_body`
        //    on the oldest keyframe still resolves the exact original body after compaction.
        let note_id = tv.ok(
            "note.create",
            json!({ "title": "Title 0", "body": "Initial words" }),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        tv.ok("note.edit", json!({ "id": &note_id, "title": "Title 1" }));
        for i in 2..=30 {
            tv.ok(
                "note.edit",
                json!({ "id": &note_id, "title": format!("Title {i}"), "body": format!("Body {i}") }),
            );
        }

        // 2. A document edited through 28 distinct blobs so intermediate `revision_blob` rows
        //    become unreferenced after compaction and are garbage-collected.
        let b0 = tv.stage(b"doc-v0");
        let doc_id = tv.ok(
            "document.add",
            json!({ "title": "Spec", "blob": &b0, "media_type": "text/plain" }),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut all_blobs = vec![b0];
        for i in 1..=28 {
            let next_blob = tv.stage(format!("doc-v{i}").as_bytes());
            all_blobs.push(next_blob.clone());
            let doc_bytes = crate::id::parse_id_bytes(&doc_id).unwrap();
            let blob_bytes = crate::blob::decode_hash(&next_blob).unwrap();
            tv.vault
                .commit(|tx| {
                    tx.connection().execute(
                        "UPDATE document SET blob = ?2 WHERE id = ?1",
                        rusqlite::params![doc_bytes.as_slice(), blob_bytes.as_slice()],
                    )?;
                    Ok(())
                })
                .expect("updates document blob");
        }

        // Compact one entity at a time via cursor pagination.
        let step1 = tv
            .vault
            .compact_revisions_step(None, 1)
            .expect("first compaction step");
        assert!(step1.compacted > 0);
        assert!(step1.next.is_some(), "cursor must point to next entity");

        let step2 = tv
            .vault
            .compact_revisions_step(step1.next.as_deref(), 1)
            .expect("second compaction step");
        assert!(step2.compacted > 0);
        assert_eq!(step2.next, None, "scan completes after second entity");

        // A follow-up pass finds nothing left to compact and writes nothing.
        let writes_before: i64 = tv
            .vault
            .read(|c| Ok(c.query_row("SELECT writes FROM vault", [], |r| r.get(0))?))
            .unwrap();
        let step3 = tv
            .vault
            .compact_revisions_step(None, 10)
            .expect("noop step");
        assert_eq!(step3.compacted, 0);
        let writes_after: i64 = tv
            .vault
            .read(|c| Ok(c.query_row("SELECT writes FROM vault", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(writes_before, writes_after);

        // `auto_vacuum = NONE` and `secure_delete = ON` remain intact.
        let (auto_vacuum, secure_delete): (i64, i64) = tv
            .vault
            .read(|c| {
                Ok((
                    c.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?,
                    c.query_row("PRAGMA secure_delete", [], |r| r.get(0))?,
                ))
            })
            .unwrap();
        assert_eq!(auto_vacuum, 0);
        assert_eq!(secure_delete, 1);

        // Oldest note revision (seq=1) had an elided body; its restored body must still be
        // `"Initial words"` (never replaced by `"Body 30"`).
        let oldest_note = tv
            .vault
            .read(|c| version_state(c, &note_id, 1))
            .unwrap()
            .expect("oldest keyframe preserved");
        assert_eq!(oldest_note["entity"]["title"], "Title 0");
        assert_eq!(oldest_note["note"]["body"], "Initial words");

        // Paged `earlier_versions` across compacted gaps stays coherent and ends cleanly.
        let (page1, page2) = tv
            .vault
            .read(|c| {
                let p1 = earlier_versions(c, &note_id, None, 10)?;
                let p2 = earlier_versions(c, &note_id, p1.next, 20)?;
                Ok((p1, p2))
            })
            .unwrap();
        assert_eq!(page1.versions.len(), 10);
        assert!(!page2.versions.is_empty());
        assert_eq!(page2.versions.last().unwrap().seq, 1);

        // Recent window of 20 revisions is intact, so `head` and `history.undo` still work.
        let head_before = tv.vault.read(|c| head(c, &note_id)).unwrap();
        assert_eq!(head_before, 30);
        tv.ok("history.undo", json!({ "id": &note_id }));
        let restored_title: String = tv
            .vault
            .read(|c| {
                Ok(c.query_row(
                    "SELECT title FROM entity WHERE id = ?1",
                    [crate::id::parse_id_bytes(&note_id).unwrap().as_slice()],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(restored_title, "Title 29");

        // Restoring the oldest keyframe (`seq = 1`) works via `history.restore_version`.
        tv.ok(
            "history.restore_version",
            json!({ "id": &note_id, "seq": 1 }),
        );
        let note_now = tv
            .vault
            .read(|c| history::current_state(c, &note_id))
            .unwrap()
            .unwrap();
        assert_eq!(note_now["entity"]["title"], "Title 0");
        assert_eq!(note_now["note"]["body"], "Initial words");

        // Unreferenced intermediate `revision_blob` hashes were collected from `blob` and
        // deleted from the byte store, while live/keyframe blobs remain present.
        let total_released = step1.released_blobs.len() + step2.released_blobs.len();
        assert!(total_released > 0, "expected intermediate blobs collected");
        let blobs = tv.vault.blobs().unwrap();
        for gone in step1.released_blobs.iter().chain(&step2.released_blobs) {
            assert!(
                blobs.get(gone).is_err(),
                "released blob {gone} must be removed from store"
            );
        }
        assert!(
            blobs.get(&all_blobs[0]).is_ok(),
            "oldest keyframe blob must survive"
        );
        assert!(
            blobs.get(all_blobs.last().unwrap()).is_ok(),
            "live blob must survive"
        );
    }
}
