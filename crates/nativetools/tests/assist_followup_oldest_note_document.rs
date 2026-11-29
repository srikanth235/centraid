use centraid_assist::native::{Flags, park::Writes};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const OWNER: &str = "Sam Park";
const JANUARY_MS: i64 = 1_577_923_200_000; // 2020-01-02T00:00:00Z
const FEBRUARY_MS: i64 = 1_580_515_200_000; // 2020-02-01T00:00:00Z
const NOW_MS: i64 = 1_795_687_200_000; // 2026-11-26T10:00:00Z

fn id(index: usize) -> String {
    format!("019a4444-4444-7444-8444-{index:012x}")
}

fn dated_month_read(kind: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let clock = SetClock::at(FEBRUARY_MS);
    let setup = Handle::create(&path, clock.clone(), "assist-followup-oldest", OWNER)
        .expect("scratch vault founds");

    let create = |kind: &str, index: usize, title: String| match kind {
        "note" => setup.must(
            "note.create",
            json!({"id":id(index),"title":title,"body":"body"}),
        ),
        "document" => setup.must(
            "document.create_text",
            json!({"id":id(index),"title":title,"body_text":"body"}),
        ),
        _ => panic!("unsupported test kind"),
    };

    create(kind, 1, format!("oldest {kind} in February"))
        .expect("matching oldest row created by its real Vault command");
    clock.set(JANUARY_MS);
    create(kind, 2, format!("out of range {kind} in January"))
        .expect("out-of-range row created by its real Vault command");
    clock.set(NOW_MS);
    for index in 0..600 {
        create(kind, 100 + index, format!("recent {kind} {index}"))
            .expect("newer row created by its real Vault command");
    }
    drop(setup);

    let mut session = open_session(
        &path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        OWNER,
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("Native Session opens over the founded Vault");
    session.call(
        "find",
        &json!({
            "kind":kind,
            "when":{
                "from":{"date":"2020-02-01"},
                "to":{"date":"2020-03-01"}
            }
        }),
    )
}

fn assert_exact_oldest_month(kind: &str) {
    let result = dated_month_read(kind);
    let rows = result["effect"]["rows"]
        .as_array()
        .expect("find returns the matched rows");
    assert_eq!(
        rows,
        &[json!({"kind":kind,"id":id(1),"n":1})],
        "the date-window read must return the exact older row and exclude newer and out-of-range rows: {result}"
    );
    let text = result["text"].as_str().expect("find returns member text");
    assert!(
        !text.contains("newest 500"),
        "an exact indexed date read must not carry the newest-window limitation: {result}"
    );
    assert!(
        !text.contains("older ones are found by name or by date"),
        "the answer must not imply that this in-range row is missing: {result}"
    );
}

#[test]
fn oldest_month_reaches_notes_and_documents_beyond_the_500_row_window() {
    assert_exact_oldest_month("note");
    assert_exact_oldest_month("document");
}
