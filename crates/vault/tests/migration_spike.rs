//! Early migration spike (Wave 1D, #1254): proves forward-only climbs, Rust `step` transforms,
//! rebuilding `entity` itself in a rung while preserving every child, edge, revision and source,
//! atomic rollback on broken foreign keys, and exact `schema_digest` convergence.

use std::sync::Arc;

use centraid_blobs::{ByteStore, ContentBytes};
use centraid_vault::clock::{Clock as _, FixedClock, SeededIds};
use centraid_vault::commands::Registry;
use centraid_vault::format::{SCHEMA_DIGEST, schema_digest};
use centraid_vault::migrations::{BASELINE_SQL, LADDER, Migration, run_rungs};
use centraid_vault::rusqlite::Connection;
use centraid_vault::{Command, CommandStatus, Principal, Vault};
use serde_json::{Value, json};
use tempfile::TempDir;

struct SpikeVault {
    dir: TempDir,
    db_path: std::path::PathBuf,
    vault: Vault,
    clock: Arc<FixedClock>,
    registry: Registry,
}

impl SpikeVault {
    fn new(seed: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("vault.db");
        let clock = Arc::new(FixedClock::frozen());
        let store = ByteStore::open(dir.path().join("blobs")).expect("byte store");
        let vault = Vault::create_with(
            &db_path,
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new(seed)),
        )
        .expect("creates vault")
        .with_blobs(Box::new(ContentBytes::new(store)));
        vault.found("Home", "Owner").expect("founds vault");
        let registry = Registry::with_system_commands().expect("registry");
        Self {
            dir,
            db_path,
            vault,
            clock,
            registry,
        }
    }

    fn ok(&self, cmd: &str, input: Value) -> Value {
        self.clock.advance_ms(1_000);
        let out = self
            .vault
            .execute(
                &self.registry,
                &Principal::owner("phone"),
                &Command::new(cmd, input),
            )
            .unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert_eq!(out.status, CommandStatus::Executed, "{cmd}: {:?}", out.reason);
        out.output
    }

    fn id_of(&self, cmd: &str, input: Value) -> String {
        self.ok(cmd, input)["id"]
            .as_str()
            .expect("id")
            .to_owned()
    }

    fn count(&self, table: &str) -> i64 {
        self.vault
            .read(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?))
            .expect("counts rows")
    }

    fn close(self) -> (TempDir, std::path::PathBuf) {
        let dir = self.dir;
        let db_path = self.db_path;
        self.vault.close().expect("closes vault");
        (dir, db_path)
    }
}

fn check_clean(connection: &Connection) {
    let fk_rows: usize = connection
        .prepare("PRAGMA foreign_key_check")
        .expect("prepares fk check")
        .query_map([], |_row| Ok(()))
        .expect("runs fk check")
        .count();
    assert_eq!(fk_rows, 0, "PRAGMA foreign_key_check must be clean");

    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity check");
    assert_eq!(integrity, "ok");
}

#[test]
fn two_rung_climb_with_rust_steps_matches_fresh_schema_digest() {
    let sv = SpikeVault::new("spike_two_rung");
    let alice = sv.id_of("person.add", json!({ "title": "Alice" }));
    let note = sv.id_of("note.create", json!({ "title": "First Note" }));
    sv.ok(
        "note.edit",
        json!({ "id": &note, "body": "Hello migration spike" }),
    );
    sv.ok(
        "edge.add",
        json!({ "from": &note, "rel": "about", "to": &alice }),
    );
    let (_dir, db_path) = sv.close();

    let ladder = [
        LADDER[0],
        Migration {
            version: 2,
            name: "add note summary column",
            sql: "ALTER TABLE note ADD COLUMN summary TEXT;",
            step: Some(|c| {
                c.execute(
                    "UPDATE note SET summary = COALESCE(substr(body, 1, 12), '')",
                    [],
                )?;
                Ok(())
            }),
        },
        Migration {
            version: 3,
            name: "add spike cache table",
            sql: "CREATE TABLE spike_cache (
                    id BLOB PRIMARY KEY CHECK (length(id) = 16),
                    item_count INTEGER NOT NULL DEFAULT 0 CHECK (item_count >= 0)
                  ) STRICT;",
            step: Some(|c| {
                c.execute(
                    "INSERT INTO spike_cache (id, item_count)
                     SELECT id, 1 FROM entity WHERE kind = 'note'",
                    [],
                )?;
                Ok(())
            }),
        },
    ];

    let connection = Connection::open(&db_path).expect("opens sqlite");
    connection
        .pragma_update(None, "foreign_keys", "OFF")
        .expect("fks off");
    let reached = run_rungs(&connection, &ladder, 1).expect("climbs two rungs");
    assert_eq!(reached, 3);
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("fks on");
    check_clean(&connection);

    let user_version: i64 = connection
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("user_version");
    assert_eq!(user_version, 3);

    let note_bytes = centraid_vault::id::parse_id_bytes(&note).expect("note bytes");
    let summary: Option<String> = connection
        .query_row(
            "SELECT summary FROM note WHERE id = ?1",
            [note_bytes.as_slice()],
            |r| r.get(0),
        )
        .expect("summary");
    assert_eq!(summary.as_deref(), Some("Hello migrat"));

    let cached: i64 = connection
        .query_row("SELECT COUNT(*) FROM spike_cache", [], |r| r.get(0))
        .expect("cache count");
    assert_eq!(cached, 1);

    let fresh = Connection::open_in_memory().expect("in memory");
    fresh
        .pragma_update(None, "foreign_keys", "OFF")
        .expect("fks off");
    assert_eq!(
        run_rungs(&fresh, &ladder, 0).expect("founds fresh v3"),
        3
    );
    fresh
        .pragma_update(None, "foreign_keys", "ON")
        .expect("fks on");
    assert_eq!(
        schema_digest(&connection).expect("migrated digest"),
        schema_digest(&fresh).expect("fresh digest"),
        "migrated 2-rung schema_digest must equal freshly founded v3 schema_digest byte-for-byte"
    );
}

