//! The restore drill (spec §7, #1209, L6): back up with the real engine, lose everything, restore
//! from the tree in the order R3, and prove it is the vault that was lost.

use crate::backup_support;

use std::cell::RefCell;
use std::collections::BTreeMap;

use backup_support::{Rig, T0, common};
use centraid_media::sealed::{self, Class, Name, PlaintextHash};
use centraid_vault::Vault;
use centraid_vault::backup::drill::dump;
use centraid_vault::backup::engine::{Env, GatewayPass, Policy, Step};
use centraid_vault::backup::restore::{self, Restore};
use centraid_vault::backup::store::{MemoryStore, Store};
use centraid_vault::backup::tree::BlobSetItem as Entry;
use common::index as index_dump;

fn back_up(
    rig: &Rig,
    stores: &[&MemoryStore],
    now_ms: u64,
) -> centraid_vault::backup::snapshot::Taken {
    assert_eq!(stores.len(), 1, "v0 has one gateway");
    let store = stores[0];
    store.set_clock_ms(T0 * 2);
    rig.pair(store);
    let taken = rig.snapshot(now_ms);
    let env = Env::new(rig.vault(), &rig.keys, &rig.state, Policy::WIFI, now_ms);
    let mut pass = GatewayPass::new(&env, store).expect("pass");
    let mut done = false;
    for _ in 0..10000 {
        match pass.step().expect("step") {
            Step::Done => {
                done = true;
                break;
            }
            Step::Stopped(why) => panic!("backup stopped: {why:?}"),
            _ => {}
        }
    }
    assert!(done, "backup completes within its structural work bound");
    taken
}

fn rig_with_a_library(seed: &str) -> (Rig, Vec<PlaintextHash>) {
    let rig = Rig::new(seed);
    rig.grow(40, seed);
    let mut originals = Vec::new();
    for n in 0..4_u8 {
        let original = rig.add_original(
            &format!("photograph {n} of the lake ")
                .repeat(500)
                .into_bytes(),
        );
        rig.add_thumbnail(
            &original,
            format!("thumbnail {n}").as_bytes(),
            &format!("2026-02-{:02}T10:00:00.000Z", n + 1),
        );
        originals.push(original);
    }
    (rig, originals)
}

/// A chat with two versions of its last question, an answer that read an app, and a settled change
/// with one undone step: everything the versions, work line and receipts keep in the vault.
fn add_a_chat_with_versions(rig: &Rig) {
    let registry = centraid_vault::commands::Registry::with_system_commands().expect("a registry");
    let owner = centraid_vault::Principal::owner("phone");
    let run = |name: &str, input: serde_json::Value| {
        let outcome = rig
            .vault()
            .execute(
                &registry,
                &owner,
                &centraid_vault::Command::new(name, input),
            )
            .expect("runs");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "{name}: {:?}",
            outcome.detail
        );
        outcome.output
    };
    let task = run("task.add", serde_json::json!({"title": "Call Ana"}));
    let saved = run(
        "thread.save_turn",
        serde_json::json!({"turn":{"question":{"text":"What is due?"},
            "answer":{"outcome":"answered","text":"One open reminder.",
                "reply":{"kind":"items","of":"task","total":1},"cards":[{"entity_id": task["id"]}]}}}),
    );
    let thread = saved["thread_id"].as_str().expect("a thread").to_owned();
    run(
        "thread.save_turn",
        serde_json::json!({"thread_id": thread, "revise_last": true,
            "turn":{"question":{"text":"Add a reminder"},"answer":{"outcome":"proposed","text":"Add it?"}}}),
    );
    run(
        "thread.settle_proposal",
        serde_json::json!({"thread_id": thread, "outcome": "applied", "text": "Done.",
            "steps":[{"verb":"add","entity_id": task["id"]}]}),
    );
    run(
        "thread.settle_proposal",
        serde_json::json!({"thread_id": thread, "outcome": "applied", "undone":[0]}),
    );
}

