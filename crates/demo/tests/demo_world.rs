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
use centraid_vault::testdoor;
use serde_json::Value;

const SEEDER_KEY: &[u8] = b"centraid-demo-seed-harness-key!!";

fn world_text() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mobile/scripts/demo-world.json");
    std::fs::read_to_string(path).expect("the demo world is in the repo")
}

#[test]
fn the_birthday_answer_and_the_linked_reminder_agree() {
    let world: Value = serde_json::from_str(&world_text()).unwrap();
    let steps = world["steps"].as_array().unwrap();
    let card = steps.iter().find(|step| step["key"] == "card").unwrap();
    let followup = steps
        .iter()
        .find(|step| step["input"]["thread_id"] == "@chat1")
        .unwrap();
    let answer = &followup["input"]["turn"]["answer"];
    assert_eq!(answer["cards"][0]["entity_id"], "@card");
    assert_eq!(card["input"]["due"], "today+1T10:00");
    assert_eq!(
        answer["text"],
        format!(
            "{} tomorrow at 10 AM.",
            card["input"]["title"].as_str().unwrap()
        )
    );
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

fn count(vault: &Vault, table: &str) -> usize {
    vault
        .read(|connection| Ok(testdoor::table_rows(connection, table)))
        .expect("reads")
}

fn the_world_has_what_its_boards_draw_and_opens(path: &Path) {
    let vault = Vault::open(path).expect("the seeded vault opens");

    let touches = vault
        .read(|connection| Ok(testdoor::touch_rows(connection)))
        .expect("reads");
    assert!(touches >= 10, "touch: {touches} rows, wanted 10");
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
    ] {
        let found = count(&vault, table);
        assert!(
            found >= at_least,
            "{table}: {found} rows, wanted {at_least}"
        );
    }
}

fn every_person_but_the_owner_and_the_duplicate_contact_has_a_birthday_and_the_world_is_invented(
    path: &Path,
) {
    let vault = Vault::open(path).expect("opens");
    let without = vault
        .read(|connection| Ok(testdoor::people_without_birthday(connection)))
        .expect("reads");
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
    let starts = vault
        .read(|connection| Ok(testdoor::event_starts(connection)))
        .expect("reads");
    assert!(
        starts.iter().any(|s| s.starts_with("2028-02-29T")),
        "an event starts on the day it was seeded"
    );
    assert!(starts.iter().all(|s| s.as_str() >= "2027-"), "{starts:?}");
}

fn every_locker_secret_opens_under_the_demo_key_and_not_the_seeders(path: &Path) {
    let vault = Vault::open(path).expect("opens");
    let seed = RecoveryPhrase::parse(DEMO_WORDS)
        .expect("the demo words parse")
        .seed();
    let key = derive_locker_key(&seed, DEMO_VAULT_INDEX).expect("derives");
    let key_id = vault.locker_generation().expect("founded");
    let sealed = vault
        .read(|connection| Ok(testdoor::sealed_passwords(connection)))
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

fn every_photograph_has_bytes_where_the_apps_own_store_looks(dir: &Path) {
    let store = ByteStore::open(dir.join("vault.bytes")).expect("the app's store opens");
    let vault = Vault::open(dir.join("vault.db"))
        .expect("opens")
        .with_blobs(Box::new(ContentBytes::new(store)));
    let photos = vault
        .read(|connection| Ok(testdoor::photo_ids(connection)))
        .expect("reads");
    assert!(photos.len() >= 30);
    let mut videos = 0;
    for id in photos {
        let location = vault.content_location(&id).expect("locates");
        let found = location
            .path
            .expect("the photograph's bytes are in the store");
        assert!(found.exists(), "{}", found.display());
        if location.media_type.starts_with("video/") {
            videos += 1;
        } else {
            assert!(location.embeddable && location.media_type.starts_with("image/"));
        }
    }
    assert_eq!(videos, 1, "the library holds one clip");
}

#[test]
fn the_world_seeded_on_the_boards_day_is_complete_invented_and_opens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = seeded(dir.path(), "2026-11-04");
    the_world_has_what_its_boards_draw_and_opens(&path);
    every_person_but_the_owner_and_the_duplicate_contact_has_a_birthday_and_the_world_is_invented(
        &path,
    );
    every_locker_secret_opens_under_the_demo_key_and_not_the_seeders(&path);
    every_photograph_has_bytes_where_the_apps_own_store_looks(dir.path());
}
