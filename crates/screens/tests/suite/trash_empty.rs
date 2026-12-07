//! Emptying the trash: every app's route purges only its own scope, the Notes route purges its
//! three kinds at once, a trash row draws its app's tile, and a swiped-away confirm closes in the
//! Core while the page under it still goes back.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::promise_support::{command, open, phone, push, send, tap};

const SENTINEL_NOTE: &str = "01900000-0000-7000-8000-000000000701";

fn empty(handle: &Handle, root_key: &str, key: &str) {
    open(handle, root_key);
    let shown = push(handle, key);
    assert_eq!(shown.room.as_ref().map(|room| room.key.as_str()), Some(key));
    let response = send(handle, &shown, tap("confirm/yes"));
    let Some(result) = response.shown.last().and_then(|shown| shown.room.clone()) else {
        panic!("{key} did not return a post-action room: {response:?}");
    };
    assert_eq!(result.key, root_key, "the confirmation pops back");
    if let Some(status) = &result.status_line {
        assert!(
            !status.refused,
            "{key} refused its registered trash scope: {status:?}"
        );
    }
}

fn trash_sentinel(handle: &Handle, key: &str) {
    command(handle, "entity.trash", json!({"ids": [SENTINEL_NOTE]}), key);
}

#[test]
fn each_apps_empty_trash_route_is_valid_and_keeps_the_other_apps_trash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "empty-trash");
    command(
        &handle,
        "note.create",
        json!({"id": SENTINEL_NOTE, "title": "Foreign trash sentinel", "body": "Keep me"}),
        "seed-foreign-trash-sentinel",
    );
    trash_sentinel(&handle, "trash-foreign-sentinel");

    for (root, key) in [
        ("calendar", "calendar/trash/empty"),
        ("money", "money/trash/empty"),
        ("reminders", "reminders/trash/empty"),
        ("health", "health/trash/empty"),
        ("docs", "docs/trash/empty"),
        ("people", "people/trash/empty"),
        ("photos", "photos/trash/empty"),
    ] {
        empty(&handle, root, key);
    }

    command(
        &handle,
        "entity.restore",
        json!({"ids": [SENTINEL_NOTE]}),
        "restore-foreign-trash-sentinel",
    );

    trash_sentinel(&handle, "retrash-foreign-sentinel-for-notes-scope");
    empty(&handle, "notes", "notes/trash/empty");
    assert_eq!(
        handle
            .command(
                "entity.restore",
                &json!({"ids": [SENTINEL_NOTE]}),
                "sentinel-gone"
            )
            .expect("the command answers")
            .status,
        centraid_vault::CommandStatus::Failed,
        "the Notes route purges the note"
    );
}

#[test]
fn a_trash_row_draws_its_apps_tile_and_the_count_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-tile");
    command(
        &handle,
        "note.create",
        json!({"id": SENTINEL_NOTE, "title": "Plant care", "body": "Water on Sundays"}),
        "seed-trash-tile",
    );
    trash_sentinel(&handle, "trash-trash-tile");
    open(&handle, "notes");
    let room = push(&handle, "notes/trash").room.expect("the trash room");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("the trash is ready: {:?}", room.state);
    };
    let trash = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Trash(trash)) => Some(trash.clone()),
            _ => None,
        })
        .expect("the trash block is drawn");
    assert_eq!(trash.heading, "Trash · 1");
    assert!(
        trash.retention.is_empty(),
        "the board draws no retention line"
    );
    let row = trash.rows.first().expect("one trashed note");
    assert_eq!(row.title, "Plant care");
    match row.mark.as_ref().and_then(|mark| mark.kind.as_ref()) {
        Some(wire::room_mark::Kind::Glyph(glyph)) => {
            assert_eq!(glyph.icon, "FileText");
            assert_eq!(glyph.hue_key, "notes");
        }
        other => panic!("the row draws the app's tile, got {other:?}"),
    }
    assert!(!row.restore_selector_id.is_empty());
    assert!(!row.purge_selector_id.is_empty());
}

#[test]
fn a_swiped_away_confirm_closes_in_the_core_and_the_page_under_it_still_goes_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "trash-dismiss");
    let root = open(&handle, "notes");
    let trash = push(&handle, "notes/trash");
    let confirm = push(&handle, "notes/trash/empty");
    assert!(
        confirm.room.as_ref().is_some_and(|room| room
            .header
            .as_ref()
            .is_none_or(|header| header.back.is_none())),
        "the confirm has no back key of its own"
    );

    let after = send(
        &handle,
        &confirm,
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    );
    assert_eq!(
        after.shown.last().expect("the page under").instance,
        trash.instance
    );

    let back = trash
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("the trash page's back key")
        .selector_id
        .clone();
    let after = send(&handle, &trash, tap(&back));
    assert_eq!(
        after.shown.last().map(|shown| shown.instance),
        Some(root.instance)
    );
}
