use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::room_support::{command, open, phone, text};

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
        "event.propose",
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
        "event.propose",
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
fn a_transaction_sets_its_category_on_the_page_and_tags_from_more() {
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
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-10", "amount_minor": -500, "title": "Coffee" }),
        "txn",
    ));
    let page = text(&open(&handle, &format!("money/txn/{txn}"), false));
    for row in [
        "#menu/share",
        "#menu/star",
        "#menu/tag",
        "#menu/trash",
        "#category/set",
        "None",
    ] {
        assert!(page.contains(row), "{row}:\n{page}");
    }
    for gone in ["#menu/category", "#menu/with"] {
        assert!(!page.contains(gone), "{gone}:\n{page}");
    }
}
