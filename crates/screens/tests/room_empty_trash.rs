use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::shell;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const SENTINEL_NOTE: &str = "01900000-0000-7000-8000-000000000701";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("screen-empty-trash")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("the vault is found");
    handle.attach_rooms(Arc::new(centraid_screens::room::RoomRuntime::new(
        shell::registry(),
    )));
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("the room call succeeds");
    match answer.kind {
        Some(wire::response::Kind::Room(response)) => response,
        other => panic!("expected a room response, got {other:?}"),
    }
}

fn open(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("the screen is shown")
}

fn empty(handle: &Handle, root_key: &str, key: &str) {
    let _root = open(handle, root_key, true);
    let shown = open(handle, key, false);
    assert_eq!(shown.room.as_ref().map(|room| room.key.as_str()), Some(key));
    let response = room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: "confirm/yes".to_owned(),
                })),
            }),
        }),
    );
    let Some(result) = response.shown.last().and_then(|shown| shown.room.clone()) else {
        panic!("{key} did not return a post-action room: {response:?}");
    };
    assert_eq!(
        result.key, root_key,
        "the confirmation action should pop back"
    );
    if let Some(status) = &result.status_line {
        assert!(
            !status.refused,
            "{key} refused its registered trash scope: {status:?}"
        );
    }
}

fn command(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle
        .command(name, &input, key)
        .expect("vault command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

#[test]
fn app_empty_trash_routes_use_valid_scopes_and_keep_foreign_trash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    command(
        &handle,
        "note.create",
        json!({"id": SENTINEL_NOTE, "title": "Foreign trash sentinel", "body": "Keep me"}),
        "seed-foreign-trash-sentinel",
    );
    command(
        &handle,
        "entity.trash",
        json!({"ids": [SENTINEL_NOTE]}),
        "trash-foreign-sentinel",
    );

    // Every room invokes the actual registered command through its confirmation handler.
    // Keep the note sentinel until the Notes scope, so each other app is checked not to purge it.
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

    // The Notes route intentionally includes note/notebook/list in one atomic command.
    command(
        &handle,
        "entity.trash",
        json!({"ids": [SENTINEL_NOTE]}),
        "retrash-foreign-sentinel-for-notes-scope",
    );
    empty(&handle, "notes", "notes/trash/empty");
    assert_eq!(
        handle
            .command(
                "entity.restore",
                &json!({"ids": [SENTINEL_NOTE]}),
                "sentinel-gone"
            )
            .unwrap()
            .status,
        centraid_vault::CommandStatus::Failed,
        "the Notes app's own multi-kind empty-trash route purges the note"
    );
}

fn trash_block(room: &wire::Room) -> wire::RoomTrash {
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("the trash is ready: {:?}", room.state);
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Trash(trash)) => Some(trash.clone()),
            _ => None,
        })
        .expect("the trash block is drawn")
}

#[test]
fn a_trash_row_draws_its_apps_tile_and_the_count_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    command(
        &handle,
        "note.create",
        json!({"id": SENTINEL_NOTE, "title": "Plant care", "body": "Water on Sundays"}),
        "seed-trash-tile",
    );
    command(
        &handle,
        "entity.trash",
        json!({"ids": [SENTINEL_NOTE]}),
        "trash-trash-tile",
    );
    let _root = open(&handle, "notes", true);
    let shown = open(&handle, "notes/trash", false);
    let room = shown.room.expect("the trash room");
    let trash = trash_block(&room);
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

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> Vec<wire::RoomShown> {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
    .shown
}

#[test]
fn a_swiped_away_confirm_closes_in_the_core_and_the_page_under_it_still_goes_back() {
    let dir = tempfile::tempdir().expect("temporary vault dir");
    let handle = phone(dir.path());
    let root = open(&handle, "notes", true);
    let trash = open(&handle, "notes/trash", false);
    let confirm = open(&handle, "notes/trash/empty", false);
    assert!(
        confirm.room.as_ref().is_some_and(|room| room
            .header
            .as_ref()
            .is_none_or(|header| header.back.is_none())),
        "the confirm has no back key of its own"
    );

    let after = send(
        &handle,
        confirm.instance,
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    );
    let under = after.last().expect("the page under the confirm");
    assert_eq!(under.instance, trash.instance);

    let back = trash
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("the trash page's back key")
        .selector_id
        .clone();
    let after = send(
        &handle,
        trash.instance,
        wire::room_event::Kind::Tap(wire::RoomTap { selector_id: back }),
    );
    assert_eq!(
        after.last().map(|shown| shown.instance),
        Some(root.instance)
    );
}
