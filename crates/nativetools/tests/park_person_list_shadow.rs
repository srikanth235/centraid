use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const PERSON: &str = "019a5555-5555-7555-8555-aaaaaaaaaaaa";
const OLD_LIST: &str = "019a5555-5555-7555-8555-bbbbbbbbbbbb";
const DESTINATION: &str = "019a5555-5555-7555-8555-cccccccccccc";
const NOW: &str = "2026-11-28T10:30:00";

fn member_ids(path: &std::path::Path, list_id: &str) -> Vec<String> {
    Reader::open(path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::people::LIST_MEMBERS,
            &Args::new().text("list", list_id),
        )
        .expect("registered list-members read succeeds")
        .rows
        .into_iter()
        .map(|person| person.id)
        .collect()
}

#[test]
fn person_add_to_confirms_and_undoes_with_old_list_outside_world_window() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-person-list-shadow",
        "Sam Park",
    )
    .expect("scratch vault founds");
    for (id, title) in [(OLD_LIST, "Old circle"), (DESTINATION, "New circle")] {
        setup
            .must(
                "container.create",
                json!({"id":id,"kind":"list","title":title}),
            )
            .expect("typed People list creation succeeds");
    }
    setup
        .must("person.add", json!({"id":PERSON,"title":"Riley Member"}))
        .expect("typed Person creation succeeds");
    setup
        .must("person.move", json!({"id":PERSON,"list_id":OLD_LIST}))
        .expect("initial list membership succeeds");

    // Keep the original parent outside World’s newest 500 People lists. The exact parent must
    // still be hydrated by the existing membership edge so the inverse is not guessed as null.
    for index in 0..499_u64 {
        let id = format!("019a6666-6666-7666-8666-{index:012x}");
        setup
            .must(
                "container.create",
                json!({"id":id,"kind":"list","title":format!("Filler {index:03}")}),
            )
            .expect("bounded-window filler list creates");
    }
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
    let person = session.call("find", &json!({"kind":"person","text":"Riley Member"}));
    assert!(
        person["text"]
            .as_str()
            .is_some_and(|text| text.contains("Riley Member")),
        "Person is found through the normal tool path: {person}"
    );
    let list = session.call("find", &json!({"kind":"list","text":"New circle"}));
    assert!(
        list["text"]
            .as_str()
            .is_some_and(|text| text.contains("New circle")),
        "destination People list is found through the normal tool path: {list}"
    );
    let destination_selector = format!(
        "#{}",
        list["effect"]["rows"][0]["n"]
            .as_u64()
            .expect("destination list has its presented row number")
    );
    let moved = session.call(
        "do",
        &json!({"verb":"add_to","rows":"@1","args":{"to":destination_selector},"more":true}),
    );
    assert!(
        moved["text"]
            .as_str()
            .is_some_and(|text| !text.starts_with("error:")),
        "Person AddTo follows the advertised action: {moved}; person={person}; list={list}"
    );
    let move_drift = session.take_drift();
    assert!(
        move_drift.is_empty(),
        "Person move Shadow drift: {move_drift:#?}"
    );
    assert_eq!(member_ids(&path, DESTINATION), [PERSON]);
    assert!(member_ids(&path, OLD_LIST).is_empty());

    let started = session.user("Undo that move");
    assert!(
        !started["ends_turn"].as_bool().unwrap_or(false),
        "Undo starts an ordinary turn: {started}"
    );
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone") && !text.contains("not undone")),
        "Person AddTo inverse restores the old list: {undone}"
    );
    let undo_drift = session.take_drift();
    assert!(
        undo_drift.is_empty(),
        "Person Undo Shadow drift: {undo_drift:#?}"
    );
    drop(session);

    assert_eq!(member_ids(&path, OLD_LIST), [PERSON]);
    assert!(member_ids(&path, DESTINATION).is_empty());
}
