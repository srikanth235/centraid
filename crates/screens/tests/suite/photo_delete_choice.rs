//! Deleting a photograph the camera roll still holds asks once; any other photograph goes to Trash
//! with Undo. The question follows the camera roll's access as the core knows it, not as the shell
//! said at launch, and a deleted photograph never leaves a viewer that cannot be left.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use super::promise_support::{call, command, last, phone, rendered, send, stage_bytes, tap};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

pub(super) fn open_on(
    handle: &Handle,
    key: &str,
    root: bool,
    delete_supported: bool,
) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            platform: "ios".to_owned(),
            photo_delete_supported: delete_supported,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("a room")
}

fn add_photo(handle: &Handle, library_ref: Option<&str>, key: &str) -> String {
    let staged = stage_bytes(handle, "image/png", TINY_PNG);
    if let Some(os_ref) = library_ref {
        stage_from_library(handle, os_ref, "image/png", TINY_PNG);
    }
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

pub(super) fn stage_from_library(
    handle: &Handle,
    os_ref: &str,
    media_type: &str,
    bytes: &[u8],
) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("a stage frame answers");
        let wire::response::Kind::Stage(stage) = answer.kind.expect("a stage answer") else {
            panic!("not a stage response");
        };
        stage.kind.expect("a stage kind")
    };
    let wire::stage_response::Kind::Begun(begun) = frame(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: media_type.to_owned(),
            byte_size: 0,
            source: wire::StageSource::OsLibrary as i32,
            os_ref: os_ref.to_owned(),
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("stage begin");
    };
    frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
        staging_id: begun.staging_id.clone(),
        seq: 0,
        payload: bytes.to_vec(),
    }));
    let wire::stage_response::Kind::Handle(staged) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("stage end");
    };
    staged
}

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

fn viewer_of(handle: &Handle, photo: &str, delete_supported: bool) -> wire::RoomShown {
    open_on(handle, "photos", true, delete_supported);
    open_on(
        handle,
        &format!("photos/photo/{photo}"),
        false,
        delete_supported,
    )
}

#[test]
fn a_photo_the_camera_roll_holds_asks_before_it_is_deleted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-roll");
    let photo = add_photo(&handle, Some("library-item-1"), "from-roll");
    let viewer = viewer_of(&handle, &photo, true);
    let asked = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let text = rendered(&asked);
    assert!(text.contains("delete/both"), "{text}");
    assert!(text.contains("delete/only"), "{text}");
    assert!(text.contains("delete/cancel"), "{text}");
}

#[test]
fn a_camera_roll_video_is_named_in_the_delete_warning() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-video");
    let bytes = b"short clip";
    let staged = stage_bytes(&handle, "video/mp4", bytes);
    stage_from_library(&handle, "library-video", "video/mp4", bytes);
    let created = command(
        &handle,
        "photo.add",
        json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "video/mp4", "form": "video" }),
        "video",
    );
    let viewer = viewer_of(&handle, created["id"].as_str().expect("a video"), true);
    let asked = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let text = rendered(&asked);
    assert!(text.contains("Delete this video?"), "{text}");
    assert!(text.contains("This video isn’t backed up yet"), "{text}");
}

#[test]
fn a_photo_whose_original_only_the_phone_library_holds_is_sent_from_there() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "send-from-library");
    let photo = add_photo(&handle, Some("library-item-9"), "from-roll");
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                refs: vec![wire::ContentRef {
                    content_id: photo.clone(),
                    owner_type: "photo".to_owned(),
                    owner_id: photo.clone(),
                    ..Default::default()
                }],
            })),
        })
        .expect("the lookup answers");
    let Some(wire::response::Kind::ContentUrls(urls)) = answer.kind else {
        panic!("not a lookup answer");
    };
    std::fs::remove_file(urls.urls[0].path.as_ref().expect("the store's copy"))
        .expect("the store's copy goes");
    stage_from_library(&handle, "library-item-9", "image/png", TINY_PNG);
    let viewer = viewer_of(&handle, &photo, true);
    assert!(!rendered(&viewer).contains("Download original"));
    let response = send(&handle, &viewer, tap("viewer/verb/send"));
    let item = response
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::Share(share)) => share.items.first(),
            _ => None,
        })
        .expect("the photo is handed over");
    assert_eq!((&*item.os_ref, &*item.path), ("library-item-9", ""));
    assert!(item.strip_location);
}

#[test]
fn deleting_from_the_phone_asks_the_shell_with_the_true_size_of_the_photo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-size");
    let photo = add_photo(&handle, Some("library-item-6"), "from-roll");
    let viewer = viewer_of(&handle, &photo, true);
    let asked = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let response = send(&handle, &asked, tap("delete/both"));
    let items = response
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::PhotoDelete(delete)) => Some(&delete.items),
            _ => None,
        })
        .expect("the phone is asked to delete");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].os_ref, "library-item-6");
    assert_eq!(items[0].byte_size, TINY_PNG.len() as u64);
}

#[test]
fn the_question_follows_the_access_the_core_holds_when_the_shell_said_yes_at_launch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-access");
    let photo = add_photo(&handle, Some("library-item-2"), "from-roll");
    camera_roll_access(&handle, wire::FollowGrant::Refused);
    let viewer = viewer_of(&handle, &photo, true);
    let moved = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let text = rendered(&moved);
    assert!(!text.contains("delete/both"), "{text}");
    assert!(text.contains("Undo"), "{text}");
}

