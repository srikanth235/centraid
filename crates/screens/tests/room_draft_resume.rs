use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle, device::DeviceStore as _};
use centraid_screens::room::{RoomRuntime, shell, snapshot};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";

fn fresh_handle() -> (tempfile::TempDir, Handle) {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let handle = Core::open(CoreConfig::new(dir.path().join("vault.db")).with_seed(seed, 0))
        .expect("Core opens");
    handle.attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
    (dir, handle)
}

fn open_home(handle: &Handle) -> wire::RoomResponse {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: "home".to_owned(),
                    tab: "home".to_owned(),
                    root: true,
                    ..Default::default()
                })),
            })),
        })
        .expect("Home open is answered")
        .kind
        .expect("response kind exists");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected RoomResponse, got {response:?}")
    };
    response
}

fn tap(handle: &Handle, instance: u64, selector: &str) -> wire::RoomResponse {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: selector.to_owned(),
                        })),
                    }),
                })),
            })),
        })
        .expect("room tap is answered")
        .kind
        .expect("response kind exists");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected RoomResponse, got {response:?}")
    };
    response
}

fn seed_draft(handle: &Handle, kind: &str, record: serde_json::Value) {
    let key = format!("draft.{}.{}", handle.device_vault_id(), kind);
    handle
        .device()
        .expect("device store opens")
        .put_core_owned(&key, &record.to_string())
        .expect("Core-owned draft can be seeded");
}

fn seed_legacy_device_value(handle: &Handle, key: &str, value: &str) {
    centraid_core::device::DirStore::open(handle.path().with_file_name("vault.db.device"))
        .expect("raw test store opens")
        .put(key, value)
        .expect("legacy test value is stored");
}

#[test]
fn cold_home_opens_the_newest_valid_editor_and_later_home_stays_home() {
    let (_dir, handle) = fresh_handle();
    seed_legacy_device_value(&handle, "welcome.seen", "1");
    seed_draft(
        &handle,
        "person",
        json!({
            "v": 1,
            "kind": "person",
            "fields": {"name": "Older draft"},
            "saved_at": 100
        }),
    );
    seed_draft(
        &handle,
        "notebook",
        json!({
            "v": 1,
            "kind": "notebook",
            "fields": {"name": "Resume this notebook"},
            "saved_at": 200
        }),
    );
    seed_draft(
        &handle,
        "checkpoint",
        json!({
            "v": 1,
            "kind": "checkpoint",
            "fields": {"amount_minor": 1000},
            "saved_at": 300
        }),
    );

    let opened = open_home(&handle);
    assert_eq!(
        opened.shown.len(),
        2,
        "Home then its resumed editor are ordered"
    );
    assert_eq!(
        opened.shown[0].transition,
        wire::RoomTransition::Replace as i32
    );
    assert_eq!(opened.shown[0].room.as_ref().unwrap().key, "home");
    assert_eq!(
        opened.shown[1].transition,
        wire::RoomTransition::Push as i32
    );
    assert_eq!(
        opened.shown[1].room.as_ref().unwrap().key,
        "notes/notebooks/new"
    );
    assert!(
        snapshot::render(opened.shown[1].room.as_ref().unwrap()).contains("Resume this notebook")
    );

    let later_home = open_home(&handle);
    assert_eq!(later_home.shown.len(), 1);
    assert_eq!(later_home.shown[0].room.as_ref().unwrap().key, "home");
}

#[test]
fn cold_home_resumes_the_explicit_save_new_calendar_form() {
    let (_dir, handle) = fresh_handle();
    seed_legacy_device_value(&handle, "welcome.seen", "1");
    seed_draft(
        &handle,
        "calendar",
        json!({
            "v": 1,
            "kind": "calendar",
            "fields": {
                "route": "calendar/calendars/new",
                "title": "Travel",
                "color": "petrol"
            },
            "saved_at": 100
        }),
    );

    let opened = open_home(&handle);
    assert_eq!(opened.shown.len(), 2);
    let editor = opened.shown[1].room.as_ref().unwrap();
    assert_eq!(editor.key, "calendar/calendars/new");
    let rendered = snapshot::render(editor);
    assert!(rendered.contains("Travel"), "{rendered}");
}

#[test]
fn malformed_and_locker_drafts_do_not_open_an_editor_or_expose_secret_text() {
    let (_dir, handle) = fresh_handle();
    let vault = handle.device_vault_id();
    seed_legacy_device_value(&handle, "welcome.seen", "1");
    seed_legacy_device_value(&handle, &format!("draft.{vault}.person"), "not-json");
    // Simulate an old or corrupt device store that predates the trusted write guard. The cold
    // resume catalog still must never discover a Locker route or expose its contents.
    seed_legacy_device_value(
        &handle,
        &format!("draft.{vault}.locker_item"),
        &json!({
            "v": 1,
            "kind": "locker_item",
            "fields": {"password": "must never render"},
            "saved_at": 999
        })
        .to_string(),
    );

    let opened = open_home(&handle);
    assert_eq!(opened.shown.len(), 1, "invalid drafts are ignored");
    let home = opened.shown[0].room.as_ref().unwrap();
    assert_eq!(home.key, "home");
    assert!(!snapshot::render(home).contains("must never render"));
}

#[test]
fn welcome_defers_resume_until_home_is_shown() {
    let (_dir, handle) = fresh_handle();
    seed_draft(
        &handle,
        "person",
        json!({
            "v": 1,
            "kind": "person",
            "fields": {"name": "Welcome draft"},
            "saved_at": 100
        }),
    );

    let welcome = open_home(&handle);
    assert_eq!(welcome.shown.len(), 1);
    let welcome_room = welcome.shown[0].room.as_ref().unwrap();
    assert_eq!(welcome_room.key, "welcome");
    assert_eq!(
        welcome.shown[0].transition,
        wire::RoomTransition::Replace as i32
    );

    let home_and_editor = tap(&handle, welcome.shown[0].instance, "welcome/start");
    assert_eq!(home_and_editor.shown.len(), 2);
    assert_eq!(home_and_editor.shown[0].room.as_ref().unwrap().key, "home");
    assert_eq!(
        home_and_editor.shown[1].room.as_ref().unwrap().key,
        "people/new"
    );
    assert!(
        snapshot::render(home_and_editor.shown[1].room.as_ref().unwrap()).contains("Welcome draft")
    );
}
