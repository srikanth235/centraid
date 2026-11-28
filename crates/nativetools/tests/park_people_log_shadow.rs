use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const PERSON: &str = "019a3333-3333-7333-8333-aaaaaaaaaaaa";
const OLD_TOUCH: &str = "019a3333-3333-7333-8333-bbbbbbbbbbbb";

fn held_touches(reader: &Reader, person: &str) -> i64 {
    reader
        .run(
            &centraid_domain::apps::people::TOUCHES_HELD,
            &Args::new().text("person", person),
        )
        .expect("typed touch count read succeeds")
        .rows
        .first()
        .map_or(0, |held| held.count)
}

#[test]
fn person_log_matches_typed_touch_reads_and_undo_restores_last_contact() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-people-log-shadow",
        "Sam Park",
    )
    .expect("scratch vault founds");
    setup
        .must("person.add", json!({"id":PERSON, "title":"Riley"}))
        .expect("typed person.add creates the contact");
    setup
        .must(
            "touch.log",
            json!({
                "id":OLD_TOUCH,
                "people":[PERSON],
                "kind":"call",
                "starts":"2026-11-20T12:00:00.000Z"
            }),
        )
        .expect("an older typed Touch establishes the previous contact date");
    drop(setup);

    let mut session = open_session(
        &path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let found = session.call("find", &json!({"kind":"person", "text":"Riley"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Riley")),
        "Person is reachable for its advertised log action: {found}"
    );
    let logged = session.call(
        "do",
        &json!({"verb":"log", "rows":"@1", "args":{"kind":"call"}}),
    );
    assert!(
        logged["text"]
            .as_str()
            .is_some_and(|text| text.contains("logged") || text.contains("call")),
        "Person log should execute: {logged}"
    );
    let drift = session.take_drift();
    assert!(
        drift.is_empty(),
        "touch.log diverged from Vault: {drift:#?}"
    );

    let reader = Reader::open(&path).expect("typed reader opens after Touch write");
    assert_eq!(held_touches(&reader, PERSON), 2);
    let touches = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new().text("kind", "touch").text("query", "Call"),
        )
        .expect("typed Touch entity query succeeds")
        .rows;
    assert_eq!(touches.len(), 2, "the new Touch is a typed Vault row");
    assert!(
        logged["text"]
            .as_str()
            .is_some_and(|text| text.contains("2026-11-28")),
        "the action's model-facing diff shows the new last-contact date: {logged}"
    );

    let undo_turn = session.user("Undo that call");
    assert!(
        !undo_turn["ends_turn"].as_bool().unwrap_or(false),
        "Undo is a separate Core action: {undo_turn}"
    );
    let undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone") && !text.contains("not undone")),
        "the Touch inverse should complete: {undone}"
    );
    let undo_drift = session.take_drift();
    assert!(
        undo_drift.is_empty(),
        "touch Undo diverged: {undo_drift:#?}"
    );
    let reader = Reader::open(&path).expect("typed reader reopens after Undo");
    assert_eq!(held_touches(&reader, PERSON), 1);
    let remaining = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new().text("kind", "touch").text("query", "Call"),
        )
        .expect("typed Touch query after Undo succeeds")
        .rows;
    assert_eq!(remaining.len(), 1);
    session.user("Check Riley's contact record");
    let restored = session.call("find", &json!({"kind":"person", "text":"Riley"}));
    assert!(
        restored["text"]
            .as_str()
            .is_some_and(|text| text.contains("2026-11-20")),
        "Undo restores the prior last-contact projection: {restored}"
    );
}
