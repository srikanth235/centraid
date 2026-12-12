//! `ChatsError`: a change to a chat that the vault will not take says so on the status line and
//! leaves the page where it was. The two ways a real phone reaches it are a rename saved with no
//! title and a delete-all confirmed after the chats it names were already deleted.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use crate::room_support::{change_text, command, first, open, phone, status_of, tap};

const REFUSED: &str = "That change wasn't saved.";

fn save_selector(room: &wire::Room) -> (String, String) {
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    let form = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => Some(form),
            _ => None,
        })
        .expect("a form");
    let Some(wire::room_form::Save::Explicit(save)) = &form.save else {
        panic!("an explicit save: {form:?}");
    };
    (
        form.fields[0].selector_id.clone(),
        save.save_selector_id.clone(),
    )
}

fn saved_chat(handle: &centraid_core::Handle, key: &str) -> String {
    let saved = command(
        handle,
        "thread.save_turn",
        json!({ "turn": { "question": { "text": "weekend plans" }, "answer": { "outcome": "answered", "text": "ok" } } }),
        key,
    );
    saved["thread_id"]
        .as_str()
        .expect("the new chat's id")
        .to_owned()
}

#[test]
fn a_rename_saved_with_no_title_is_refused_on_the_status_line_and_the_sheet_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chats-error-rename");
    let id = saved_chat(&handle, "turn");

    let sheet = open(&handle, &format!("chat/{id}/rename"), false);
    let (title, save) = save_selector(sheet.room.as_ref().expect("room"));
    change_text(&handle, sheet.instance, &title, "   ");
    let refused = first(tap(&handle, sheet.instance, &save));
    let line = status_of(&refused).expect("the refusal is said");
    assert_eq!(line.sentence, REFUSED);
    assert!(line.refused);
    assert_eq!(
        refused.room.as_ref().expect("room").kind(),
        wire::RoomKind::Sheet,
        "nothing was saved, so the sheet stays"
    );
}

#[test]
fn deleting_all_chats_that_are_already_gone_is_refused_and_the_list_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chats-error-delete");
    let id = saved_chat(&handle, "turn");

    let sheet = open(&handle, "chat/threads/delete-all", false);
    command(&handle, "entity.trash", json!({ "ids": [id] }), "trash");
    let confirm = confirm_selector(sheet.room.as_ref().expect("room"));
    let after = first(tap(&handle, sheet.instance, &confirm));
    let line = status_of(&after).expect("the refusal is said");
    assert!(line.refused, "{line:?}");
    assert!(!line.sentence.is_empty());
}

fn confirm_selector(room: &wire::Room) -> String {
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Confirm(confirm)) => {
                Some(confirm.confirm_selector_id.clone())
            }
            _ => None,
        })
        .expect("a confirm")
}

#[test]
fn delete_all_chats_offers_undo_for_only_the_last_group() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "delete-many");
    let archived = saved_chat(&handle, "archived");
    let detail = open(&handle, &format!("chat/{archived}"), true);
    tap(&handle, detail.instance, "menu/archive");
    for i in 0..centraid_domain::action::MAX_TARGETS {
        saved_chat(&handle, &format!("chat-{i}"));
    }
    let list = open(&handle, "chat/threads", true);
    let sheet = open(&handle, "chat/threads/delete-all", false);
    let prompt = crate::room_support::text(&sheet);
    assert!(prompt.contains("including archived") || prompt.contains("includes archived"));
    assert!(prompt.contains("only the last group"));
    let confirm = confirm_selector(sheet.room.as_ref().unwrap());
    let after = first(tap(&handle, sheet.instance, &confirm));
    let line = status_of(&after).expect("the last group can be undone");
    assert!(line.sentence.contains("only the last group"));
    assert!(!line.action_selector_id.is_empty());
    let remaining = handle.with_vault(|v| Ok(v.chat_threads(1)?)).unwrap();
    assert!(remaining.is_empty());
    first(tap(&handle, list.instance, &line.action_selector_id));
    let restored = handle.with_vault(|v| Ok(v.chat_threads(2)?)).unwrap();
    assert_eq!(restored.len(), 1);
}
