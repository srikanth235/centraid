//! Deleting a photo never takes the phone's copy by surprise: a camera-roll photo asks once and
//! is trashed only when the phone confirms its own delete, "Remove from Centraid only" leaves the
//! phone's copy, a cancelled phone confirm changes nothing, a photo the phone does not hold gets
//! the plain trash, and the review lists only what the platform said was deleted.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::photos as photo_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{call, command, phone, read, rendered, send, tap};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
const OWN_PHOTO: &str = "01900000-0000-7000-8000-000000009302";

fn stage(handle: &Handle, bytes: &[u8], os_ref: &str) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    ..Default::default()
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
            media_type: "image/png".to_owned(),
            byte_size: bytes.len() as u64,
            source: if os_ref.is_empty() {
                wire::StageSource::Owned as i32
            } else {
                wire::StageSource::OsLibrary as i32
            },
            os_ref: os_ref.to_owned(),
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("stage begin");
    };
    let wire::stage_response::Kind::Chunked(_) =
        frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }))
    else {
        panic!("stage chunk");
    };
    let wire::stage_response::Kind::Handle(staged) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("stage end");
    };
    staged
}

fn camera_roll(
    handle: &Handle,
    records: &[serde_json::Value],
    gone: &[&str],
    complete: bool,
    key: &str,
) {
    command(
        handle,
        "follow.camera_roll",
        json!({
            "origin": {"ref": "camera-roll", "label": "Camera roll", "device_id": "this-phone"},
            "records": records,
            "gone": gone,
            "complete": complete
        }),
        key,
    );
}

fn roll_record(handle: &Handle, os_ref: &str, bytes: &[u8]) -> serde_json::Value {
    let hash = stage(handle, bytes, os_ref).content_hash;
    json!({
        "external_id": os_ref,
        "device_id": "this-phone",
        "size": bytes.len(),
        "fields": {
            "blob": hash,
            "media_type": "image/png",
            "form": "photo",
            "taken_at": "2026-11-20T10:15:00.000Z"
        }
    })
}

fn live_blob(handle: &Handle, id: &str) -> Option<String> {
    read(handle, &photo_reads::BY_ID, &Args::new().text("id", id))
        .into_iter()
        .next()
        .map(|photo| photo.blob)
}

fn add_roll_photo(handle: &Handle, os_ref: &str) -> String {
    let record = roll_record(handle, os_ref, TINY_PNG);
    let hash = record["fields"]["blob"]
        .as_str()
        .expect("a blob")
        .to_owned();
    camera_roll(handle, &[record], &[], false, os_ref);
    read(handle, &photo_reads::LIBRARY, &Args::new())
        .into_iter()
        .map(|tile| tile.id)
        .find(|id| live_blob(handle, id).as_deref() == Some(hash.as_str()))
        .expect("the follower's photograph")
}

fn in_review(handle: &Handle, id: &str) -> bool {
    read(handle, &photo_reads::ROLL_GONE, &Args::new())
        .iter()
        .any(|row| row.id == id)
}

fn library_refs(handle: &Handle, blob: &str) -> usize {
    let hash = centraid_vault::blob::decode_hash(blob).expect("a content hash");
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::LibraryRefs(wire::LibraryRefsRequest {
                content_hashes: vec![hash.to_vec()],
            })),
        })
        .expect("library refs answer");
    let Some(wire::response::Kind::LibraryRefs(answer)) = answer.kind else {
        panic!("not a library refs response");
    };
    answer.items.len()
}

fn trashed(handle: &Handle, id: &str) -> bool {
    live_blob(handle, id).is_none()
}

fn open_ios(handle: &Handle, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "photos".to_owned(),
            root: true,
            photo_delete_supported: true,
            platform: "ios".to_owned(),
            ..Default::default()
        }),
    )
    .shown
    .remove(0)
}

#[test]
fn a_camera_roll_photo_asks_once_and_deletes_from_the_phone_only_when_the_phone_confirms() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-delete");
    let camera = add_roll_photo(&handle, "library-item-1");
    let blob = live_blob(&handle, &camera).expect("the photo");
    assert_eq!(library_refs(&handle, &blob), 1);

    let viewer = open_ios(&handle, &format!("photos/photo/{camera}"));
    let asked = send(&handle, &viewer, tap("viewer/verb/trash"));
    let sheet = asked.shown.last().expect("the delete sheet");
    let sheet_room = sheet.room.as_ref().expect("a room");
    assert!(
        sheet_room.key.starts_with("photos/delete/"),
        "{}",
        sheet_room.key
    );
    let text = centraid_screens::room::snapshot::render(sheet_room);
    assert!(
        text.contains("Delete from Centraid and this phone"),
        "{text}"
    );
    assert!(text.contains("Remove from Centraid only"), "{text}");
    assert!(!trashed(&handle, &camera), "asking deletes nothing");

    let both = send(&handle, sheet, tap("delete/both"));
    let effect = both
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PhotoDelete(_))))
        .expect("the phone's own delete is asked for");
    let Some(wire::shell_effect::Kind::PhotoDelete(request)) = &effect.kind else {
        unreachable!()
    };
    assert_eq!(request.items.len(), 1);
    assert_eq!(request.items[0].os_ref, "library-item-1");
    assert!(
        !trashed(&handle, &camera),
        "nothing is trashed before the phone confirms"
    );

    let confirmed = send(
        &handle,
        sheet,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::PhotoDeleted(
                wire::ShellPhotoDeleted {
                    os_refs: vec!["library-item-1".to_owned()],
                },
            )),
        }),
    );
    assert!(!confirmed.shown.is_empty());
    assert!(
        trashed(&handle, &camera),
        "the photo is in Centraid's trash"
    );
    assert!(
        !in_review(&handle, &camera),
        "trashed, so not in the review"
    );
    command(
        &handle,
        "entity.restore",
        json!({ "ids": [camera] }),
        "restore",
    );
    assert!(
        in_review(&handle, &camera),
        "restored, it is marked gone from the roll and listed"
    );
    assert_eq!(
        library_refs(&handle, &blob),
        1,
        "released is Free up space's alone: the ledger is untouched"
    );
}

