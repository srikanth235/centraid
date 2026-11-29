use centraid_assist::native::meta::Kind;
use centraid_assist::native::{Flags, park::Writes};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const OWNER: &str = "Sam Park";
const OLD_MS: i64 = 1_577_966_400_000; // 2020-01-02T00:00:00Z
const NOW_MS: i64 = 1_795_687_200_000; // 2026-11-28T00:00:00Z

fn id(index: usize) -> String {
    format!("019a4444-4444-7444-8444-{index:012x}")
}

fn open(path: &std::path::Path) -> centraid_assist::native::Session {
    open_session(
        path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        OWNER,
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("native session opens over real vault")
}

#[test]
fn date_reach_reads_oldest_note_and_document_past_the_500_row_window() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let clock = SetClock::at(OLD_MS);
    let setup = Handle::create(&path, clock.clone(), "store-reach-live", OWNER)
        .expect("scratch vault founds");
    setup
        .must(
            "note.create",
            json!({"id":id(1),"title":"Old note marker","body":"old"}),
        )
        .expect("old note is created through the Vault command");
    setup
        .must(
            "document.create_text",
            json!({"id":id(2),"title":"Old document marker","body_text":"old"}),
        )
        .expect("old document is created through the Vault command");

    clock.set(NOW_MS);
    for index in 0..500 {
        setup
            .must(
                "note.create",
                json!({"id":id(100 + index),"title":format!("Recent note {index}"),"body":"recent"}),
            )
            .expect("recent note is created through the Vault command");
        setup
            .must(
                "document.create_text",
                json!({"id":id(1000 + index),"title":format!("Recent document {index}"),"body_text":"recent"}),
            )
            .expect("recent document is created through the Vault command");
    }
    drop(setup);

    let mut session = open(&path);
    let note = session.call("find", &json!({"kind":"note","when":{"date":"2020-01-02"}}));
    assert!(
        note["text"]
            .as_str()
            .is_some_and(|text| text.contains("Old note marker")),
        "date-constrained note reach should hydrate the matching old row, got {note}"
    );
    let document = session.call(
        "find",
        &json!({"kind":"document","when":{"date":"2020-01-02"}}),
    );
    assert!(
        document["text"]
            .as_str()
            .is_some_and(|text| text.contains("Old document marker")),
        "date-constrained document reach should hydrate the matching old row, got {document}"
    );
}

#[test]
fn person_and_photo_counts_do_not_use_broader_store_population() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let clock = SetClock::at(NOW_MS);
    let setup =
        Handle::create(&path, clock, "store-count-live", OWNER).expect("scratch vault founds");

    for index in 0..502 {
        setup
            .must(
                "person.add",
                json!({
                    "id":id(2000 + index),
                    "title":format!("Contact {index}"),
                    "form":if index == 0 { "org" } else { "person"}
                }),
            )
            .expect("person or organization is created through Vault command");
    }

    let parent = setup
        .must(
            "note.create",
            json!({"id":id(3000),"title":"Photo parent","body":""}),
        )
        .expect("photo parent is created")
        .get("id")
        .and_then(serde_json::Value::as_str)
        .expect("parent id is returned")
        .to_owned();
    for index in 0..501 {
        let (blob, size) = setup
            .keep(format!("unique photo bytes {index}").as_bytes())
            .expect("photo bytes are held by the real content store");
        setup
            .must(
                "photo.add",
                json!({
                    "id":id(4000 + index),
                    "blob":blob,
                    "size":size,
                    "media_type":"image/jpeg",
                    "title":format!("Photo {index}"),
                    "home":if index == 500 { Some(parent.as_str()) } else { None }
                }),
            )
            .expect("photo is created through the Vault command");
    }
    drop(setup);

    let mut session = open(&path);
    let initial_people = session
        .world()
        .of_kind(Kind::Person)
        .filter(|row| !row.trashed)
        .count();
    let initial_photos = session
        .world()
        .of_kind(Kind::Photo)
        .filter(|row| !row.trashed)
        .count();
    assert!(
        initial_people <= 500,
        "initial People window is bounded: {initial_people}"
    );
    assert!(
        initial_photos <= 500,
        "initial Photos window is bounded: {initial_photos}"
    );
    assert!(session.world().older.contains(&Kind::Person));
    assert!(session.world().older.contains(&Kind::Photo));
    let people = session.call("compute", &json!({"op":"count","kind":"person"}));
    let eligible_people = session
        .world()
        .of_kind(Kind::Person)
        .filter(|row| !row.trashed)
        .count();
    assert!(
        eligible_people == 502
            && people["effect"]["value"]["values"][0]["amount"] == eligible_people,
        "the count must include the 501 actual people plus the vault owner and exclude the organization row: {people}"
    );
    let photos = session.call("compute", &json!({"op":"count","kind":"photo"}));
    let eligible_photos = session
        .world()
        .of_kind(Kind::Photo)
        .filter(|row| !row.trashed)
        .count();
    assert!(
        eligible_photos == 500
            && photos["effect"]["value"]["values"][0]["amount"] == eligible_photos,
        "the count must exclude the one child photo omitted from World: {photos}"
    );
}

#[test]
fn person_and_photo_counts_refuse_when_rows_exceed_the_bounded_hydration_limit() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(&path, SetClock::at(NOW_MS), "store-count-boundary", OWNER)
        .expect("scratch vault founds");

    // One extra owner row is created by Handle::create, so this is 1,002 actual people.
    for index in 0..1001 {
        setup
            .must(
                "person.add",
                json!({
                    "id":id(6000 + index),
                    "title":format!("Person {index}"),
                    "form":"person"
                }),
            )
            .expect("person is created through the Vault command");
    }
    for index in 0..1001 {
        let bytes = format!("bounded-count photo bytes {index}");
        let (blob, size) = setup
            .keep(bytes.as_bytes())
            .expect("photo bytes are held by the real content store");
        setup
            .must(
                "photo.add",
                json!({
                    "id":id(8000 + index),
                    "blob":blob,
                    "size":size,
                    "media_type":"image/jpeg",
                    "title":format!("Photo {index}")
                }),
            )
            .expect("photo is created through the Vault command");
    }
    assert_eq!(
        setup
            .table("person", "id", "id", "id")
            .expect("people read")
            .len(),
        1002,
        "the founded owner plus 1,001 added people are present in the Vault"
    );
    assert_eq!(
        setup
            .table("photo", "id", "id", "id")
            .expect("photos read")
            .len(),
        1001,
        "all 1,001 independently staged photo assets are present in the Vault"
    );
    drop(setup);

    let mut session = open(&path);
    assert!(session.world().older.contains(&Kind::Person));
    assert!(session.world().older.contains(&Kind::Photo));
    let count = session.call("compute", &json!({"op":"count","kind":"person"}));
    assert!(
        count["text"].as_str().is_some_and(|text| {
            text.starts_with("error:")
                && text.contains("more people")
                && text.contains("counted exactly")
        }),
        "a person count beyond bounded hydration must refuse instead of using the 500-row window or a broader store count: {count}"
    );
    let photo_count = session.call("compute", &json!({"op":"count","kind":"photo"}));
    assert!(
        photo_count["text"].as_str().is_some_and(|text| {
            text.starts_with("error:")
                && text.contains("more photos")
                && text.contains("counted exactly")
        }),
        "a photo count beyond bounded hydration must refuse instead of using the 500-row window or a broader store count: {photo_count}"
    );
}
