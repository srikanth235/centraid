use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use crate::promise_support::{command, last, phone, rendered, send, tap, text_change};
use crate::room_support::open;

fn chat(handle: &centraid_core::Handle, question: &str) -> String {
    command(
        handle,
        "thread.save_turn",
        json!({"turn":{"question":{"text":question},"answer":{"text":"ok","outcome":"answered"}}}),
        question,
    )["thread_id"]
        .as_str()
        .expect("a thread")
        .to_owned()
}

fn trash_row(shown: &wire::RoomShown) -> Vec<wire::RoomTrashRow> {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("a room").state else {
        panic!("not ready");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Trash(trash)) => Some(trash.rows.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn trash_entry(shown: &wire::RoomShown) -> wire::RoomRow {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("a room").state else {
        panic!("not ready");
    };
    ready
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) => Some(&section.blocks),
            _ => None,
        })
        .flatten()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Row(row)) if row.title == "Trash" => {
                assert!(row.chevron);
                Some((**row).clone())
            }
            _ => None,
        })
        .expect("a Trash row")
}

#[test]
fn chat_settings_leads_to_a_trash_that_restores_and_deletes_only_chats() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-trash");
    let first = chat(&handle, "passport expiry");
    let second = chat(&handle, "grocery spending");
    let kept = chat(&handle, "gift ideas");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Packing", "body": "Boots" }),
        "note",
    )["id"]
        .clone();
    assert_eq!(
        trash_entry(&open(&handle, "chat/settings", true)).trailing,
        ""
    );

    command(
        &handle,
        "entity.trash",
        json!({ "ids": [first, second, note] }),
        "go",
    );
    assert_eq!(
        trash_entry(&open(&handle, "chat/settings", true)).trailing,
        "2"
    );

    for gone in ["chat/threads", "chat"] {
        let page = rendered(&open(&handle, gone, true));
        assert!(!page.contains("passport expiry"), "{gone}: {page}");
    }
    let drawer = open(&handle, "chat/threads", true);
    let field = drawer.room.as_ref().expect("room").search.as_ref();
    let field = field.expect("a search").selector_id.clone();
    let found = send(&handle, &drawer, text_change(&field, 1, "passport"));
    assert!(
        !rendered(&last(found)).contains("passport expiry"),
        "a trashed chat is not searched up"
    );

    let settings = open(&handle, "chat/settings", true);
    let entry = trash_entry(&settings).selector_id;
    let page = last(send(&handle, &settings, tap(&entry)));
    assert_eq!(page.room.as_ref().expect("room").key, "chat/trash");
    let drawn = rendered(&page);
    for words in [
        "passport expiry",
        "grocery spending",
        "Erases ",
        "Kept for 30 days",
        "Empty trash",
    ] {
        assert!(drawn.contains(words), "{words}: {drawn}");
    }
    assert!(!drawn.contains("Packing"), "{drawn}");
    let rows = trash_row(&page);
    assert_eq!(rows.len(), 2);
    let row_of = |title: &str| {
        rows.iter()
            .find(|row| row.title == title)
            .expect("its row")
            .clone()
    };

    let restored = last(send(
        &handle,
        &page,
        tap(&row_of("passport expiry").restore_selector_id),
    ));
    let drawn = rendered(&restored);
    assert!(drawn.contains("#status/undo"), "{drawn}");
    assert!(rendered(&open(&handle, "chat/threads", true)).contains("passport expiry"));

    let page = open(&handle, "chat/trash", true);
    let sheet = last(send(
        &handle,
        &page,
        tap(&trash_row(&page)[0].purge_selector_id),
    ));
    assert!(rendered(&sheet).contains("Delete this chat forever?"));
    let after = last(send(&handle, &sheet, tap("confirm/yes")));
    assert!(trash_row(&after).is_empty());

    command(&handle, "entity.trash", json!({ "ids": [kept] }), "again");
    let page = open(&handle, "chat/trash", true);
    let sheet = last(send(&handle, &page, tap("trash/empty")));
    let after = last(send(&handle, &sheet, tap("confirm/yes")));
    assert!(rendered(&after).contains("Trash is empty"));
    assert!(rendered(&open(&handle, "notes/trash", true)).contains("Packing"));
}
