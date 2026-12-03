mod common;
use centraid_core::Handle;
use centraid_vault::backup::files::measurements::{CHUNK_QUERIES, INVENTORY, missing_photos};
use common::*;
use serde_json::json;
use std::sync::atomic::Ordering::Relaxed;

fn reset() {
    INVENTORY.store(0, Relaxed);
    CHUNK_QUERIES.store(0, Relaxed);
}
fn assert_no_scan(label: &str) {
    assert_eq!(INVENTORY.load(Relaxed), 0, "{label} enumerated vault media");
    assert_eq!(
        CHUNK_QUERIES.load(Relaxed),
        0,
        "{label} queried individual chunk lists"
    );
}
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn measure(p: &Handle) {
    reset();
    status(p);
    assert_no_scan("status");
    drain(p, at_home());
    assert_no_scan("unchanged pass");
    command(
        p,
        "note.create",
        &json!({"title":"only note","body":"edited","format":"plain"}),
        "note",
    );
    reset();
    drain(p, at_home());
    assert_no_scan("note only");
}

#[test]
fn routine_work() {
    let _serial = SERIAL.lock().expect("measurement");
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    for i in 0..128 {
        let id = format!("photo-{i}");
        followed_library_photo(&p, &id, "image/jpeg", id.as_bytes());
    }
    pair(&p, &g);
    for _ in 0..5 {
        let out = drain(&p, at_home());
        if out.need_bytes.is_empty() {
            break;
        }
        for n in out.need_bytes {
            let id = n.os_ref;
            stage(
                &p,
                library("image/jpeg", &id, id.as_bytes(), false),
                id.as_bytes(),
            );
        }
    }
    assert_eq!(status(&p).content_confirmed, 128);
    measure(&p);
}

#[test]
#[ignore = "large first inventory and local gateway"]
fn large_catalog_without_local_payloads() {
    let _serial = SERIAL.lock().expect("measurement");
    let g = gateway();
    let dir = tempfile::tempdir().unwrap();
    let p = phone(dir.path());
    p.with_vault(|vault| Ok(missing_photos(vault, 90000)?))
        .expect("library");
    pair(&p, &g);
    reset();
    drain(&p, at_home());
    assert!(INVENTORY.load(Relaxed) >= 90000);
    assert!(g.writer(&vault_id()).1.is_some());
    assert_eq!(status(&p).content_total, 90000);
    measure(&p);
}
