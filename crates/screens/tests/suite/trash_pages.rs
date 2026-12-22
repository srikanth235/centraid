use serde_json::json;

use super::promise_support::{command, phone, rendered, stage_bytes};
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
    }
}
