//! Adding several selected photos to an album, and the album picker saying its sentence once.

use serde_json::json;

use super::promise_support::{command, last, open, phone, push, rendered, send, stage_bytes, tap};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn photo(handle: &centraid_core::Handle, key: &str) -> String {
    let mut bytes = TINY_PNG.to_vec();
    bytes.extend_from_slice(key.as_bytes());
    let staged = stage_bytes(handle, "image/png", &bytes);
    command(
        handle,
        "photo.add",
        json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png" }),
        key,
    )["id"]
        .as_str()
        .expect("a photo")
        .to_owned()
}

fn album_members(handle: &centraid_core::Handle, album: &str) -> usize {
    let page = push(handle, &format!("photos/album/{album}"));
    rendered(&page).matches("tile kind").count()
}

#[test]
fn several_selected_photos_go_to_an_album_in_one_pick() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "selection-album");
    let first = photo(&handle, "one");
    let second = photo(&handle, "two");
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Lisbon" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();

    let library = open(&handle, "photos");
    let selecting = last(send(&handle, &library, tap("header/select")));
    let picked = last(send(&handle, &selecting, tap(&format!("tile/{first}"))));
    let picked = last(send(&handle, &picked, tap(&format!("tile/{second}"))));
    let text = rendered(&picked);
    assert!(text.contains("selection/album"), "{text}");

    let sheet = last(send(&handle, &picked, tap("selection/album")));
    let text = rendered(&sheet);
    assert!(text.contains(&format!("album/{album}")), "{text}");
    let done = last(send(&handle, &sheet, tap(&format!("album/{album}"))));
    assert_eq!(done.room.as_ref().expect("a room").key, "photos");
    assert_eq!(album_members(&handle, &album), 2);
}

#[test]
fn the_album_picker_says_its_sentence_once_whether_or_not_something_is_chosen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-sentence");
    let first = photo(&handle, "one");
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Coorg trip" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();
    open(&handle, "photos");
    let picker = push(&handle, &format!("photos/album/{album}/add"));
    let sentence = "Photos stay in your library too.";
    let note = |shown: &centraid_api_proto::core_v1::RoomShown| {
        shown.room.as_ref().expect("a room").foot_note.clone()
    };
    assert_eq!(note(&picker), sentence);
    assert_eq!(rendered(&picker).matches(sentence).count(), 0);
    let chosen = last(send(&handle, &picker, tap(&format!("tile/{first}"))));
    assert_eq!(rendered(&chosen).matches(sentence).count(), 0);
    let room = chosen.room.as_ref().expect("a room");
    assert_eq!(room.foot_note, sentence);
    assert_eq!(room.foot_caption, "1 chosen");
}

#[test]
fn the_album_picker_draws_every_tile_with_its_ring() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-rings");
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Rings" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();
    photo(&handle, "ring-a");
    let picker = open(&handle, &format!("photos/album/{album}/add"));
    assert!(
        rendered(&picker).contains("photo_grid unspecified selecting"),
        "{}",
        rendered(&picker)
    );
}
