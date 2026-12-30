use crate::backup_support;

use backup_support::{Rig, T0, common};
use centraid_media::sealed::{self, BackupKeys};
use centraid_vault::Vault;
use centraid_vault::backup::restore::Restore;
use centraid_vault::backup::state::DeviceState;
use centraid_vault::backup::store::MemoryStore;
use centraid_vault::backup::{
    snapshot::{self, Options},
    tree, wal,
};
use centraid_vault::pagesource::live_pins;

fn root_of(rig: &Rig, taken: &snapshot::Taken) -> tree::Root {
    tree::root_of(&rig.state, &taken.root).expect("root")
}
fn restore_taken(
    rig: &Rig,
    store: &MemoryStore,
    taken: &snapshot::Taken,
) -> BTreeMap<String, Vec<String>> {
    let out = tempfile::tempdir().expect("directory");
    let path = out.path().join("restored.db");
    let restore = Restore::open(&rig.keys, &[store], &taken.root.name).expect("opens");
    let report = restore.records(&path).expect("restores");
    assert!(report.checks.iter().any(|c| c.name == "db_accumulator"));
    centraid_vault::backup::drill::dump(&Vault::open(&path).expect("vault")).expect("dump")
}
use std::collections::BTreeMap;

#[test]
fn restoring_the_records_counts_bytes_up_to_the_whole_file() {
    let rig = Rig::new("records-progress");
    rig.grow(40, "progress");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    let taken = rig.snapshot(T0);
    let out = tempfile::tempdir().expect("directory");
    let restore = Restore::open(&rig.keys, &[&store], &taken.root.name).expect("opens");
    let mut seen = Vec::new();
    let report = restore
        .records_with(&out.path().join("restored.db"), &mut |done, total| {
            seen.push((done, total));
        })
        .expect("restores");
    assert_eq!(seen.first().map(|first| first.0), Some(0));
    assert_eq!(seen.last(), Some(&(report.bytes, report.bytes)));
    assert!(seen.windows(2).all(|pair| pair[0].0 <= pair[1].0));
}

#[test]
fn restoring_the_records_counts_each_range_as_it_arrives() {
    let rig = Rig::new("records-progress-each");
    rig.grow(40, "progress");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    let taken = rig.snapshot(T0);
    let out = tempfile::tempdir().expect("directory");
    let restore = Restore::open(&rig.keys, &[&store], &taken.root.name).expect("opens");
    let mut seen = Vec::new();
    let report = restore
        .records_with(&out.path().join("restored.db"), &mut |done, _| {
            seen.push(done);
        })
        .expect("restores");
    assert!(report.ranges > 1 && report.ranges <= 64, "one batch");
    assert_eq!(
        seen.len() as u64,
        report.ranges + 1,
        "the start, then one count per range"
    );
}

