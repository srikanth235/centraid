use serde_json::json;

use super::promise_support::{command, last, phone, rendered, send, stage_bytes, tap};
use super::room_support::{open, passed, unlock_wall};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn every_app_trash_says_how_long_it_keeps_things() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-pages");
    let apps = [
        "calendar",
        "docs",
        "health",
        "locker",
        "money",
        "notes",
        "people",
        "photos",
        "reminders",
    ];
    let wall = open(&handle, "locker", true);
    unlock_wall(&handle, &wall, passed());
    for app in apps {
        let page = rendered(&open(&handle, &format!("{app}/trash"), false));
        assert!(page.contains("Trash is empty"), "{app}: {page}");
        assert!(!page.contains("Kept for 30 days"), "{app}: {page}");
    }

    let account = command(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "account",
    )["id"]
        .clone();
    let staged = stage_bytes(&handle, "image/png", TINY_PNG);
    let seeds = [
        (
            "calendar",
            "event.propose",
            json!({ "title": "Lunch", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
        ),
        ("docs", "document.create_text", json!({ "title": "Lease" })),
        (
            "health",
            "reading.add",
            json!({ "metric": "weight_kg", "at": "2026-11-26T08:00:00.000Z", "value": 61.0 }),
        ),
        (
            "locker",
            "locker.add_item",
            json!({ "item_id": "018f0000-0000-7000-8000-000000000001", "title": "Router", "type": "login" }),
        ),
        (
            "money",
            "txn.add",
            json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -1250, "title": "Espresso" }),
        ),
        (
            "notes",
            "note.create",
            json!({ "title": "Packing", "body": "Boots" }),
        ),
        ("people", "person.add", json!({ "title": "Priya Nair" })),
        (
            "photos",
            "photo.add",
            json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png" }),
        ),
        (
            "reminders",
            "task.add",
            json!({ "title": "Renew passport" }),
        ),
    ];
    for (app, name, input) in seeds {
        let made = command(&handle, name, input, app);
        let id = made["id"]
            .as_str()
            .or_else(|| made["created_ids"][0].as_str());
        let id = id.or_else(|| made["ids"][0].as_str());
        let id = id.unwrap_or_else(|| panic!("{app}: {made}")).to_owned();
        command(
            &handle,
            "entity.trash",
            json!({ "ids": [id] }),
            &format!("trash-{app}"),
        );
        let page = rendered(&open(&handle, &format!("{app}/trash"), false));
        assert!(!page.contains("Trash is empty"), "{app}: {page}");
        assert!(page.contains("Kept for 30 days"), "{app}: {page}");
        assert!(!page.contains("Untitled"), "{app}: {page}");
    }
    let health = rendered(&open(&handle, "health/trash", false));
    assert!(health.contains("Weight · 61.0 kg"), "{health}");
    let pressure = command(
        &handle,
        "reading.add",
        json!({ "metric": "blood_pressure", "at": "2026-11-26T09:00:00.000Z", "value": 121.0, "value2": 79.0 }),
        "pressure",
    )["id"]
        .clone();
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [pressure] }),
        "trash-pressure",
    );
    let health = rendered(&open(&handle, "health/trash", false));
    assert!(health.contains("Blood pressure · 121/79 mmHg"), "{health}");
    for glyph in ["Scale", "Gauge"] {
        assert!(health.contains(glyph), "{glyph}: {health}");
    }

    let unnamed = command(
        &handle,
        "txn.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount_minor": -1 }),
        "unnamed",
    )["id"]
        .clone();
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [unnamed] }),
        "trash-unnamed",
    );
    let money = rendered(&open(&handle, "money/trash", false));
    assert!(money.contains("Transaction"), "{money}");
}

fn header_of(shown: &centraid_api_proto::core_v1::RoomShown) -> String {
    shown.room.as_ref().expect("a room").key.clone()
}

#[test]
fn trashing_from_a_sheet_or_a_page_closes_it_and_offers_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-closes");
    let id_of = |name: &str, input| {
        command(&handle, name, input, name)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let calendar = id_of(
        "container.create",
        json!({ "kind": "calendar", "title": "Work" }),
    );
    let list = id_of(
        "container.create",
        json!({ "kind": "task_list", "title": "Chores" }),
    );
    let folder = id_of(
        "container.create",
        json!({ "kind": "folder", "title": "Papers" }),
    );
    for (under, page, confirm, yes) in [
        (
            "calendar",
            format!("calendar/calendar/{calendar}/edit"),
            format!("calendar/calendar/{calendar}/trash-confirm"),
            "confirm/yes",
        ),
        (
            "reminders",
            format!("reminders/list/{list}"),
            format!("reminders/list/{list}/trash-confirm"),
            "confirm/yes",
        ),
        (
            "docs",
            format!("docs/folder/{folder}"),
            format!("docs/folder/{folder}/trash-confirm"),
            "confirm/yes",
        ),
    ] {
        open(&handle, under, true);
        open(&handle, &page, false);
        let sheet = open(&handle, &confirm, false);
        let after = last(send(&handle, &sheet, tap(yes)));
        assert_eq!(header_of(&after), under, "{confirm}");
        let drawn = rendered(&after);
        assert!(drawn.contains("moved to trash"), "{drawn}");
        assert!(drawn.contains("#status/undo"), "{drawn}");
    }
}

#[test]
fn the_founding_calendar_is_never_offered_to_the_trash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "founding-calendar");
    let pages = [
        "calendar/calendars",
        "calendar/calendar/calendar:default/edit",
    ];
    for page in pages {
        let drawn = rendered(&open(&handle, page, false));
        assert!(drawn.contains("Calendar"), "{drawn}");
        assert!(!drawn.contains("Move to trash"), "{page}: {drawn}");
    }
}

#[test]
fn a_trash_confirm_says_it_cannot_be_undone_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "confirm-once");
    let made = command(&handle, "task.add", json!({ "title": "Old" }), "old");
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [made["id"]] }),
        "go",
    );
    let event = command(
        &handle,
        "event.propose",
        json!({ "title": "Old", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
        "event",
    );
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [event["id"]] }),
        "off",
    );
    for app in ["calendar", "reminders"] {
        let trash = open(&handle, &format!("{app}/trash"), true);
        let empty = rendered(&last(send(&handle, &trash, tap("trash/empty"))));
        assert_eq!(empty.matches("cannot be undone").count(), 1, "{empty}");
    }
}
