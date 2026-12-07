//! Ruling 29: a new item the member started and never saved survives the app being killed. A cold
//! Home opens the newest valid draft's editor; a later Home stays Home; a corrupt or Locker draft
//! opens nothing and shows nothing; the welcome waits for Home before it resumes.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::device::DeviceStore as _;
use serde_json::json;

use super::promise_support::{bare_phone, call, rendered, send_all, tap};

fn fresh_handle() -> (tempfile::TempDir, Handle) {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let handle = bare_phone(dir.path(), "draft-resume");
    centraid_screens::attach(&handle);
    (dir, handle)
}

fn open_home(handle: &Handle) -> wire::RoomResponse {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "home".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
}

fn seed_draft(handle: &Handle, kind: &str, record: serde_json::Value) {
    let key = format!("draft.{}.{}", handle.device_vault_id(), kind);
    handle
        .device()
        .expect("the device store opens")
        .put_core_owned(&key, &record.to_string())
        .expect("a Core-owned draft is seeded");
}

fn seed_raw_device_value(handle: &Handle, key: &str, value: &str) {
    centraid_core::device::DirStore::open(handle.path().with_file_name("vault.db.device"))
        .expect("the raw store opens")
        .put(key, value)
        .expect("the raw value is stored");
}

fn room_key(response: &wire::RoomResponse, at: usize) -> &str {
    &response.shown[at].room.as_ref().expect("a room").key
}

#[test]
fn a_cold_home_opens_the_newest_valid_editor_and_a_later_home_stays_home() {
    let (_dir, handle) = fresh_handle();
    seed_raw_device_value(&handle, "welcome.seen", "1");
    seed_draft(
        &handle,
        "person",
        json!({"v": 1, "kind": "person", "fields": {"name": "Older draft"}, "saved_at": 100}),
    );
    seed_draft(
        &handle,
        "notebook",
        json!({"v": 1, "kind": "notebook", "fields": {"name": "Resume this notebook"}, "saved_at": 200}),
    );
    seed_draft(
        &handle,
        "checkpoint",
        json!({"v": 1, "kind": "checkpoint", "fields": {"amount_minor": 1000}, "saved_at": 300}),
    );

    let opened = open_home(&handle);
    assert_eq!(
        opened.shown.len(),
        2,
        "Home then its resumed editor, in order"
    );
    assert_eq!(
        opened.shown[0].transition,
        wire::RoomTransition::Replace as i32
    );
    assert_eq!(room_key(&opened, 0), "home");
    assert_eq!(
        opened.shown[1].transition,
        wire::RoomTransition::Push as i32
    );
    assert_eq!(room_key(&opened, 1), "notes/notebooks/new");
    assert!(rendered(&opened.shown[1]).contains("Resume this notebook"));

    let later_home = open_home(&handle);
    assert_eq!(later_home.shown.len(), 1);
    assert_eq!(room_key(&later_home, 0), "home");
}

#[test]
fn a_cold_home_resumes_the_explicit_save_new_calendar_form() {
    let (_dir, handle) = fresh_handle();
    seed_raw_device_value(&handle, "welcome.seen", "1");
    seed_draft(
        &handle,
        "calendar",
        json!({
            "v": 1,
            "kind": "calendar",
            "fields": {"route": "calendar/calendars/new", "title": "Travel", "color": "petrol"},
            "saved_at": 100
        }),
    );

    let opened = open_home(&handle);
    assert_eq!(opened.shown.len(), 2);
    assert_eq!(room_key(&opened, 1), "calendar/calendars/new");
    let text = rendered(&opened.shown[1]);
    assert!(text.contains("Travel"), "{text}");
}

#[test]
fn a_malformed_or_locker_draft_opens_no_editor_and_shows_no_secret() {
    let (_dir, handle) = fresh_handle();
    let vault = handle.device_vault_id();
    seed_raw_device_value(&handle, "welcome.seen", "1");
    seed_raw_device_value(&handle, &format!("draft.{vault}.person"), "not-json");
    seed_raw_device_value(
        &handle,
        &format!("draft.{vault}.locker_item"),
        &json!({"v": 1, "kind": "locker_item", "fields": {"password": "must never render"}, "saved_at": 999})
            .to_string(),
    );

    let opened = open_home(&handle);
    assert_eq!(opened.shown.len(), 1, "invalid drafts are ignored");
    assert_eq!(room_key(&opened, 0), "home");
    assert!(!rendered(&opened.shown[0]).contains("must never render"));
}

#[test]
fn the_welcome_defers_the_resume_until_home_is_shown() {
    let (_dir, handle) = fresh_handle();
    seed_draft(
        &handle,
        "person",
        json!({"v": 1, "kind": "person", "fields": {"name": "Welcome draft"}, "saved_at": 100}),
    );

    let welcome = open_home(&handle);
    assert_eq!(welcome.shown.len(), 1);
    assert_eq!(room_key(&welcome, 0), "welcome");
    assert_eq!(
        welcome.shown[0].transition,
        wire::RoomTransition::Replace as i32
    );

    let resumed = send_all(&handle, welcome.shown[0].instance, tap("welcome/start"));
    assert_eq!(resumed.shown.len(), 2);
    assert_eq!(room_key(&resumed, 0), "home");
    assert_eq!(room_key(&resumed, 1), "people/new");
    assert!(rendered(&resumed.shown[1]).contains("Welcome draft"));
}
