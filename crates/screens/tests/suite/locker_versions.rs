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

fn facts(shown: &wire::RoomShown) -> Vec<&wire::RoomFact> {
    fn walk<'a>(blocks: &'a [wire::RoomBlock], found: &mut Vec<&'a wire::RoomFact>) {
        for block in blocks {
            match &block.kind {
                Some(wire::room_block::Kind::Facts(facts)) => found.extend(&facts.facts),
                Some(wire::room_block::Kind::Section(section)) => walk(&section.blocks, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(blocks(shown), &mut found);
    found
}

#[test]
fn an_earlier_versions_secret_is_a_masked_line_never_an_empty_card() {
    let (_dir, handle) = seeded();
    let preview = open(&handle, &format!("locker/item/{ITEM}/versions/1"), false);
    let fact = facts(&preview)
        .into_iter()
        .find(|fact| fact.label == "Password")
        .expect("the earlier password's line");
    assert!(fact.sealed && fact.value == "••••••••", "{fact:?}");
    assert!(fact.changed && fact.note == "Changed since", "{fact:?}");
    assert!(!fact.reveal_selector_id.is_empty(), "{fact:?}");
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
    assert_eq!(
        preview
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref())
            .map(|header| header.subtitle.as_str()),
        Some("Read only"),
        "{rendered}"
    );
    let otp = facts(&preview)
        .into_iter()
        .find(|fact| fact.label == "One-time code")
        .expect("the one-time code fact");
    assert!(
        otp.sealed && !otp.value.is_empty(),
        "a masked value, not an empty card"
    );
}

fn rows(shown: &wire::RoomShown) -> Vec<&wire::RoomRow> {
    fn walk<'a>(blocks: &'a [wire::RoomBlock], found: &mut Vec<&'a wire::RoomRow>) {
        for block in blocks {
            match &block.kind {
                Some(wire::room_block::Kind::Row(row)) => found.push(row),
                Some(wire::room_block::Kind::Section(section)) => walk(&section.blocks, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(blocks(shown), &mut found);
    found
}

fn back_label(shown: &wire::RoomShown) -> Option<String> {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .map(|back| back.label.clone())
}

#[test]
fn the_current_and_earlier_rows_read_strongly_and_the_earlier_one_restores() {
    let (_dir, handle) = seeded();
    let versions = open(&handle, &format!("locker/item/{ITEM}/versions"), false);
    let listed = rows(&versions);
    assert_eq!(listed.len(), 2, "{}", text(&versions));
    assert!(
        listed.iter().all(|row| row.title_strong),
        "{}",
        text(&versions)
    );
    assert_eq!(listed[0].title, "Changed the password");
    assert_eq!(listed[0].meta, "Current version");
    assert_eq!(listed[1].title, "Added the item");
    assert!(
        listed.iter().all(|row| !row.trailing.contains("Restore")),
        "{}",
        text(&versions)
    );
}

#[test]
fn an_earlier_versions_value_stays_masked_in_every_row_and_in_the_whole_page() {
    let (_dir, handle) = seeded();
    let versions = open(&handle, &format!("locker/item/{ITEM}/versions"), false);
    let rendered = format!("{versions:?}");
    for secret in ["first-password", "second-password", "JBSWY3DPEHPK3PXP"] {
        assert!(!rendered.contains(secret), "{secret} leaked");
    }
    let preview = open(&handle, &format!("locker/item/{ITEM}/versions/1"), false);
    let rendered = format!("{preview:?}");
    for secret in ["first-password", "second-password", "JBSWY3DPEHPK3PXP"] {
        assert!(!rendered.contains(secret), "{secret} leaked");
    }
    assert!(
        rendered.contains("••••••••"),
        "a masked line stands where the value would be"
    );
}

#[test]
fn the_back_label_names_the_item_while_unlocked() {
    let (_dir, handle) = seeded();
    let versions = open(&handle, &format!("locker/item/{ITEM}/versions"), false);
    assert_eq!(back_label(&versions).as_deref(), Some("GitHub"));
}

#[test]
fn locked_the_versions_route_lands_on_the_wall_and_reads_nothing_of_the_item() {
    let (_dir, handle) = seeded();
    handle.locker_lock().expect("lock");
    let landed = open(&handle, &format!("locker/item/{ITEM}/versions"), false);
    let room = landed.room.as_ref().expect("room");
    assert_eq!(room.key, "locker", "the wall, not the versions page");
    assert!(room.secure);
    let rendered = format!("{landed:?}");
    for word in ["GitHub", "first-password", "second-password", "Restore"] {
        assert!(!rendered.contains(word), "{word} shown while locked");
    }
    assert_ne!(back_label(&landed).as_deref(), Some("GitHub"));
}

#[test]
fn the_earlier_version_page_closes_on_a_ruled_foot_with_one_restore() {
    let (_dir, handle) = seeded();
    let preview = open(&handle, &format!("locker/item/{ITEM}/versions/1"), false);
    let room = preview.room.as_ref().expect("room");
    assert!(
        room.action_bar.is_none(),
        "the foot is pills, not an icon bar"
    );
    let foot = blocks(&preview)
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) if section.pinned => Some(section),
            _ => None,
        })
        .expect("a pinned foot");
    assert!(foot.ruled, "a hairline above the foot");
    let Some(wire::room_block::Kind::Actions(pills)) = foot.blocks[1].kind.as_ref() else {
        panic!("the foot holds the pills: {foot:?}");
    };
    let labels: Vec<(&str, bool)> = pills
        .actions
        .iter()
        .map(|action| (action.label.as_str(), action.primary))
        .collect();
    assert_eq!(labels, [("Restore", true)], "{}", text(&preview));
    assert!(!pills.stacked && !pills.keys);
}
