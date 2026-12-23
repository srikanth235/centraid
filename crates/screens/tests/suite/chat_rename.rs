use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use crate::room_support::{change_text, change_text_seq, command, first, open, phone, tap, text};

fn form_of(room: &wire::Room) -> &wire::RoomForm {
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => Some(form),
            _ => None,
        })
        .expect("a form")
}

#[test]
fn renaming_a_chat_is_a_sheet_with_one_title_field_and_save_and_cancel() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-rename");
    let saved = command(
        &handle,
        "thread.save_turn",
        json!({ "turn": { "question": { "text": "weekend plans" }, "answer": { "outcome": "answered", "text": "ok" } } }),
        "turn",
    );
    let id = saved["thread_id"].as_str().expect("the new thread's id");

    let sheet = open(&handle, &format!("chat/{id}/rename"), false);
    let room = sheet.room.as_ref().expect("room");
    assert_eq!(room.kind(), wire::RoomKind::Sheet);
    assert_eq!(room.header.as_ref().expect("header").title, "Rename chat");
    let form = form_of(room);
    assert_eq!(form.fields.len(), 1, "one title field");
    assert_eq!(form.fields[0].label, "Title");
    let Some(wire::room_form::Save::Explicit(save)) = &form.save else {
        panic!("an explicit save: {form:?}");
    };
    assert_eq!(
        (save.save_label.as_str(), save.cancel_label.as_str()),
        ("Save", "Cancel")
    );
    assert!(!save.cancel_selector_id.is_empty());
    assert!(!save.save_enabled, "Save is off until the title changes");

    let changed = first(change_text(
        &handle,
        sheet.instance,
        &form.fields[0].selector_id,
        "Trip to Lisbon",
    ));
    let Some(wire::room_form::Save::Explicit(changed_save)) =
        &form_of(changed.room.as_ref().expect("room")).save
    else {
        panic!("an explicit save");
    };
    assert!(changed_save.save_enabled, "a changed title turns Save on");
    let blank = first(change_text_seq(
        &handle,
        sheet.instance,
        &form.fields[0].selector_id,
        2,
        "   ",
    ));
    let Some(wire::room_form::Save::Explicit(blank)) =
        &form_of(blank.room.as_ref().expect("room")).save
    else {
        panic!("an explicit save");
    };
    assert!(!blank.save_enabled, "only spaces are no title");
    let long = first(change_text_seq(
        &handle,
        sheet.instance,
        &form.fields[0].selector_id,
        3,
        &"a".repeat(61),
    ));
    assert!(
        text(&long).contains("60 letters"),
        "the limit is said: {}",
        text(&long)
    );
    change_text_seq(
        &handle,
        sheet.instance,
        &form.fields[0].selector_id,
        4,
        "Trip to Lisbon",
    );
    let closed = first(tap(&handle, sheet.instance, &save.save_selector_id));
    assert!(
        text(&closed).contains("Trip to Lisbon"),
        "Save renames and shows the chat again: {}",
        text(&closed)
    );
}
