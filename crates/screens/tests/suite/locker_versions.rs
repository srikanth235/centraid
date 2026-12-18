//! Locker's earlier versions: one row each with nothing drawn after it, and a preview that lists the
//! fields in the order the item has them.

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{command, open, passed, phone, text, unlock_wall};

const ITEM: &str = "019a1111-1111-7111-8111-222222222222";

fn seeded() -> (tempfile::TempDir, centraid_core::Handle) {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-versions");
    handle.locker_unlock().expect("unlock to seed");
    let seal = |key: &str, secret: &str| {
        handle
            .locker_seal_field(&field_id_of(ITEM, key), secret)
            .expect("seal")
    };
    let (password, password_key) = seal("password", "first-password");
    let (otp, otp_key) = seal("otp_seed", "JBSWY3DPEHPK3PXP");
    command(
        &handle,
        "locker.add_item",
        json!({
            "item_id": ITEM,
            "type": "login",
            "title": "GitHub",
            "fields": [
                { "field_id": field_id_of(ITEM, "username"), "field_key": "username",
                  "label": "Username", "kind": "text", "value": "ada@example.com" },
                { "field_id": field_id_of(ITEM, "password"), "field_key": "password",
                  "label": "Password", "kind": "sealed", "value": password, "key_id": password_key },
                { "field_id": field_id_of(ITEM, "otp_seed"), "field_key": "otp_seed",
                  "label": "One-time code", "kind": "otp", "value": otp, "key_id": otp_key }
            ]
        }),
        "seed-versions",
    );
    let (changed, changed_key) = seal("password", "second-password");
    command(
        &handle,
        "locker.set_field",
        json!({
            "item_id": ITEM,
            "field_id": field_id_of(ITEM, "password"),
            "field_key": "password",
            "label": "Password",
            "kind": "sealed",
            "changed": true,
            "value": changed,
            "key_id": changed_key
        }),
        "change-password",
    );
    handle.locker_lock().expect("lock");
    let wall = open(&handle, "locker", true);
    let _home = unlock_wall(&handle, &wall, passed());
    (dir, handle)
}

fn blocks(shown: &wire::RoomShown) -> &[wire::RoomBlock] {
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    &ready.blocks
}

#[test]
fn an_earlier_versions_secret_is_a_masked_line_never_an_empty_card() {
    let (_dir, handle) = seeded();
    let versions = open(&handle, &format!("locker/item/{ITEM}/versions"), false);
    let fact = blocks(&versions)
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) => {
                section.blocks.iter().find_map(|inner| match &inner.kind {
                    Some(wire::room_block::Kind::Facts(facts)) => facts.facts.first(),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("the earlier password's line");
    assert_eq!(fact.label, "Password", "{}", text(&versions));
    assert!(fact.sealed && fact.value == "••••••••", "{fact:?}");
}

#[test]
fn an_earlier_version_previews_its_fields_in_the_items_order_and_masks_each_secret() {
    let (_dir, handle) = seeded();
    let seq = 1;
    let preview = open(
        &handle,
        &format!("locker/item/{ITEM}/versions/{seq}"),
        false,
    );
    let rendered = text(&preview);
    let at = |label: &str| {
        rendered
            .find(label)
            .unwrap_or_else(|| panic!("{label}: {rendered}"))
    };
    assert!(
        at("Username") < at("Password") && at("Password") < at("One-time code"),
        "{rendered}"
    );
    assert!(!rendered.contains("JBSWY3DPEHPK3PXP") && !rendered.contains("first-password"));
    let otp = blocks(&preview)
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) => {
                section.blocks.iter().find_map(|inner| match &inner.kind {
                    Some(wire::room_block::Kind::Facts(facts)) => Some(facts),
                    _ => None,
                })
            }
            _ => None,
        })
        .and_then(|facts| {
            facts
                .facts
                .iter()
                .find(|fact| fact.label == "One-time code")
        })
        .expect("the one-time code fact");
    assert!(
        otp.sealed && !otp.value.is_empty(),
        "a masked value, not an empty card"
    );
}
