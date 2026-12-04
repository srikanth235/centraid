use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::photos as photo_reads;
use centraid_domain::read::{Args, Reader};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("link-picker")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .unwrap();
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("the byte store opens");
    centraid_screens::attach(&handle);
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(resp) => resp.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn stage(handle: &Handle, media_type: &str, bytes: &[u8], os_ref: &str) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    ..Default::default()
                })),
            })
            .expect("stage frame");
        let wire::response::Kind::Stage(stage) = answer.kind.expect("stage answer") else {
            panic!("stage response");
        };
        stage.kind.expect("stage kind")
    };
    let wire::stage_response::Kind::Begun(begun) = frame(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: media_type.to_owned(),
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

const OWN_PHOTO: &str = "01900000-0000-7000-8000-000000009302";

fn add_photo(handle: &Handle, id: &str, bytes: &[u8], os_ref: &str) {
    let staged = stage(handle, "image/png", bytes, "");
    let done = handle
        .command(
            "photo.add",
            &json!({
                "id": id,
                "title": "Beach",
                "blob": staged.content_hash,
                "size": staged.byte_size,
                "media_type": "image/png",
                "form": "photo",
                "taken_at": "2026-11-20T10:15:00.000Z"
            }),
            id,
        )
        .expect("photo.add");
    assert_eq!(
        done.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        done.reason
    );
    if !os_ref.is_empty() {
        stage(handle, "image/png", bytes, os_ref);
    }
}

/// A photograph the way the camera-roll follower makes one: bytes staged under a library ref, then a
/// pass that states the record. Returns the photograph's id.
fn add_roll_photo(handle: &Handle, bytes: &[u8], os_ref: &str) -> String {
    let staged = stage(handle, "image/png", bytes, os_ref);
    let done = handle
        .command(
            "follow.camera_roll",
            &json!({
                "origin": {"ref": "camera-roll", "label": "Camera roll", "device_id": "this-phone"},
                "records": [{
                    "external_id": os_ref,
                    "device_id": "this-phone",
                    "size": bytes.len(),
                    "fields": {
                        "blob": staged.content_hash,
                        "media_type": "image/png",
                        "form": "photo",
                        "taken_at": "2026-11-20T10:15:00.000Z"
                    }
                }],
                "complete": false
            }),
            os_ref,
        )
        .expect("follow.camera_roll");
    assert_eq!(
        done.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        done.reason
    );
    let reader = reader(handle);
    let tiles = reader
        .run(&photo_reads::LIBRARY, &Args::new())
        .expect("library read")
        .rows;
    tiles
        .into_iter()
        .map(|tile| tile.id)
        .find(|id| live_blob(handle, id).as_deref() == Some(staged.content_hash.as_str()))
        .expect("the follower's photograph")
}

fn reader(handle: &Handle) -> Reader {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path).expect("the vault reads")
}

/// Whether the review lists the photograph: marked gone from the roll and not in the trash.
fn in_review(handle: &Handle, id: &str) -> bool {
    reader(handle)
        .run(&photo_reads::ROLL_GONE, &Args::new())
        .expect("roll gone read")
        .rows
        .iter()
        .any(|row| row.id == id)
}

fn open_viewer(handle: &Handle, id: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: format!("photos/photo/{id}"),
            tab: "photos".to_owned(),
            root: true,
            photo_delete_supported: true,
            platform: "ios".to_owned(),
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent { kind: Some(kind) }),
                })),
            })),
        })
        .expect("room event");
    let wire::response::Kind::Room(response) = answer.kind.expect("room response") else {
        panic!("room response");
    };
    response
}

fn tap(selector_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector_id.to_owned(),
    })
}

fn live_blob(handle: &Handle, id: &str) -> Option<String> {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let reader = Reader::open(path).expect("the photo reads");
    reader
        .run(&photo_reads::BY_ID, &Args::new().text("id", id))
        .expect("photo read")
        .rows
        .into_iter()
        .next()
        .map(|photo| photo.blob)
}

fn library_refs(handle: &Handle, blob: &str) -> usize {
    let hash = centraid_vault::blob::decode_hash(blob).expect("a content hash");
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::LibraryRefs(wire::LibraryRefsRequest {
                content_hashes: vec![hash.to_vec()],
            })),
        })
        .expect("library refs");
    let Some(wire::response::Kind::LibraryRefs(answer)) = answer.kind else {
        panic!("library refs response");
    };
    answer.items.len()
}

fn trashed(handle: &Handle, id: &str) -> bool {
    live_blob(handle, id).is_none()
}

