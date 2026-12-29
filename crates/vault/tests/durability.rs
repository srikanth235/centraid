//! Tier-1 real-disk durability, SQLCipher at-rest encryption, disk-full rollback,
//! and SIGKILL crash-recovery tests.
//!
//! These tests deliberately bypass `TemplateVault` and exercise real `Vault::create*` /
//! `Vault::open*` with `synchronous = FULL`, `fsync`, and child `SIGKILL` processes.

mod common;

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use centraid_vault::backup::restore::restore_check_with_key;
use centraid_vault::clock::{Clock as _, FixedClock, SeededIds};
use centraid_vault::commands::Registry;
use centraid_vault::format::APPLICATION_ID;
use centraid_vault::index::{drain_batch, index_file_for};
use centraid_vault::pagesource::PinnedPages;
use centraid_vault::stage::{self, Stage};
use centraid_vault::{
    Command as VaultCommand, CommandStatus, Principal, Vault, VaultError, durability_pragmas,
};
use serde_json::json;

// -----------------------------------------------------------------------------
// 1. Durability pragmas
// -----------------------------------------------------------------------------

#[test]
fn apple_targets_set_fullfsync() {
    let apple = durability_pragmas(true);
    for (name, value) in [("fullfsync", "ON"), ("checkpoint_fullfsync", "ON")] {
        assert!(
            apple.contains(&(name, value)),
            "an Apple build sets {name} = {value}: {apple:?}"
        );
    }
    let other = durability_pragmas(false);
    assert!(
        other.iter().all(|(name, _)| !name.contains("fullfsync")),
        "no other target does: {other:?}"
    );
    for list in [&apple, &other] {
        for pair in [
            ("journal_mode", "wal"),
            ("synchronous", "FULL"),
            ("secure_delete", "ON"),
        ] {
            assert!(list.contains(&pair), "{pair:?} is in {list:?}");
        }
    }
}

#[cfg(target_vendor = "apple")]
#[test]
fn a_vault_on_an_apple_target_reads_fullfsync_on() {
    let scratch = common::Scratch::durable_founded("pragmas").expect("a vault");
    for pragma in ["fullfsync", "checkpoint_fullfsync"] {
        let value: i64 = scratch
            .vault
            .read(|connection| {
                Ok(connection.query_row(&format!("PRAGMA {pragma}"), [], |r| r.get(0))?)
            })
            .expect("reads");
        assert_eq!(value, 1, "{pragma}");
    }
}

#[test]
fn a_founded_vault_reads_the_pragmas_the_list_names() {
    let scratch = common::Scratch::durable_founded("pragmas-real").expect("a vault");
    let sync: i64 = scratch
        .vault
        .read(|connection| Ok(connection.query_row("PRAGMA synchronous", [], |r| r.get(0))?))
        .expect("reads");
    let secure: i64 = scratch
        .vault
        .read(|connection| Ok(connection.query_row("PRAGMA secure_delete", [], |r| r.get(0))?))
        .expect("reads");
    assert_eq!(sync, 2, "synchronous = FULL");
    assert_eq!(secure, 1, "secure_delete = ON");
}

// -----------------------------------------------------------------------------
// 2. SQLCipher at-rest encryption
// -----------------------------------------------------------------------------

const SQLCIPHER_CANARY: &str = "CANARY-SQLCIPHER-SECRET-99887766";

fn execute(
    vault: &Vault,
    registry: &Registry,
    clock: &FixedClock,
    cmd: &str,
    input: serde_json::Value,
) -> serde_json::Value {
    clock.advance_ms(1_000);
    let out = vault
        .execute(
            registry,
            &Principal::owner("phone"),
            &VaultCommand::new(cmd, input),
        )
        .unwrap_or_else(|err| panic!("{cmd}: {err}"));
    assert_eq!(
        out.status,
        CommandStatus::Executed,
        "{cmd}: {:?}",
        out.detail
    );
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
            json!({ "title": "Encrypted Secret", "body": SQLCIPHER_CANARY }),
        );
        let note_id = note["id"].as_str().expect("note id").to_owned();

        execute(
            &vault,
            &registry,
            &clock,
            "note.edit",
            json!({ "id": note_id, "body": format!("{SQLCIPHER_CANARY} updated revision") }),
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
        assert!(
            hits_before_finish >= 1,
            "expected FTS5 rows indexed on commit"
        );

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
        !raw_db
            .windows(SQLCIPHER_CANARY.len())
            .any(|w| w == SQLCIPHER_CANARY.as_bytes()),
        "encrypted vault.db must not contain plaintext canary"
    );
    assert!(
        !raw_index
            .windows(SQLCIPHER_CANARY.len())
            .any(|w| w == SQLCIPHER_CANARY.as_bytes()),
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
    assert!(
        report.is_clean(),
        "expected clean integrity/fk check: {report:?}"
    );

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
    assert!(body.contains(SQLCIPHER_CANARY));
    assert!(
        fts_hits >= 1,
        "expected FTS5 search to match indexed canary"
    );

    assert!(
        PinnedPages::begin(&db_path).is_err(),
        "unkeyed PinnedPages must fail"
    );
    let mut pinned =
        PinnedPages::begin_with_key(&db_path, Some(&db_key)).expect("keyed PinnedPages opens");
    assert!(pinned.range_count() > 0);
    let range0 = pinned.range(0).expect("reads range 0 from encrypted DB");
    assert!(!range0.is_empty());
    pinned.end().expect("closes pinned pages");

    reopened.finish().expect("closes reopened vault");
}

