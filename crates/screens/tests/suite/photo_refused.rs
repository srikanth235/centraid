//! With photo access off, the Library says what Collections says: the access sentence, Open
//! Settings, and "0 photos" under the title.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;

use super::promise_support::{call, last, phone, rendered, send, tap};

fn camera_roll_access(handle: &Handle, grant: wire::FollowGrant) {
    handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Follow(wire::FollowRequest {
                verb: wire::FollowVerb::ObserveAccess as i32,
                access: [("camera_roll".to_owned(), grant as i32)].into(),
                ..Default::default()
            })),
        })
        .expect("access is observed");
}

fn library(handle: &Handle) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "photos".to_owned(),
            tab: "home".to_owned(),
            root: true,
            platform: "android".to_owned(),
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("a room")
}

#[test]
fn the_library_with_access_off_says_it_and_counts_zero_photos() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "library-refused");
    camera_roll_access(&handle, wire::FollowGrant::Refused);
    let shown = library(&handle);
    let text = rendered(&shown);
    assert!(text.contains("Centraid can’t see your photos."), "{text}");
    assert!(text.contains("Open Settings"), "{text}");
    let header = shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("a header");
    assert_eq!(header.subtitle, "0 photos");
}

#[test]
fn the_grid_keeps_the_top_of_the_library_and_the_line_leaves_while_picking() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "library-line");
    super::search_rows::add_photo(&handle, "Beach", 1);
    camera_roll_access(&handle, wire::FollowGrant::Refused);
    let shown = library(&handle);
    let kinds: Vec<bool> = match shown.room.as_ref().and_then(|room| room.state.as_ref()) {
        Some(wire::room::State::Ready(ready)) => ready
            .blocks
            .iter()
            .map(|block| matches!(block.kind, Some(wire::room_block::Kind::PhotoGrid(_))))
            .collect(),
        other => panic!("not ready: {other:?}"),
    };
    assert_eq!(kinds, [true, false]);
    let text = rendered(&shown);
    assert!(text.contains("Centraid can’t see your photos."), "{text}");
    let picking = last(send(&handle, &shown, tap("filter/select")));
    let text = rendered(&picking);
    assert!(!text.contains("Centraid can’t see your"), "{text}");
}
