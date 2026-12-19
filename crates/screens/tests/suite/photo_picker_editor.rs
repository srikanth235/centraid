//! The album picker, the editor and the edited-copy page say their look in Rust: the picker's
//! tiles, the editor's keys and summary, the small header, so both shells draw them alike.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::promise_support::{call, command, last, phone, send, stage_bytes, tap};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    let open = |key: &str, root: bool| {
        call(
            handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: key.to_owned(),
                tab: "home".to_owned(),
                root,
                platform: "ios".to_owned(),
                ..Default::default()
            }),
        )
        .shown
        .into_iter()
        .last()
        .expect("a room")
    };
    open("photos", true);
    open(key, false)
}

fn photo(handle: &Handle, title: &str) -> String {
    let mut bytes = TINY_PNG.to_vec();
    bytes.extend_from_slice(title.as_bytes());
    let staged = stage_bytes(handle, "image/png", &bytes);
    command(
        handle,
        "photo.add",
        json!({
            "blob": staged.content_hash,
            "size": staged.byte_size,
            "media_type": "image/png",
            "title": title,
        }),
        "photo",
    )["id"]
        .as_str()
        .expect("a photo")
        .to_owned()
}

fn blocks(shown: &wire::RoomShown) -> Vec<wire::room_block::Kind> {
    let room = shown.room.as_ref().expect("a room");
    match room.state.as_ref() {
        Some(wire::room::State::Ready(ready)) => ready
            .blocks
            .iter()
            .filter_map(|block| block.kind.clone())
            .collect(),
        other => panic!("not ready: {other:?}"),
    }
}

fn tiles(shown: &wire::RoomShown) -> Vec<wire::RoomPhotoTile> {
    blocks(shown)
        .into_iter()
        .filter_map(|kind| match kind {
            wire::room_block::Kind::PhotoGrid(grid) => Some(grid),
            _ => None,
        })
        .flat_map(|grid| grid.sections)
        .flat_map(|section| section.tiles)
        .collect()
}

#[test]
fn a_photo_already_in_the_album_is_faded_not_chosen_and_a_picked_one_is_chosen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picker-look");
    let inside = photo(&handle, "Inside");
    photo(&handle, "Outside");
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Coorg trip" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();
    command(
        &handle,
        "edge.add",
        json!({ "from": album, "rel": "contains", "to": inside }),
        "in-album",
    );
    let picker = open(&handle, &format!("photos/album/{album}/add"));
    let room = picker.room.as_ref().expect("a room");
    assert!(
        room.header
            .as_ref()
            .is_some_and(|header| header.back.is_some()),
        "the picker has its round X"
    );
    let before = tiles(&picker);
    let existing: Vec<_> = before.iter().filter(|tile| tile.existing).collect();
    assert_eq!(existing.len(), 1);
    assert!(
        !existing[0].selected,
        "an existing photo is not a chosen one"
    );
    assert!(
        blocks(&picker).iter().any(|kind| matches!(
            kind,
            wire::room_block::Kind::Prose(prose) if prose.lead == "Check" && prose.quiet
        )),
        "the legend carries its check chip"
    );
    let free = before
        .iter()
        .find(|tile| !tile.existing)
        .unwrap_or_else(|| panic!("a free tile: {before:?}"));
    let after = last(send(&handle, &picker, tap(&free.selector_id)));
    let chosen: Vec<_> = tiles(&after)
        .into_iter()
        .filter(|tile| tile.selected)
        .collect();
    assert_eq!(chosen.len(), 1);
    assert!(!chosen[0].existing);
    let foot = after.room.as_ref().expect("a room");
    assert!(
        foot.foot_intro && foot.foot_caption == "1 chosen",
        "{foot:?}"
    );
}

#[test]
fn the_editor_saves_nothing_until_something_changed_and_says_it_in_one_strong_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "editor-look");
    let id = photo(&handle, "Morning walk");
    let editor = open(&handle, &format!("photos/photo/{id}/edit"));
    let save_enabled = |shown: &wire::RoomShown| {
        shown
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref())
            .map(|header| header.keys.iter().all(|key| key.enabled))
            .expect("a header")
    };
    assert!(!save_enabled(&editor), "Save new photo waits for a change");
    assert!(
        !blocks(&editor).iter().any(|kind| matches!(
            kind,
            wire::room_block::Kind::Prose(prose) if prose.strong
        )),
        "no summary before a change"
    );
    let keys = blocks(&editor)
        .into_iter()
        .find_map(|kind| match kind {
            wire::room_block::Kind::Actions(actions) if actions.keys => Some(actions),
            _ => None,
        })
        .expect("the three keys");
    let glyphs: Vec<_> = keys.actions.iter().map(|key| key.icon.as_str()).collect();
    assert_eq!(glyphs, ["Refresh", "Flip", "Reset"]);
    let ratio = blocks(&editor)
        .into_iter()
        .find_map(|kind| match kind {
            wire::room_block::Kind::Choice(choice) => Some(choice),
            _ => None,
        })
        .expect("the ratio choice");
    assert!(ratio.label.is_empty() && ratio.tinted);

    let turned = last(send(&handle, &editor, tap(&keys.actions[0].selector_id)));
    assert!(save_enabled(&turned), "a rotation can be saved");
    assert!(
        blocks(&turned).iter().any(|kind| matches!(
            kind,
            wire::room_block::Kind::Prose(prose) if prose.strong && prose.text.contains("Rotated")
        )),
        "the summary says what changed: {:?}",
        blocks(&turned)
    );
}

#[test]
fn the_edited_copy_page_has_a_small_header_and_a_white_bold_choose_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "edited-copy-look");
    let id = photo(&handle, "Morning walk");
    let page = open(&handle, &format!("photos/photo/{id}/edited-copy"));
    let room = page.room.as_ref().expect("a room");
    assert!(room.header.as_ref().is_some_and(|header| header.small));
    let row = blocks(&page)
        .into_iter()
        .find_map(|kind| match kind {
            wire::room_block::Kind::Row(row) => Some(row),
            _ => None,
        })
        .expect("the choose row");
    assert_eq!(row.box_hue, "card");
    assert!(row.title_strong && row.chevron);
}