#[test]
fn first_snapshot_streams_every_range_without_a_disk_spool() {
    let rig = Rig::new("first-v7");
    rig.grow(40, "first");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    let taken = rig.snapshot(T0);
    let root = root_of(&rig, &taken);
    assert!(taken.full);
    assert!(root.range_count() > 4);
    assert_eq!(taken.ranges_read, root.range_count());
    assert_eq!(taken.ranges_new as u64, root.range_count());
    for range in tree::ranges_of(&rig.state, &root).expect("ranges") {
        assert!(store.has_bytes(&range.name));
    }
    let names = std::fs::read_dir(rig.vault().path().parent().expect("parent"))
        .expect("entries")
        .map(|p| p.expect("entry").file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(names.iter().all(|n| !n.contains("staging")));
    assert_eq!(live_pins(), 0);
    assert_eq!(
        restore_taken(&rig, &store, &taken),
        centraid_vault::backup::drill::dump(rig.vault()).expect("dump")
    );
}

#[test]
fn a_new_vault_groups_commit_metadata_in_one_backup_range() {
    let rig = Rig::new("commit metadata");
    let pin = centraid_vault::pagesource::PinnedPages::begin(rig.vault().path()).expect("pin");
    let range = |table| {
        let page = pin.root_page(table).expect("page lookup").expect("table");
        (page - 1) * pin.page_size() / tree::RANGE_BYTES as u64
    };
    assert_eq!(range("vault"), range("search_owed"));
    assert_eq!(range("vault"), range("sqlite_sequence"));
}

#[test]
fn one_page_edit_reads_one_range_and_updates_the_accumulator() {
    let rig = Rig::new("one-page-v7");
    rig.grow(40, "ranges");
    let first = rig.snapshot(T0);
    let before = root_of(&rig, &first);
    let raw = rig.raw();
    raw.execute("UPDATE vault SET writes=writes+1", [])
        .expect("edit");
    drop(raw);
    let next = rig.snapshot(T0 + 1);
    let after = root_of(&rig, &next);
    assert!(!next.full);
    assert_eq!(next.ranges_read, 1);
    assert_eq!(next.range_leaves_read, 1);
    assert_eq!(next.ranges_new, 1);
    assert_ne!(before.db_accumulator, after.db_accumulator);
    let old = tree::ranges_of(&rig.state, &before).expect("old");
    let new = tree::ranges_of(&rig.state, &after).expect("new");
    assert_eq!(
        old.iter()
            .zip(new)
            .filter(|(a, b)| a.name != b.name)
            .count(),
        1
    );
}

#[test]
fn quiet_wakes_never_force_periodic_or_daily_full_reads() {
    let rig = Rig::new("quiet-v7");
    rig.grow(20, "quiet");
    let first = rig.snapshot(T0);
    let root = root_of(&rig, &first);
    for round in 1..=12 {
        let next = rig.snapshot(T0 + round * 86_400_000);
        assert!(!next.full);
        assert_eq!(next.ranges_read, 0);
        assert_eq!(next.ranges_new, 0);
        assert_eq!(root_of(&rig, &next).db_accumulator, root.db_accumulator);
        assert!(next.blobs_reused);
    }
}

#[test]
fn outside_checkpoint_is_detected_from_the_persistent_disk_mark() {
    let rig = Rig::new("external-checkpoint-v7");
    rig.grow(40, "data");
    rig.snapshot(T0);
    let raw = rig.raw();
    raw.execute("UPDATE vault SET writes=writes+1", [])
        .expect("edit");
    raw.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        r.get::<_, i64>(0)
    })
    .expect("checkpoint");
    drop(raw);
    assert!(
        wal::frame_ranges(rig.vault().path())
            .expect("WAL")
            .is_empty()
    );
    let taken = rig.snapshot(T0 + 1);
    assert!(taken.full);
    assert_eq!(taken.ranges_read, root_of(&rig, &taken).range_count());
    assert_eq!(taken.ranges_new, 1);
}

#[test]
fn writes_during_the_pin_are_carried_to_the_next_snapshot() {
    let rig = Rig::new("pin-carry-v7");
    rig.grow(30, "before");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    rig.snapshot(T0);
    let before = centraid_vault::backup::drill::dump(rig.vault()).expect("dump");
    let during = || {
        common::insert_note(rig.vault(), "written while pinned").expect("commit");
    };
    let mut options = Options::at(T0 + 1);
    options.on_pin = Some(&during);
    let pinned = rig.snapshot_with(options);
    assert_eq!(live_pins(), 0);
    assert_eq!(restore_taken(&rig, &store, &pinned), before);
    let next = rig.snapshot(T0 + 2);
    assert!(next.ranges_read > 0);
    assert_eq!(
        restore_taken(&rig, &store, &next),
        centraid_vault::backup::drill::dump(rig.vault()).expect("dump")
    );
}

#[test]
fn a_snapshot_cannot_run_inside_a_commit() {
    let rig = Rig::new("in-commit-v7");
    let store = MemoryStore::new("desk");
    rig.vault()
        .commit(|_| {
            assert!(
                snapshot::take_streaming(
                    rig.vault(),
                    &rig.keys,
                    &rig.state,
                    &store,
                    Options::at(T0)
                )
                .is_err()
            );
            Ok(())
        })
        .expect("outer commit");
    assert!(rig.state.device().expect("device").newest.is_none());
    assert_eq!(live_pins(), 0);
}

