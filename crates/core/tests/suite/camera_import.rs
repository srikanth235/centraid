use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_vault::backup::state::opens_on_this_thread;
use serde_json::json;

use crate::common::*;

const PAGE: usize = 500;

fn follow(handle: &Handle, request: wire::FollowRequest) -> wire::FollowResponse {
    let wire::response::Kind::Follow(answer) = ask(handle, wire::request::Kind::Follow(request))
    else {
        panic!("a follow answer")
    };
    answer
}

fn camera_read(handle: &Handle) -> u64 {
    loop {
        let event = handle
            .next_event(Duration::ZERO)
            .expect("the event queue reads")
            .expect("a camera roll read was asked");
        if let Some(wire::event::Kind::Effect(effect)) = event.kind
            && matches!(&effect.kind, Some(wire::shell_effect::Kind::StoreRead(read)) if read.system == "camera_roll")
        {
            return effect.effect_id;
        }
    }
}

fn discover(handle: &Handle, photos: usize) {
    let asked = follow(
        handle,
        wire::FollowRequest {
            verb: wire::FollowVerb::Enrol as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    );
    assert_eq!(asked.asked, 1, "{asked:?}");
    for start in (0..photos).step_by(PAGE) {
        let end = (start + PAGE).min(photos);
        let records: Vec<_> = (start..end)
            .map(|n| {
                let id = format!("photo-{n:05}");
                json!({"external_id": id, "version_token": "v1", "fields": {
                    "media_type": "image/jpeg", "form": "image",
                    "taken_at": format!("2026-01-01T{:02}:{:02}:00.000Z", n / 60 % 24, n % 60),
                    "width": 640, "height": 480,
                    "paired_roles": [{"role": "original", "os_ref": id, "media_type": "image/jpeg"}]
                }})
            })
            .collect();
        let answer = follow(
            handle,
            wire::FollowRequest {
                verb: wire::FollowVerb::Pass as i32,
                system: "camera_roll".to_owned(),
                ask_id: camera_read(handle),
                grant: wire::FollowGrant::Granted as i32,
                input_json: json!({
                    "origin": {"ref": "camera-roll", "label": "Photos", "cursor": format!("p{end}")},
                    "metadata_only": true, "records": records,
                    "complete": end == photos, "has_more": end < photos
                })
                .to_string(),
                ..Default::default()
            },
        );
        assert!(!answer.declined, "{}", answer.sentence);
    }
}

fn import_one(handle: &Handle) {
    let answer = drain(handle, at_home());
    let need = answer.need_bytes.first().expect("a photo is asked for");
    assert!(!need.derivatives_only, "{need:?}");
    let bytes = bytes_of(&need.os_ref, 3217);
    let original = stage(
        handle,
        wire::StageBegin {
            byte_size: bytes.len() as u64,
            source_key: need.source_key.clone(),
            version_token: need.version_token.clone(),
            paired_role: need.paired_role.clone(),
            stream_lane: need.stream_lane,
            quantum_bytes: need.quantum_bytes,
            ..library(&need.media_type, &need.os_ref, &bytes, false)
        },
        &bytes,
    );
    for tier in ["thumb", "preview"] {
        let jpeg = bytes_of(&format!("{} {tier}", need.os_ref), 211);
        stage(
            handle,
            wire::StageBegin {
                tier: tier.to_owned(),
                ..thumb_of(&original, &jpeg)
            },
            &jpeg,
        );
    }
}

/// Ledger opens of each of four photos, and of one follow status read, on a library of `photos`.
fn ledger_opens(photos: usize) -> (Vec<usize>, usize) {
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    discover(&phone, photos);
    let per_photo = (0..4)
        .map(|_| {
            let before = opens_on_this_thread();
            import_one(&phone);
            opens_on_this_thread() - before
        })
        .collect();
    let landed = phone
        .with_vault(|vault| Ok(centraid_vault::testdoor::camera_photos(vault)?.len()))
        .expect("the photos read");
    assert_eq!(landed, 4);
    let before = opens_on_this_thread();
    let status = follow(
        &phone,
        wire::FollowRequest {
            verb: wire::FollowVerb::Status as i32,
            system: "camera_roll".to_owned(),
            ..Default::default()
        },
    );
    assert!(status.status.is_some());
    (per_photo, opens_on_this_thread() - before)
}

#[test]
fn a_photo_costs_the_same_few_ledger_opens_on_a_small_and_a_large_library() {
    let small = ledger_opens(200);
    let large = ledger_opens(2_000);
    assert_eq!(small, large);
    assert_eq!(small.1, 0, "a status read opens no ledger");
    for opens in small.0 {
        assert!(opens <= 24, "one photo opened the ledger {opens} times");
    }
}
