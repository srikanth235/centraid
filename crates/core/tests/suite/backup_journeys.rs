use crate::common;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_media::sealed::PlaintextHash;
use centraid_vault::bytes::BlobStore;
use common::*;
use serde_json::json;
use std::{path::Path, time::Duration};

// The transfer memory budget is shared by the process. Each journey simulates one phone.
static PHONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn phone_budget() -> std::sync::MutexGuard<'static, ()> {
    PHONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn follow(h: &Handle, r: wire::FollowRequest) -> wire::FollowResponse {
    let wire::response::Kind::Follow(v) = ask(h, wire::request::Kind::Follow(r)) else {
        panic!()
    };
    v
}

fn discover(h: &Handle, verb: wire::FollowVerb, ids: &[&str], grant: wire::FollowGrant) {
    let r = follow(
        h,
        wire::FollowRequest {
            verb: verb as i32,
            system: "camera_roll".into(),
            ..Default::default()
        },
    );
    assert_eq!(r.asked, 1, "{r:?}");
    let effect = loop {
        let event = h
            .next_event(Duration::ZERO)
            .unwrap()
            .expect("requested a reader");
        if let Some(wire::event::Kind::Effect(e)) = event.kind
            && matches!(&e.kind,Some(wire::shell_effect::Kind::StoreRead(v)) if v.system=="camera_roll")
        {
            break e;
        }
    };
    let records: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let video = id.starts_with('v');
            let mime = if video {
                "video/quicktime"
            } else {
                "image/jpeg"
            };
            json!({
                "external_id": id, "version_token": "v1",
                "fields": {
                    "media_type": mime, "form": if video { "video" } else { "image" },
                    "taken_at": format!("2026-01-{:02}T10:00:00.000Z",i+1),
                    "width": 640, "height": 480,
                    "paired_roles": [{"role":"original", "os_ref":id, "media_type":mime}]
                }
            })
        })
        .collect();
    let input = json!({
        "origin": {"ref":"camera-roll", "label":"Photos", "cursor":format!("p{}",effect.effect_id)},
        "metadata_only": true, "records": records,
        "complete": grant == wire::FollowGrant::Granted, "has_more": false
    });
    let r = follow(
        h,
        wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "camera_roll".into(),
            ask_id: effect.effect_id,
            grant: grant as i32,
            input_json: input.to_string(),
            ..Default::default()
        },
    );
    assert!(!r.declined, "{}", r.sentence);
}

fn count(h: &Handle) -> usize {
    h.with_vault(|v| Ok(centraid_vault::testdoor::camera_photos(v)?.len()))
        .unwrap()
}

fn data(id: &str) -> Vec<u8> {
    bytes_of(id, 3217)
}

fn run(h: &Handle, mut request: wire::DrainRequest) {
    for _ in 0..24 {
        let d = drain(h, request);
        request.wants_snapshot = false;
        let mut progressed = false;
        for n in &d.need_bytes {
            if d.stopped != wire::DrainStop::Empty as i32
                && (n.source_key.is_empty() || d.stopped == wire::DrainStop::Deadline as i32)
            {
                continue;
            }
            let bytes = data(&n.os_ref);
            let handle = stage(
                h,
                wire::StageBegin {
                    byte_size: n.size,
                    source_key: n.source_key.clone(),
                    version_token: n.version_token.clone(),
                    paired_role: n.paired_role.clone(),
                    stream_lane: n.stream_lane,
                    quantum_bytes: n.quantum_bytes,
                    ..library(&n.media_type, &n.os_ref, &bytes, false)
                },
                &bytes,
            );
            if !n.source_key.is_empty() {
                for tier in ["thumb", "preview"] {
                    let b = bytes_of(&format!("{} {tier}", n.os_ref), 211);
                    stage(
                        h,
                        wire::StageBegin {
                            tier: tier.into(),
                            ..thumb_of(&handle, &b)
                        },
                        &b,
                    );
                }
            }
            progressed = true;
        }
        if !progressed {
            return;
        }
    }
    panic!("repeated requests, imported {}", count(h))
}

fn verify(h: &Handle, ids: &[&str]) {
    assert_eq!(count(h), ids.len(), "imported");
    assert!(status(h).last_snapshot_ms.is_some());
    for id in ids {
        assert!(
            state(h.path())
                .blob_confirmed(&PlaintextHash::of(&data(id)))
                .unwrap(),
            "missing receipt for {id}"
        )
    }
    let wire::response::Kind::CheckBackup(c) = ask(
        h,
        wire::request::Kind::CheckBackup(wire::CheckBackupRequest {
            rule: wire::TransferRule::WifiOnly as i32,
            ..Default::default()
        }),
    ) else {
        panic!()
    };
    assert_eq!(
        c.devices[0].verdict,
        wire::device_check::Verdict::Opens as i32,
        "{:?}",
        c.devices[0]
    );
    assert_eq!(
        (c.devices[0].files_missing, c.devices[0].files_damaged),
        (0, 0)
    );
}

