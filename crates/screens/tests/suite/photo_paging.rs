//! Moving from one photo to the next keeps the way back.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::photo_info_card::TINY_PNG;
use super::promise_support::{call, command, last, phone, send, stage_bytes, tap};

fn photos(handle: &Handle) -> Vec<String> {
    (0..3_u8)
        .map(|n| {
            let bytes = [TINY_PNG, &[n]].concat();
            let staged = stage_bytes(handle, "image/png", &bytes);
            command(
                handle,
                "photo.add",
                json!({
                    "blob": staged.content_hash,
                    "size": staged.byte_size,
                    "media_type": "image/png",
                    "title": format!("Photo {n}"),
                }),
                &format!("photo-{n}"),
            )["id"]
                .as_str()
                .expect("a photo")
                .to_owned()
        })
        .collect()
}

fn open(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    last(call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            platform: "ios".to_owned(),
            ..Default::default()
        }),
    ))
}

fn viewer(shown: &wire::RoomShown) -> &wire::RoomPhotoViewer {
    let Some(wire::room::State::Ready(ready)) =
        shown.room.as_ref().and_then(|room| room.state.as_ref())
    else {
        panic!("no photo: {shown:?}")
    };
    let Some(wire::room_block::Kind::PhotoGrid(grid)) = &ready.blocks[0].kind else {
        panic!("no photo: {shown:?}")
    };
    grid.viewer.as_ref().expect("a viewer")
}

fn page(handle: &Handle, shown: &wire::RoomShown) -> wire::RoomShown {
    let viewer = viewer(shown);
    last(send(
        handle,
        shown,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: viewer.tile_selector_id.clone(),
            kind: Some(wire::room_canvas_event::Kind::PhotoPage(
                wire::RoomPhotoPaged {
                    index: (viewer.index + 1) % viewer.count,
                },
            )),
        }),
    ))
}

#[test]
fn a_slideshow_that_has_moved_on_still_closes_to_the_photo_it_began_at() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "slideshow");
    let ids = photos(&handle);
    open(&handle, "photos", true);
    let photo = open(&handle, &format!("photos/photo/{}", ids[0]), false);
    let began = open(&handle, &format!("photos/slideshow/{}", ids[0]), false);

    let moved = page(&handle, &page(&handle, &began));
    assert_ne!(
        viewer(&moved).tile_selector_id,
        viewer(&began).tile_selector_id
    );
    assert_eq!(
        moved.instance, began.instance,
        "a close sent while it moves on finds it"
    );
    let closed = last(send(
        &handle,
        &began,
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    ));
    assert_eq!(closed.instance, photo.instance);
    assert_eq!(closed.depth, 2);
}

#[test]
fn going_back_from_the_next_photo_returns_to_the_page_the_first_was_opened_from() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "paging");
    let ids = photos(&handle);
    open(&handle, "photos", true);
    let album = command(
        &handle,
        "container.create",
        json!({ "kind": "album", "title": "Walks" }),
        "album",
    )["id"]
        .as_str()
        .expect("an album")
        .to_owned();
    let album = open(&handle, &format!("photos/album/{album}"), false);
    let first = open(&handle, &format!("photos/photo/{}", ids[0]), false);

    let next = page(&handle, &first);
    assert_ne!(next.instance, first.instance);
    assert_eq!(next.depth, first.depth);
    let close = viewer(&next).close_selector_id.clone();
    let back = last(send(&handle, &next, tap(&close)));
    assert_eq!(back.instance, album.instance);
}