#[test]
fn plane_a_records_only_blob_hashes_and_sizes_without_reading_media() {
    let rig = Rig::new("blob-set-v7");
    let original = rig.add_original(&b"original ".repeat(300));
    let thumb = rig.add_thumbnail(&original, b"preview", "2026-01-02T03:04:05.000Z");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    let taken = rig.snapshot(T0);
    let root = root_of(&rig, &taken);
    let entries = tree::entries_of(&rig.state, &root.blob_set_root).expect("set");
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|e| e.h == original));
    assert!(entries.iter().any(|e| e.h == thumb));
    assert!(!store.has_bytes(&sealed::chunk_name(&rig.keys, &original)));
    assert!(!store.has_bytes(&sealed::chunk_name(&rig.keys, &thumb)));
    let next = rig.snapshot(T0 + 1);
    assert!(next.blobs_reused);
    assert_eq!(root_of(&rig, &next).blob_set_root, root.blob_set_root);
}

#[test]
fn note_edits_reuse_blob_set_while_add_and_remove_change_it() {
    let rig = Rig::new("note-delta-v7");
    let first_blob = rig.add_original(b"one");
    let note = common::insert_note(rig.vault(), "notes").expect("note");
    let first = rig.snapshot(T0);
    let before = root_of(&rig, &first);
    let id = centraid_vault::id::parse_id_bytes(&note).expect("id");
    rig.vault()
        .commit(|tx| {
            tx.connection()
                .execute("UPDATE note SET body='edited' WHERE id=?1", [id])?;
            Ok(())
        })
        .expect("edit");
    let next = rig.snapshot(T0 + 1);
    assert!(next.blobs_reused);
    assert_eq!(root_of(&rig, &next).blob_set_root, before.blob_set_root);
    let second_blob = rig.add_original(b"two");
    let after = rig.snapshot(T0 + 2);
    let root = root_of(&rig, &after);
    assert_ne!(root.blob_set_root, before.blob_set_root);
    assert!(
        tree::lookup_entry(&rig.state, &root.blob_set_root, &first_blob)
            .expect("first")
            .is_some()
    );
    assert!(
        tree::lookup_entry(&rig.state, &root.blob_set_root, &second_blob)
            .expect("second")
            .is_some()
    );
}

#[test]
fn explicit_full_check_recomputes_the_same_accumulator() {
    let rig = Rig::new("full-check-v7");
    rig.grow(40, "full");
    let first = rig.snapshot(T0);
    let mut options = Options::at(T0 + 1);
    options.force_full = true;
    let full = rig.snapshot_with(options);
    assert!(full.full);
    assert_eq!(full.ranges_read, root_of(&rig, &full).range_count());
    assert_eq!(full.ranges_new, 0);
    assert_eq!(
        root_of(&rig, &first).db_accumulator,
        root_of(&rig, &full).db_accumulator
    );
}

#[test]
fn tail_growth_adds_new_tags_without_requiring_old_tags() {
    let rig = Rig::new("growth-v7");
    let first = rig.snapshot(T0);
    let before = root_of(&rig, &first).range_count();
    rig.grow(100, "growth");
    let next = rig.snapshot(T0 + 1);
    let root = root_of(&rig, &next);
    assert!(!next.full);
    assert!(root.range_count() > before);
    assert!(next.ranges_read >= root.range_count() - before);
    for i in 0..root.range_count() {
        assert!(rig.state.range_tag(i).expect("tag").is_some());
    }
}

#[test]
fn offline_wal_fold_keeps_every_write_for_the_next_incremental_capture() {
    let rig = Rig::new("fold-v7");
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    rig.snapshot(T0);
    rig.grow(40, "offline");
    assert!(snapshot::fold_wal_if_needed(rig.vault(), &rig.state, T0 + 1, 1).expect("folds"));
    assert!(!rig.state.dirty_ranges().expect("dirty").is_empty());
    let next = rig.snapshot(T0 + 2);
    assert_eq!(
        restore_taken(&rig, &store, &next),
        centraid_vault::backup::drill::dump(rig.vault()).expect("dump")
    );
    assert!(rig.state.dirty_ranges().expect("dirty").is_empty());
}