#[test]
fn a_downgrade_to_limited_access_stops_phone_deletion_before_the_next_scan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-limited");
    let photo = add_photo(&handle, Some("library-visible"), "from-roll");
    camera_roll_access(&handle, wire::FollowGrant::Granted);
    let viewer = viewer_of(&handle, &photo, true);
    camera_roll_access(&handle, wire::FollowGrant::Limited);
    let moved = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let text = rendered(&moved);
    assert!(!text.contains("delete/both"), "{text}");
    assert!(text.contains("Undo"), "{text}");
}

#[test]
fn a_shell_that_cannot_delete_from_the_phone_never_asks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-unsupported");
    let photo = add_photo(&handle, Some("library-item-3"), "from-roll");
    let viewer = viewer_of(&handle, &photo, false);
    let moved = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let text = rendered(&moved);
    assert!(!text.contains("delete/both"), "{text}");
    assert!(text.contains("Undo"), "{text}");
}

#[test]
fn a_photo_that_did_not_come_from_the_roll_goes_straight_to_trash_with_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-owned");
    let photo = add_photo(&handle, None, "owned");
    let viewer = viewer_of(&handle, &photo, true);
    let moved = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let text = rendered(&moved);
    assert!(!text.contains("delete/both"), "{text}");
    assert!(text.contains("Undo"), "{text}");
    assert_eq!(moved.room.as_ref().expect("a room").key, "photos");
}

#[test]
fn removing_from_centraid_only_leaves_the_viewer_for_the_grid_with_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-only");
    let photo = add_photo(&handle, Some("library-item-4"), "from-roll");
    let viewer = viewer_of(&handle, &photo, true);
    let asked = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let removed = last(send(&handle, &asked, tap("delete/only")));
    assert_eq!(removed.room.as_ref().expect("a room").key, "photos");
    let text = rendered(&removed);
    assert!(text.contains("Undo"), "{text}");
    assert!(!text.contains("isn't here"), "{text}");
}

#[test]
fn cancelling_the_question_keeps_the_photo_where_it_was() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "delete-choice-cancel");
    let photo = add_photo(&handle, Some("library-item-5"), "from-roll");
    let viewer = viewer_of(&handle, &photo, true);
    let asked = last(send(&handle, &viewer, tap("viewer/verb/trash")));
    let cancelled = last(send(&handle, &asked, tap("delete/cancel")));
    assert_eq!(cancelled.room.as_ref().expect("a room").key, "photos");
}

#[test]
fn a_video_the_phone_cannot_produce_says_so_under_the_photo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "video-unavailable");
    let photo = add_photo(&handle, Some("library-item-3"), "icloud-video");
    let viewer = viewer_of(&handle, &photo, true);
    let said = last(send(&handle, &viewer, tap("viewer/original-unavailable")));
    let text = rendered(&said);
    assert!(text.contains("original_error"), "{text}");
}

#[test]
fn a_photo_no_backup_has_says_so_and_offers_no_second_try() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-in-no-backup");
    let photo = add_photo(&handle, None, "photo");
    let ledger = centraid_vault::backup::state::DeviceState::open_beside(handle.path())
        .expect("the ledger opens");
    let hash = centraid_vault::backup::naming::PlaintextHash::of(TINY_PNG);
    ledger
        .mark_restore_sources()
        .expect("this phone has no copy");
    let said = |handle: &Handle| {
        let viewer = viewer_of(handle, &photo, true);
        rendered(&last(send(
            handle,
            &viewer,
            tap("viewer/original-unavailable"),
        )))
    };
    let asking = said(&handle);
    assert!(asking.contains("Try again"), "{asking}");
    assert!(!asking.contains("in the backup"), "{asking}");

    ledger
        .mark_bytestore_missing(&hash)
        .expect("the gateway has none");
    let gone = said(&handle);
    assert!(gone.contains("This photo wasn’t in the backup."), "{gone}");
    assert!(!gone.contains("Try again"), "{gone}");
    assert!(!gone.contains("viewer/original-load"), "{gone}");
}

#[test]
fn a_trashed_photo_is_a_tile_with_its_days_left_and_opens_to_restore() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-trash-grid");
    let id = add_photo(&handle, None, "photo");
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [&id] }),
        "trash-photo",
    );

    let trash = open_on(&handle, "photos/trash", false, true);
    let page = rendered(&trash);
    assert!(page.contains("Kept for 30 days"), "{page}");
    assert!(page.contains("photo_grid all in_page"), "{page}");
    assert!(page.contains("badge=\"30 days\""), "{page}");
    assert!(!page.contains("Delete forever"), "{page}");

    let opened = last(send(&handle, &trash, tap(&format!("trash/{id}"))));
    let page = rendered(&opened);
    for expected in ["In Trash. Erases Sat 26 Dec.", "Delete forever", "Restore"] {
        assert!(page.contains(expected), "{expected}: {page}");
    }

    let back = last(send(&handle, &opened, tap("trash/restore")));
    assert!(!rendered(&back).contains(&id), "{}", rendered(&back));
}
