//! Back always leaves a page. A page opened with nothing beneath it (from a link) goes to its app's
//! first page, and a photo deleted from a viewer that stood alone closes to the Photos page with the Undo line.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::promise_support::{command, last, open, phone, push, rendered, send, stage_bytes, tap};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn left(shown: &wire::RoomShown) -> String {
    shown.room.as_ref().expect("a room").key.clone()
}

#[test]
fn back_from_a_reminder_opened_alone_leaves_for_reminders() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "back-alone-reminder");
    let task = command(&handle, "task.add", json!({ "title": "Pay rent" }), "pay")["id"]
        .as_str()
        .expect("a task")
        .to_owned();
    let page = open(&handle, &format!("reminders/task/{task}"));
    assert_eq!(left(&page), format!("reminders/task/{task}"));
    let back = last(send(&handle, &page, tap("back")));
    assert_eq!(left(&back), "reminders");
}

#[test]
fn back_from_an_event_opened_alone_leaves_for_calendar() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "back-alone-event");
    let event = command(
        &handle,
        "event.propose",
        json!({
            "title": "Design review",
            "starts": "2026-11-26T10:00",
            "ends": "2026-11-26T11:00",
            "timing": "floating"
        }),
        "review",
    )["id"]
        .as_str()
        .expect("an event")
        .to_owned();
    let page = open(&handle, &format!("calendar/event/{event}"));
    let back = last(send(&handle, &page, tap("back")));
    assert_eq!(left(&back), "calendar");
}

#[test]
fn a_photo_deleted_from_a_viewer_that_stood_alone_closes_to_photos_with_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "back-alone-photo");
    let staged = stage_bytes(&handle, "image/png", TINY_PNG);
    let photo = command(
        &handle,
        "photo.add",
        json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png" }),
        "lone",
    )["id"]
        .as_str()
        .expect("a photo")
        .to_owned();
    let viewer = open(&handle, &format!("photos/photo/{photo}"));
    let closed = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    assert_eq!(left(&closed), "photos");
    let text = rendered(&closed);
    assert!(text.contains("Undo"), "{text}");
}

#[test]
fn back_is_named_for_the_page_it_returns_to() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "back-named");
    let task = command(&handle, "task.add", json!({ "title": "Pay rent" }), "pay")["id"]
        .as_str()
        .expect("a task")
        .to_owned();
    let home = open(&handle, "calendar");
    let title = home
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("a header")
        .title
        .clone();
    let page = push(&handle, &format!("reminders/task/{task}"));
    let back = page
        .room
        .and_then(|room| room.header)
        .and_then(|header| header.back)
        .expect("a back key");
    assert_eq!(back.label, title);
    assert_ne!(back.label, "Reminders");
}

#[test]
fn back_over_welcome_names_centraid() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "back-welcome");
    let welcome = open(&handle, "home");
    assert_eq!(left(&welcome), "welcome");
    let page = push(&handle, "notes/trash");
    let back = page
        .room
        .and_then(|room| room.header)
        .and_then(|header| header.back)
        .expect("a back key");
    assert_eq!(back.label, "Centraid");
}
