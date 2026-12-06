//! End-to-end SQLCipher at-rest encryption test (#1254 D11).
//!
//! Proves that a vault created with `Vault::create_encrypted` stores no plaintext SQLite header
//! or payload bytes on disk (in either `vault.db` or `vault.index.db`), refuses wrong or missing
//! keys, supports normal edits/history (`open_snapshot`) and FTS5 search when opened with the key,
//! passes `restore_check_with_key`, and works with `PinnedPages::begin_with_key`.

use std::sync::Arc;

use centraid_vault::backup::restore::restore_check_with_key;
use centraid_vault::clock::{Clock as _, FixedClock, SeededIds};
use centraid_vault::commands::Registry;
use centraid_vault::index::{drain_batch, index_file_for};
use centraid_vault::pagesource::PinnedPages;
use centraid_vault::{Command, CommandStatus, Principal, Vault};
use serde_json::json;

const CANARY: &str = "CANARY-SQLCIPHER-SECRET-99887766";

fn execute(vault: &Vault, registry: &Registry, clock: &FixedClock, cmd: &str, input: serde_json::Value) -> serde_json::Value {
    clock.advance_ms(1_000);
    let out = vault
        .execute(registry, &Principal::owner("phone"), &Command::new(cmd, input))
        .unwrap_or_else(|err| panic!("{cmd}: {err}"));
    assert_eq!(out.status, CommandStatus::Executed, "{cmd}: {:?}", out.reason);
    out.output
}

#[test]
fn encrypted_vault_hides_plaintext_on_disk_and_supports_edits_fts5_and_pagesource() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("vault.db");
    let index_path = index_file_for(&db_path);
    let db_key: [u8; 32] = [0x42; 32];
    let wrong_key: [u8; 32] = [0x99; 32];
    let clock = Arc::new(FixedClock::frozen());
    let registry = Registry::with_system_commands().expect("registry");

    {
        let vault = Vault::create_with_key(
            &db_path,
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new("sqlcipher")),
            Some(db_key),
        )
        .expect("creates encrypted vault");
        vault.found("Home", "Owner").expect("founds vault");

        let note = execute(
            &vault,
            &registry,
            &clock,
            "note.create",
            json!({ "title": "Encrypted Secret", "body": CANARY }),
        );
        let note_id = note["id"].as_str().expect("note id").to_owned();

        // Editing exercises history::open_snapshot on an encrypted WAL connection.
        execute(
            &vault,
            &registry,
            &clock,
            "note.edit",
            json!({ "id": note_id, "body": format!("{CANARY} updated revision") }),
        );

        let hits_before_finish: i64 = vault
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM search WHERE search MATCH 'SQLCIPHER'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .expect("queries FTS5 index");
        assert!(hits_before_finish >= 1, "expected FTS5 rows indexed on commit");

        let drained = vault
            .commit(|tx| drain_batch(tx.connection(), 64, clock.now_ms()))
            .expect("drains FTS5 index");
        assert_eq!(drained.value, 0, "inline reindex leaves zero owed rows");

        vault.finish().expect("checkpoints and closes vault");
    }

    let raw_db = std::fs::read(&db_path).expect("reads raw db bytes");
    let raw_index = std::fs::read(&index_path).expect("reads raw index bytes");
    assert!(
        !raw_db.starts_with(b"SQLite format 3\0"),
        "encrypted vault.db must not expose plaintext SQLite magic header"
    );
    assert!(
        !raw_index.starts_with(b"SQLite format 3\0"),
        "encrypted vault.index.db must not expose plaintext SQLite magic header"
    );
    assert!(
        !raw_db.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
        "encrypted vault.db must not contain plaintext canary"
    );
    assert!(
        !raw_index.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
        "encrypted vault.index.db must not contain plaintext canary"
    );

    assert!(Vault::open(&db_path).is_err(), "unkeyed open must fail");
    assert!(
        Vault::open_encrypted(&db_path, wrong_key).is_err(),
        "wrong-key open must fail"
    );
    assert!(
        restore_check_with_key(&db_path, None).is_err(),
        "unkeyed restore_check must fail"
    );
    let report = restore_check_with_key(&db_path, Some(&db_key)).expect("keyed restore_check");
    assert!(report.is_clean(), "expected clean integrity/fk check: {report:?}");

    let reopened = Vault::open_encrypted(&db_path, db_key).expect("opens encrypted vault");
    let (body, fts_hits): (String, i64) = reopened
        .read(|conn| {
            let body: String = conn.query_row(
                "SELECT body FROM note WHERE body LIKE '%updated revision%'",
                [],
                |row| row.get(0),
            )?;
            let fts_hits: i64 = conn.query_row(
                "SELECT COUNT(*) FROM search WHERE search MATCH 'SQLCIPHER'",
                [],
                |row| row.get(0),
            )?;
            Ok((body, fts_hits))
        })
        .expect("reads reopened encrypted vault");
    assert!(body.contains(CANARY));
    assert!(fts_hits >= 1, "expected FTS5 search to match indexed canary");

    assert!(PinnedPages::begin(&db_path).is_err(), "unkeyed PinnedPages must fail");
    let mut pinned =
        PinnedPages::begin_with_key(&db_path, Some(&db_key)).expect("keyed PinnedPages opens");
    assert!(pinned.range_count() > 0);
    let range0 = pinned.range(0).expect("reads range 0 from encrypted DB");
    assert!(!range0.is_empty());
    pinned.end().expect("closes pinned pages");

    reopened.finish().expect("closes reopened vault");
}
