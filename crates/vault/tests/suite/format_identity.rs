//! A vault file names its format ([#1146](https://github.com/srikanth235/centraid/issues/1146), D3):
//! a new `application_id` and a digest of the schema, both checked when a file is opened. There is
//! no compatibility with a file of the model before [#1135](https://github.com/srikanth235/centraid/issues/1135)
//! (R-FP-10): it is refused with a sentence, never migrated and never opened by guesswork.

use centraid_vault::Vault;

/// The `application_id` the model before #1135 wrote (`CEN1`).
const EARLIER_APPLICATION_ID: i64 = 0x4345_4e31;

/// A founded vault's file, closed and checkpointed so the `.db` alone is the vault, in a scratch
/// directory of its own.
fn founded_file() -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = centraid_ontology::scratch::scratch_dir();
    std::fs::create_dir_all(&dir).expect("a directory");
    let file = dir.join("vault.db");
    let vault = Vault::create(&file).expect("a vault");
    vault.found("Test", "Owner").expect("founded");
    vault.finish().expect("closes");
    (dir, file)
}

/// Change the file underneath, as a plain SQLite connection would.
fn tamper(file: &std::path::Path, sql: &str) {
    let connection = rusqlite::Connection::open(file).expect("opens as a plain file");
    connection.execute_batch(sql).expect("tampers");
}

