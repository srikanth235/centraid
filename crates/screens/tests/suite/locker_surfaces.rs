//! What a Locker page shows and what it must not: the wall and the unlocked home are pinned by
//! snapshot; an item draws sealed values masked, expiry alerts name neither item nor field, a
//! new item is never drafted to disk, and no route offers an unencrypted export of the whole.

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_screens::room::snapshot;
use serde_json::json;

use super::room_support::{add_login, command, first, open, passed, phone, tap, text, unlock_wall};
use centraid_vault::commands::locker::field_id_of;

const ITEM: &str = "019a1111-1111-7111-8111-111111111111";
const DATE_FIELD: &str = "019a1111-1111-7111-8111-222222222222";
const SECRET: &str = "never-render-this-secret";

#[test]
fn the_wall_and_the_unlocked_home_are_pinned_and_a_locked_deep_link_lands_on_the_wall() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-surfaces-home");
    handle.locker_unlock().expect("unlock to seed");
    add_login(
        &handle,
        ITEM,
        "GitHub",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    handle.locker_lock().expect("lock");

    let locked = open(&handle, "locker", true);
    let room = locked.room.as_ref().expect("room");
    assert!(room.secure, "a locked Locker is a secure room");
    assert!(room.search.is_none(), "no search while locked");
    snapshot::assert_room("locker_locked", room);

    let deep = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert_eq!(deep.room.as_ref().unwrap().key, "locker");
    assert!(deep.room.as_ref().unwrap().secure);
    assert!(deep.room.as_ref().unwrap().search.is_none());

    let wall = open(&handle, "locker", true);
    let unlocked = unlock_wall(&handle, &wall, passed());
    assert!(unlocked.room.as_ref().unwrap().secure);
    snapshot::assert_room("locker_unlocked", unlocked.room.as_ref().unwrap());
    let all = text(&first(tap(&handle, unlocked.instance, "tile/all")));
    assert!(all.contains("GitHub"));
    assert!(!all.contains("Share"), "Locker offers no Share");
}

#[test]
fn an_item_draws_sealed_values_masked_and_expiry_alerts_never_name_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-surfaces-item");
    handle.locker_unlock().expect("unlock");
    let (ciphertext, key_id) = handle
        .locker_seal_field(&field_id_of(ITEM, "password"), SECRET)
        .expect("seal");
    command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": ITEM,
            "type": "login",
            "title": "GitHub",
            "fields": [
                { "field_key": "username", "label": "Username", "kind": "text", "value": "srikanth" },
                { "field_id": field_id_of(ITEM, "password"), "field_key": "password", "label": "Password", "kind": "sealed", "value": ciphertext, "key_id": key_id },
                { "field_id": DATE_FIELD, "label": "Passport renewal", "kind": "date", "value": "2027-01-15" }
            ]
        }),
        "seed-surfaces-item",
    );
    command(
        &handle,
        "reminder.add",
        json!({ "entity_id": ITEM, "field_id": DATE_FIELD, "offset_min": 1440 }),
        "seed-surfaces-reminder",
    );

    let detail = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert!(detail.room.as_ref().unwrap().secure);
    let drawn = text(&detail);
    assert!(drawn.contains("srikanth"));
    assert!(drawn.contains("sealed"));
    assert!(!drawn.contains(SECRET), "a sealed value never renders");
    assert!(!drawn.contains(&ciphertext), "the ciphertext never renders");
    assert!(!drawn.contains("Share"));

    let retype = open(&handle, &format!("locker/item/{ITEM}/type"), true);
    assert!(retype.room.as_ref().unwrap().secure);
    tap(&handle, retype.instance, "type/card");
    let after = text(&open(&handle, &format!("locker/item/{ITEM}"), true));
    assert!(after.contains("Card"));
    assert!(
        after.contains("srikanth"),
        "a field survives a change of type"
    );

    let alerts = open(&handle, "locker/alerts", true);
    assert!(alerts.room.as_ref().unwrap().secure);
    let drawn = text(&alerts);
    assert!(drawn.contains("An item in Locker expires soon"), "{drawn}");
    assert!(!drawn.contains("GitHub"), "an alert never names the item");
    assert!(
        !drawn.contains("Passport renewal"),
        "an alert never names the field"
    );
    assert!(drawn.contains("Snooze"));
}

#[test]
fn a_new_item_is_never_drafted_to_disk_and_there_is_no_whole_locker_export_route() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-surfaces-draft");
    handle.locker_unlock().expect("unlock");

    let form = open(&handle, "locker/new", true);
    assert!(form.room.as_ref().unwrap().secure);
    super::room_support::change_text(&handle, form.instance, "field/title", "Secret");
    assert!(
        handle
            .device()
            .expect("device")
            .list("draft.")
            .expect("keys")
            .is_empty(),
        "Locker never writes a draft to disk"
    );

    let export = handle.call(&wire::Request {
        kind: Some(wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                key: "locker/export".to_owned(),
                tab: "home".to_owned(),
                root: true,
                ..Default::default()
            })),
        })),
    });
    assert!(
        export.is_err(),
        "there is no Locker export route to land on"
    );
}
