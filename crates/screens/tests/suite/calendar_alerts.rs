//! Every alert of one event, set in one sheet.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::calendar as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    call, command, last, open, phone, push, read, rendered, send, tap, text_change,
};

fn leads(handle: &Handle, id: &str) -> Vec<i64> {
    let mut leads: Vec<i64> = read(handle, &reads::REMINDERS, &Args::new().text("event_id", id))
        .iter()
        .map(|alert| alert.offset_min)
        .collect();
    leads.sort_unstable();
    leads
}

fn change(selector_id: &str, value: wire::room_change::Value) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector_id.to_owned(),
        seq: 1,
        value: Some(value),
    })
}

fn unit(code: &str) -> wire::room_event::Kind {
    change(
        "field/lead_unit/choice",
        wire::room_change::Value::Option(code.to_owned()),
    )
}

/// The event's editor, on its page.
fn editor(handle: &Handle, event: serde_json::Value) -> (String, wire::RoomShown) {
    let id = command(handle, "event.propose", event, "event")["id"]
        .as_str()
        .expect("an event")
        .to_owned();
    open(handle, "calendar");
    let form = push(handle, &format!("calendar/event/{id}/edit"));
    (id, form)
}

fn step(handle: &Handle, shown: &wire::RoomShown, tag: &str) -> wire::RoomShown {
    last(send(handle, shown, tap(tag)))
}

fn order(drawn: &str, words: &[&str]) {
    let places: Vec<usize> = words
        .iter()
        .map(|word| {
            drawn
                .find(word)
                .unwrap_or_else(|| panic!("{word}: {drawn}"))
        })
        .collect();
    assert!(places.is_sorted(), "{words:?}: {drawn}");
}

#[test]
fn the_alerts_sheet_adds_and_removes_in_firing_order_and_one_undo_takes_them_all_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "alerts");
    let (id, form) = editor(
        &handle,
        json!({ "title": "Exam", "starts": "2026-12-11T10:00", "ends": "2026-12-11T12:00",
                "timing": "floating", "reminders": [1440, 30] }),
    );
    let drawn = rendered(&form);
    assert!(drawn.contains("1 day before and 1 more"), "{drawn}");

    let sheet = step(&handle, &form, "field/alerts");
    let drawn = rendered(&sheet);
    order(
        &drawn,
        &["1 day before", "30 minutes before", "Add another"],
    );
    order(
        &drawn,
        &["At the start", "10 minutes", "1 hour", "2 hours", "1 week"],
    );
    for used in ["alerts/quick/30", "alerts/quick/1440"] {
        assert!(!drawn.contains(used), "{used}: {drawn}");
    }

    let sheet = step(&handle, &sheet, "alerts/quick/10080");
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/lead_count", 1, "3"),
    ));
    assert!(rendered(&sheet).contains("Add 3 weeks before"));
    let sheet = step(&handle, &sheet, "alerts/add");
    let again = send(&handle, &sheet, tap("alerts/add"));
    assert!(rendered(&last(again)).contains("This event already has that alert."));
    let sheet = last(send(&handle, &sheet, unit("hours")));
    assert!(rendered(&sheet).contains("Add 3 hours before"));
    let sheet = step(&handle, &sheet, "alert/30/remove");
    order(
        &rendered(&sheet),
        &[
            "3 weeks before",
            "1 week before",
            "1 day before",
            "Add another",
        ],
    );
    assert_eq!(leads(&handle, &id), [30, 1440], "nothing is saved yet");

    let form = step(&handle, &sheet, "form/save");
    assert!(rendered(&form).contains("3 weeks before and 2 more"));
    let page = step(&handle, &form, "form/save");
    assert_eq!(leads(&handle, &id), [1440, 10_080, 30_240]);
    send(&handle, &page, tap("status/undo"));
    assert_eq!(leads(&handle, &id), [30, 1440]);
}