// -----------------------------------------------------------------------------
// 3. Disk full (exact rollback verification)
// -----------------------------------------------------------------------------

fn cap_pages(vault: &Vault, pages: i64) {
    vault
        .commit(|tx| {
            tx.connection()
                .pragma_update(None, "max_page_count", pages)?;
            Ok(())
        })
        .expect("the cap is set");
}

fn page_count(vault: &Vault) -> i64 {
    vault
        .read(|connection| Ok(connection.query_row("PRAGMA page_count", [], |row| row.get(0))?))
        .expect("the count reads")
}

#[test]
fn a_note_save_preserves_disk_full_when_sqlite_already_rolled_back() {
    let scratch = common::Scratch::durable_founded("note-full").expect("founded vault");
    let vault = &scratch.vault;
    let registry = Registry::with_system_commands().expect("commands");
    let owner = Principal::owner("phone");
    let title = "Trip planning";
    let save = VaultCommand::new(
        "note.create",
        json!({ "title": title, "body": "Travel plans. ".repeat(4096) }),
    );
    let copies = || {
        vault
            .read(|db| Ok(centraid_vault::testdoor::live_entities_titled(db, title)))
            .expect("count notes")
    };
    cap_pages(vault, page_count(vault));
    let error = vault
        .execute(&registry, &owner, &save)
        .expect_err("the note needs more pages");
    assert!(error.is_disk_full(), "{error}");
    assert_eq!(copies(), 0);
    cap_pages(vault, 1_073_741_823);
    let saved = vault.execute(&registry, &owner, &save).expect("retry");
    assert_eq!(saved.status, CommandStatus::Executed);
    assert_eq!(copies(), 1);
}

