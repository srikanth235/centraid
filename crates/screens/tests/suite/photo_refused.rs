//! With photo access off, the Library says what Collections says: the access sentence, Open
//! Settings, and "0 photos" under the title.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;

use super::promise_support::{call, last, phone, rendered, send, stage_bytes, tap};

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
    assert!(
        text.contains("Photo library access is off. Photos and videos you add here stay visible."),
        "{text}"
    );
    assert!(text.contains("Open Settings"), "{text}");
    let header = shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("a header");
    assert_eq!(header.subtitle, "0 photos");
    assert!(!text.contains("#first/photos/action"), "{text}");
    let pick = text.find("#first/photos/also").expect("local import");
    assert!(pick < text.find("#access/settings").expect("settings"));
}

#[test]
fn a_single_movie_appears_in_the_vault_without_library_consent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "movie-only");
    camera_roll_access(&handle, wire::FollowGrant::Refused);
    let page = library(&handle);
    let picker = send(&handle, &page, tap("first/photos/also"));
    assert!(
        matches!(picker.effects.as_slice(), [wire::ShellEffect {kind: Some(wire::shell_effect::Kind::PickFile(types)), ..}] if types.types == ["image/*", "video/*"] && !types.multiple)
    );
    let staged = stage_bytes(&handle, "video/mp4", b"synthetic clip");
    let added = last(send(
        &handle,
        &page,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: picker.effects[0].effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "Park.mp4".to_owned(),
                        media_type: "video/mp4".to_owned(),
                        size: staged.byte_size,
                        stage_handle: Some(staged),
                        ..Default::default()
                    }],
                },
            )),
        }),
    ));
    for screen in [added, library(&handle)] {
        let text = rendered(&screen);
        assert!(
            text.contains("kind=video") && text.contains("Park"),
            "{text}"
        );
        assert!(text.contains("Photo library access is off."), "{text}");
        assert!(text.contains("#access/settings"), "{text}");
    }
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
    assert!(
        text.contains("Photo library access is off. Photos and videos you add here stay visible."),
        "{text}"
    );
    let picking = last(send(&handle, &shown, tap("filter/select")));
    let text = rendered(&picking);
    assert!(!text.contains("Photo library access is off."), "{text}");
}
