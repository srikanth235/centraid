use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const PHOTO_ID: &str = "019a2222-2222-7222-8222-aaaaaaaaaaaa";

fn seed_photo(path: &std::path::Path) {
    let setup = Handle::create(
        path,
        SetClock::at(1_795_687_200_000),
        "park-photo-shadow",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let (blob, size) = setup
        .keep(b"photo bytes for the typed Vault fixture")
        .unwrap();
    let added = setup
        .must(
            "photo.add",
            json!({
                "id": PHOTO_ID,
                "blob": blob,
                "size": size,
                "media_type": "image/jpeg",
                "title": "Morning walk",
                "taken_at": "2026-11-27T08:00:00Z"
            }),
        )
        .expect("typed photo.add seeds a real photo");
    assert_eq!(added["id"], PHOTO_ID);
}

fn session(path: &std::path::Path) -> centraid_assist::native::Session {
    open_session(
        path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens")
}

#[test]
fn photo_taken_at_edit_matches_the_typed_vault_projection() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    seed_photo(&path);
    let mut session = session(&path);

    let found = session.call("find", &json!({"kind":"photo", "text":"Morning walk"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Morning walk")),
        "photo should be reachable for edit: {found}"
    );
    let edited = session.call(
        "edit",
        &json!({
            "rows":"@1",
            "args":{"taken_at":"2026-11-26T11:45:00-05:00"}
        }),
    );
    assert!(
        !edited["text"]
            .as_str()
            .unwrap_or_default()
            .starts_with("error:"),
        "photo.edit should succeed: {edited}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "photo.edit diverged from Vault: {drift:#?}"
    );

    drop(session);
    let photo = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::photos::BY_ID,
            &Args::new().text("id", PHOTO_ID),
        )
        .expect("registered photo detail query")
        .rows
        .into_iter()
        .next()
        .expect("edited photo remains available");
    assert_eq!(photo.taken_at.as_deref(), Some("2026-11-26T16:45:00.000Z"));
}