#[test]
fn back_up_lose_everything_restore_in_the_order_of_r3_and_prove_it() {
    let (rig, originals) = rig_with_a_library("drill");
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let before = dump(rig.vault()).expect("dumps");
    assert!(before.values().map(Vec::len).sum::<usize>() > 40);

    // Everything is lost but the 24 words (the keys) and the gateway.
    let restored_dir = tempfile::tempdir().expect("a directory");
    let path = restored_dir.path().join("vault.db");
    let head = store.head().expect("head").expect("a head");
    assert_eq!(head.name, taken.root.name);
    let restore = Restore::open(&rig.keys, &[&store], &head.name).expect("opens the tree");

    let events: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let restored_media: RefCell<BTreeMap<PlaintextHash, Vec<u8>>> = RefCell::new(BTreeMap::new());
    let mut opened = |path: &std::path::Path| -> centraid_vault::backup::Result<()> {
        // THE VAULT OPENS after the records phase and before any media.
        let vault = Vault::open(path).expect("opens through the ladder");
        events
            .borrow_mut()
            .push(format!("open:{}", restored_media.borrow().len()));
        assert_eq!(
            dump(&vault).expect("dumps"),
            before,
            "the records are the vault that was lost"
        );
        Ok(())
    };
    let metadata = centraid_vault::backup::files::content_files(rig.vault())
        .expect("metadata")
        .into_iter()
        .map(|f| {
            (
                f.h,
                (
                    if f.variant.is_some() {
                        Class::Thumbnails
                    } else {
                        Class::Originals
                    },
                    centraid_vault::clock::parse_iso_ms(&f.created_at).unwrap_or(0),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut order: Vec<(i64, Class)> = Vec::new();
    let mut sink = |entry: &Entry, bytes: &[u8]| -> centraid_vault::backup::Result<()> {
        assert_eq!(PlaintextHash::of(bytes), entry.h);
        let (class, time) = metadata.get(&entry.h).copied().expect("blob metadata");
        order.push((time, class));
        restored_media.borrow_mut().insert(entry.h, bytes.to_vec());
        events.borrow_mut().push(format!("media:{class:?}"));
        Ok(())
    };
    let (records, thumbnails, originals_report) = restore
        .restore_all(&path, &mut opened, &mut sink)
        .expect("restores");

    let checks: Vec<&str> = records.checks.iter().map(|check| check.name).collect();
    assert_eq!(
        checks,
        [
            "ranges",
            "db_accumulator",
            "integrity_check",
            "application_id",
            "header",
            "schema",
            "semantic"
        ]
    );
    assert!(records.ranges > 2);
    assert_eq!(
        (thumbnails.restored, thumbnails.missing, thumbnails.damaged),
        (4, 0, 0)
    );
    assert_eq!(originals_report.restored, 4);
    let log = events.borrow();
    assert_eq!(
        log[0], "open:0",
        "the vault opened before a single photo came back"
    );
    assert!(
        log[1..5].iter().all(|event| event == "media:Thumbnails"),
        "{log:?}"
    );
    assert!(
        log[5..].iter().all(|event| event == "media:Originals"),
        "{log:?}"
    );
    // Newest first within a class.
    for class in [Class::Thumbnails, Class::Originals] {
        let times: Vec<i64> = order
            .iter()
            .filter(|(_, c)| *c == class)
            .map(|(t, _)| *t)
            .collect();
        assert!(
            times.windows(2).all(|pair| pair[0] >= pair[1]),
            "{class:?}: {times:?}"
        );
    }
    // Every original the member took is back, byte for byte.
    let media = restored_media.borrow();
    for original in &originals {
        assert!(media.contains_key(original));
    }
}

#[test]
fn a_chat_with_versions_a_reply_and_a_change_survives_backup_and_restore() {
    let rig = Rig::new("chat-drill");
    rig.grow(5, "chat-drill");
    add_a_chat_with_versions(&rig);
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let before = dump(rig.vault()).expect("dumps");
    let parts = before
        .get("message_part")
        .expect("message parts are backed up");
    assert!(parts.len() >= 2, "the card and the step row: {parts:?}");
    let messages = before.get("message").expect("messages are backed up");
    assert_eq!(messages.len(), 4, "both versions of the question stay");

    let restored_dir = tempfile::tempdir().expect("a directory");
    let path = restored_dir.path().join("vault.db");
    let head = store.head().expect("head").expect("a head");
    assert_eq!(head.name, taken.root.name);
    let restore = Restore::open(&rig.keys, &[&store], &head.name).expect("opens the tree");
    let mut opened = |_: &std::path::Path| -> centraid_vault::backup::Result<()> { Ok(()) };
    let mut sink = |_: &Entry, _: &[u8]| -> centraid_vault::backup::Result<()> { Ok(()) };
    restore
        .restore_all(&path, &mut opened, &mut sink)
        .expect("restores");
    let vault = Vault::open(&path).expect("opens through the ladder");
    assert_eq!(dump(&vault).expect("dumps"), before);
}

#[test]
fn one_gateway_reports_missing_originals_and_refuses_multi_gateway_restore() {
    let (rig, originals) = rig_with_a_library("single");
    let one = MemoryStore::new("one");
    let two = MemoryStore::new("two");
    let taken = back_up(&rig, &[&one], T0);
    assert!(one.lose_bytes(&centraid_media::sealed::chunk_name(
        &rig.keys,
        &originals[0]
    )));
    let dir = tempfile::tempdir().expect("directory");
    let restore = Restore::open(&rig.keys, &[&one], &taken.root.name).expect("root");
    restore
        .records(&dir.path().join("vault.db"))
        .expect("records");
    let report = restore.originals(&mut |_, _| Ok(())).expect("walks");
    assert_eq!((report.restored, report.missing), (3, 1));
    assert!(Restore::open(&rig.keys, &[&one, &two], &taken.root.name).is_err());
}

#[test]
fn a_range_that_rotted_on_the_gateway_is_refused_and_no_vault_is_claimed() {
    let (rig, _) = rig_with_a_library("damage");
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let ranges = {
        let restore =
            Restore::open(&rig.keys, &[&store as &dyn Store], &taken.root.name).expect("opens");
        centraid_vault::backup::tree::ranges_of(&restore, &restore.root).expect("ranges")
    };
    // A range rots on the gateway: it will not open, so no vault is claimed to be restored.
    assert!(store.flip_bit(&ranges[2].name));
    let dir = tempfile::tempdir().expect("a directory");
    let restore =
        Restore::open(&rig.keys, &[&store as &dyn Store], &taken.root.name).expect("opens");
    assert!(restore.records(&dir.path().join("v.db")).is_err());
}

#[test]
fn check_my_backup_restores_into_scratch_and_removes_it() {
    let (rig, _) = rig_with_a_library("check");
    let store = MemoryStore::new("desk");
    back_up(&rig, &[&store], T0);
    let scratch = rig.scratch.join("vault.scratch");
    let report = restore::check(&rig.keys, &store, &scratch).expect("checks");
    assert_eq!(
        (report.thumbnails_missing, report.originals_missing),
        (0, 0)
    );
    assert!(!scratch.exists(), "the scratch directory is gone");

    // A media chunk the gateway lost is reported, not hidden.
    let thumb = centraid_vault::backup::files::content_files(rig.vault())
        .expect("metadata")
        .into_iter()
        .find(|f| f.variant.is_some())
        .expect("thumbnail");
    let lost = centraid_media::sealed::chunk_name(&rig.keys, &thumb.h);
    assert!(store.lose_bytes(&lost));
    store.check_name(&lost).expect("the gateway notices");
    let report = restore::check(&rig.keys, &store, &scratch).expect("checks");
    assert_eq!(report.thumbnails_missing, 1);
}

#[test]
fn the_structural_check_still_judges_a_vault_file() {
    let rig = Rig::new("structural");
    rig.grow(5, "s");
    let raw = rig.raw();
    raw.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    })
    .expect("folds");
    let report = restore::restore_check(rig.vault().path()).expect("checks");
    assert!(report.is_clean());
    assert!(restore::restore_check(&rig.scratch.join("nothing.db")).is_err());
}

/// A photograph with a place, so the spatial index has a point to keep.
fn add_located_photo(rig: &Rig, title: &str, lat: f64, lon: f64) {
    let original = rig.add_original(format!("{title} pixels").as_bytes());
    let id = rig.vault().ids().next();
    let id_bytes = centraid_vault::id::parse_id_bytes(&id).expect("id bytes");
    let now = rig.vault().clock().now_text();
    let now_ms = centraid_vault::clock::parse_iso_ms(&now).expect("iso");
    rig.vault()
        .commit(|tx| {
            tx.insert_entity(&id, centraid_vault::model::Kind::Photo, title, &now)?;
            tx.connection().execute(
                "INSERT INTO photo (id, blob, media_type, form, effective_at, lat, lon)
                 VALUES (?1, ?2, 'image/jpeg', 'photo', ?3, ?4, ?5)",
                rusqlite::params![id_bytes, original.as_bytes().as_slice(), now_ms, lat, lon],
            )?;
            Ok(())
        })
        .expect("a located photograph");
}

fn copy_index_file(from: &std::path::Path, to: &std::path::Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut source = from.to_path_buf().into_os_string();
        source.push(suffix);
        let mut target = to.to_path_buf().into_os_string();
        target.push(suffix);
        if std::path::Path::new(&source).exists() {
            std::fs::copy(source, target).expect("copies");
        }
    }
}

/// An event, a task and a person's date, each with a reminder (raw rows isolate alert restore from
/// command validation; `reminder.add` creates the reminders), so the alert table has rows
/// of every shape to rebuild.
fn add_reminders(rig: &Rig) {
    const AT: &str = "2030-01-01T09:00:00.000Z";
    let (event, task, person, date) = (
        rig.vault().ids().next(),
        rig.vault().ids().next(),
        rig.vault().ids().next(),
        rig.vault().ids().next(),
    );
    let event_bytes = centraid_vault::id::parse_id_bytes(&event).expect("event id");
    let task_bytes = centraid_vault::id::parse_id_bytes(&task).expect("task id");
    let person_bytes = centraid_vault::id::parse_id_bytes(&person).expect("person id");
    let date_bytes = centraid_vault::id::parse_id_bytes(&date).expect("date id");
    rig.vault()
        .commit(|tx| {
            use centraid_vault::model::Kind;
            tx.insert_entity_in(&event, Kind::Event, "Standup", Some("calendar:default"), AT)?;
            tx.connection().execute(
                "INSERT INTO event (id, starts, timing) VALUES (?1, '2031-03-01T10:00', 'floating')",
                [event_bytes],
            )?;
            tx.insert_entity(&task, Kind::Task, "Call", AT)?;
            tx.connection().execute(
                "INSERT INTO task (id, due, due_timing) VALUES (?1, '2031-03-02T10:00', 'floating')",
                [task_bytes],
            )?;
            tx.insert_entity(&person, Kind::Person, "Ada", AT)?;
            tx.connection()
                .execute("INSERT INTO person (id) VALUES (?1)", [person_bytes])?;
            tx.connection().execute(
                "INSERT INTO person_date (id, person_id, kind, label, date)
                 VALUES (?1, ?2, 'birthday', NULL, '1990-03-14')",
                rusqlite::params![date_bytes, person_bytes],
            )?;
            Ok(())
        })
        .expect("the fixtures");
    let registry = centraid_vault::commands::Registry::with_system_commands().expect("a registry");
    for input in [
        serde_json::json!({ "entity_id": event, "offset_min": 10 }),
        serde_json::json!({ "entity_id": task, "offset_min": 30 }),
        serde_json::json!({ "entity_id": person, "date_id": date, "offset_min": 1440 }),
    ] {
        let outcome = rig
            .vault()
            .execute(
                &registry,
                &centraid_vault::Principal::owner("phone"),
                &centraid_vault::Command::new("reminder.add", input),
            )
            .expect("runs");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "{:?}",
            outcome.detail
        );
    }
}

