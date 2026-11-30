//! The demo world (`mobile/scripts/demo-world.json`) seeds a vault a shell can show: dates move
//! with the day it is seeded, photographs carry real bytes with thumbnails, and every Locker
//! secret opens under the key the demo recovery words derive, not the harness key.

use std::path::{Path, PathBuf};

use centraid_identity::derive::{derive_locker_key, restore_vault_keys};
use centraid_identity::phrase::{RecoveryPhrase, Seed};
use centraid_nativetools::seed::{DEMO_VAULT_INDEX, DEMO_WORDS, Options, seed_with};
use centraid_nativetools::vaultio::{Handle, SetClock, int, text};
use centraid_vault::custody::locker_key::decrypt_under_locker_key;
use serde_json::Value;

const HARNESS_KEY: &[u8] = b"centraid-nativetools-harness-key";
/// The id a backup of the demo vault is kept under and a restore from [`DEMO_WORDS`] looks for:
/// the identity key of the vault at [`DEMO_VAULT_INDEX`] (`Keyring::vault_hex`).
const DEMO_VAULT_HEX: &str = "f2ee1ee5284af1a30f9db9bf045dde9a6e85191768356b4fd9d6c28fad7c5d18";

fn words_seed() -> Seed {
    RecoveryPhrase::parse(DEMO_WORDS)
        .expect("the demo words are a recovery phrase the app accepts")
        .seed()
}

fn demo_seed() -> [u8; 64] {
    centraid_nativetools::seed::demo_seed().expect("the demo words parse")
}

fn world() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mobile/scripts/demo-world.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("the demo world is in the repo"))
        .expect("the demo world is JSON")
}

fn seeded(dir: &Path, today: &str) -> Handle {
    let path: PathBuf = dir.join("vault.db");
    let options = Options {
        today: Some(today.to_owned()),
        locker_seed: Some(demo_seed()),
    };
    seed_with(&world(), &path, &options).expect("the demo world seeds");
    Handle::open(&path, SetClock::at(0), "demo-world-test").expect("opens")
}

fn rows(handle: &Handle, table: &str) -> usize {
    handle.table(table, "id", "id", "id").expect("reads").len()
}

fn starts_at(handle: &Handle, wanted: &str) -> bool {
    handle
        .table("event", "id, starts", "starts", "id")
        .expect("reads")
        .iter()
        .filter_map(|row| text(row, "starts"))
        .any(|starts| starts == wanted)
}

#[test]
fn the_world_has_what_its_boards_draw_and_its_secrets_open_under_the_demo_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded(dir.path(), "2026-11-04");

    for (table, at_least) in [
        ("person", 20),
        ("event", 18),
        ("task", 30),
        ("note", 14),
        ("document", 14),
        ("photo", 30),
        ("txn", 60),
        ("account", 3),
        ("locker_item", 8),
        ("thread", 3),
        ("touch", 10),
    ] {
        let found = rows(&handle, table);
        assert!(
            found >= at_least,
            "{table}: {found} rows, wanted {at_least}"
        );
    }
    assert!(starts_at(&handle, "2026-11-04T11:15"));
    has_the_audits_gaps(&handle);

    let photos = handle
        .table("photo", "id, width", "id", "id")
        .expect("reads");
    assert!(photos.iter().all(|row| int(row, "width").unwrap_or(0) > 0));
    let thumbs = handle
        .table_where(
            "derivative",
            "blob, variant",
            "blob",
            "blob",
            "variant = ?",
            &["thumb".to_owned()],
        )
        .expect("reads");
    assert!(
        thumbs.len() >= photos.len(),
        "every photograph has a thumbnail"
    );

    let key = derive_locker_key(&words_seed(), DEMO_VAULT_INDEX).expect("derives");
    let key_id = handle.vault.locker_generation().expect("founded");
    let sealed = handle
        .table_where(
            "locker_item_field",
            "id, value_sealed",
            "id",
            "id",
            "field_key = ?",
            &["password".to_owned()],
        )
        .expect("reads");
    assert!(!sealed.is_empty());
    for row in &sealed {
        let id = text(row, "id").expect("id");
        let value = text(row, "value_sealed").expect("sealed");
        let plain = decrypt_under_locker_key(key.as_bytes(), &key_id, &id, &value)
            .expect("the demo key opens it");
        assert!(!plain.is_empty());
        assert!(decrypt_under_locker_key(HARNESS_KEY, &key_id, &id, &value).is_err());
    }
}

