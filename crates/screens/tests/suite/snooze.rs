use centraid_api_proto::core_v1 as wire;
use centraid_core::notify::snooze::{Choice, Choices, KEY};
use centraid_domain::apps::reminders::{BY_ID, REMINDERS};
use centraid_domain::read::Args;
use serde_json::json;

use crate::room_support::{
    change_moment, change_option, command, first, open, phone, reader, status_of, tap, text,
};

fn add(handle: &centraid_core::Handle, input: serde_json::Value) -> String {
    let key = input["title"].as_str().expect("a title").to_owned();
    command(handle, "task.add", input, &key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn snoozed(handle: &centraid_core::Handle, id: &str) -> Vec<(i64, Option<i64>)> {
    handle
        .with_vault(|vault| {
            Ok(vault
                .read(|connection| centraid_vault::alerts::reminders_of(connection, id))?
                .into_iter()
                .map(|reminder| (reminder.offset_min, reminder.snoozed_until))
                .collect())
        })
        .expect("the reminders")
}

fn ms(instant: &str) -> i64 {
    centraid_vault::time::recurrence::parse_instant_ms(instant).expect("an instant")
}

#[test]
fn snooze_is_offered_wherever_the_reminder_is_drawn_and_only_with_an_alert() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "snooze-offered");
    let rings = add(
        &handle,
        json!({ "title": "Call", "due": "2026-11-26T19:00" }),
    );
    let quiet = add(&handle, json!({ "title": "Read", "due": "2026-11-26" }));
    for (page, at) in [
        ("reminders/smart/today", "task"),
        ("reminders/smart/all", "task"),
        ("reminders/inbox", "inbox-task"),
    ] {
        let drawn = text(&open(&handle, page, false));
        let offers = |id: &str, name: &str| drawn.contains(&format!("#{at}/{id}/menu/{name}"));
        assert!(offers(&rings, "snooze"), "{page}: {drawn}");
        assert!(offers(&quiet, "done"), "{page}: {drawn}");
        assert!(!offers(&quiet, "snooze"), "{page}: {drawn}");
    }
    let page = |id: &str| text(&open(&handle, &format!("reminders/task/{id}"), false));
    assert!(page(&rings).contains("#menu/snooze"));
    assert!(!page(&quiet).contains("#menu/snooze"));
    command(&handle, "task.complete", json!({ "id": rings }), "done");
    assert!(!page(&rings).contains("#menu/snooze"));
}

#[test]
fn the_sheet_moves_one_alert_and_the_reminder_keeps_its_date() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "snooze-sheet");
    let id = add(
        &handle,
        json!({ "title": "Call", "due": "2026-11-26T14:00", "reminders": [0, 60] }),
    );
    let page = open(&handle, &format!("reminders/task/{id}"), false);
    let sheet = first(tap(&handle, page.instance, "menu/snooze"));
    let drawn = text(&sheet);
    for said in [
        "\"In 10 minutes\"",
        "\"In 1 hour\"",
        "\"This evening\"",
        "\"Tomorrow morning\"",
        "\"Next week\"",
        "\"Pick a day and time\"",
        "On the alert itself",
        "The reminder keeps its date.",
    ] {
        assert!(drawn.contains(said), "{said}: {drawn}");
    }
    let done = tap(&handle, sheet.instance, "snooze/evening");
    let after = done.shown.last().expect("the page");
    assert_eq!(
        after.room.as_ref().expect("a room").key,
        format!("reminders/task/{id}")
    );
    let status = status_of(after).expect("it says what it did");
    assert!(
        status.sentence.contains("“Call” snoozed until 18:00"),
        "{status:?}"
    );
    let evening = Some(ms("2026-11-26T18:00:00Z"));
    assert_eq!(snoozed(&handle, &id), [(0, None), (60, evening)]);
    let due = reader(&handle)
        .run(&BY_ID, &Args::new().text("id", &id))
        .expect("the reminder")
        .rows
        .remove(0)
        .due;
    assert!(
        due.as_deref()
            .is_some_and(|due| due.starts_with("2026-11-26T14:00"))
    );
}

#[test]
fn a_day_and_time_of_the_members_own_has_its_own_key_and_must_be_ahead() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "snooze-own");
    let id = add(
        &handle,
        json!({ "title": "Call", "due": "2026-11-26T14:00" }),
    );
    let alert = reader(&handle)
        .run(&REMINDERS, &Args::new().text("task_id", &id))
        .expect("its alerts")
        .rows
        .remove(0)
        .id;
    let sheet = open(&handle, &format!("snooze/{id}/{alert}"), false);
    let save = |shown: &wire::RoomShown| {
        text(shown)
            .lines()
            .find(|line| line.contains("#form/save"))
            .expect("a Snooze key")
            .to_owned()
    };
    let picking = first(tap(&handle, sheet.instance, "snooze/pick"));
    let ready = save(&picking);
    let past = first(change_moment(
        &handle,
        sheet.instance,
        "field/until",
        "2026-11-26T01:00",
    ));
    assert!(
        text(&past).contains("Choose a time later than now."),
        "{}",
        text(&past)
    );
    assert_ne!(save(&past), ready, "{}", text(&past));
    assert_eq!(
        snoozed(&handle, &id),
        [(0, None)],
        "choosing a time moves nothing yet"
    );
    change_moment(&handle, sheet.instance, "field/until", "2026-11-28T10:15");
    tap(&handle, sheet.instance, "form/save");
    assert_eq!(
        snoozed(&handle, &id),
        [(0, Some(ms("2026-11-28T10:15:00Z")))]
    );
}

#[test]
fn the_three_on_the_alert_are_this_phones_and_never_the_same_twice() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "snooze-three");
    let id = add(
        &handle,
        json!({ "title": "Call", "due": "2026-11-26T14:00" }),
    );
    let sheet = open(&handle, &format!("snooze/{id}"), false);
    let held = || {
        let device = handle.device().expect("the phone's store");
        let stored = device.get(KEY).expect("a read");
        Choices::read(stored.as_deref()).all().map(Choice::id)
    };
    assert_eq!(held(), ["10m", "60m", "tomorrow"]);
    let after = first(change_option(
        &handle,
        sheet.instance,
        "field/choice-1",
        "30m",
    ));
    assert_eq!(held(), ["30m", "60m", "tomorrow"]);
    assert!(
        text(&after).contains("\"In 30 minutes\""),
        "{}",
        text(&after)
    );
    change_option(&handle, sheet.instance, "field/choice-3", "30m");
    assert_eq!(held(), ["tomorrow", "60m", "30m"], "the two change places");
    assert_eq!(snoozed(&handle, &id), [(0, None)]);
}

#[test]
fn an_item_that_is_gone_says_so() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "snooze-gone");
    let sheet = open(
        &handle,
        "snooze/01900000-0000-7000-8000-0000000000ff",
        false,
    );
    assert!(
        text(&sheet).contains("This item is no longer here."),
        "{}",
        text(&sheet)
    );
}
