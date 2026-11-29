use centraid_assist::native::{Flags, park::Writes};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::{Value, json};

const OWNER: &str = "Sam Park";
const NOW_MS: i64 = 1_795_687_200_000; // 2026-11-26T10:00:00Z

fn event(setup: &Handle, id: &str, title: &str, starts: &str, ends: &str, rule: Option<&str>) {
    let mut input = json!({
        "id": id,
        "title": title,
        "starts": starts,
        "ends": ends,
        "timing": "zoned",
        "zone": "Etc/UTC",
        "status": "confirmed"
    });
    if let Some(rule) = rule {
        input["rule"] = Value::String(rule.to_owned());
    }
    let receipt = setup
        .run("event.propose", input)
        .expect("typed event.propose runs");
    assert!(receipt.ok, "event fixture is committed: {receipt:?}");
}

fn session(path: &std::path::Path) -> centraid_assist::native::Session {
    open_session(
        path,
        "2026-11-29T10:00:00".parse().expect("session clock parses"),
        OWNER,
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("Native Session opens over the founded Vault")
}

#[test]
fn dated_event_name_anchors_before_phrase_but_recurring_base_does_not() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(NOW_MS),
        "assist-dates-context-one-off",
        OWNER,
    )
    .expect("scratch vault founds");
    event(
        &setup,
        "019a4444-4444-7444-8444-aaaaaaaaaaa1",
        "Dentist \"follow-up\"",
        "2026-12-02T16:00:00Z",
        "2026-12-02T17:00:00Z",
        None,
    );
    event(
        &setup,
        "019a4444-4444-7444-8444-aaaaaaaaaaa2",
        "Dentist",
        "2026-12-03T16:00:00Z",
        "2026-12-03T17:00:00Z",
        Some("FREQ=WEEKLY"),
    );
    drop(setup);

    let session = session(&path);
    let readings = session.date_readings("schedule errands before the dentist");
    let anchor = readings
        .iter()
        .find(|reading| reading.phrase == "before the dentist")
        .expect("one-off named event grounds the date phrase");
    assert_eq!(
        anchor.resolution,
        "..2026-12-02 (event \"Dentist 'follow-up'\")"
    );
}

#[test]
fn same_named_events_on_different_dates_leave_the_anchor_ambiguous() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let setup = Handle::create(
        &path,
        SetClock::at(NOW_MS),
        "assist-dates-context-ambiguous",
        OWNER,
    )
    .expect("scratch vault founds");
    event(
        &setup,
        "019a4444-4444-7444-8444-bbbbbbbbbbb1",
        "Dentist",
        "2026-12-02T16:00:00Z",
        "2026-12-02T17:00:00Z",
        None,
    );
    event(
        &setup,
        "019a4444-4444-7444-8444-bbbbbbbbbbb2",
        "Dentist",
        "2026-12-04T16:00:00Z",
        "2026-12-04T17:00:00Z",
        None,
    );
    drop(setup);

    let session = session(&path);
    let readings = session.date_readings("schedule errands before the dentist");
    assert!(
        !readings
            .iter()
            .any(|reading| reading.phrase == "before the dentist"),
        "runtime must not guess which same-named dated event is intended: {readings:?}"
    );
}
