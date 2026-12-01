//! The demo vault as `mobile/scripts/demo-vault.sh` lays it down (seeded by `nativetools`, its
//! content store renamed to `vault.bytes`), opened through the shelf as a debug build opens it
//! with the demo seed: its photographs resolve to files and its Locker secrets open.

mod vault_support;

use std::path::Path;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx;
use centraid_nativetools::seed::{Options, demo_seed, seed_with};
use vault_support::*;

fn world() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mobile/scripts/demo-world.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("the demo world is in the repo"))
        .expect("the demo world is JSON")
}

/// `demo-vault.sh`'s steps: seed `<dir>/demo-vault/vault.db` under the demo seed, then move the
/// seeder's content store to where the app's store is.
fn lay_down_demo(dir: &Path) -> std::path::PathBuf {
    let home = dir.join("demo-vault");
    std::fs::create_dir_all(&home).expect("a vault directory");
    let file = home.join("vault.db");
    let options = Options {
        today: Some("2026-11-04".to_owned()),
        locker_seed: Some(demo_seed().expect("the demo words parse")),
    };
    seed_with(&world(), &file, &options).expect("the demo world seeds");
    std::fs::rename(home.join("vault.db.blobs"), home.join("vault.bytes"))
        .expect("the seeder kept a content store");
    for suffix in ["vault.db-wal", "vault.db-shm"] {
        let _ = std::fs::remove_file(home.join(suffix));
    }
    file
}

fn uuid(hex: &str) -> String {
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn ids(file: &Path, sql: &str) -> Vec<Vec<String>> {
    let connection = rusqlite::Connection::open(file).expect("the seeded file opens");
    let mut statement = connection.prepare(sql).expect("prepares");
    let width = statement.column_count();
    statement
        .query_map([], |row| {
            (0..width)
                .map(|at| row.get::<_, String>(at).map(|hex| uuid(&hex)))
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .expect("reads")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("reads")
}

fn opened(dir: &Path) -> Phone {
    let mut phone = Phone::on(dir, Some(SEED));
    phone.launch();
    assert!(phone.driver.handle.keyed().expect("keyed() answers"));
    phone
}

#[test]
fn every_demo_photograph_is_a_file_the_shell_can_open() {
    let dir = scratch();
    let file = lay_down_demo(&dir);
    let photos = ids(&file, "SELECT lower(hex(id)) FROM photo ORDER BY id");
    assert!(!photos.is_empty());
    let phone = opened(&dir);

    let refs = photos
        .iter()
        .map(|row| wire::ContentRef {
            content_id: row[0].clone(),
            owner_type: "photo".to_owned(),
            owner_id: row[0].clone(),
        })
        .collect();
    let answer = phone
        .driver
        .handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                refs,
            })),
        })
        .expect("content_urls answers");
    let Some(wire::response::Kind::ContentUrls(urls)) = answer.kind else {
        panic!("content_urls answered {:?}", answer.kind);
    };
    assert_eq!(urls.urls.len(), photos.len());
    for url in &urls.urls {
        assert_eq!(
            url.source,
            wire::ContentSource::Store as i32,
            "{}: {}",
            url.content_id,
            url.absent_reason
        );
        let path = url.path.as_deref().expect("a held file has a path");
        assert!(Path::new(path).is_file(), "{path} is on disk");
    }
}

#[test]
fn every_demo_locker_secret_opens_under_the_demo_seed() {
    let dir = scratch();
    let file = lay_down_demo(&dir);
    let sealed = ids(
        &file,
        "SELECT lower(hex(f.item_id)), lower(hex(f.id)) FROM locker_item_field f
           JOIN entity e ON e.id = f.item_id
          WHERE f.kind = 'sealed' AND e.deleted_at IS NULL ORDER BY f.id",
    );
    assert!(!sealed.is_empty());
    let phone = opened(&dir);

    phone.driver.handle.locker_unlock().expect("Locker unlocks");
    for row in &sealed {
        let plain = phone
            .driver
            .handle
            .locker_reveal_field(&row[0], &row[1])
            .unwrap_or_else(|error| panic!("{} {}: {error}", row[0], row[1]));
        assert!(!plain.is_empty());
    }
}

#[test]
fn the_demo_world_has_birthdays_coming_up_so_upcoming_is_not_empty() {
    let dir = scratch();
    let file = lay_down_demo(&dir);
    let connection = rusqlite::Connection::open(&file).expect("the seeded file opens");
    let soon: Vec<String> = connection
        .prepare(
            "SELECT substr(d.date, -5) FROM person_date d \
             WHERE d.kind = 'birthday' \
               AND EXISTS (SELECT 1 FROM reminder r WHERE r.date_id = d.id) \
               AND substr(d.date, -5) BETWEEN '11-04' AND '12-04' \
             ORDER BY 1",
        )
        .expect("prepares")
        .query_map([], |row| row.get(0))
        .expect("reads")
        .collect::<rusqlite::Result<_>>()
        .expect("reads");
    assert_eq!(soon, ["11-08", "11-16", "11-30"]);
}