fn count(handle: &Handle, table: &str, predicate: &str, binds: &[&str]) -> usize {
    let binds: Vec<String> = binds.iter().map(|bind| (*bind).to_owned()).collect();
    handle
        .table_where(table, "id", "id", "id", predicate, &binds)
        .expect("reads")
        .len()
}

fn titled(handle: &Handle, kind: &str, title: &str) -> String {
    let rows = handle
        .table_where(
            "entity",
            "id",
            "id",
            "id",
            "kind = ? AND title = ? AND deleted_at IS NULL",
            &[kind.to_owned(), title.to_owned()],
        )
        .expect("reads");
    assert_eq!(rows.len(), 1, "one live {kind} titled {title}");
    text(&rows[0], "id").expect("id")
}

/// What the boards need that the audit found missing (#1214 U-1, MO-10).
fn has_the_audits_gaps(handle: &Handle) {
    let taxes = titled(handle, "folder", "Taxes 2025");
    let filled = "kind = 'document' AND deleted_at IS NULL AND parent_id = ?";
    assert_eq!(count(handle, "entity", filled, &[&taxes]), 12);
    assert_eq!(
        count(
            handle,
            "origin",
            "system = 'files' AND fills = ?",
            &[&taxes]
        ),
        1,
        "Taxes 2025 is followed"
    );
    let drafts = titled(handle, "folder", "Drafts");
    assert_eq!(count(handle, "entity", "parent_id = ?", &[&drafts]), 0);
    titled(handle, "document", "Packing list.txt");

    let invoice = titled(handle, "task", "Send the invoice");
    let versions = handle
        .table_where(
            "revision",
            "entity_id, seq",
            "seq",
            "seq",
            "entity_id = ?",
            &[invoice],
        )
        .expect("reads");
    assert!(versions.len() >= 3, "{} versions", versions.len());

    let ada = titled(handle, "person", "Ada Lovelace");
    assert_eq!(count(handle, "source", "entity_id = ?", &[&ada]), 1);

    let stated = "entered = 'statement' AND amount_minor < 0";
    assert!(count(handle, "txn", stated, &[]) >= 15);

    let categories = handle
        .table_where(
            "entity",
            "id, title",
            "id",
            "id",
            "kind = 'category' AND deleted_at IS NULL",
            &[],
        )
        .expect("reads");
    let names: Vec<String> = categories
        .iter()
        .filter_map(|row| text(row, "title"))
        .collect();
    for gone in ["Dining out", "Health care"] {
        assert!(!names.iter().any(|name| name == gone), "{gone} overlaps");
    }
    for kept in ["Eating out", "Groceries", "Health"] {
        assert!(
            names.iter().any(|name| name == kept),
            "{kept} is the boards' word"
        );
    }
}

#[test]
fn the_world_moves_with_the_day_it_is_seeded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded(dir.path(), "2028-02-29");
    assert!(starts_at(&handle, "2028-02-29T11:15"));
}

#[test]
fn the_demo_words_are_twenty_four_and_name_the_vault_a_backup_restores() {
    assert_eq!(DEMO_WORDS.split_whitespace().count(), 24);
    assert_eq!(&demo_seed(), words_seed().as_bytes());
    let keys = restore_vault_keys(&words_seed(), DEMO_VAULT_INDEX).expect("derives");
    assert_eq!(
        hex::encode(keys.identity.public().to_bytes()),
        DEMO_VAULT_HEX
    );
}
