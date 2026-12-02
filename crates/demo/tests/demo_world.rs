//! The demo world (`mobile/scripts/demo-world.json`) seeds a vault a shell can open: dates move
//! with the day it is seeded, every person has a birthday and an invented name, and every Locker
//! secret opens under the key the demo recovery words derive, not the seeder's own.

use std::path::{Path, PathBuf};

use centraid_blobs::{ByteStore, ContentBytes};
use centraid_demo::{DEMO_VAULT_INDEX, DEMO_WORDS, Options, demo_seed, seed_with};
use centraid_identity::derive::derive_locker_key;
use centraid_identity::phrase::RecoveryPhrase;
use centraid_vault::Vault;
use centraid_vault::custody::locker_key::decrypt_under_locker_key;
use centraid_vault::id::get_id_by_name;
use serde_json::Value;

const SEEDER_KEY: &[u8] = b"centraid-demo-seed-harness-key!!";

fn world_text() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mobile/scripts/demo-world.json");
    std::fs::read_to_string(path).expect("the demo world is in the repo")
}

fn seeded(dir: &Path, today: &str) -> PathBuf {
    let path = dir.join("vault.db");
    let world: Value = serde_json::from_str(&world_text()).expect("the demo world is JSON");
    let options = Options {
        today: Some(today.to_owned()),
        locker_seed: Some(demo_seed().expect("the demo words parse")),
    };
    seed_with(&world, &path, &options).expect("the demo world seeds");
    path
}

fn texts(vault: &Vault, sql: &str) -> Vec<String> {
    vault
        .read(|connection| {
            let mut statement = connection.prepare(sql)?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .expect("reads")
}

fn count(vault: &Vault, table: &str) -> usize {
    texts(
        vault,
        &format!("SELECT CAST(count(*) AS TEXT) FROM {table}"),
    )[0]
    .parse()
    .expect("a count")
}

#[test]
fn the_world_has_what_its_boards_draw_and_opens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = seeded(dir.path(), "2026-11-04");
    let vault = Vault::open(&path).expect("the seeded vault opens");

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
        let found = count(&vault, table);
        assert!(
            found >= at_least,
            "{table}: {found} rows, wanted {at_least}"
        );
    }
}

#[test]
fn every_person_but_the_owner_and_the_duplicate_contact_has_a_birthday_and_the_world_is_invented() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = seeded(dir.path(), "2026-11-04");
    let vault = Vault::open(&path).expect("opens");
    let without = texts(
        &vault,
        "SELECT e.title FROM person p JOIN entity e ON e.id = p.id \
         WHERE e.deleted_at IS NULL \
           AND NOT EXISTS (SELECT 1 FROM person_date d WHERE d.person_id = p.id AND d.kind = 'birthday') \
         ORDER BY 1",
    );
    assert_eq!(without, ["Ada Lindel", "Sara Reid"]);

    let raw = world_text();
    for at in raw.match_indices('@') {
        let tail: String = raw[at.0..]
            .chars()
            .take_while(|c| !matches!(c, '"' | '\\' | ' ' | ';'))
            .collect();
        if tail.contains('.') {
            assert!(tail.ends_with("@example.com"), "{tail} is not example.com");
        }
    }
}

#[test]
fn the_world_moves_with_the_day_it_is_seeded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = seeded(dir.path(), "2028-02-29");
    let vault = Vault::open(&path).expect("opens");
    let starts = texts(&vault, "SELECT starts FROM event");
    assert!(
        starts.iter().any(|s| s.starts_with("2028-02-29T")),
        "an event starts on the day it was seeded"
    );
    assert!(starts.iter().all(|s| s.as_str() >= "2027-"), "{starts:?}");
}

#[test]
fn every_locker_secret_opens_under_the_demo_key_and_not_the_seeders() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = seeded(dir.path(), "2026-11-04");
    let vault = Vault::open(&path).expect("opens");
    let seed = RecoveryPhrase::parse(DEMO_WORDS)
        .expect("the demo words parse")
        .seed();
    let key = derive_locker_key(&seed, DEMO_VAULT_INDEX).expect("derives");
    let key_id = vault.locker_generation().expect("founded");
    let sealed: Vec<(String, String)> = vault
        .read(|connection| {
            let mut statement = connection.prepare(
                "SELECT id, value_sealed FROM locker_item_field WHERE field_key = 'password'",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((get_id_by_name(row, "id")?, row.get::<_, String>(1)?))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .expect("reads");
    assert!(!sealed.is_empty());
    for (id, value) in &sealed {
        let plain = decrypt_under_locker_key(key.as_bytes(), &key_id, id, value)
            .expect("the demo key opens it");
        assert!(!plain.is_empty());
        assert!(decrypt_under_locker_key(SEEDER_KEY, &key_id, id, value).is_err());
    }
}

#[test]
fn the_demo_words_are_twenty_four() {
    assert_eq!(DEMO_WORDS.split_whitespace().count(), 24);
    assert_eq!(
        &demo_seed().expect("parses"),
        RecoveryPhrase::parse(DEMO_WORDS)
            .expect("parses")
            .seed()
            .as_bytes()
    );
}

#[test]
fn every_photograph_has_bytes_where_the_apps_own_store_looks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = seeded(dir.path(), "2026-11-04");
    let store = ByteStore::open(dir.path().join("vault.bytes")).expect("the app's store opens");
    let vault = Vault::open(&path)
        .expect("opens")
        .with_blobs(Box::new(ContentBytes::new(store)));
    let photos: Vec<String> = vault
        .read(|connection| {
            let mut statement = connection.prepare("SELECT id FROM photo")?;
            let rows = statement.query_map([], |row| get_id_by_name(row, "id"))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .expect("reads");
    assert!(photos.len() >= 30);
    for id in photos {
        let location = vault.content_location(&id).expect("locates");
        let found = location
            .path
            .expect("the photograph's bytes are in the store");
        assert!(found.exists(), "{}", found.display());
        assert!(location.embeddable && location.media_type.starts_with("image/"));
    }
}
