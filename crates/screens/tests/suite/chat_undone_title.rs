use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use crate::room_support::{command, open, phone};

fn last_card(room: &wire::Room) -> wire::RoomChatChange {
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::ChatThread(thread)) => {
                thread.messages.last().and_then(|m| m.change.clone())
            }
            _ => None,
        })
        .expect("a change card")
}

#[test]
fn an_undone_row_keeps_its_title_even_though_the_undo_trashed_the_item() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-undone-title");
    let task = command(&handle, "task.add", json!({"title": "Call Ana"}), "task");
    let saved = command(
        &handle,
        "thread.save_turn",
        json!({"turn":{"question":{"text":"Remind me to call Ana"},"answer":{"outcome":"proposed","text":"Add it?"}}}),
        "turn",
    );
    let id = saved["thread_id"].as_str().expect("thread id");
    command(
        &handle,
        "thread.settle_proposal",
        json!({"thread_id": id, "outcome": "applied", "text": "Done.", "steps": [
            {"verb": "add", "entity_id": task["id"]}]}),
        "settle",
    );
    command(
        &handle,
        "thread.settle_proposal",
        json!({"thread_id": id, "outcome": "applied", "undone": [0]}),
        "undone",
    );
    command(&handle, "entity.trash", json!({"id": task["id"]}), "trash");

    let card = last_card(
        open(&handle, &format!("chat/{id}"), true)
            .room
            .as_ref()
            .unwrap(),
    );
    assert_eq!(card.steps[0].receipt, "Undone");
    assert_eq!(card.steps[0].title, "Call Ana");
}
