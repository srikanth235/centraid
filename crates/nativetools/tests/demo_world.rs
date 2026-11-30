//! The demo world (`mobile/scripts/demo-world.json`) seeds a vault a shell can show: dates move
//! with the day it is seeded, photographs carry real bytes with thumbnails, and every Locker
//! secret opens under the key the demo recovery words derive, not the harness key.

use std::path::{Path, PathBuf};

use centraid_identity::derive::derive_locker_key;
use centraid_identity::phrase::Seed;
use centraid_nativetools::seed::{Options, seed_with};
use centraid_nativetools::vaultio::{Handle, SetClock, int, text};
use centraid_vault::custody::locker_key::decrypt_under_locker_key;
use serde_json::Value;

const DEMO_SEED: &str = "5eb00bbddcf069084889a8ab9155568165f5c453ccb85e70811aaed6f6da5fc19a5ac40b389cd370d086206dec8aa6c43daea6690f20ad3d8d48b2d2ce9e38e4";
const HARNESS_KEY: &[u8] = b"centraid-nativetools-harness-key";

fn demo_seed() -> [u8; 64] {
    hex::decode(DEMO_SEED)
        .expect("hex")
        .try_into()
        .expect("64 bytes")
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

    let key = derive_locker_key(&Seed::from_bytes(demo_seed()), 0).expect("derives");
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

#[test]
fn the_world_moves_with_the_day_it_is_seeded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded(dir.path(), "2028-02-29");
    assert!(starts_at(&handle, "2028-02-29T11:15"));
}
