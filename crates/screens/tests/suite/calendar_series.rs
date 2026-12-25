//! A repeating event, changed or removed a day at a time.

use centraid_core::Handle;
use centraid_domain::apps::calendar as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    A_SITTING, clock, command, last, open, phone, phone_at, push, read, rendered, send, tap,
    text_change,
};

const FIRST: &str = "2026-11-02T09:00";
const THIRD: &str = "2026-11-16T09:00";

fn standup(handle: &Handle, key: &str) -> String {
    command(
        handle,
        "event.propose",
        json!({ "title": "Team standup", "starts": FIRST, "timing": "floating",
                "ends": "2026-11-02T09:30", "rule": "FREQ=WEEKLY" }),
        key,
    )["id"]
        .as_str()
        .expect("an event")
        .to_owned()
}

fn day(event: &str, key: &str) -> String {
    format!("calendar/event/{event}/occurrence/{key}")
}

fn rule_of(handle: &Handle, event: &str) -> Option<String> {
    read(handle, &reads::BY_ID, &Args::new().text("id", event))
        .into_iter()
        .next()
        .and_then(|row| row.rule)
}

#[test]
fn editing_this_and_following_days_cuts_the_series_only_when_saved_and_undoes_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "series-following");
    let event = standup(&handle, "standup");
    open(&handle, "calendar");
    let page = push(&handle, &day(&event, THIRD));
    let form = last(send(&handle, &page, tap("menu/split")));
    let drawn = rendered(&form);
    assert!(drawn.contains("Edit this and later days"), "{drawn}");
    assert!(drawn.contains(THIRD), "the form is that day's: {drawn}");
    send(&handle, &form, tap("form/cancel"));
    assert_eq!(rule_of(&handle, &event).as_deref(), Some("FREQ=WEEKLY"));

    let page = push(&handle, &day(&event, THIRD));
    let form = last(send(&handle, &page, tap("menu/split")));
    send(&handle, &form, text_change("field/title", 1, "Team lunch"));
    let shown = last(send(&handle, &form, tap("form/save")));
    assert_eq!(
        shown.room.as_ref().map(|room| room.key.as_str()),
        Some("calendar"),
        "{}",
        rendered(&shown)
    );
    assert_ne!(rule_of(&handle, &event).as_deref(), Some("FREQ=WEEKLY"));

    send(&handle, &shown, tap("status/undo"));
    assert_eq!(rule_of(&handle, &event).as_deref(), Some("FREQ=WEEKLY"));
    let trash = rendered(&open(&handle, "calendar/trash"));
    assert!(
        !trash.contains("Team lunch"),
        "the half the cut made is erased: {trash}"
    );
}

#[test]
fn moving_a_day_of_a_series_to_trash_asks_which_days_and_each_answer_undoes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "series-trash");
    let removed = |choice: &str, undone: bool| {
        let event = standup(&handle, &format!("{choice}/{undone}"));
        open(&handle, "calendar");
        let page = push(&handle, &day(&event, THIRD));
        let sheet = last(send(&handle, &page, tap("menu/trash")));
        let drawn = rendered(&sheet);
        assert!(drawn.contains("Move which days to trash?"), "{drawn}");
        assert!(drawn.contains(", Mon 16 Nov\""), "{drawn}");
        let left = last(send(&handle, &sheet, tap(choice)));
        assert_eq!(
            left.room.as_ref().map(|room| room.key.as_str()),
            Some("calendar"),
            "{choice}: {}",
            rendered(&left)
        );
        if undone {
            send(&handle, &left, tap("status/undo"));
        }
        [FIRST, THIRD, "2026-11-23T09:00"]
            .map(|key| rendered(&push(&handle, &day(&event, key))).contains("no longer here"))
    };
    for (choice, gone) in [
        ("days/only", [false, true, false]),
        ("days/later", [false, true, true]),
        ("days/every", [true, true, true]),
    ] {
        assert_eq!(removed(choice, false), gone, "{choice}");
        assert_eq!(removed(choice, true), [false; 3], "{choice}, undone");
    }

    let event = standup(&handle, "first");
    open(&handle, "calendar");
    let page = push(&handle, &day(&event, FIRST));
    let sheet = rendered(&last(send(&handle, &page, tap("menu/trash"))));
    assert!(
        !sheet.contains("This and later days"),
        "from the first day on is every day: {sheet}"
    );
}

#[test]
fn a_canceled_event_is_brought_back_from_its_menu() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let handle = phone_at(dir.path(), "series-uncancel", clock.clone());
    let event = command(
        &handle,
        "event.propose",
        json!({ "title": "Dentist", "starts": FIRST, "timing": "floating" }),
        "dentist",
    )["id"]
        .as_str()
        .expect("an event")
        .to_owned();
    clock.advance_ms(A_SITTING);
    command(&handle, "event.cancel", json!({ "id": event }), "cancel");
    clock.advance_ms(A_SITTING);
    open(&handle, "calendar");
    let page = push(&handle, &format!("calendar/event/{event}"));
    let drawn = rendered(&page);
    assert!(drawn.contains("Bring event back"), "{drawn}");
    assert!(!drawn.contains("\"Cancel event\""), "{drawn}");
    let back = rendered(&last(send(&handle, &page, tap("menu/uncancel"))));
    assert!(!back.contains("Canceled"), "{back}");
    assert!(back.contains("\"Cancel event\""), "{back}");
    let history = rendered(&push(&handle, &format!("calendar/event/{event}/versions")));
    assert!(
        history.contains("Brought back") && history.contains("Canceled"),
        "{history}"
    );
}