#[test]
fn a_camera_roll_photo_asks_once_and_deletes_from_the_phone_only_when_the_phone_confirms() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let camera = add_roll_photo(&handle, TINY_PNG, "library-item-1");
    let blob = live_blob(&handle, &camera).expect("the photo");
    assert_eq!(library_refs(&handle, &blob), 1);

    let viewer = open_viewer(&handle, &camera);
    let asked = send(&handle, viewer.instance, tap("viewer/verb/trash"));
    let sheet = asked.shown.last().expect("the delete sheet is shown");
    let sheet_room = sheet.room.as_ref().expect("room");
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

    let both = send(&handle, sheet.instance, tap("delete/both"));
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
        sheet.instance,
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
    let restored = handle
        .command("entity.restore", &json!({ "ids": [camera] }), "restore")
        .expect("restore");
    assert_eq!(restored.status, centraid_vault::CommandStatus::Executed);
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
fn removing_from_centraid_only_leaves_the_phones_copy_and_a_cancelled_phone_confirm_changes_nothing()
 {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let camera = add_roll_photo(&handle, TINY_PNG, "library-item-1");
    let blob = live_blob(&handle, &camera).expect("the photo");

    let viewer = open_viewer(&handle, &camera);
    let asked = send(&handle, viewer.instance, tap("viewer/verb/trash"));
    let sheet = asked.shown.last().expect("the delete sheet");
    let both = send(&handle, sheet.instance, tap("delete/both"));
    let effect = both
        .effects
        .first()
        .expect("the phone's delete is asked for");
    send(
        &handle,
        sheet.instance,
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
    send(&handle, sheet.instance, tap("delete/only"));
    assert!(trashed(&handle, &camera));
    assert_eq!(
        library_refs(&handle, &blob),
        1,
        "the phone's copy is not touched"
    );
}

#[test]
fn a_photo_not_from_the_camera_roll_gets_the_plain_trash() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    add_photo(&handle, OWN_PHOTO, TINY_PNG, "");
    let viewer = open_viewer(&handle, OWN_PHOTO);
    let done = send(&handle, viewer.instance, tap("viewer/verb/trash"));
    assert!(
        done.shown.iter().all(|shown| shown
            .room
            .as_ref()
            .is_none_or(|room| !room.key.starts_with("photos/delete/"))),
        "no question for a photo the phone does not hold"
    );
    assert!(trashed(&handle, OWN_PHOTO));
}

fn follow_pass(handle: &Handle, complete: bool, refs: &[&str]) {
    let records: Vec<serde_json::Value> = refs
        .iter()
        .map(|os_ref| {
            let hash = stage(handle, "image/png", os_ref.as_bytes(), os_ref).content_hash;
            json!({
                "external_id": os_ref,
                "device_id": "this-phone",
                "size": os_ref.len(),
                "fields": {
                    "blob": hash,
                    "media_type": "image/png",
                    "form": "photo",
                    "taken_at": "2026-11-20T10:15:00.000Z"
                }
            })
        })
        .collect();
    let done = handle
        .command(
            "follow.camera_roll",
            &json!({
                "origin": {"ref": "camera-roll", "label": "Camera roll", "device_id": "this-phone"},
                "records": records,
                "complete": complete
            }),
            &format!("pass-{complete}-{}", refs.len()),
        )
        .expect("follow.camera_roll");
    assert_eq!(
        done.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        done.reason
    );
}

fn review(handle: &Handle) -> String {
    let shown = room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "photos/roll-gone".to_owned(),
            tab: "photos".to_owned(),
            root: true,
            platform: "ios".to_owned(),
            photo_delete_supported: true,
            ..Default::default()
        }),
    )
    .remove(0);
    centraid_screens::room::snapshot::render(shown.room.as_ref().expect("room"))
}

#[test]
fn the_review_lists_only_what_the_platform_said_was_deleted_and_delete_here_or_keep_settles_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let refs: Vec<String> = (0..12).map(|n| format!("lib-{n}")).collect();
    let all: Vec<&str> = refs.iter().map(String::as_str).collect();
    follow_pass(&handle, true, &all);
    assert!(review(&handle).contains("Nothing was deleted on your phone"));

    // A walk that lists only some photographs, complete or not, says nothing about the rest.
    follow_pass(&handle, false, &all[..1]);
    follow_pass(&handle, true, &all[..10]);
    assert!(review(&handle).contains("Nothing was deleted on your phone"));

    // The platform's deletion signal marks the two it names.
    let done = handle
        .command(
            "follow.camera_roll",
            &json!({
                "origin": {"ref": "camera-roll", "label": "Camera roll", "device_id": "this-phone"},
                "records": [],
                "gone": ["lib-10", "lib-11"],
                "complete": false
            }),
            "gone-signal",
        )
        .expect("follow.camera_roll");
    assert_eq!(
        done.status,
        centraid_vault::CommandStatus::Executed,
        "{:?}",
        done.reason
    );
    let listed = review(&handle);
    assert_eq!(listed.matches("row #roll/").count(), 2, "{listed}");

    let id = listed
        .split("row #roll/")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("a listed photo")
        .to_owned();
    let shown = room_call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "photos/roll-gone".to_owned(),
            tab: "photos".to_owned(),
            root: true,
            platform: "ios".to_owned(),
            photo_delete_supported: true,
            ..Default::default()
        }),
    )
    .remove(0);
    let kept = send(&handle, shown.instance, tap(&format!("roll/{id}/keep")));
    assert!(!kept.shown.is_empty());
    assert_eq!(
        review(&handle).matches("row #roll/").count(),
        1,
        "kept leaves the review"
    );

    let left = review(&handle);
    let remaining = left
        .split("row #roll/")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("one photo is left")
        .to_owned();
    assert_ne!(remaining, id);
    let shown = room_call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "photos/roll-gone".to_owned(),
            tab: "photos".to_owned(),
            root: true,
            platform: "ios".to_owned(),
            photo_delete_supported: true,
            ..Default::default()
        }),
    )
    .remove(0);
    send(&handle, shown.instance, tap("roll/delete-all"));
    assert!(trashed(&handle, &remaining));
    assert!(!trashed(&handle, &id), "a kept photo stays");
    let after = review(&handle);
    assert!(
        after.contains("Nothing was deleted on your phone"),
        "a trashed photo is not listed: {after}"
    );
}