fn alerts_of(vault: &Vault) -> Vec<String> {
    vault
        .read(|c| {
            let mut statement = c.prepare("SELECT * FROM ix.alert ORDER BY reminder_id")?;
            let columns = statement.column_count();
            let rows = statement
                .query_map([], |row| {
                    Ok(format!(
                        "{:?}",
                        (0..columns)
                            .map(|i| row.get::<_, rusqlite::types::Value>(i))
                            .collect::<rusqlite::Result<Vec<_>>>()?
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .expect("reads")
}

/// A restore brings back `vault.db` only. The index file (search, the spatial index, the alerts) is
/// derived data: it is founded again and written from the restored rows, so what is searched, found
/// on the map and alerted after a restore is what it was before the backup, even when an index
/// file built from NEWER rows stands where the restore lands (a vault restored over a damaged one).
#[test]
fn a_restore_founds_the_index_file_again_and_search_equals_the_backed_up_vault() {
    let (rig, _) = rig_with_a_library("index-restore");
    add_reminders(&rig);
    add_located_photo(&rig, "the harbour at dawn", 52.52, 13.405);
    rig.grow(3, "lighthouse");
    index_dump::drain(rig.vault());
    let dir = rig.scratch.dir().to_path_buf();
    let before = index_dump::dump(&dir);
    assert!(
        before.iter().any(|line| line.starts_with("geo|"))
            && before.iter().any(|line| line.contains("lighthouse")),
        "the backed-up vault has words and a point to find"
    );
    let alerts_before = alerts_of(rig.vault());
    assert_eq!(
        alerts_before.len(),
        3,
        "an event's, a task's and a person date's alert: {alerts_before:?}"
    );
    // The backup is taken with the index owed some rows (a commit's rest, not yet paid): the queue
    // is in `vault.db` and travels with it, and a restored vault pays it (and everything else).
    rig.vault()
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO search_owed (n) SELECT n FROM entity ORDER BY n LIMIT 5
                 ON CONFLICT (n) DO NOTHING",
                [],
            )?;
            Ok(())
        })
        .expect("owes");
    assert!(rig.vault().index_owed().expect("asks"));
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);

    // The vault goes on: more rows, so its index file now holds words the backup does not.
    rig.grow(2, "afterwards");
    index_dump::drain(rig.vault());
    assert_ne!(index_dump::dump(&dir), before);

    // A restore lands where an index file built from those newer rows stands.
    let restored_dir = tempfile::tempdir().expect("a directory");
    let path = restored_dir.path().join("vault.db");
    copy_index_file(
        &centraid_vault::index::index_file_for(rig.vault().path()),
        &centraid_vault::index::index_file_for(&path),
    );
    let restore =
        Restore::open(&rig.keys, &[&store as &dyn Store], &taken.root.name).expect("opens");
    let mut checked = false;
    // The index is rebuilt under the clock the backed-up vault ran on: a repeating reminder's next
    // alert is a function of "now", so a fair comparison holds the clock still.
    let clock = std::sync::Arc::clone(&rig.scratch.clock);
    let (records, _, _) = restore
        .restore_all_with(
            &path,
            &|| {
                (
                    Box::new(std::sync::Arc::clone(&clock)),
                    Box::new(centraid_vault::clock::SeededIds::new("restore")),
                )
            },
            &mut |opened_path| {
                let vault = Vault::open(opened_path).expect("opens through the ladder");
                assert!(
                    !vault.index_owed().expect("asks"),
                    "nothing is left owed to the index"
                );
                assert_eq!(alerts_of(&vault), alerts_before);
                checked = true;
                Ok(())
            },
            &mut |_, _| Ok(()),
        )
        .expect("restores");
    assert!(checked && records.ranges > 2);
    let after = index_dump::dump(restored_dir.path());
    assert_eq!(
        after, before,
        "search and the spatial index after a restore equal those before the backup"
    );
    assert!(
        !after.iter().any(|line| line.contains("afterwards")),
        "an index built from newer rows did not survive the restore"
    );
    // And the restored vault's index is exactly what a rebuild from its rows gives.
    index_dump::assert_equals_a_rebuild(restored_dir.path(), "after a restore");
}

/// Restoring over a path that has an index file and sidecars removes them, even when the restore
/// is driven in two steps (`records`, then the caller opens): the next open founds the file again
/// and owes it every entity.
#[test]
fn records_leaves_no_index_file_and_the_first_open_owes_every_entity() {
    let (rig, _) = rig_with_a_library("index-owed");
    index_dump::drain(rig.vault());
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let restored_dir = tempfile::tempdir().expect("a directory");
    let path = restored_dir.path().join("vault.db");
    copy_index_file(
        &centraid_vault::index::index_file_for(rig.vault().path()),
        &centraid_vault::index::index_file_for(&path),
    );
    let restore =
        Restore::open(&rig.keys, &[&store as &dyn Store], &taken.root.name).expect("opens");
    restore.records(&path).expect("restores");
    let beside: Vec<_> = std::fs::read_dir(restored_dir.path())
        .expect("lists")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    assert!(
        beside
            .iter()
            .all(|file| !centraid_vault::index::is_index_file(&path, file)),
        "no index file stood after the records: {beside:?}"
    );
    let vault = Vault::open(&path).expect("opens");
    assert!(
        vault.index_owed().expect("asks"),
        "a founded-again index owes every entity"
    );
    index_dump::drain(&vault);
    vault.finish().expect("closes");
    assert_eq!(
        index_dump::dump(restored_dir.path()),
        index_dump::dump(rig.scratch.dir())
    );
}

/// A backup of a vault founded on another baseline (tables this build's rung does not make) is
/// refused with a sentence and nothing is written: no vault file, no index file.
#[test]
fn a_backup_of_an_earlier_baseline_is_refused_with_a_sentence_before_anything_is_written() {
    use centraid_vault::backup::restore::RestoreError;
    use centraid_vault::migrations::Migration;
    let (rig, _) = rig_with_a_library("earlier");
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let restore =
        Restore::open(&rig.keys, &[&store as &dyn Store], &taken.root.name).expect("opens");
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("vault.db");
    // This build's rung one, with a table the backed-up vault does not have: the backed-up tables
    // are not the ones this rung makes, as when the backup was founded on the earlier baseline.
    let ladder = [Migration {
        version: 1,
        name: "baseline",
        sql: "CREATE TABLE a_table_of_another_baseline (id TEXT PRIMARY KEY) STRICT;",
        step: None,
    }];
    let error = restore.records_on(&ladder, &path).expect_err("refused");
    assert!(
        matches!(error, RestoreError::SchemaMismatch { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("tables are not rung"));
    assert_eq!(
        std::fs::read_dir(dir.path()).expect("lists").count(),
        0,
        "nothing was written"
    );
}

#[test]
fn every_restore_verifies_the_accumulator_and_preserves_the_existing_target_on_failure() {
    use centraid_vault::backup::store::Outgoing;
    use centraid_vault::backup::tree::{self, Node};
    let rig = Rig::new("bad-accumulator");
    rig.grow(20, "records");
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let mut root = tree::root_of(&rig.state, &taken.root).expect("root");
    root.db_accumulator[0] ^= 1;
    let object = Node::Root(Box::new(root))
        .seal(&rig.keys)
        .expect("sealed root");
    let name = object.name;
    store
        .bundle(&[Outgoing::of(name, object.object)])
        .expect("stores");
    let restore = Restore::open(&rig.keys, &[&store], &name).expect("opens root");
    let dir = tempfile::tempdir().expect("directory");
    let target = dir.path().join("vault.db");
    std::fs::write(&target, b"existing member vault").expect("existing file");
    let error = restore.records(&target).expect_err("accumulator mismatch");
    assert!(error.to_string().contains("db_accumulator"));
    assert_eq!(
        std::fs::read(&target).expect("existing file"),
        b"existing member vault"
    );
    assert!(!restore::partial_checkpoint_path(&target).exists());
}

#[test]
fn a_newer_schema_is_refused_before_creating_a_partial_target() {
    use centraid_vault::backup::store::Outgoing;
    use centraid_vault::backup::tree::{self, Node};
    let rig = Rig::new("newer-schema");
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let mut root = tree::root_of(&rig.state, &taken.root).expect("root");
    root.user_version += 1;
    let object = Node::Root(Box::new(root)).seal(&rig.keys).expect("root");
    let name = object.name;
    store
        .bundle(&[Outgoing::of(name, object.object)])
        .expect("stores");
    let restore = Restore::open(&rig.keys, &[&store], &name).expect("opens");
    let dir = tempfile::tempdir().expect("directory");
    assert!(matches!(
        restore.records(&dir.path().join("vault.db")),
        Err(restore::RestoreError::NewerBuild { .. })
    ));
    assert_eq!(std::fs::read_dir(dir.path()).expect("directory").count(), 0);
}

#[test]
fn intact_sqlite_pages_with_a_missing_host_row_are_refused() {
    let rig = Rig::new("semantic-orphan");
    let id = common::insert_note(rig.vault(), "must have a host").expect("note");
    let raw = rig.raw();
    raw.pragma_update(None, "foreign_keys", false)
        .expect("foreign keys");
    raw.execute(
        "DELETE FROM note WHERE id=?1",
        [centraid_vault::id::parse_id_bytes(&id).expect("id")],
    )
    .expect("delete host");
    drop(raw);
    let store = MemoryStore::new("desk");
    rig.pair(&store);
    let taken = rig.snapshot(T0);
    let restore = Restore::open(&rig.keys, &[&store], &taken.root.name).expect("opens");
    let dir = tempfile::tempdir().expect("directory");
    let target = dir.path().join("vault.db");
    let error = restore.records(&target).expect_err("missing host");
    assert!(error.to_string().contains("semantic"));
    assert!(!target.exists());
}

struct InterruptingStore {
    inner: MemoryStore,
    remaining: std::cell::Cell<Option<usize>>,
    fetched: std::cell::RefCell<Vec<Name>>,
    generated_leaves: Option<(sealed::BackupKeys, BTreeMap<Name, u64>)>,
}
impl Store for InterruptingStore {
    fn gateway_id(&self) -> &str {
        self.inner.gateway_id()
    }
    fn incarnation(&self) -> Result<[u8; 16], centraid_vault::backup::store::StoreError> {
        self.inner.incarnation()
    }
    fn exists(
        &self,
        names: &[Name],
    ) -> Result<Vec<Name>, centraid_vault::backup::store::StoreError> {
        self.inner.exists(names)
    }
    fn bundle(
        &self,
        parts: &[centraid_vault::backup::store::Outgoing],
    ) -> Result<
        Vec<(Name, centraid_vault::backup::store::FrameAnswer)>,
        centraid_vault::backup::store::StoreError,
    > {
        self.inner.bundle(parts)
    }
    fn get(
        &self,
        name: &Name,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, centraid_vault::backup::store::StoreError> {
        if let Some(left) = self.remaining.get() {
            if left == 0 {
                return Err(centraid_vault::backup::store::StoreError::Unreachable(
                    "interrupted".into(),
                ));
            }
            self.remaining.set(Some(left - 1));
        }
        self.fetched.borrow_mut().push(*name);
        if let Some((keys, leaves)) = &self.generated_leaves
            && let Some(first) = leaves.get(name)
        {
            let object = sealed::seal_records(keys, &synthetic_range_leaf(*first))
                .expect("generated leaf")
                .object;
            sink.write_all(&object)?;
            return Ok(object.len() as u64);
        }
        self.inner.get(name, sink)
    }
    fn head(
        &self,
    ) -> Result<
        Option<centraid_vault::backup::store::Head>,
        centraid_vault::backup::store::StoreError,
    > {
        self.inner.head()
    }
    fn set_head(
        &self,
        name: &Name,
        prev: Option<&Name>,
        at: u64,
        writes: u64,
    ) -> Result<centraid_vault::backup::store::Head, centraid_vault::backup::store::StoreError>
    {
        self.inner.set_head(name, prev, at, writes)
    }
    fn snapshots(
        &self,
    ) -> Result<
        Vec<centraid_vault::backup::store::SnapshotEntry>,
        centraid_vault::backup::store::StoreError,
    > {
        self.inner.snapshots()
    }
    fn list(
        &self,
        after: Option<&Name>,
        limit: usize,
    ) -> Result<
        Vec<centraid_vault::backup::store::ObjectEntry>,
        centraid_vault::backup::store::StoreError,
    > {
        self.inner.list(after, limit)
    }
    fn delete(
        &self,
        names: &[Name],
        root: Option<&Name>,
    ) -> Result<centraid_vault::backup::store::Deleted, centraid_vault::backup::store::StoreError>
    {
        self.inner.delete(names, root)
    }
    fn held(
        &self,
        after: Option<&Name>,
        limit: usize,
    ) -> Result<
        Vec<centraid_vault::backup::store::HeldEntry>,
        centraid_vault::backup::store::StoreError,
    > {
        self.inner.held(after, limit)
    }
    fn undo(
        &self,
        names: Option<&[Name]>,
    ) -> Result<u64, centraid_vault::backup::store::StoreError> {
        self.inner.undo(names)
    }
}

#[test]
fn interrupted_records_restore_resumes_after_the_last_durable_batch() {
    let rig = Rig::new("resume-ranges");
    for i in 0..3 {
        common::insert_note_with(
            rig.vault(),
            &format!("large {i}"),
            &"large records body ".repeat(150_000),
        )
        .expect("note");
    }
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let interrupted = InterruptingStore {
        inner: store.clone(),
        remaining: std::cell::Cell::new(None),
        fetched: std::cell::RefCell::new(Vec::new()),
        generated_leaves: None,
    };
    let restore = Restore::open(&rig.keys, &[&interrupted], &taken.root.name).expect("opens");
    let ranges = centraid_vault::backup::tree::ranges_of(&restore, &restore.root).expect("ranges");
    assert!(ranges.len() > 64);
    interrupted.fetched.borrow_mut().clear();
    interrupted.remaining.set(Some(64));
    let dir = tempfile::tempdir().expect("directory");
    let target = dir.path().join("vault.db");
    assert!(restore.records(&target).is_err());
    assert!(!target.exists());
    assert!(restore::partial_checkpoint_path(&target).exists());
    interrupted.remaining.set(None);
    interrupted.fetched.borrow_mut().clear();
    restore.records(&target).expect("resumes");
    let requested = interrupted.fetched.borrow().clone();
    let completed = ranges[..64]
        .iter()
        .map(|r| r.name)
        .collect::<std::collections::BTreeSet<_>>();
    let remaining = ranges[64..]
        .iter()
        .map(|r| r.name)
        .collect::<std::collections::BTreeSet<_>>();
    for name in completed.difference(&remaining) {
        assert!(
            !requested.contains(name),
            "completed range was downloaded twice"
        );
    }
    assert!(!restore::partial_checkpoint_path(&target).exists());
    let opened = Vault::open(&target).expect("opens");
    assert_eq!(
        dump(&opened).expect("dump"),
        dump(rig.vault()).expect("source")
    );
}

#[test]
fn adopted_records_seed_incremental_tags_without_another_gateway_read() {
    use centraid_vault::backup::{snapshot, state::DeviceState, tree, wal};
    let rig = Rig::new("adopt-baseline");
    rig.grow(40, "records");
    rig.add_original(b"original");
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let restore = Restore::open(&rig.keys, &[&store], &taken.root.name).expect("root");
    let dir = tempfile::tempdir().expect("directory");
    let partial = dir.path().join("incoming.db");
    let target = dir.path().join("vault.db");
    restore.records(&partial).expect("records");
    let state = DeviceState::open_beside(&target).expect("state");
    assert!(snapshot::record_restored_disk_mark(&partial, &state).is_err());
    let fetches = store.fetches();
    let source = DeviceState::open_beside(&partial).expect("verified metadata");
    restore::adopt_baseline(&rig.keys, &restore.root_ref, &source, &state, &partial)
        .expect("baseline");
    assert_eq!(store.fetches(), fetches);
    std::fs::rename(&partial, &target).expect("installs");
    snapshot::record_restored_disk_mark(&target, &state).expect("mark");
    let probe = centraid_vault::testdoor::backup_open_probe(&target);
    let vault = Vault::open(&target).expect("opens");
    assert_eq!(probe.load(std::sync::atomic::Ordering::Relaxed), 0);
    vault.close().expect("closes after deriving index");
    let vault = Vault::open(&target).expect("reopens adopted vault");
    assert_eq!(probe.load(std::sync::atomic::Ordering::Relaxed), 0);
    let mut expected_dirty = state.dirty_ranges().expect("dirty ranges");
    let tail = wal::frames_after(&target, state.wal_position().expect("position")).expect("tail");
    expected_dirty.extend(tail.ranges);
    let opened = snapshot::take_streaming(
        &vault,
        &rig.keys,
        &state,
        &store,
        snapshot::Options::at(T0 + 1),
    )
    .expect("derived index changes");
    assert!(!opened.full);
    assert_eq!(opened.ranges_read, expected_dirty.len() as u64);
    let quiet = snapshot::take_streaming(
        &vault,
        &rig.keys,
        &state,
        &store,
        snapshot::Options::at(T0 + 2),
    )
    .expect("quiet");
    assert!(!quiet.full);
    assert_eq!(quiet.ranges_read, 0);
    common::insert_note(&vault, "first edit after restore").expect("edit");
    let next = snapshot::take_streaming(
        &vault,
        &rig.keys,
        &state,
        &store,
        snapshot::Options::at(T0 + 3),
    )
    .expect("incremental edit");
    assert!(!next.full);
    assert_eq!(next.range_leaves_read, 1);
    assert_ne!(
        tree::root_of(&state, &next.root)
            .expect("root")
            .db_accumulator,
        restore.root.db_accumulator
    );
    let verified = dir.path().join("verified.db");
    Restore::open(&rig.keys, &[&store], &next.root.name)
        .expect("incremental root")
        .records(&verified)
        .expect("derived and member edits verify against the updated accumulator");
    let checked = Vault::open(&verified).expect("verified vault");
    assert_eq!(
        dump(&checked).expect("restored"),
        dump(&vault).expect("adopted")
    );
}

fn synthetic_range_leaf(first: u64) -> Vec<u8> {
    use centraid_vault::backup::tree::{LEAF_RANGES, Node, RANGE_BYTES, RangeLeaf};
    Node::Leaf(RangeLeaf {
        first,
        ranges: (0..LEAF_RANGES)
            .map(|offset| {
                let mut name = [0; 32];
                name[..8].copy_from_slice(&(first + offset as u64).to_be_bytes());
                name[31] = 1;
                sealed::RecordsRef {
                    name: Name::from_bytes(name),
                    digest: sealed::Digest::of(&name),
                    len: RANGE_BYTES as u32,
                    profile: sealed::EncodingProfile::Raw,
                }
            })
            .collect(),
    })
    .encode()
}

#[test]
fn the_largest_range_tree_is_walked_with_one_leaf_and_bounded_batches() {
    use centraid_vault::backup::store::Outgoing;
    use centraid_vault::backup::tree::{self, Node, RangeBranch, Root};
    let keys = sealed::BackupKeys::from_root(&[7; 32], &[42; 32]);
    let inner = MemoryStore::new("max-range-tree");
    let mut generated = BTreeMap::new();
    let mut leaves = Vec::new();
    for index in 0..tree::LEAF_RANGES {
        let first = (index * tree::LEAF_RANGES) as u64;
        let leaf = sealed::seal_records(&keys, &synthetic_range_leaf(first)).expect("leaf");
        generated.insert(leaf.name, first);
        leaves.push(leaf.records_reference().expect("reference"));
    }
    let branch = sealed::seal_records(&keys, &Node::Branch(RangeBranch { leaves }).encode())
        .expect("branch");
    let mut entries = (0_u64..5000)
        .map(|index| tree::BlobSetItem {
            h: PlaintextHash::of(&index.to_be_bytes()),
            size: index,
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.h);
    let mut blob_nodes = Vec::new();
    let blobs = tree::build_blobs(&keys, &entries, &mut blob_nodes).expect("blobs");
    let blob_node_count = blob_nodes.len();
    for batch in blob_nodes.chunks(32) {
        inner
            .bundle(
                &batch
                    .iter()
                    .map(|node| Outgoing::of(node.sealed.name, node.sealed.object.clone()))
                    .collect::<Vec<_>>(),
            )
            .expect("blob metadata");
    }
    drop(blob_nodes);
    let root = sealed::seal_records(
        &keys,
        &Node::Root(Box::new(Root {
            writes: 1,
            user_version: 1,
            page_size: 4096,
            page_count: (tree::LEAF_RANGES * tree::LEAF_RANGES) as u64 * tree::RANGE_BYTES as u64
                / 4096,
            schema_digest: [0; 32],
            taken_at_ms: T0,
            db_accumulator: [0; 32],
            range_root: branch.records_reference().expect("branch ref"),
            blob_set_root: blobs,
            parent_root: None,
            ancestors: Vec::new(),
        }))
        .encode(),
    )
    .expect("root");
    let name = root.name;
    inner
        .bundle(&[
            Outgoing::of(root.name, root.object),
            Outgoing::of(branch.name, branch.object),
        ])
        .expect("metadata");
    let store = InterruptingStore {
        inner,
        remaining: std::cell::Cell::new(None),
        fetched: std::cell::RefCell::new(Vec::new()),
        generated_leaves: Some((keys.clone(), generated)),
    };
    let restore = Restore::open(&keys, &[&store], &name).expect("lazy root");
    assert_eq!(store.fetched.borrow().len(), 2);
    let mut ranges = 0;
    let mut batches = 0;
    let mut maximum = 0;
    restore
        .visit_range_batches(&mut |first, references| {
            assert_eq!(first, ranges);
            assert!(references.len() <= 64);
            ranges += references.len() as u64;
            batches += 1;
            maximum = maximum.max(restore.cached_range_metadata_bytes());
            Ok(())
        })
        .expect("bounded walk");
    assert_eq!(ranges, 1024 * 1024);
    assert_eq!(batches, 1024 * 16);
    assert_eq!(store.fetched.borrow().len(), 1024 + 2);
    assert!(maximum < 256 * 1024, "retained metadata: {maximum}");
    assert!(maximum + 2 * tree::MAX_NODE_PLAINTEXT_BYTES < 512 * 1024);
    let retained = restore.cached_range_metadata_bytes();
    let mut visited = 0;
    let stats = restore
        .visit_entries(&mut |entry| {
            assert_eq!(entry, entries[visited]);
            visited += 1;
            assert_eq!(restore.cached_range_metadata_bytes(), retained);
            Ok(())
        })
        .expect("sorted bounded blob walk");
    assert_eq!(visited, entries.len());
    assert_eq!(stats.blob_count, entries.len() as u64);
    assert_eq!(
        stats.total_bytes,
        entries.iter().map(|entry| entry.size).sum::<u64>()
    );
    assert_eq!(store.fetched.borrow().len(), 1024 + 2 + blob_node_count);
}

#[test]
fn restore_all_streaming_restores_records_thumbnails_and_originals_through_scratch_files() {
    let (rig, originals) = rig_with_a_library("streaming-drill");
    let store = MemoryStore::new("desk");
    let taken = back_up(&rig, &[&store], T0);
    let before = dump(rig.vault()).expect("dumps");

    let restored_dir = tempfile::tempdir().expect("tempdir");
    let scratch_dir = restored_dir.path().join("stream-scratch");
    std::fs::create_dir_all(&scratch_dir).expect("scratch dir");
    let path = restored_dir.path().join("vault.db");
    let head = store.head().expect("head").expect("head");
    assert_eq!(head.name, taken.root.name);
    let restore = Restore::open(&rig.keys, &[&store], &head.name).expect("opens tree");

    let mut opened_rows = None;
    let mut opened = |p: &std::path::Path| -> centraid_vault::backup::Result<()> {
        let vault = Vault::open(p).expect("opens restored vault");
        opened_rows = Some(dump(&vault).expect("dumps"));
        Ok(())
    };
    let mut landed: BTreeMap<PlaintextHash, Vec<u8>> = BTreeMap::new();
    let mut sink = |entry: &Entry, file: &std::path::Path| -> centraid_vault::backup::Result<()> {
        let bytes = std::fs::read(file).expect("reads streamed temp file");
        assert_eq!(PlaintextHash::of(&bytes), entry.h);
        landed.insert(entry.h, bytes);
        Ok(())
    };
    let (records, thumbnails, originals_report) = restore
        .restore_all_streaming(&path, &scratch_dir, &mut opened, &mut sink)
        .expect("streaming restore succeeds");

    assert_eq!(opened_rows.expect("opened callback ran"), before);
    assert!(records.ranges > 0);
    assert_eq!(
        (thumbnails.restored, thumbnails.missing, thumbnails.damaged),
        (4, 0, 0)
    );
    assert_eq!(
        (
            originals_report.restored,
            originals_report.missing,
            originals_report.damaged
        ),
        (4, 0, 0)
    );
    for h in originals {
        assert!(landed.contains_key(&h), "missing streamed original {h:?}");
    }
}
