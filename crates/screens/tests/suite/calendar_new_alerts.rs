//! The alert new events start with, chosen in Calendar's More.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::calendar as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    call, command, last, open, phone, push, read, rendered, send, tap, text_change,
};

fn step(handle: &Handle, shown: &wire::RoomShown, tag: &str) -> wire::RoomShown {
    last(send(handle, shown, tap(tag)))
}

fn change(selector_id: &str, value: wire::room_change::Value) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector_id.to_owned(),
        seq: 1,
        value: Some(value),
    })
}

fn chosen(handle: &Handle) -> Vec<(String, Option<i64>)> {
    let mut rows: Vec<_> = read(handle, &reads::NEW_ALERTS, &Args::new())
        .into_iter()
        .map(|row| {
            let kind = row
                .all_day
                .map(|on| if on { "all-day" } else { "timed" }.to_owned());
            (kind.or(row.calendar_id).expect("a key"), row.offset_min)
        })
        .collect();
    rows.sort();
    rows
}

fn leads(handle: &Handle, title: &str) -> Vec<i64> {
    let args = Args::new()
        .text("low", "2026-01-01T00:00:00Z")
        .text("high", "2027-12-31T00:00:00Z");
    let event = read(handle, &reads::RANGE_SHORT, &args)
        .into_iter()
        .find(|event| event.title == title)
        .unwrap_or_else(|| panic!("no event {title}"));
    read(
        handle,
        &reads::REMINDERS,
        &Args::new().text("event_id", &event.id),
    )
    .iter()
    .map(|alert| alert.offset_min)
    .collect()
}

fn work(handle: &Handle) -> String {
    let made = json!({ "kind": "calendar", "title": "Work" });
    command(handle, "container.create", made, "work")["id"]
        .as_str()
        .expect("a calendar")
        .to_owned()
}

#[test]
fn the_choices_are_kept_together_on_done_and_one_undo_takes_them_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "new-alerts");
    let work = work(&handle);
    let calendar = open(&handle, "calendar");
    assert!(rendered(&calendar).contains("Alerts for new events"));
    let sheet = push(&handle, "calendar/new-alerts");
    let drawn = rendered(&sheet);
    for said in [
        "Events with a time",
        "All-day events",
        "By calendar",
        "Same as above",
    ] {
        assert!(drawn.contains(said), "{said}: {drawn}");
    }

    let pick = step(&handle, &sheet, "new-alert/timed");
    assert!(
        !rendered(&pick).contains("Same as above"),
        "{}",
        rendered(&pick)
    );
    let pick = step(&handle, &pick, "new-alert/pick/30");
    let sheet = step(&handle, &pick, "form/cancel");
    assert!(!rendered(&sheet).contains("30 minutes before"));
    let pick = step(&handle, &sheet, "new-alert/timed");
    let pick = step(&handle, &pick, "new-alert/pick/30");
    let sheet = step(&handle, &pick, "form/save");
    let pick = step(&handle, &sheet, "new-alert/all-day");
    let pick = step(&handle, &pick, "new-alert/pick/1440");
    let sheet = step(&handle, &pick, "form/save");
    let pick = step(&handle, &sheet, &format!("new-alert/{work}"));
    let pick = step(&handle, &pick, "new-alert/pick/none");
    let sheet = step(&handle, &pick, "form/save");
    let drawn = rendered(&sheet);
    for said in ["30 minutes before", "The day before, 09:00", "\"None\""] {
        assert!(drawn.contains(said), "{said}: {drawn}");
    }
    assert!(chosen(&handle).is_empty(), "nothing is saved before Done");

    let page = step(&handle, &sheet, "form/save");
    assert_eq!(chosen(&handle), {
        let mut want = vec![
            ("all-day".to_owned(), Some(1440)),
            ("timed".to_owned(), Some(30)),
            (work, None),
        ];
        want.sort();
        want
    });
    assert!(rendered(&page).contains("Alerts for new events saved"));
    send(&handle, &page, tap("status/undo"));
    assert!(chosen(&handle).is_empty());
}

#[test]
fn a_new_event_shows_the_alert_it_starts_with_until_the_member_sets_another() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "new-alerts-form");
    let work = work(&handle);
    let own = read(&handle, &reads::CALENDARS, &Args::new())
        .into_iter()
        .find(|calendar| calendar.id != work)
        .expect("the first calendar")
        .id;
    let form = |day: &str| {
        last(call(
            &handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: format!("calendar/new/{day}"),
                tab: "home".to_owned(),
                time_zone: "Asia/Kolkata".to_owned(),
                ..Default::default()
            }),
        ))
    };
    let first = form("2026-12-10");
    let drawn = rendered(&first);
    assert!(drawn.contains("\"Alerts\" \"None\""), "{drawn}");
    send(&handle, &first, tap("form/cancel"));
    let choices = json!({ "timed": 30, "all_day": 1440,
        "calendars": [{ "calendar_id": work, "offset_min": 10 }] });
    command(&handle, "event.set_new_alerts", choices, "choices");

    let shown = form("2026-12-11");
    let to = |calendar: &str| {
        change(
            "field/calendar_id/choice",
            wire::room_change::Value::Option(calendar.to_owned()),
        )
    };
    let shown = last(send(&handle, &shown, to(&own)));
    let drawn = rendered(&shown);
    assert!(drawn.contains("30 minutes before"), "{drawn}");
    let all_day = |on: bool| change("field/all_day", wire::room_change::Value::Flag(on));
    let shown = last(send(&handle, &shown, to(&work)));
    assert!(rendered(&shown).contains("10 minutes before"));
    let shown = last(send(&handle, &shown, all_day(true)));
    assert!(rendered(&shown).contains("The day before, 09:00"));
    let shown = last(send(&handle, &shown, all_day(false)));
    assert!(rendered(&shown).contains("10 minutes before"));

    let sheet = step(&handle, &shown, "field/alerts");
    let sheet = step(&handle, &sheet, "alert/10/remove");
    let shown = step(&handle, &sheet, "form/save");
    assert!(rendered(&shown).contains("\"Alerts\" \"None\""));
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/title", 1, "Quiet"),
    ));
    step(&handle, &shown, "form/save");
    assert!(
        leads(&handle, "Quiet").is_empty(),
        "the member's None stands"
    );

    let quick = push(&handle, "calendar/quick/2026-11-27");
    let quick = last(send(
        &handle,
        &quick,
        text_change("field/quick", 1, "Lunch tomorrow 13:00"),
    ));
    send(&handle, &quick, tap("quick/add"));
    assert_eq!(leads(&handle, "Lunch").len(), 1);
}