#[test]
fn a_busy_fold_keeps_its_new_main_marker_and_every_dirty_range() {
    use std::io::{Seek, SeekFrom, Write};

    let rig = Rig::new("busy-fold-marker");
    let person = rig.vault().self_id().expect("owner").expect("person");
    let id = centraid_vault::id::parse_id_bytes(&person).expect("person id");
    rig.vault()
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE entity SET arrived_via='vcard',arrived_label=?1 WHERE id=?2",
                rusqlite::params!["a".repeat(128 * 1024), id.as_slice()],
            )?;
            Ok(())
        })
        .expect("overflow pages in a valid arrival label");
    rig.snapshot(T0);
    let prior = rig.state.disk_mark().expect("marker");
    let raw = rig.raw();
    assert_eq!(
        raw.query_row(
            "SELECT count(*) FROM pragma_table_xinfo('entity') WHERE hidden<>0",
            [],
            |row| row.get::<_, i64>(0)
        )
        .expect("ordinary columns"),
        0
    );
    let rowid = raw
        .query_row("SELECT n FROM entity WHERE id=?1", [id.as_slice()], |row| {
            row.get::<_, i64>(0)
        })
        .expect("person row");
    let pages = raw
        .query_row("PRAGMA page_count", [], |row| row.get::<_, i64>(0))
        .expect("page count");
    // Backfill can advance only if the earlier page has no newer frame beyond the reader.
    let mut body = raw
        .blob_open(rusqlite::MAIN_DB, "entity", "arrived_label", rowid, false)
        .expect("in-place text update");
    body.seek(SeekFrom::Start(64 * 1024))
        .expect("overflow offset");
    body.write_all(b"b").expect("first committed page");
    drop(body);
    raw.execute("UPDATE vault SET writes=writes+1", [])
        .expect("first write counter");
    assert_eq!(
        raw.query_row("PRAGMA page_count", [], |row| row.get::<_, i64>(0))
            .expect("unchanged page count"),
        pages
    );
    drop(raw);
    let reader = rig.raw();
    reader.execute_batch("BEGIN").expect("read pin");
    reader
        .query_row("SELECT count(*) FROM entity", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("pins committed prefix");
    let later = rig.raw();
    later
        .execute("UPDATE vault SET writes=writes+1", [])
        .expect("later disjoint page");
    drop(later);
    let timeout = rig
        .vault()
        .read(|c| Ok(c.query_row("PRAGMA busy_timeout", [], |row| row.get::<_, i64>(0))?))
        .expect("timeout");
    assert!(snapshot::fold_wal_if_needed(rig.vault(), &rig.state, T0 + 1, 1).expect("fold"));
    assert_eq!(
        rig.vault()
            .read(|c| Ok(c.query_row("PRAGMA busy_timeout", [], |row| row.get::<_, i64>(0))?))
            .expect("restored timeout"),
        timeout
    );
    assert!(rig.state.wal_position().expect("position").is_some());
    let mark = rig.state.disk_mark().expect("updated marker");
    assert!(mark.is_some());
    assert_ne!(mark, prior);
    let dirty = rig.state.dirty_ranges().expect("durable dirty");
    assert!(!dirty.is_empty());
    let tail = wal::frames_after(
        rig.vault().path(),
        rig.state.wal_position().expect("position"),
    )
    .expect("consumed tail");
    assert_eq!(tail.frames_read, 0);
    reader.execute_batch("ROLLBACK").expect("releases reader");
    drop(reader);
    let next = rig.snapshot(T0 + 2);
    assert!(!next.full);
    assert_eq!(next.ranges_read, dirty.len() as u64);
}

#[test]
fn matching_disk_mark_survives_a_fresh_vault_handle() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("vault.db");
    let vault = Vault::create(&path).expect("vault");
    vault.found("Household", "Ada").expect("found");
    let state = DeviceState::open_beside(&path).expect("state");
    let keys = BackupKeys::from_root(&[1; 32], &[2; 32]);
    let store = MemoryStore::new("desk");
    snapshot::take_streaming(&vault, &keys, &state, &store, Options::at(T0)).expect("first");
    drop(vault);
    let open_probe = centraid_vault::testdoor::backup_open_probe(&path);
    let reopened = Vault::open(&path).expect("reopens");
    assert_eq!(open_probe.load(std::sync::atomic::Ordering::Relaxed), 0);
    let mut expected_dirty = state.dirty_ranges().expect("close-folded dirty ranges");
    let tail = wal::frames_after(&path, state.wal_position().expect("position")).expect("tail");
    expected_dirty.extend(tail.ranges);
    let next = snapshot::take_streaming(&reopened, &keys, &state, &store, Options::at(T0 + 1))
        .expect("wake");
    assert!(!next.full);
    assert_eq!(next.ranges_read, expected_dirty.len() as u64);
    let dirty_count = state.dirty_ranges().expect("remaining dirty").len();
    assert_eq!(dirty_count, 0);
    let quiet = snapshot::take_streaming(&reopened, &keys, &state, &store, Options::at(T0 + 2))
        .expect("quiet wake");
    assert_eq!(quiet.ranges_read, 0);
}