#[test]
fn entity_table_rebuild_preserves_all_children_edges_revisions_and_schema_digest() {
    let sv = SpikeVault::new("spike_entity_rebuild");
    let alice = sv.id_of("person.add", json!({ "title": "Alice" }));
    let _cal = sv.id_of(
        "container.create",
        json!({ "kind": "calendar", "title": "Work" }),
    );
    sv.ok(
        "event.propose",
        json!({
            "title": "Review",
            "starts": "2026-12-06T10:00",
            "ends": "2026-12-06T11:00",
            "zone": "UTC"
        }),
    );
    sv.ok(
        "task.add",
        json!({ "title": "Ship spike", "due": "2026-12-07" }),
    );
    let note = sv.id_of("note.create", json!({ "title": "Rebuild Note" }));
    sv.ok("note.edit", json!({ "id": &note, "body": "v1 body" }));
    sv.ok("note.edit", json!({ "id": &note, "body": "v2 body" }));
    sv.ok(
        "edge.add",
        json!({ "from": &note, "rel": "about", "to": &alice }),
    );

    let store = sv.vault.blobs().expect("blobs");
    let doc_hash = store.put(b"pdf-bytes").expect("doc bytes");
    sv.ok("blob.stage", json!({ "hash": &doc_hash, "size": 9 }));
    let account = sv.id_of(
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    );
    let txn = sv.id_of(
        "txn.add",
        json!({
            "account_id": &account,
            "posted_on": "2026-12-06",
            "amount_minor": -500,
            "title": "Tea"
        }),
    );
    sv.ok(
        "document.add",
        json!({
            "title": "Receipt",
            "blob": &doc_hash,
            "media_type": "application/pdf",
            "home": &txn
        }),
    );
    let img_hash = store.put(b"jpeg-bytes").expect("img bytes");
    sv.ok("blob.stage", json!({ "hash": &img_hash, "size": 10 }));
    sv.ok(
        "photo.add",
        json!({ "blob": &img_hash, "media_type": "image/jpeg", "home": &txn }),
    );
    sv.ok(
        "locker.add_item",
        json!({ "item_id": sv.vault.ids().next(), "type": "note", "title": "Secret", "fields": [] }),
    );

    let origin_id = sv.vault.ids().next();
    let source_id = sv.vault.ids().next();
    let origin_bytes = centraid_vault::id::parse_id_bytes(&origin_id).expect("origin bytes");
    let source_bytes = centraid_vault::id::parse_id_bytes(&source_id).expect("source bytes");
    let alice_bytes = centraid_vault::id::parse_id_bytes(&alice).expect("alice bytes");
    let at = sv.clock.now_ms();
    sv.vault
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO origin (id, system, ref, label, device_id, created_at) VALUES (?1, 'contacts', 'icloud', 'iCloud', 'phone-1', ?2)",
                centraid_vault::rusqlite::params![origin_bytes.as_slice(), at],
            )?;
            tx.connection().execute(
                "INSERT INTO source (id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at)
                 VALUES (?1, ?2, 'contacts', 'ext-alice', 'phone-1', ?3, 'person', '{\"title\":\"Alice\"}', ?4)",
                centraid_vault::rusqlite::params![
                    source_bytes.as_slice(),
                    origin_bytes.as_slice(),
                    alice_bytes.as_slice(),
                    at,
                ],
            )?;
            Ok(())
        })
        .expect("seeds source");

    let tables = [
        "entity",
        "person",
        "event",
        "task",
        "note",
        "document",
        "photo",
        "txn",
        "locker_item",
        "edge",
        "revision",
        "source",
    ];
    let before_counts: Vec<(&str, i64)> = tables.iter().map(|&t| (t, sv.count(t))).collect();
    for &(t, c) in &before_counts {
        assert!(c > 0, "expected populated rows in `{t}` before rebuild");
    }
    let max_n_before: i64 = sv
        .vault
        .read(|c| Ok(c.query_row("SELECT MAX(n) FROM entity", [], |r| r.get(0))?))
        .expect("max n");
    let (_dir, db_path) = sv.close();

    // Extract exact CREATE TABLE / INDEX / TRIGGER statements for `entity` from `BASELINE_SQL`
    // and execute a full SQLite table rebuild (CREATE entity_new, copy rows, DROP, RENAME, indexes, triggers).
    let entity_create_start = BASELINE_SQL
        .find("CREATE TABLE entity (")
        .expect("entity DDL");
    let entity_block_end = BASELINE_SQL
        .find("-- label_kind")
        .expect("entity block end");
    let entity_section = &BASELINE_SQL[entity_create_start..entity_block_end];
    let rebuild_table_sql =
        entity_section.replacen("CREATE TABLE entity (", "CREATE TABLE entity_new (", 1);
    let first_index = rebuild_table_sql
        .find("CREATE INDEX entity_by_title")
        .expect("first entity index");
    let entity_new_table = &rebuild_table_sql[..first_index];
    let entity_indexes_and_triggers = &rebuild_table_sql[first_index..];
    let rebuild_sql = format!(
        "{entity_new_table}
         INSERT INTO entity_new (n, id, kind, title, parent_id, parent_kind, created_at, updated_at,
                                 edit_version, deleted_at, purge_at, trashed_by, starred_at, archived_at,
                                 arrived_via, arrived_label)
         SELECT n, id, kind, title, parent_id, parent_kind, created_at, updated_at,
                edit_version, deleted_at, purge_at, trashed_by, starred_at, archived_at,
                arrived_via, arrived_label
           FROM entity;
         DROP TABLE entity;
         ALTER TABLE entity_new RENAME TO entity;
         {entity_indexes_and_triggers}
         CREATE TRIGGER edge_label_cascade_delete AFTER DELETE ON entity
           BEGIN DELETE FROM edge WHERE label_id = old.id AND label_id <> x''; END;
         CREATE TRIGGER task_leaves_its_section_with_its_list AFTER UPDATE OF parent_id ON entity
           WHEN new.parent_id IS NOT old.parent_id
           BEGIN UPDATE task SET section_id = NULL WHERE id = new.id AND section_id IS NOT NULL; END;"
    );

    let rebuild_ladder = [
        LADDER[0],
        Migration {
            version: 2,
            name: "rebuild entity table",
            sql: Box::leak(rebuild_sql.into_boxed_str()),
            step: None,
        },
    ];
    let connection = Connection::open(&db_path).expect("opens sqlite");
    connection
        .pragma_update(None, "foreign_keys", "OFF")
        .expect("fks off");
    let reached = run_rungs(&connection, &rebuild_ladder, 1).expect("rebuilds entity via run_rungs");
    assert_eq!(reached, 2);
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("fks on");
    check_clean(&connection);

    for &(t, expected) in &before_counts {
        let actual: i64 = connection
            .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
            .expect("counts after rebuild");
        assert_eq!(actual, expected, "row count changed for `{t}`");
    }
    assert_eq!(
        schema_digest(&connection).expect("rebuilt digest"),
        SCHEMA_DIGEST,
        "rebuilding entity must preserve SCHEMA_DIGEST byte-for-byte"
    );

    connection
        .pragma_update(None, "user_version", 1)
        .expect("resets user_version to head v1 for reopen");
    drop(connection);
    let reopened = Vault::open(&db_path).expect("reopens rebuilt vault");
    let registry = Registry::with_system_commands().expect("registry");
    let created = reopened
        .execute(
            &registry,
            &Principal::owner("phone"),
            &Command::new("person.add", json!({ "title": "After Rebuild" })),
        )
        .expect("creates post-rebuild person");
    assert_eq!(created.status, CommandStatus::Executed);
    let next_id = created.output["id"].as_str().unwrap().to_owned();
    let next_bytes = centraid_vault::id::parse_id_bytes(&next_id).expect("next bytes");
    let next_n: i64 = reopened
        .read(|c| {
            Ok(c.query_row(
                "SELECT n FROM entity WHERE id = ?1",
                [next_bytes.as_slice()],
                |r| r.get(0),
            )?)
        })
        .expect("next n");
    assert!(
        next_n > max_n_before,
        "AUTOINCREMENT must advance past {max_n_before}, got {next_n}"
    );
}

#[test]
fn rung_that_breaks_foreign_keys_rolls_back_atomically() {
    let sv = SpikeVault::new("spike_fk_rollback");
    let (_dir, db_path) = sv.close();

    let ladder = [
        LADDER[0],
        Migration {
            version: 2,
            name: "broken foreign key",
            sql: "INSERT INTO note (id, body)
                  VALUES (X'01010101010101010101010101010101', 'orphan');",
            step: None,
        },
    ];

    let connection = Connection::open(&db_path).expect("opens");
    connection
        .pragma_update(None, "foreign_keys", "OFF")
        .expect("fks off");
    let err = run_rungs(&connection, &ladder, 1).expect_err("broken FK must fail and roll back");
    assert!(err.to_string().contains("foreign key"), "{err}");

    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    assert_eq!(version, 1);
    let notes: i64 = connection
        .query_row("SELECT COUNT(*) FROM note", [], |r| r.get(0))
        .expect("notes");
    assert_eq!(notes, 0);
}