fn recover(g: &Gateway, ids: &[&str]) {
    let fresh = tempfile::tempdir().unwrap();
    let r = restore(fresh.path(), g);
    let h = reopen(Path::new(&r.vaults[0].path));
    run(&h, at_home());
    assert_eq!(count(&h), ids.len());
    for id in ids {
        let b = data(id);
        let hash = hex::encode(blake3::hash(&b).as_bytes());
        let p = h
            .bytes()
            .unwrap()
            .path_of(&hash)
            .unwrap()
            .expect("restored original");
        assert_eq!(std::fs::read(p).unwrap(), b);
    }
}
use wire::{
    FollowGrant::Granted,
    FollowVerb::{Enrol, Trigger},
};
#[test]
fn pair_first_mixed_then_restart_and_add() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    pair(&h, &g);
    run(&h, at_home());
    verify(&h, &[]);
    discover(&h, Enrol, &["a", "b", "v1"], Granted);
    run(&h, at_home());
    verify(&h, &["a", "b", "v1"]);
    drop(h);
    let h = reopen(&dir.path().join("vault.db"));
    discover(&h, Trigger, &["a", "b", "v1", "new"], Granted);
    run(&h, at_home());
    verify(&h, &["a", "b", "v1", "new"]);
    drop(h);
    recover(&g, &["a", "b", "v1", "new"]);
}
#[test]
fn photos_first_then_pair() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    let ids = ["a", "b", "c"];
    discover(&h, Enrol, &ids, Granted);
    run(&h, at_home());
    assert_eq!(
        count(&h),
        ids.len(),
        "Photos must import before a gateway is paired"
    );
    assert!(status(&h).last_snapshot_ms.is_none());
    pair(&h, &g);
    run(&h, at_home());
    verify(&h, &ids);
    drop(h);
    recover(&g, &ids);
}
#[test]
fn empty_then_one_photo_then_repeat() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    discover(&h, Enrol, &[], Granted);
    pair(&h, &g);
    run(&h, at_home());
    verify(&h, &[]);
    for _ in 0..2 {
        discover(&h, Trigger, &["a"], Granted);
        run(&h, at_home());
        verify(&h, &["a"])
    }
}
#[test]
fn cellular_to_wifi() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    pair(&h, &g);
    discover(&h, Enrol, &["a", "v1"], Granted);
    run(
        &h,
        wire::DrainRequest {
            metered: true,
            ..at_home()
        },
    );
    assert!(
        !state(h.path())
            .blob_confirmed(&PlaintextHash::of(&data("a")))
            .unwrap()
    );
    run(&h, at_home());
    verify(&h, &["a", "v1"]);
}

#[test]
fn limited_expand_then_narrow() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    pair(&h, &g);
    discover(&h, Enrol, &["a"], wire::FollowGrant::Limited);
    run(&h, at_home());
    verify(&h, &["a"]);
    discover(&h, Trigger, &["a", "b"], Granted);
    run(&h, at_home());
    verify(&h, &["a", "b"]);
    discover(&h, Trigger, &["a"], wire::FollowGrant::Limited);
    run(&h, at_home());
    verify(&h, &["a", "b"]);
    drop(h);
    recover(&g, &["a", "b"]);
}
#[test]
fn restart_after_discovery_before_first_read() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    pair(&h, &g);
    discover(&h, Enrol, &["a", "b"], Granted);
    assert_eq!(count(&h), 0);
    drop(h);
    let h = reopen(&dir.path().join("vault.db"));
    run(&h, at_home());
    verify(&h, &["a", "b"]);
}
#[test]
fn gateway_offline_when_new_photo_arrives() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    pair(&h, &g);
    discover(&h, Enrol, &["a"], Granted);
    run(&h, at_home());
    verify(&h, &["a"]);
    g.cable().cut();
    discover(&h, Trigger, &["b"], Granted);
    run(&h, at_home());
    assert!(
        !state(h.path())
            .blob_confirmed(&PlaintextHash::of(&data("b")))
            .unwrap()
    );
    assert_eq!(
        count(&h),
        2,
        "a sleeping gateway must not block local import"
    );
    g.cable().mend();
    run(&h, at_home());
    verify(&h, &["a", "b"]);
    drop(h);
    recover(&g, &["a", "b"]);
}
#[test]
fn deny_then_explicitly_reconnect() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    pair(&h, &g);
    discover(&h, Enrol, &[], wire::FollowGrant::Refused);
    assert_eq!(count(&h), 0);
    discover(&h, Enrol, &["a"], Granted);
    run(&h, at_home());
    verify(&h, &["a"]);
}
#[test]
fn manual_only_then_ask() {
    let _budget = phone_budget();
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path());
    pair(&h, &g);
    discover(&h, Enrol, &["a", "b"], Granted);
    let mut request = at_home();
    request.rule = wire::TransferRule::Manual as i32;
    run(&h, request);
    assert!(
        !state(h.path())
            .blob_confirmed(&PlaintextHash::of(&data("a")))
            .unwrap()
    );
    request.asked = true;
    run(&h, request);
    verify(&h, &["a", "b"]);
}