#[test]
fn consumed_wal_prefix_is_not_reparsed_on_quiet_wakes() {
    let rig = Rig::new("wal-cursor-v7");
    rig.snapshot(T0);
    let saved = rig.state.wal_position().expect("position");
    let tail = wal::frames_after(rig.vault().path(), saved).expect("tail");
    assert!(tail.ranges.is_empty());
    let raw = rig.raw();
    raw.execute("UPDATE vault SET writes=writes+1", [])
        .expect("edit");
    let next = wal::frames_after(rig.vault().path(), saved).expect("new tail");
    assert_eq!(next.ranges.len(), 1);
    assert!(next.consumed_frames > 0);
    if next.salts == tail.salts {
        assert!(next.consumed_frames > saved.map_or(0, |p| p.consumed_frames));
    }
    assert_eq!(tail.frames_read, 0);
}

#[test]
fn incomplete_blob_capture_does_not_change_the_prior_baseline() {
    let rig = Rig::new("capture-crash-v7");
    let first = rig.add_original(b"before");
    let taken = rig.snapshot(T0);
    let prior = root_of(&rig, &taken);
    let added = rig.add_original(b"after");
    rig.state
        .transaction(|s| s.begin_range_capture(false))
        .expect("capture");
    rig.state
        .transaction(|s| s.begin_range_capture(false))
        .expect("repeat after crash");
    let next = rig.snapshot(T0 + 1);
    let root = root_of(&rig, &next);
    let mut expected = vec![
        tree::BlobSetItem { h: first, size: 6 },
        tree::BlobSetItem { h: added, size: 5 },
    ];
    expected.sort_by_key(|e| e.h);
    let mut nodes = Vec::new();
    assert_eq!(
        root.blob_set_root,
        tree::build_blobs(&rig.keys, &expected, &mut nodes).expect("canonical")
    );
    assert_ne!(root.blob_set_root, prior.blob_set_root);
}

#[test]
fn include_videos_changes_policy_without_rewriting_the_blob_set() {
    let rig = Rig::new("include-policy-v7");
    rig.add_original(b"opaque locker bytes");
    let first = rig.snapshot(T0);
    let mut options = Options::at(T0 + 1);
    options.exclude_videos = true;
    let next = rig.snapshot_with(options);
    assert_eq!(
        root_of(&rig, &first).blob_set_root,
        root_of(&rig, &next).blob_set_root
    );
    assert_eq!(next.ranges_read, 0);
}

#[test]
fn schema_and_index_are_not_copied_into_the_backup_ledger() {
    let rig = Rig::new("index-separation-v7");
    common::insert_note(rig.vault(), "indexed words").expect("note");
    rig.vault().rebuild_index().expect("index");
    let taken = rig.snapshot(T0);
    let root = root_of(&rig, &taken);
    assert_eq!(
        root.schema_digest,
        centraid_vault::format::SCHEMA_DIGEST
            .parse::<sealed::PlaintextHash>()
            .expect("schema hash")
            .as_bytes()
            .to_owned()
    );
    assert_eq!(
        root.range_count(),
        rig.vault()
            .read(|c| Ok(
                c.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))? as u64 * 4096
            )
            .map(|n| n.div_ceil(65536)))
            .expect("length")
    );
}