fn refusal(file: &std::path::Path) -> String {
    match Vault::open(file) {
        Ok(_) => panic!("the file was opened"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn a_file_of_the_earlier_model_is_refused_with_a_sentence() {
    let (dir, file) = founded_file();
    tamper(
        &file,
        &format!("PRAGMA application_id = {EARLIER_APPLICATION_ID}"),
    );
    let said = refusal(&file);
    assert!(
        said.contains("made by an earlier version of Centraid that this one cannot open"),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_whose_schema_is_not_this_versions_is_refused_with_a_sentence() {
    let (dir, file) = founded_file();
    tamper(&file, "CREATE TABLE intruder (x TEXT)");
    let said = refusal(&file);
    assert!(
        said.contains("does not match this version of Centraid"),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_is_not_a_vault_at_all_is_still_not_a_vault() {
    let (dir, file) = founded_file();
    tamper(&file, "PRAGMA application_id = 7");
    let said = refusal(&file);
    assert!(said.contains("is not a Centraid vault"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------
// #1191 V15, V16, V21: a migration at open, no copy beside the vault, a damaged file
// ---------------------------------------------------------------------------------------------

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use centraid_vault::clock::{Clock as _, FixedClock, Ids as _, SeededIds};
use centraid_vault::stage::{self, Stage};

/// A file below the head of the ladder: tagged as a vault, at rung 0, so `Vault::open` migrates it.
fn lower_rung_file(dir: &std::path::Path) -> std::path::PathBuf {
    let file = dir.join("vault.db");
    let lower = rusqlite::Connection::open(&file).expect("a file");
    lower
        .pragma_update(None, "application_id", centraid_vault::APPLICATION_ID)
        .expect("tagged");
    lower
        .pragma_update(None, "journal_mode", "wal")
        .expect("wal");
    file
}

fn is_vault_file_or_index_sidecar(vault: &std::path::Path, candidate: &std::path::Path) -> bool {
    let Some(vault_name) = vault.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let vault_sidecar = candidate.parent() == vault.parent()
        && candidate
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                ["", "-wal", "-shm", "-journal", ".founding"]
                    .iter()
                    .any(|suffix| name == format!("{vault_name}{suffix}"))
            });
    vault_sidecar || centraid_vault::index::is_index_file(vault, candidate)
}

fn is_backup_state_sidecar(vault: &std::path::Path, candidate: &std::path::Path) -> bool {
    let state = centraid_vault::backup::state::DeviceState::path_for(vault);
    let Some(name) = state.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    candidate.parent() == state.parent()
        && candidate
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|file| {
                ["", "-wal", "-shm", "-journal"]
                    .iter()
                    .any(|suffix| file == format!("{name}{suffix}"))
            })
}

#[test]
fn a_vault_opened_through_a_migration_has_foreign_keys_and_its_clock() {
    let dir = centraid_ontology::scratch::scratch_dir().join("migrated");
    std::fs::create_dir_all(&dir).expect("a directory");
    let file = lower_rung_file(&dir);
    let clock = Arc::new(FixedClock::at(1_800_000_000_000));
    let vault = Vault::open_with(
        &file,
        Box::new(Arc::clone(&clock)),
        Box::new(SeededIds::new("rung")),
    )
    .expect("the lower file opens, migrated");
    let keys: i64 = vault
        .read(|c| Ok(c.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?))
        .expect("reads");
    assert_eq!(keys, 1, "foreign keys survive the migration");
    // A dangling reference is refused: the migration did not leave them off.
    let dangling = vault.commit(|tx| {
        tx.connection().execute(
            "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ('nobody', 'about', 'nobody', ?1)",
            [clock.now_ms()],
        )?;
        Ok(())
    });
    assert!(dangling.is_err(), "a dangling reference was accepted");
    // The injected clock and id source are the ones that stamp.
    let founded = vault.found("Home", "Ada").expect("founds");
    assert_eq!(founded.self_id, SeededIds::new("rung").next());
    let created: i64 = vault
        .read(|c| Ok(c.query_row("SELECT created_at FROM vault", [], |r| r.get(0))?))
        .expect("reads");
    assert_eq!(
        centraid_vault::clock::format_iso_ms(created),
        clock.now_text()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_migration_leaves_no_plaintext_copy_of_the_vault() {
    let dir = centraid_ontology::scratch::scratch_dir().join("no-copy");
    std::fs::create_dir_all(&dir).expect("a directory");
    let file = lower_rung_file(&dir);
    let vault = Vault::open(&file).expect("migrates");
    vault.found("Home", "Ada").expect("founds");
    vault
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO entity (id, kind, title, created_at, updated_at)
                 VALUES (X'01900000000070008000000000000001', 'note', 'quokka-title', 1772355600000, 1772355600000)",
                [],
            )?;
            tx.connection()
                .execute(
                "INSERT INTO note (id, body) VALUES (X'01900000000070008000000000000001', 'quokka-body')",
                [],
            )?;
            Ok(())
        })
        .expect("a note");
    vault.finish().expect("closes");
    // The directory holds the vault (and its sidecars) and nothing else: no `.gz`, no copy, no
    // `snapshots/`, and no other file holds the note's bytes.
    let mut others = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("lists") {
        let path = entry.expect("an entry").path();
        let name = path
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        assert!(!name.ends_with(".gz"), "a compressed copy: {name}");
        if is_vault_file_or_index_sidecar(&file, &path) {
            continue;
        }
        if !is_backup_state_sidecar(&file, &path) {
            others.push(name.clone());
        }
        if path.is_file() {
            let bytes = std::fs::read(&path).expect("reads");
            assert!(
                !bytes.windows(11).any(|w| w == b"quokka-body"),
                "{name} holds the note's words"
            );
        }
    }
    let state = rusqlite::Connection::open_with_flags(
        centraid_vault::backup::state::DeviceState::path_for(&file),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("state");
    state
        .pragma_update(None, "wal_autocheckpoint", 0)
        .expect("manual checkpoint");
    assert_eq!(
        state
            .query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))
            .expect("state identity"),
        centraid_vault::backup::state::STATE_APPLICATION_ID
    );
    assert_eq!(state.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN('vault','entity','note','locker_item','locker_item_field','revision')",[],|row|row.get::<_,i64>(0)).expect("state schema"),0,"the ledger is not a plaintext vault copy");
    drop(state);
    assert!(others.is_empty(), "files beside the vault: {others:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_prefix_lookalike_is_scanned_instead_of_exempted_as_an_index_sidecar() {
    let dir = centraid_ontology::scratch::scratch_dir().join("index-prefix-lookalike");
    std::fs::create_dir_all(&dir).expect("a directory");
    let vault = dir.join("vault.db");
    let actual_index = centraid_vault::index::index_file_for(&vault);
    let alias = dir.join("vault.index.db.bak");
    std::fs::write(&alias, b"quokka-body").expect("a prefix-lookalike file");
    assert!(is_vault_file_or_index_sidecar(&vault, &vault));
    assert!(is_vault_file_or_index_sidecar(
        &vault,
        &actual_index.with_file_name("vault.index.db-wal")
    ));
    assert!(!is_vault_file_or_index_sidecar(&vault, &alias));
    assert!(!is_backup_state_sidecar(
        &vault,
        &dir.join("vault.state.db.bak")
    ));
    let bytes = std::fs::read(&alias).expect("reads lookalike");
    assert!(bytes.windows(11).any(|window| window == b"quokka-body"));
    let _ = std::fs::remove_dir_all(&dir);
}

static QUICK_CHECKS: AtomicUsize = AtomicUsize::new(0);

fn count_quick_checks(stage: Stage) -> std::io::Result<()> {
    if stage == Stage::QuickChecked {
        QUICK_CHECKS.fetch_add(1, Ordering::SeqCst);
    }
    Ok(())
}

#[test]
fn open_of_a_damaged_vault_is_a_typed_error() {
    let (dir, file) = founded_file();
    // A healthy vault opens with exactly one quick check.
    QUICK_CHECKS.store(0, Ordering::SeqCst);
    stage::set_hook(Some(count_quick_checks));
    Vault::open(&file).expect("opens").finish().expect("closes");
    stage::set_hook(None);
    assert_eq!(QUICK_CHECKS.load(Ordering::SeqCst), 1);
    // A damaged page is `Damaged`, not a panic or a later query error.
    let mut bytes = std::fs::read(&file).expect("reads");
    let page = 4096;
    assert!(
        bytes.len() > 6 * page,
        "the founded file has pages to damage"
    );
    for byte in &mut bytes[4 * page..5 * page] {
        *byte = 0xA5;
    }
    std::fs::write(&file, bytes).expect("writes");
    match Vault::open(&file) {
        Err(centraid_vault::VaultError::Damaged { .. }) => {}
        Err(other) => panic!("expected Damaged, got {other}"),
        Ok(_) => panic!("a damaged vault opened"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_incompatible_schema_is_refused_before_foreign_key_checks_or_sidecar_writes() {
    let dir = centraid_ontology::scratch::scratch_dir();
    std::fs::create_dir_all(&dir).expect("a directory");
    let file = dir.join("vault.db");
    let plain = rusqlite::Connection::open(&file).expect("opens");
    plain
        .execute_batch(
            "PRAGMA application_id = 0x43454e32;
         PRAGMA user_version = 1;
         PRAGMA journal_mode = WAL;
         CREATE TABLE entity (id TEXT PRIMARY KEY);
         CREATE TABLE note (id TEXT REFERENCES entity(missing_column), body TEXT);
         INSERT INTO entity VALUES ('held');",
        )
        .expect("a different layout with the same header");
    drop(plain);
    let sibling = dir.join("sibling");
    std::fs::write(&sibling, b"untouched").expect("sentinel");
    let before = std::fs::read(&file).expect("bytes before open");
    let said = refusal(&file);
    assert!(
        said.contains("does not match this version of Centraid"),
        "{said}"
    );
    let after = std::fs::read(&file).expect("bytes after open");
    assert_eq!(before, after);
    assert_eq!(
        std::fs::read(&sibling).expect("sibling after refusal"),
        b"untouched"
    );
    assert_eq!(std::fs::read_dir(&dir).expect("list").count(), 2);
    assert!(!dir.join("vault.index.db").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
