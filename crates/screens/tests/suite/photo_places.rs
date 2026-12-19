//! The places page closes on a white card with plain bold words.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::promise_support::{call, command, phone, stage_bytes};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn open(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            platform: "android".to_owned(),
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("a room")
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
    match shown.room.as_ref().and_then(|room| room.state.as_ref()) {
        Some(wire::room::State::Ready(ready)) => ready
            .blocks
            .iter()
            .filter_map(|block| block.kind.clone())
            .collect(),
        other => panic!("not ready: {other:?}"),
    }
}

#[test]
fn photos_with_no_place_end_the_places_page_as_a_white_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "places-card");
    photo(&handle, "No place");
    open(&handle, "photos", true);
    let places = open(&handle, "photos/places", false);
    let row = blocks(&places)
        .into_iter()
        .find_map(|kind| match kind {
            wire::room_block::Kind::Row(row) if row.selector_id.contains("places/unplaced") => {
                Some(row)
            }
            _ => None,
        })
        .expect("the unplaced row");
    assert_eq!(row.box_hue, "card");
    assert!(row.trailing_figure, "the closing words are plain bold");
    assert_eq!(row.trailing, "Open them.");
}
