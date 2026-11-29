use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session_in};
use serde_json::json;

#[test]
fn recurring_event_reschedule_refuses_series_change_and_one_off_reschedule_undoes() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let recurring_id = "019a4444-4444-7444-8444-aaaaaaaaaaaa";
    let one_off_id = "019a4444-4444-7444-8444-bbbbbbbbbbbb";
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
                "id":recurring_id,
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
    let one_off = setup
        .run(
            "event.propose",
            json!({
                "id":one_off_id,
                "title":"Call Riley",
                "starts":"2026-11-29T22:00:00Z",
                "ends":"2026-11-29T22:45:00Z",
                "timing":"zoned",
                "zone":"America/Los_Angeles",
                "status":"tentative"
            }),
        )
        .expect("typed one-off event.propose runs");
    assert!(one_off.ok, "one-off fixture commits: {one_off:?}");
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
    let refused = session.call("edit", &json!({"rows":"@1", "args":{"date":"2026-12-01"}}));
    assert!(
        refused["text"].as_str().is_some_and(|text| {
            text.contains("repeats")
                && text.contains("Choose its date in Calendar to change timing")
                && text.contains("nothing was changed")
                && !text.contains("split")
        }),
        "a recurring series must direct the member to the one-day Calendar editor without implying a split: {refused}"
    );
    let refusal_drift = session.take_drift();
    assert!(
        refusal_drift.is_empty(),
        "refusal drift: {refusal_drift:#?}"
    );

    let recurring = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", recurring_id),
        )
        .expect("registered recurring event read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("recurring event remains present");
    assert_eq!(recurring.starts, "2026-11-29T22:00:00.000Z");
    assert_eq!(recurring.ends.as_deref(), Some("2026-11-29T22:45:00.000Z"));
    assert_eq!(recurring.timing, "zoned");
    assert_eq!(recurring.zone.as_deref(), Some("America/Los_Angeles"));
    assert_eq!(recurring.rule.as_deref(), Some("FREQ=DAILY"));

    let recurring_duration = session.call("find", &json!({"kind":"event", "text":"Walk with Ari"}));
    assert!(
        recurring_duration["text"]
            .as_str()
            .is_some_and(|text| text.contains("Walk with Ari")),
        "the recurring event is available for a duration edit: {recurring_duration}"
    );
    let refused_duration = session.call("edit", &json!({"rows":"@1", "args":{"duration":"60"}}));
    assert!(
        refused_duration["text"].as_str().is_some_and(|text| {
            text.contains("repeats")
                && text.contains("Choose its date in Calendar to change timing")
                && text.contains("nothing was changed")
                && !text.contains("split")
        }),
        "a recurring duration edit must refuse before planning a write: {refused_duration}"
    );
    let duration_refusal_drift = session.take_drift();
    assert!(
        duration_refusal_drift.is_empty(),
        "recurring duration refusal drift: {duration_refusal_drift:#?}"
    );
    let recurring_after_duration_refusal = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", recurring_id),
        )
        .expect("registered recurring event read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("recurring event remains present after refusal");
    assert_eq!(
        recurring_after_duration_refusal.starts,
        "2026-11-29T22:00:00.000Z"
    );
    assert_eq!(
        recurring_after_duration_refusal.ends.as_deref(),
        Some("2026-11-29T22:45:00.000Z")
    );
    assert_eq!(recurring_after_duration_refusal.timing, "zoned");
    assert_eq!(
        recurring_after_duration_refusal.zone.as_deref(),
        Some("America/Los_Angeles")
    );
    assert_eq!(
        recurring_after_duration_refusal.rule.as_deref(),
        Some("FREQ=DAILY")
    );

    let one_off_found = session.call("find", &json!({"kind":"event", "text":"Call Riley"}));
    assert!(
        one_off_found["text"]
            .as_str()
            .is_some_and(|text| text.contains("Call Riley")),
        "the one-off event is available: {one_off_found}"
    );
    let one_off_result = one_off_found["effect"]["result"]
        .as_str()
        .filter(|result| result.starts_with('@'))
        .expect("find returns its issued result handle");
    let moved = session.call(
        "edit",
        &json!({"rows":one_off_result, "args":{"date":"2026-12-01"}}),
    );
    assert!(
        moved["text"]
            .as_str()
            .is_some_and(|text| !text.starts_with("error:")),
        "a one-off event still reschedules: {moved}"
    );
    let move_drift = session.take_drift();
    assert!(
        move_drift.is_empty(),
        "one-off reschedule drift: {move_drift:#?}"
    );
    let moved_one_off = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", one_off_id),
        )
        .expect("registered one-off event read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("one-off event remains present");
    assert_eq!(moved_one_off.starts, "2026-12-01T22:00:00.000Z");
    assert_eq!(
        moved_one_off.ends.as_deref(),
        Some("2026-12-01T22:45:00.000Z")
    );
    assert_eq!(moved_one_off.timing, "zoned");
    assert_eq!(moved_one_off.zone.as_deref(), Some("America/Los_Angeles"));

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
        "Undo restores the one-off event: {undone}"
    );
    let undo_drift = session.take_drift();
    assert!(undo_drift.is_empty(), "one-off Undo drift: {undo_drift:#?}");

    let duration_turn = session.user("Change the one-off event duration after the move is undone.");
    assert!(
        !duration_turn["ends_turn"].as_bool().unwrap_or(false),
        "duration edit starts a fresh turn: {duration_turn}"
    );
    let one_off_for_duration = session.call("find", &json!({"kind":"event", "text":"Call Riley"}));
    assert!(
        one_off_for_duration["text"]
            .as_str()
            .is_some_and(|text| text.contains("Call Riley")),
        "the one-off event is available for a duration edit: {one_off_for_duration}"
    );
    let one_off_duration_result = one_off_for_duration["effect"]["result"]
        .as_str()
        .filter(|result| result.starts_with('@'))
        .expect("duration lookup returns its issued result handle");
    let edited_duration = session.call(
        "edit",
        &json!({"rows":one_off_duration_result, "args":{"duration":"60"}}),
    );
    assert!(
        edited_duration["text"]
            .as_str()
            .is_some_and(|text| !text.starts_with("error:")),
        "one-off duration edit remains supported: {edited_duration}"
    );
    let duration_drift = session.take_drift();
    assert!(
        duration_drift.is_empty(),
        "one-off duration edit drift: {duration_drift:#?}"
    );
    let duration_edited = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", one_off_id),
        )
        .expect("registered one-off event read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("one-off event remains present after duration edit");
    assert_eq!(duration_edited.starts, "2026-11-29T22:00:00.000Z");
    assert_eq!(
        duration_edited.ends.as_deref(),
        Some("2026-11-29T23:00:00.000Z")
    );
    assert_eq!(duration_edited.timing, "zoned");
    assert_eq!(duration_edited.zone.as_deref(), Some("America/Los_Angeles"));

    let duration_undo_started = session.user("Undo that duration change");
    assert!(
        !duration_undo_started["ends_turn"]
            .as_bool()
            .unwrap_or(false),
        "duration Undo starts an ordinary turn: {duration_undo_started}"
    );
    let duration_undone = session.call("do", &json!({"verb":"undo"}));
    assert!(
        duration_undone["text"]
            .as_str()
            .is_some_and(|text| text.contains("undone") && !text.contains("not undone")),
        "Undo restores the one-off duration: {duration_undone}"
    );
    assert!(
        session.take_drift().is_empty(),
        "one-off duration Undo drift must be empty"
    );
    drop(session);
    let restored_one_off = Reader::open(&path)
        .expect("typed reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", one_off_id),
        )
        .expect("registered restored one-off event read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("one-off event remains present after Undo");
    assert_eq!(restored_one_off.starts, "2026-11-29T22:00:00.000Z");
    assert_eq!(
        restored_one_off.ends.as_deref(),
        Some("2026-11-29T22:45:00.000Z")
    );
}