#[test]
fn streamed_blob_set_splits_and_merges_to_the_same_canonical_root() {
    let rig = Rig::new("streamed-split-merge");
    let mut entries = (0_u64..256)
        .map(|i| tree::BlobSetItem {
            h: sealed::PlaintextHash::of(&i.to_be_bytes()),
            size: i,
        })
        .collect::<Vec<_>>();
    rig.vault()
        .commit(|tx| {
            for e in &entries {
                tx.connection().execute(
                    "INSERT INTO blob(hash,size) VALUES(?1,?2)",
                    rusqlite::params![e.h.as_bytes().as_slice(), e.size as i64],
                )?;
            }
            Ok(())
        })
        .expect("initial roster");
    rig.snapshot(T0);
    let added = tree::BlobSetItem {
        h: sealed::PlaintextHash::of(&999_u64.to_be_bytes()),
        size: 999,
    };
    rig.vault()
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO blob(hash,size) VALUES(?1,?2)",
                rusqlite::params![added.h.as_bytes().as_slice(), added.size as i64],
            )?;
            Ok(())
        })
        .expect("add");
    entries.push(added);
    entries.sort_by_key(|e| e.h);
    let split = rig.snapshot(T0 + 1);
    let mut rebuilt = Vec::new();
    assert_eq!(
        root_of(&rig, &split).blob_set_root,
        tree::build_blobs(&rig.keys, &entries, &mut rebuilt).expect("canonical split")
    );
    let removed = entries.remove(0);
    rig.vault()
        .commit(|tx| {
            tx.connection().execute(
                "DELETE FROM blob WHERE hash=?1",
                [removed.h.as_bytes().as_slice()],
            )?;
            Ok(())
        })
        .expect("remove");
    let merged = rig.snapshot(T0 + 2);
    let mut rebuilt = Vec::new();
    assert_eq!(
        root_of(&rig, &merged).blob_set_root,
        tree::build_blobs(&rig.keys, &entries, &mut rebuilt).expect("canonical merge")
    );
}

#[test]
fn a_missing_or_mismatched_marker_still_runs_the_open_integrity_check() {
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("vault.db");
    let vault = Vault::create(&path).expect("vault");
    vault.found("Household", "Ada").expect("founds");
    drop(vault);
    let probe = centraid_vault::testdoor::backup_open_probe(&path);
    let vault = Vault::open(&path).expect("untrusted open");
    assert_eq!(probe.load(Ordering::Relaxed), 1);
    let keys = BackupKeys::from_root(&[1; 32], &[2; 32]);
    let state = DeviceState::open_beside(&path).expect("state");
    let store = MemoryStore::new("desk");
    snapshot::take_streaming(&vault, &keys, &state, &store, Options::at(T0)).expect("snapshot");
    let raw = rusqlite::Connection::open(&path).expect("raw");
    raw.execute("UPDATE vault SET writes=writes+1", [])
        .expect("external write");
    raw.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    })
    .expect("external checkpoint");
    drop(raw);
    drop(vault);
    let reopened = Vault::open(&path).expect("mismatched open");
    assert_eq!(probe.load(Ordering::Relaxed), 2);
    drop(reopened);
}

#[test]
fn the_blob_scan_probe_catches_a_forced_reconcile_on_a_new_pin() {
    let rig = Rig::new("pin-probe-control");
    rig.snapshot(T0);
    let probe = centraid_vault::testdoor::backup_blob_read_probe(rig.vault()).expect("probe");
    let store = rig.records_sink.borrow();
    let mut options = Options::at(T0 + 1);
    options.force_full = true;
    assert!(
        snapshot::take_streaming(rig.vault(), &rig.keys, &rig.state, &*store, options).is_err()
    );
    assert!(probe.load(std::sync::atomic::Ordering::Relaxed) > 0);
    centraid_vault::testdoor::clear_backup_blob_read_probe(rig.vault()).expect("clears probe");
}

#[test]
fn a_restored_widget_keeps_its_recipe_and_reference_to_the_original_note() {
    use centraid_vault::{Command, CommandStatus, Principal, commands::Registry};
    use serde_json::json;

    let rig = Rig::new("restored-widget");
    let note = common::insert_note(rig.vault(), "Packing list").expect("note");
    let recipe = json!({
        "layout":"mix", "size":"large",
        "parts":[
            {"source":"note","style":"text","item_id":note},
            {"source":"water","style":"number","button":"glass"}
        ]
    });
    let result = rig
        .vault()
        .execute(
            &Registry::with_system_commands().expect("registry"),
            &Principal::owner("phone"),
            &Command::new(
                "vault.widget_create",
                json!({"title":"Travel","recipe":recipe}),
            ),
        )
        .expect("create widget");
    assert_eq!(
        result.status,
        CommandStatus::Executed,
        "{:?}",
        result.detail
    );
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    let taken = rig.snapshot(T0);
    let restored = restore_taken(&rig, &store, &taken);
    assert_eq!(restored["widget"].len(), 1);
    assert!(restored["widget"][0].contains(&note));
    assert_eq!(
        restored,
        centraid_vault::backup::drill::dump(rig.vault()).expect("dump")
    );
}