#[test]
fn a_cancelled_phone_confirm_changes_nothing_and_centraid_only_leaves_the_phones_copy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-delete");
    let camera = add_roll_photo(&handle, "library-item-1");
    let blob = live_blob(&handle, &camera).expect("the photo");

    let viewer = open_ios(&handle, &format!("photos/photo/{camera}"));
    let asked = send(&handle, &viewer, tap("viewer/verb/trash"));
    let sheet = asked.shown.last().expect("the delete sheet");
    let both = send(&handle, sheet, tap("delete/both"));
    let effect = both
        .effects
        .first()
        .expect("the phone's delete is asked for");
    send(
        &handle,
        sheet,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Failed(
                wire::ShellFailed {
                    cancelled: true,
                    ..Default::default()
                },
            )),
        }),
    );
    assert!(!trashed(&handle, &camera), "a cancel changes nothing");
    assert_eq!(library_refs(&handle, &blob), 1);
    assert!(!in_review(&handle, &camera));

    send(&handle, sheet, tap("delete/only"));
    assert!(trashed(&handle, &camera));
    assert_eq!(
        library_refs(&handle, &blob),
        1,
        "the phone's copy is not touched"
    );
}

#[test]
fn a_photo_the_phone_does_not_hold_gets_the_plain_trash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-delete");
    let staged = stage(&handle, TINY_PNG, "");
    command(
        &handle,
        "photo.add",
        json!({
            "id": OWN_PHOTO, "title": "Beach", "blob": staged.content_hash,
            "size": staged.byte_size, "media_type": "image/png", "form": "photo",
            "taken_at": "2026-11-20T10:15:00.000Z"
        }),
        OWN_PHOTO,
    );
    let viewer = open_ios(&handle, &format!("photos/photo/{OWN_PHOTO}"));
    let done = send(&handle, &viewer, tap("viewer/verb/trash"));
    assert!(
        done.shown.iter().all(|shown| shown
            .room
            .as_ref()
            .is_none_or(|room| !room.key.starts_with("photos/delete/"))),
        "no question for a photo the phone does not hold"
    );
    assert!(trashed(&handle, OWN_PHOTO));
}

#[test]
fn the_review_lists_only_what_the_platform_said_was_deleted_and_each_choice_settles_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "photo-delete");
    let refs: Vec<String> = (0..12).map(|n| format!("lib-{n}")).collect();
    let records = |names: &[String]| -> Vec<serde_json::Value> {
        names
            .iter()
            .map(|name| roll_record(&handle, name, name.as_bytes()))
            .collect()
    };
    let review = || rendered(&open_ios(&handle, "photos/roll-gone"));

    camera_roll(&handle, &records(&refs), &[], true, "pass-all");
    assert!(review().contains("Nothing was deleted on your phone"));

    camera_roll(&handle, &records(&refs[..1]), &[], false, "pass-one");
    camera_roll(&handle, &records(&refs[..10]), &[], true, "pass-ten");
    assert!(
        review().contains("Nothing was deleted on your phone"),
        "a walk that lists only some photographs says nothing about the rest"
    );

    camera_roll(&handle, &[], &["lib-10", "lib-11"], false, "gone-signal");
    let listed = review();
    assert_eq!(listed.matches("row #roll/").count(), 2, "{listed}");
    let first_listed = |text: &str| {
        text.split("row #roll/")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .expect("a listed photo")
            .to_owned()
    };
    let id = first_listed(&listed);

    let shown = open_ios(&handle, "photos/roll-gone");
    send(&handle, &shown, tap(&format!("roll/{id}/keep")));
    let left = review();
    assert_eq!(
        left.matches("row #roll/").count(),
        1,
        "kept leaves the review"
    );
    let remaining = first_listed(&left);
    assert_ne!(remaining, id);

    let shown = open_ios(&handle, "photos/roll-gone");
    send(&handle, &shown, tap("roll/delete-all"));
    assert!(trashed(&handle, &remaining));
    assert!(!trashed(&handle, &id), "a kept photo stays");
    let after = review();
    assert!(
        after.contains("Nothing was deleted on your phone"),
        "{after}"
    );
}