#[test]
fn cancel_leaves_the_alerts_and_a_number_out_of_range_adds_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "alerts-cancel");
    let (_, form) = editor(
        &handle,
        json!({ "title": "Exam", "starts": "2026-12-11T10:00", "timing": "floating" }),
    );
    let sheet = step(&handle, &form, "field/alerts");
    let drawn = rendered(&sheet);
    assert!(drawn.contains("Add an alert"), "{drawn}");
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/lead_count", 1, "60"),
    ));
    let drawn = rendered(&sheet);
    assert!(drawn.contains("Enter a number from 1 to 52."), "{drawn}");
    assert!(!drawn.contains("#alerts/add"), "{drawn}");
    let sheet = step(&handle, &sheet, "alerts/quick/60");
    let form = step(&handle, &sheet, "form/cancel");
    let drawn = rendered(&form);
    assert!(
        drawn.contains("Alerts") && !drawn.contains("1 hour before"),
        "{drawn}"
    );
}

#[test]
fn an_all_day_event_takes_days_or_weeks_and_a_time_and_says_both() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "alerts-day");
    let (id, form) = editor(
        &handle,
        json!({ "title": "Fair", "starts": "2026-12-11", "timing": "all-day", "reminders": [1440] }),
    );
    let sheet = step(&handle, &form, "field/alerts");
    let drawn = rendered(&sheet);
    assert!(drawn.contains("The day before, 09:00"), "{drawn}");
    assert!(!drawn.contains("Hours"), "{drawn}");
    assert!(drawn.contains("Add at 09:00, 2 weeks before"), "{drawn}");
    let sheet = step(&handle, &sheet, "alerts/add");
    let sheet = last(send(&handle, &sheet, unit("days")));
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/lead_count", 1, "0"),
    ));
    let noon = change(
        "field/lead_time",
        wire::room_change::Value::Moment("12:00".to_owned()),
    );
    let sheet = last(send(&handle, &sheet, noon));
    assert!(rendered(&sheet).contains("Add on the day, 12:00"));
    let sheet = step(&handle, &sheet, "alerts/add");
    order(
        &rendered(&sheet),
        &[
            "At 09:00, 2 weeks before",
            "The day before, 09:00",
            "On the day, 12:00",
        ],
    );
    let form = step(&handle, &sheet, "form/save");
    step(&handle, &form, "form/save");
    assert_eq!(leads(&handle, &id), [-180, 1440, 20_160]);

    let form = last(call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: format!("calendar/event/{id}/edit"),
            tab: "home".to_owned(),
            time_zone: "Asia/Kolkata".to_owned(),
            ..Default::default()
        }),
    ));
    let timed = change("field/all_day", wire::room_change::Value::Flag(false));
    let form = last(send(&handle, &form, timed));
    step(&handle, &form, "form/save");
    assert_eq!(leads(&handle, &id), [0, 1440, 20_160]);
}

#[test]
fn the_sheet_stops_at_ten_and_says_when_an_alert_waits_for_the_phone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "alerts-full");
    let nine: Vec<i64> = (1..=9).map(|n| n * 5).collect();
    let (_, form) = editor(
        &handle,
        json!({ "title": "Launch", "starts": "2027-06-11T10:00", "timing": "floating", "reminders": nine }),
    );
    let sheet = step(&handle, &form, "field/alerts");
    let drawn = rendered(&sheet);
    assert!(drawn.contains("Open Centraid within 90 days"), "{drawn}");
    let sheet = step(&handle, &sheet, "alerts/quick/60");
    let drawn = rendered(&sheet);
    assert!(
        drawn.contains("An event can have up to 10 alerts. Remove one to add another."),
        "{drawn}"
    );
    assert!(!drawn.contains("Choose the time"), "{drawn}");
    let sheet = step(&handle, &sheet, "alert/5/remove");
    assert!(rendered(&sheet).contains("Choose the time"));
}
