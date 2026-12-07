//! Selecting photos: a bulk star's Undo takes back only the star it added, a no-op bulk star
//! offers no false Undo and leaves the earlier real one eligible, and the purge question names
//! what is being deleted.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::photos as photo_reads;
use centraid_domain::read::Args;
use centraid_screens::room::snapshot;
use serde_json::json;

use super::promise_support::{command, last, open, phone_without_bytes, read, send, tap};

const PHOTO_A: &str = "01900000-0000-7000-8000-000000009101";
const PHOTO_B: &str = "01900000-0000-7000-8000-000000009102";
const BLOB_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BLOB_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn world(dir: &std::path::Path) -> Handle {
    let handle = phone_without_bytes(dir, "room-photo-selection");
    for (id, blob, title, key) in [
        (PHOTO_A, BLOB_A, "Morning", "photo-a"),
        (PHOTO_B, BLOB_B, "Evening", "photo-b"),
    ] {
        command(
            &handle,
            "photo.add",
            json!({
                "id": id, "title": title, "blob": blob, "size": 1024,
                "media_type": "image/jpeg", "form": "photo"
            }),
            key,
        );
    }
    command(
        &handle,
        "flag.set",
        json!({ "id": PHOTO_A, "flag": "starred" }),
        "pre-star-a",
    );
    handle
}

fn starred(handle: &Handle, id: &str) -> bool {
    read(handle, &photo_reads::BY_ID, &Args::new().text("id", id))
        .remove(0)
        .starred
}

fn select(handle: &Handle, ids: &[&str]) -> wire::RoomShown {
    let library = open(handle, "photos");
    let mut shown = last(send(handle, &library, tap("header/select")));
    assert!(
        shown
            .room
            .as_ref()
            .and_then(|room| room.selection.as_ref())
            .is_some_and(|selection| selection.on),
        "the grid enters Select mode"
    );
    for id in ids {
        shown = last(send(handle, &shown, tap(&format!("tile/{id}"))));
    }
    shown
}

fn action_label(shown: &wire::RoomShown) -> Option<&str> {
    shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .map(|line| line.action_label.as_str())
}

#[test]
fn a_bulk_star_undo_removes_only_the_star_it_added() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let selected = select(&handle, &[PHOTO_A, PHOTO_B]);
    assert_eq!(
        selected
            .room
            .as_ref()
            .and_then(|room| room.selection.as_ref())
            .map(|selection| selection.count),
        Some(2)
    );
    let shown = last(send(&handle, &selected, tap("selection/star")));
    assert_eq!(action_label(&shown), Some("Undo"));
    assert!(starred(&handle, PHOTO_A) && starred(&handle, PHOTO_B));

    send(&handle, &shown, tap("status/undo"));
    assert!(
        starred(&handle, PHOTO_A),
        "the star the member already had stays"
    );
    assert!(
        !starred(&handle, PHOTO_B),
        "the star the bulk action added goes"
    );
}

#[test]
fn a_no_op_bulk_star_offers_no_false_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let selected = select(&handle, &[PHOTO_A]);
    let changed = last(send(&handle, &selected, tap("selection/star")));
    assert_ne!(action_label(&changed), Some("Undo"));
}

#[test]
fn a_no_op_bulk_star_keeps_the_earlier_real_undo_eligible() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let selected = select(&handle, &[PHOTO_B]);
    let changed = last(send(&handle, &selected, tap("selection/star")));
    assert_eq!(action_label(&changed), Some("Undo"));
    let prior_undo = changed
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("the first change owns Undo")
        .action_selector_id
        .clone();

    let reselected = last(send(&handle, &changed, tap("header/select")));
    let reselected = last(send(&handle, &reselected, tap(&format!("tile/{PHOTO_A}"))));
    let unchanged = last(send(&handle, &reselected, tap("selection/star")));
    assert_eq!(unchanged.instance, changed.instance);
    assert_eq!(
        action_label(&unchanged),
        Some("Undo"),
        "the no-op keeps the prior Undo"
    );
    let undo = unchanged
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("a status line")
        .action_selector_id
        .clone();
    assert_eq!(undo, prior_undo);

    send(&handle, &unchanged, tap(&undo));
    assert!(starred(&handle, PHOTO_A));
    assert!(!starred(&handle, PHOTO_B));
}

#[test]
fn the_purge_question_names_what_is_being_deleted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    for (name, input, key, id, expected) in [
        (
            "container.create",
            json!({"id": "01900000-0000-7000-8000-000000009111", "kind": "album", "title": "Trip"}),
            "create-album",
            "01900000-0000-7000-8000-000000009111",
            "Delete this album forever?",
        ),
        (
            "place.add",
            json!({"id": "01900000-0000-7000-8000-000000009112", "title": "Harbor"}),
            "create-place",
            "01900000-0000-7000-8000-000000009112",
            "Delete this place forever?",
        ),
    ] {
        command(&handle, name, input, key);
        command(
            &handle,
            "entity.trash",
            json!({ "ids": [id] }),
            &format!("trash-{key}"),
        );
        let confirm = open(&handle, &format!("photos/trash/purge/{id}"))
            .room
            .expect("the question");
        let text = snapshot::render(&confirm);
        assert!(text.contains(expected), "wrong noun: {text}");
    }
}
