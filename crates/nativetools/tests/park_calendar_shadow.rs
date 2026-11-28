use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session_in};
use serde_json::json;

#[test]
fn parked_recurring_zoned_event_reschedule_preserves_rule_zone_and_duration() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let event_id = "019a4444-4444-7444-8444-aaaaaaaaaaaa";
    let setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "park-shadow-calendar-reschedule-fixture",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let created = setup
        .run(
            "event.propose",
            json!({
                "id":event_id,
                "title":"Walk with Ari",
                "starts":"2026-11-29T22:00:00Z",
                "ends":"2026-11-29T22:45:00Z",
                "timing":"zoned",
                "zone":"America/Los_Angeles",
                "rule":"FREQ=DAILY",
                "status":"tentative"
            }),
        )
        .expect("typed event.propose runs");
    assert!(created.ok, "event fixture commits: {created:?}");
    drop(setup);

    let mut session = open_session_in(
        &path,
        "2026-11-28T10:30:02".parse().expect("clock parses"),
        "America/Los_Angeles",
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");
    let found = session.call("find", &json!({"kind":"event", "text":"Walk with Ari"}));
    assert!(
        found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Walk with Ari")),
        "the event appears in the World used for rescheduling: {found}"
    );
    let moved = session.call("edit", &json!({"rows":"@1", "args":{"date":"2026-12-01"}}));
    assert!(
        !moved["text"]
            .as_str()
            .unwrap_or_default()
            .starts_with("error:"),
        "rescheduling a model-visible event should succeed: {moved}"
    );
    let drift = session.take_drift();
    assert!(drift.is_empty(), "event reschedule diverged: {drift:#?}");

    let event = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", event_id),
        )
        .expect("registered event detail read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("event detail remains present");
    assert_eq!(event.starts, "2026-12-01T22:00:00.000Z");
    assert_eq!(event.ends.as_deref(), Some("2026-12-01T22:45:00.000Z"));
    assert_eq!(event.timing, "zoned");
    assert_eq!(event.zone.as_deref(), Some("America/Los_Angeles"));
    assert_eq!(event.rule.as_deref(), Some("FREQ=DAILY"));
}
