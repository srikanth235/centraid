use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const NOW: &str = "2026-11-28T10:30:02";
const PERSON: &str = "019a1111-1111-7111-8111-aaaaaaaaaaaa";

#[test]
fn explicit_person_note_create_projects_exact_about_edge_and_one_undo_keeps_person() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-person-note",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let added = setup
        .run("person.add", json!({"id":PERSON,"title":"Mira Sen"}))
        .expect("person.add executes");
    assert!(added.ok, "{added:?}");
    drop(setup);

    let mut session = open_session(
        &path,
        NOW.parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let person = session.call("find", &json!({"kind":"person","text":"Mira Sen"}));
    let selector = person["effect"]["rows"][0]["n"]
        .as_u64()
        .map(|n| format!("#{n}"))
        .expect("find presents a selectable person");
    let created = session.call(
        "create",
        &json!({
            "kind":"note",
            "args":{"person":selector,"name":"Project details","body":"Schedule the review on Tuesday."}
        }),
    );
    assert!(
        created["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("created:")),
        "{created}"
    );
    assert!(session.take_drift().is_empty(), "person note create drift");
    let note_id = created["effect"]["diff"]["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find_map(|row| {
                (row["kind"] == "note" && row["change"] == "created")
                    .then(|| row["id"].as_str())
                    .flatten()
            })
        })
        .expect("created note ID, not person ID, appears in the diff");
    assert_ne!(note_id, PERSON);
    let note = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::notes::BY_ID,
            &Args::new().text("id", note_id),
        )
        .expect("typed note detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("created note is present");
    assert_eq!(note.title, "Project details");
    assert_eq!(note.body, "Schedule the review on Tuesday.");
    let about = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::people::NOTES,
            &Args::new().text("person", PERSON),
        )
        .expect("registered People notes read succeeds")
        .rows;
    assert!(about.iter().any(|row| row.0 == note_id), "{about:?}");

    let next = session.user("Undo that note creation.");
    assert!(!next["ends_turn"].as_bool().unwrap_or(false), "{next}");
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone")),
        "{undone}"
    );
    assert!(session.take_drift().is_empty(), "person note Undo drift");
    assert!(
        Reader::open(&path)
            .expect("reader opens")
            .run(
                &centraid_domain::apps::notes::BY_ID,
                &Args::new().text("id", note_id)
            )
            .expect("typed note detail after Undo succeeds")
            .rows
            .is_empty(),
        "Undo removes only the created note"
    );
    assert!(
        Reader::open(&path)
            .expect("reader opens")
            .run(
                &centraid_domain::apps::people::BY_ID,
                &Args::new().text("id", PERSON),
            )
            .expect("typed person read after Undo succeeds")
            .rows
            .iter()
            .any(|person| person.id == PERSON && person.title == "Mira Sen"),
        "Undo leaves the member-stated Person intact"
    );
    let about_after = Reader::open(&path)
        .expect("reader opens")
        .run(
            &centraid_domain::apps::people::NOTES,
            &Args::new().text("person", PERSON),
        )
        .expect("registered People notes read after Undo succeeds")
        .rows;
    assert!(
        about_after.is_empty(),
        "Undo removes the exact About edge: {about_after:?}"
    );
}