#[test]
fn a_full_disk_at_the_log_insert_rolls_the_whole_commit_back() {
    let scratch = common::Scratch::durable_founded("diskfull").expect("a vault is founded");
    cap_pages(&scratch.vault, page_count(&scratch.vault) + 1);

    let mut error = None;
    let mut persons_before_fail: i64 = 0;
    let mut entities_before_fail: i64 = 0;

    for index in 0..200 {
        let (persons_now, entities_now): (i64, i64) = scratch
            .vault
            .read(|connection| {
                Ok(connection.query_row(
                    "SELECT (SELECT COUNT(*) FROM person), (SELECT COUNT(*) FROM entity)",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .expect("counts before attempt");
        let outcome = scratch.vault.commit(|tx| {
            tx.set_producer("test.full");
            for inner in 0..20 {
                common::add_person(
                    tx,
                    &format!("{index:08x}-0000-7000-8000-{inner:012x}"),
                    &"X".repeat(400),
                    "2026-01-01T00:00:00.000Z",
                )?;
            }
            Ok(())
        });
        if let Err(failure) = outcome {
            persons_before_fail = persons_now;
            entities_before_fail = entities_now;
            error = Some(failure);
            break;
        }
    }

    let error = error.expect("the cap was never reached");
    assert!(
        error.is_disk_full(),
        "the error is not DiskFull: {error} ({error:?})"
    );
    assert!(error.to_string().contains("disk is full"));

    let (persons_after, entities_after): (i64, i64) = scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT (SELECT COUNT(*) FROM person), (SELECT COUNT(*) FROM entity)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .expect("the counts read");

    assert_eq!(
        persons_after, persons_before_fail,
        "failing commit must not leak partial person rows"
    );
    assert_eq!(
        entities_after, entities_before_fail,
        "failing commit must not leak partial entity rows"
    );

    scratch
        .vault
        .commit(|tx| {
            tx.connection()
                .pragma_update(None, "max_page_count", 1_073_741_823_i64)?;
            Ok(())
        })
        .expect("the cap lifts");
    let recovered = scratch
        .vault
        .commit(|tx| {
            tx.set_producer("test.after");
            common::add_person(
                tx,
                "01900000-0000-7000-8000-00000000ffff",
                "After",
                "2026-01-01T00:00:00.000Z",
            )?;
            Ok(())
        })
        .expect("the vault still works");
    assert_eq!(
        recovered.rows, 3,
        "the rolled-back commit replayed: {} rows",
        recovered.rows
    );
}

fn full_at_the_flush(stage: Stage) -> std::io::Result<()> {
    if stage == Stage::FoundingCheckpointed {
        return Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
    }
    Ok(())
}

fn full_in_a_rung(stage: Stage) -> std::io::Result<()> {
    if stage == Stage::RungWritten {
        return Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
    }
    Ok(())
}

#[test]
fn a_full_disk_while_founding_leaves_no_vault_and_no_side_file_and_says_so() {
    let dir = centraid_ontology::scratch::scratch_dir().join("full-founding");
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("vault.db");
    stage::set_hook(Some(full_at_the_flush));
    let outcome = Vault::create(&path);
    stage::set_hook(None);
    match outcome {
        Err(VaultError::DiskFull { .. }) => {}
        Err(other) => panic!("expected DiskFull, got {other}"),
        Ok(_) => panic!("a founding that hit a full disk succeeded"),
    }
    assert!(!path.exists(), "no vault is left at the path");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert!(
        leftovers.is_empty(),
        "nothing is left behind: {leftovers:?}"
    );
    Vault::create(&path)
        .expect("founds again")
        .close()
        .expect("closes");
    Vault::open(&path).expect("opens").close().expect("closes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_full_disk_in_a_migration_at_open_changes_nothing_and_the_file_opens_when_there_is_room() {
    let dir = centraid_ontology::scratch::scratch_dir().join("full-migration");
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("vault.db");
    {
        let lower = centraid_vault::rusqlite::Connection::open(&path).expect("a file");
        lower
            .pragma_update(None, "application_id", APPLICATION_ID)
            .expect("tagged");
        lower
            .pragma_update(None, "journal_mode", "wal")
            .expect("wal");
    }
    stage::set_hook(Some(full_in_a_rung));
    let outcome = Vault::open(&path);
    stage::set_hook(None);
    match outcome {
        Err(VaultError::DiskFull { .. }) => {}
        Err(other) => panic!("expected DiskFull, got {other}"),
        Ok(_) => panic!("a migration that hit a full disk succeeded"),
    }
    let tables: i64 = {
        let connection = centraid_vault::rusqlite::Connection::open(&path).expect("reads");
        connection
            .query_row("SELECT COUNT(*) FROM sqlite_schema", [], |row| row.get(0))
            .expect("counts")
    };
    assert_eq!(tables, 0, "the rung that failed wrote nothing");
    Vault::open(&path)
        .expect("with room, the same file migrates and opens")
        .close()
        .expect("closes");
    let _ = std::fs::remove_dir_all(&dir);
}

// -----------------------------------------------------------------------------
// 4. SIGKILL crash recovery: founding, commit, migration, index drain
// -----------------------------------------------------------------------------

const KILL_ROLE: &str = "CENTRAID_DURABILITY_ROLE";
const KILL_STAGE: &str = "CENTRAID_DURABILITY_STAGE";
const KILL_DIR: &str = "CENTRAID_DURABILITY_DIR";
const COMMIT_ROWS: i64 = 6_000;

fn named_stage(stage: Stage) -> &'static str {
    match stage {
        Stage::FoundingLaidDown => "laid-down",
        Stage::FoundingCheckpointed => "checkpointed",
        Stage::FoundingFlushed => "flushed",
        Stage::FoundingRenamed => "renamed",
        Stage::RungWritten => "rung-written",
        Stage::BeforeCommit => "before-commit",
        Stage::Committed => "committed",
        Stage::IndexWritten => "index-written",
        Stage::QuickChecked => "quick-checked",
    }
}

fn pause_on_stage(stage: Stage) -> std::io::Result<()> {
    if std::env::var(KILL_STAGE).as_deref() == Ok(named_stage(stage)) {
        println!("STAGE {}", named_stage(stage));
        loop {
            std::thread::park();
        }
    }
    Ok(())
}

#[test]
fn durability_child_worker() {
    let (Some(role), Some(_), Some(dir)) = (
        std::env::var(KILL_ROLE).ok(),
        std::env::var_os(KILL_STAGE),
        std::env::var_os(KILL_DIR).map(PathBuf::from),
    ) else {
        return;
    };
    stage::set_hook(Some(pause_on_stage));
    match role.as_str() {
        "founding" => {
            let vault = Vault::create(dir.join("vault.db")).expect("founds");
            vault.close().expect("closes");
        }
        "commit" => {
            let vault = Vault::open(dir.join("vault.db")).expect("opens");
            vault
                .commit(|tx| {
                    tx.connection().execute_batch(&format!(
                        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {COMMIT_ROWS})
                         INSERT INTO entity (id, kind, title, created_at, updated_at)
                         SELECT unhex(printf('%08x00007000' || '8000' || '%012x', 25165824, i)), 'note', 'T' || i, 1772355600000, 1772355600000 FROM n;
                         INSERT INTO note (id, body)
                         SELECT id, printf('%02000d', rowid) FROM entity WHERE kind = 'note';"
                    ))?;
                    Ok(())
                })
                .expect("commits");
        }
        "migration" => {
            let vault = Vault::open(dir.join("vault.db")).expect("migrates");
            vault.close().expect("closes");
        }
        "index" => {
            let vault = Vault::open(dir.join("vault.db")).expect("opens");
            vault
                .commit(|tx| drain_batch(tx.connection(), 8, 1_772_355_600_000))
                .expect("drains");
        }
        other => panic!("unknown durability child role: {other}"),
    }
}

fn spawn_and_kill(role: &str, stage: &str, dir: &Path) {
    let exe = std::env::current_exe().expect("test binary");
    let mut child = Command::new(exe)
        .args([
            "--exact",
            "durability_child_worker",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(KILL_ROLE, role)
        .env(KILL_STAGE, stage)
        .env(KILL_DIR, dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("child starts");
    let marker = format!("STAGE {stage}");
    let reached = BufReader::new(child.stdout.take().expect("pipe"))
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains(&marker));
    assert!(reached, "child `{role}` never reached `{stage}`");
    child.kill().expect("SIGKILL");
    child.wait().expect("reaped");
}

fn side_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("lists")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.contains(".founding"))
        .collect()
}

#[test]
fn a_process_killed_mid_founding_leaves_a_vault_that_founds_again() {
    for (stage, vault_exists) in [
        ("laid-down", false),
        ("checkpointed", false),
        ("flushed", false),
        ("renamed", true),
    ] {
        let dir = centraid_ontology::scratch::scratch_dir().join(format!("kill-{stage}"));
        std::fs::create_dir_all(&dir).expect("dir");
        spawn_and_kill("founding", stage, &dir);
        let vault_file = dir.join("vault.db");
        assert_eq!(vault_file.exists(), vault_exists, "at `{stage}`");
        if vault_exists {
            Vault::open(&vault_file)
                .unwrap_or_else(|e| panic!("`{stage}` reopen: {e}"))
                .close()
                .expect("closes");
        } else {
            assert!(!side_files(&dir).is_empty(), "left side file at `{stage}`");
            let vault = Vault::create(&vault_file).expect("founds again");
            vault.close().expect("closes");
            Vault::open(&vault_file)
                .expect("reopens")
                .close()
                .expect("closes");
        }
        assert!(side_files(&dir).is_empty(), "`{stage}` side file survived");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

static ARRIVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RELEASE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn hold_the_founding(stage: Stage) -> std::io::Result<()> {
    use std::sync::atomic::Ordering::SeqCst;
    if stage == Stage::FoundingLaidDown {
        ARRIVED.store(true, SeqCst);
        while !RELEASE.load(SeqCst) {
            std::thread::yield_now();
        }
    }
    Ok(())
}

#[test]
fn an_open_during_a_founding_leaves_its_side_file_alone() {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = centraid_ontology::scratch::scratch_dir().join("open-during-founding");
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("vault.db");
    let founding = {
        let path = path.clone();
        std::thread::spawn(move || {
            stage::set_hook(Some(hold_the_founding));
            Vault::create(&path).map(|vault| vault.close())
        })
    };
    while !ARRIVED.load(SeqCst) {
        std::thread::yield_now();
    }
    assert!(!side_files(&dir).is_empty(), "the founding has a side file");
    assert!(matches!(
        Vault::open(&path),
        Err(VaultError::Missing { .. })
    ));
    assert!(!side_files(&dir).is_empty(), "open kept side file");
    RELEASE.store(true, SeqCst);
    founding
        .join()
        .expect("thread")
        .expect("lands")
        .expect("closes");
    Vault::open(&path).expect("opens").close().expect("closes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_process_killed_mid_commit_loses_the_commit_and_opens_clean() {
    let notes = |dir: &Path| -> i64 {
        let vault = Vault::open(dir.join("vault.db")).expect("killed commit opens clean");
        let count = vault
            .read(|c| {
                Ok(
                    c.query_row("SELECT COUNT(*) FROM entity WHERE kind = 'note'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .expect("counts");
        vault.finish().expect("closes");
        count
    };

    let dir_before = centraid_ontology::scratch::scratch_dir().join("commit-kill-before");
    std::fs::create_dir_all(&dir_before).expect("dir");
    let vault = Vault::create(dir_before.join("vault.db")).expect("founds");
    vault.found("Home", "Ada").expect("founds");
    vault.finish().expect("closes");
    spawn_and_kill("commit", "before-commit", &dir_before);
    assert!(
        std::fs::read_dir(&dir_before).expect("lists").any(|e| e
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .ends_with("-wal")),
        "kill left a WAL beside the vault"
    );
    assert_eq!(notes(&dir_before), 0, "uncommitted write must be absent");
    let _ = std::fs::remove_dir_all(&dir_before);

    let dir_after = centraid_ontology::scratch::scratch_dir().join("commit-kill-after");
    std::fs::create_dir_all(&dir_after).expect("dir");
    let vault = Vault::create(dir_after.join("vault.db")).expect("founds");
    vault.found("Home", "Ada").expect("founds");
    vault.finish().expect("closes");
    spawn_and_kill("commit", "committed", &dir_after);
    assert_eq!(
        notes(&dir_after),
        COMMIT_ROWS,
        "committed write must survive"
    );

    let vault = Vault::open(dir_after.join("vault.db")).expect("opens durable commit");
    let ledger =
        centraid_vault::backup::state::DeviceState::open_beside(vault.path()).expect("ledger");
    let writes = vault
        .read(centraid_vault::clock::writes_and_written_at)
        .expect("writes")
        .0 as u64;
    assert!(ledger.applied_vault_writes().expect("ledger writes") < writes);
    assert!(
        ledger
            .reconcile_from_vault(&vault)
            .expect("repairs interrupted ledger commit")
    );
    assert_eq!(ledger.applied_vault_writes().expect("applied"), writes);
    let reads = centraid_vault::testdoor::backup_blob_read_probe(&vault).expect("probe");
    assert!(
        !ledger
            .reconcile_from_vault(&vault)
            .expect("next pass incremental")
    );
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), 0);
    centraid_vault::testdoor::clear_backup_blob_read_probe(&vault).expect("clear");
    drop(ledger);
    vault.finish().expect("closes");
    let _ = std::fs::remove_dir_all(&dir_after);
}

#[test]
fn a_process_killed_mid_migration_leaves_zero_partial_tables_and_recovers() {
    let dir = centraid_ontology::scratch::scratch_dir().join("kill-migration");
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("vault.db");
    {
        let lower = centraid_vault::rusqlite::Connection::open(&path).expect("a file");
        lower
            .pragma_update(None, "application_id", APPLICATION_ID)
            .expect("tagged");
        lower
            .pragma_update(None, "journal_mode", "wal")
            .expect("wal");
    }
    spawn_and_kill("migration", "rung-written", &dir);
    let tables: i64 = {
        let conn = centraid_vault::rusqlite::Connection::open(&path).expect("reads");
        conn.query_row("SELECT COUNT(*) FROM sqlite_schema", [], |row| row.get(0))
            .expect("counts")
    };
    assert_eq!(
        tables, 0,
        "SIGKILL mid-rung must roll back the rung cleanly"
    );
    Vault::open(&path)
        .expect("reopen after SIGKILL climbs cleanly")
        .close()
        .expect("closes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_process_killed_after_index_written_reconciles_owed_rows_cleanly() {
    let dir = centraid_ontology::scratch::scratch_dir().join("kill-index");
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("vault.db");
    {
        let vault = Vault::create(&path).expect("founds");
        vault.found("Home", "Ada").expect("founds");
        for n in 0..4 {
            common::insert_note(&vault, &format!("OwedNote{n} Quartz")).expect("note");
        }
        vault.finish().expect("closes");
        // Drop the derived index file so the next open owes every entity again.
        let _ = std::fs::remove_file(index_file_for(&path));
    }
    spawn_and_kill("index", "index-written", &dir);
    let vault = Vault::open(&path).expect("reopens cleanly after index kill");
    assert!(
        vault.index_owed().expect("checks owed"),
        "killed before clearing search_owed, so rows remain queued"
    );
    vault
        .commit(|tx| drain_batch(tx.connection(), 64, 1_772_355_601_000))
        .expect("drains remaining owed rows");
    assert!(!vault.index_owed().expect("queue cleared"));
    let hits: i64 = vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM search WHERE search MATCH 'quartz'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("searches");
    assert_eq!(hits, 4, "all 4 notes are searchable without duplicates");
    vault.finish().expect("closes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wal_fold_checkpoint_and_reopen_keep_all_committed_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("vault.db");
    let vault = Vault::create(&path).expect("creates");
    vault.found("Home", "Ada").expect("founds");
    let note_id = common::insert_note(&vault, "WAL Fold Survival").expect("insert");
    let wal = path.with_file_name("vault.db-wal");
    assert!(wal.exists(), "WAL file exists before explicit finish/fold");
    vault
        .finish()
        .expect("checkpoints WAL into main file and closes");

    // Reopening from the folded main file alone (even with no WAL) preserves the note.
    let reopened = Vault::open(&path).expect("reopens folded vault");
    let title: String = reopened
        .read(|c| {
            Ok(c.query_row(
                "SELECT title FROM entity WHERE id = ?1",
                [common::bind_id(&note_id)],
                |r| r.get(0),
            )?)
        })
        .expect("reads folded note");
    assert_eq!(title, "WAL Fold Survival");
    reopened.finish().expect("closes");
}

#[test]
fn a_protected_shelf_holds_no_plain_database_and_reopens_only_with_its_secret() {
    use centraid_vault::{backup::state::DeviceState, file::protection::Protection};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let mount = Protection::mount(dir.path(), [41; 32]).unwrap();
    let path = home.join("vault.db");
    let vault = Vault::create(&path).unwrap();
    vault.found("Orchids", "Me").unwrap();
    vault.close().unwrap();
    let state = DeviceState::open_beside(&path).unwrap();
    state.set_exclude_videos(true).unwrap();
    drop(state);
    let vault = Vault::open(&path).unwrap();
    let state = DeviceState::open_beside(&path).unwrap();
    assert!(state.exclude_videos().unwrap());
    let mut pinned = PinnedPages::begin(&path).unwrap();
    assert!(pinned.range(0).is_ok());
    drop(pinned);
    drop(state);
    vault.close().unwrap();
    for file in [&path, &index_file_for(&path), &DeviceState::path_for(&path)] {
        let bytes = std::fs::read(file).unwrap();
        assert!(!bytes.starts_with(b"SQLite format 3"), "{}", file.display());
        assert!(!bytes.windows(7).any(|s| s == b"Orchids"));
        let plain = rusqlite::Connection::open(file).unwrap();
        assert!(
            plain
                .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
                .is_err()
        );
    }
    drop(mount);
    assert!(Vault::open(&path).is_err());
    assert!(Protection::mount(dir.path(), [42; 32]).is_err());
    let _mount = Protection::mount(dir.path(), [41; 32]).unwrap();
    let vault = Vault::open(&path).unwrap();
    vault
        .read(|c| {
            assert_eq!(
                c.query_row("SELECT name FROM vault", [], |r| r.get::<_, String>(0))?,
                "Orchids"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn two_openers_of_one_sample_both_find_it_encrypted_and_whole() {
    use centraid_vault::file::protection::Protection;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let path = home.join("vault.db");
    let vault = Vault::create(&path).unwrap();
    vault.found("Orchids", "Me").unwrap();
    vault.finish().unwrap();
    let guard = Protection::mount(dir.path(), [41; 32]).unwrap();
    let together = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                together.wait();
                guard.encrypt_samples().unwrap();
                assert!(Vault::probe_shelf_entry(&path).unwrap().is_some());
            });
        }
    });
    assert!(
        !std::fs::read(&path)
            .unwrap()
            .starts_with(b"SQLite format 3")
    );
}
