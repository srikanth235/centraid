use centraid_assist::native::{Flags, park::Writes};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

const OWNER: &str = "Sam Park";
const OLD_MS: i64 = 1_577_966_400_000; // 2020-01-02T00:00:00Z
const RECENT_MS: i64 = 1_795_687_200_000; // 2026-11-28T00:00:00Z

fn id(index: usize) -> String {
    format!("019a4444-4444-7444-8444-{index:012x}")
}

fn session(path: &std::path::Path) -> centraid_assist::native::Session {
    open_session(
        path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        OWNER,
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("NativeSession opens over the real Vault")
}

#[test]
fn a_past_weekly_series_outside_the_newest_500_makes_date_reads_fail_closed() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let clock = SetClock::at(OLD_MS);
    let setup = Handle::create(&path, clock.clone(), "event-recurrence-read", OWNER)
        .expect("scratch Vault founds");
    setup
        .must(
            "event.propose",
            json!({
                "id": id(1),
                "title": "Weekly marker",
                "starts": "2020-01-02T09:00:00",
                "timing": "floating",
                "rule": "FREQ=WEEKLY",
                "status": "confirmed"
            }),
        )
        .expect("old weekly series is created through the Vault command");

    clock.set(RECENT_MS);
    for index in 0..501 {
        setup
            .must(
                "event.propose",
                json!({
                    "id": id(100 + index),
                    "title": format!("Recent event {index}"),
                    "starts": "2026-11-28T12:00:00",
                    "timing": "floating",
                    "status": "confirmed"
                }),
            )
            .expect("recent one-off event is created through the Vault command");
    }
    drop(setup);

    let mut session = session(&path);
    let found = session.call(
        "find",
        &json!({"kind":"event", "when":{"date":"2026-12-10"}}),
    );
    assert!(
        found["effect"]["error"].as_str().is_some_and(|text| {
            text.contains("Recurring events may affect this date") && text.contains("Calendar")
        }),
        "a date read cannot report false empty when an old weekly series may contribute: {found}"
    );
    assert!(
        !found["text"]
            .as_str()
            .unwrap_or_default()
            .contains("0 events match"),
        "an incomplete recurrence read is not presented as empty: {found}"
    );

    let count = session.call(
        "compute",
        &json!({"op":"count", "kind":"event", "when":{"date":"2026-12-10"}}),
    );
    assert!(
        count["text"].as_str().is_some_and(|text| {
            text.contains("Recurring events may affect this date") && text.contains("Calendar")
        }),
        "a date count cannot silently count only base rows: {count}"
    );
}

#[test]
fn a_nonrecurring_event_date_read_still_returns_its_event() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(RECENT_MS),
        "event-nonrecurring-read",
        OWNER,
    )
    .expect("scratch Vault founds");
    setup
        .must(
            "event.propose",
            json!({
                "id": id(2),
                "title": "One-off marker",
                "starts": "2026-12-10T09:00:00",
                "timing": "floating",
                "status": "confirmed"
            }),
        )
        .expect("one-off event is created through the Vault command");
    drop(setup);

    let mut session = session(&path);
    let found = session.call(
        "find",
        &json!({"kind":"event", "when":{"date":"2026-12-10"}}),
    );
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("One-off marker")),
        "ordinary non-recurring date reads remain available: {found}"
    );
    assert!(found["effect"].get("error").is_none(), "{found}");
}
