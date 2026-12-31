use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::room_support::{change_flag, command, open, phone, tap, text};

fn keys(shown: &wire::RoomShown) -> Vec<String> {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("header")
        .keys
        .iter()
        .map(|key| key.selector_id.clone())
        .collect()
}

fn id_of(value: &serde_json::Value) -> String {
    value["id"].as_str().expect("id").to_owned()
}

#[test]
fn an_event_and_a_reminder_keep_share_and_trash_under_more() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "more-and-edit");
    let event = id_of(&command(
        &handle,
        "event.add",
        json!({
            "title": "Dentist",
            "starts": "2026-11-27T09:00",
            "ends": "2026-11-27T10:00",
            "timing": "floating",
        }),
        "event",
    ));
    let reminder = id_of(&command(
        &handle,
        "task.add",
        json!({ "title": "Pay the bill" }),
        "task",
    ));
    for (key, share) in [
        (format!("calendar/event/{event}"), "#menu/share"),
        (format!("reminders/task/{reminder}"), "#menu/share"),
    ] {
        let shown = open(&handle, &key, false);
        let page = text(&shown);
        assert_eq!(keys(&shown), ["key/menu", "key/edit"], "{page}");
        for row in [share, "#menu/trash"] {
            assert!(page.contains(row), "{row}:\n{page}");
        }
        for gone in ["#event/share", "#event/trash", "#menu/edit", "band"] {
            assert!(!page.contains(gone), "{gone}:\n{page}");
        }
    }
}

#[test]
fn an_editor_is_named_for_what_it_does_not_for_the_record() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "editor-titles");
    let event = id_of(&command(
        &handle,
        "event.add",
        json!({
            "title": "Lunch with Ana",
            "starts": "2026-11-27T12:00",
            "ends": "2026-11-27T13:00",
            "timing": "floating",
        }),
        "event",
    ));
    let reminder = id_of(&command(
        &handle,
        "task.add",
        json!({ "title": "Pay the bill" }),
        "task",
    ));
    for (key, title) in [
        (format!("calendar/event/{event}/edit"), "Edit event"),
        (format!("reminders/task/{reminder}/edit"), "Edit reminder"),
    ] {
        let page = text(&open(&handle, &key, false));
        assert!(
            page.contains(&format!("header title=\"{title}\"")),
            "{page}"
        );
    }
}

#[test]
fn a_transaction_sets_its_category_and_tags_on_the_page_and_keeps_tag_in_more() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "more-and-edit-txn");
    let account = id_of(&command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    ));
    let txn = id_of(&command(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-10", "amount": "5.00", "flow": "out", "title": "Coffee" }),
        "txn",
    ));
    let page = text(&open(&handle, &format!("money/txn/{txn}"), false));
    for row in [
        "#menu/share",
        "#menu/star",
        "#menu/tag",
        "#tag-field/open",
        "#menu/trash",
        "#category/set",
        "No category",
    ] {
        assert!(page.contains(row), "{row}:\n{page}");
    }
    for gone in ["#menu/category", "#menu/with"] {
        assert!(!page.contains(gone), "{gone}:\n{page}");
    }
}

#[test]
fn a_canceled_event_says_so_and_offers_nothing_that_needs_it_live() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "canceled-event");
    let event = id_of(&command(
        &handle,
        "event.add",
        json!({ "title": "Dentist", "starts": "2026-11-27T09:00", "ends": "2026-11-27T10:00", "timing": "floating", "reminders": [30] }),
        "event",
    ));
    let page = open(&handle, &format!("calendar/event/{event}"), true);
    let live = text(&page);
    for offered in ["#menu/cancel", "#menu/snooze", "#section/alerts"] {
        assert!(live.contains(offered), "{offered}: {live}");
    }
    let confirm = open(
        &handle,
        &format!("calendar/event/{event}/cancel-confirm"),
        false,
    );
    let after = tap(&handle, confirm.instance, "confirm/yes").shown;
    let after = text(after.last().expect("the page"));
    assert!(after.contains("“Dentist” canceled"), "{after}");
    assert!(after.contains("#status/undo"), "{after}");
    assert!(after.contains("Canceled · "), "{after}");
    for gone in ["#menu/cancel", "#menu/snooze", "#section/alerts"] {
        assert!(!after.contains(gone), "{gone}: {after}");
    }
}

#[test]
fn editing_one_day_hints_at_no_time_only_all_day_and_asks_before_dropping_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "one-day");
    let event = id_of(&command(
        &handle,
        "event.add",
        json!({ "title": "Standup", "starts": "2026-11-27T09:00", "ends": "2026-11-27T10:00", "timing": "floating", "rule": "FREQ=DAILY" }),
        "event",
    ));
    let form = open(
        &handle,
        &format!("calendar/event/{event}/occurrence/2026-11-28T09:00/edit"),
        true,
    );
    let timed = text(&form);
    assert!(!timed.contains("No time set"), "{timed}");
    let switched = change_flag(&handle, form.instance, "field/all_day", true).shown;
    let all_day = text(&switched[0]);
    assert!(all_day.contains("No time set"), "{all_day}");
    let asked = tap(&handle, form.instance, "form/cancel").shown;
    let question = text(&asked[0]);
    assert!(question.contains("Discard changes?"), "{question}");
}
