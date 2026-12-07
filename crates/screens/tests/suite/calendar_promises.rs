//! What Calendar owes a member who edits or cancels: a stale save is refused and keeps the typed
//! words, cancelling asks first and writes nothing until confirmed, a cancelled event or series
//! comes back with one Undo, and the series confirm says it is the entire series.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::{calendar as calendar_reads, entity as entity_reads};
use centraid_domain::read::Args;
use centraid_screens::room::snapshot;
use serde_json::json;

use super::promise_support::{call, command, last, phone, read, send, tap, text_change};

fn open_in_utc(handle: &Handle, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "calendar".to_owned(),
            root: false,
            time_zone: "Etc/UTC".to_owned(),
            ..Default::default()
        }),
    )
    .shown
    .remove(0)
}

fn event(handle: &Handle, id: &str) -> calendar_reads::EventDetail {
    read(handle, &calendar_reads::BY_ID, &Args::new().text("id", id)).remove(0)
}

fn revision(handle: &Handle, id: &str) -> i64 {
    read(
        handle,
        &entity_reads::REVISION_HEAD,
        &Args::new().text("id", id),
    )
    .first()
    .expect("a revision head")
    .seq
}

fn title_field(shown: &wire::RoomShown) -> String {
    let Some(wire::room::State::Ready(ready)) =
        shown.room.as_ref().and_then(|room| room.state.as_ref())
    else {
        panic!("a ready form");
    };
    ready
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Form(form)) => Some(&form.fields),
            _ => None,
        })
        .flatten()
        .find(|field| field.selector_id == "field/title")
        .and_then(|field| match field.input.as_ref() {
            Some(wire::room_field::Input::Text(text)) => Some(text.value.clone()),
            _ => None,
        })
        .expect("the title field")
}

fn undo_of(shown: &wire::RoomShown) -> String {
    let status = shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("a status line");
    assert_eq!(status.action_label, "Undo");
    status.action_selector_id.clone()
}

#[test]
fn a_concurrent_edit_refuses_the_stale_save_and_keeps_the_typed_title() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-promises");
    let id = "01900000-0000-7000-8000-000000000433";
    command(
        &handle,
        "event.propose",
        json!({
            "id": id, "title": "Original title", "starts": "2026-06-01T07:00:00.000Z",
            "ends": "2026-06-01T07:30:00.000Z", "timing": "zoned", "zone": "Europe/Paris"
        }),
        "seed-event",
    );
    let editor = open_in_utc(&handle, &format!("calendar/event/{id}/edit"));
    send(
        &handle,
        &editor,
        text_change("field/title", 1, "Local draft"),
    );
    command(
        &handle,
        "event.edit",
        json!({ "id": id, "title": "Concurrent title", "expected_rev": revision(&handle, id) }),
        "concurrent-edit",
    );

    let refused = last(send(&handle, &editor, tap("form/save")));
    let status = refused
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("the refusal is visible");
    assert!(status.refused, "{}", status.sentence);
    assert_eq!(title_field(&refused), "Local draft");
    assert_eq!(event(&handle, id).title, "Concurrent title");
}

#[test]
fn cancelling_a_one_off_event_asks_first_writes_nothing_until_yes_and_undoes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-promises");
    let id = "01900000-0000-7000-8000-000000000460";
    command(
        &handle,
        "event.propose",
        json!({
            "id": id, "title": "Planning check-in", "starts": "2026-06-18T09:00",
            "ends": "2026-06-18T09:30", "timing": "floating"
        }),
        "seed-cancel-one-off",
    );
    let before = revision(&handle, id);

    let detail = open_in_utc(&handle, &format!("calendar/event/{id}"));
    let review = last(send(&handle, &detail, tap("menu/cancel")));
    let room = review.room.as_ref().expect("the confirmation");
    assert_eq!(room.key, format!("calendar/event/{id}/cancel-confirm"));
    let text = snapshot::render(room);
    for words in ["Cancel event?", "Planning check-in", "Keep event"] {
        assert!(text.contains(words), "{words}: {text}");
    }
    assert_ne!(
        event(&handle, id).status,
        "cancelled",
        "opening the review cancels nothing"
    );
    assert_eq!(
        revision(&handle, id),
        before,
        "opening the review writes nothing"
    );

    let dismissed = last(send(&handle, &review, tap("confirm/no")));
    assert_eq!(
        dismissed.room.as_ref().map(|room| room.key.clone()),
        Some(format!("calendar/event/{id}"))
    );
    assert_ne!(event(&handle, id).status, "cancelled");
    assert_eq!(
        revision(&handle, id),
        before,
        "dismissing the review writes nothing"
    );

    let review = last(send(&handle, &dismissed, tap("menu/cancel")));
    let confirmed = last(send(&handle, &review, tap("confirm/yes")));
    assert_eq!(event(&handle, id).status, "cancelled");
    let restored = last(send(&handle, &confirmed, tap(&undo_of(&confirmed))));
    assert_ne!(event(&handle, id).status, "cancelled");
    assert_eq!(
        restored.room.as_ref().map(|room| room.key.clone()),
        Some(format!("calendar/event/{id}"))
    );
}

#[test]
fn cancelling_a_series_names_the_entire_series_and_undoes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-promises");
    let id = "01900000-0000-7000-8000-000000000461";
    command(
        &handle,
        "event.propose",
        json!({
            "id": id, "title": "Weekly planning", "starts": "2026-06-01T09:00",
            "ends": "2026-06-01T09:30", "timing": "floating", "rule": "FREQ=WEEKLY"
        }),
        "seed-cancel-recurring",
    );
    let detail = open_in_utc(&handle, &format!("calendar/event/{id}"));
    assert!(snapshot::render(detail.room.as_ref().expect("the series")).contains("Cancel series"));
    let review = last(send(&handle, &detail, tap("menu/cancel")));
    let text = snapshot::render(review.room.as_ref().expect("the confirmation"));
    for words in [
        "Weekly planning",
        "entire",
        "series",
        "Cancel series",
        "Keep event",
    ] {
        assert!(text.contains(words), "{words}: {text}");
    }
    assert_ne!(
        event(&handle, id).status,
        "cancelled",
        "opening the review changes nothing"
    );

    let confirmed = last(send(&handle, &review, tap("confirm/yes")));
    assert_eq!(event(&handle, id).status, "cancelled");
    send(&handle, &confirmed, tap(&undo_of(&confirmed)));
    assert_ne!(
        event(&handle, id).status,
        "cancelled",
        "Undo restores the series"
    );
}
