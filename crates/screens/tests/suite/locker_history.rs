//! A password's earlier values: shown only after a fresh owner check, wiped when Locker is
//! covered, left, or backgrounded, and never offered from a full-version preview.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::entity::EARLIER_VERSIONS;
use centraid_domain::read::Args;
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

use super::room_support::{
    background, cancels_owner_prompt, command, first, foreground, key_of, open, owner_answer,
    owner_prompt, passed, phone, reader, room_call, tap, text,
};

const ITEM: &str = "019a7711-1111-7111-8111-000000000101";
const OLD: &str = "HISTORICAL-SECRET-OLD-4x9p";
const NEW: &str = "HISTORICAL-SECRET-NEW-7k2m";

fn field() -> String {
    field_id_of(ITEM, "password")
}

fn seeded(dir: &std::path::Path, ids: &str) -> (Handle, i64) {
    let handle = phone(dir, ids);
    handle.locker_unlock().expect("unlock to seed");
    super::room_support::add_login(&handle, ITEM, "History mailbox", &field(), OLD);
    let (ciphertext, key_id) = handle
        .locker_seal_field(&field(), NEW)
        .expect("seal the new value");
    command(
        &handle,
        "locker.set_field",
        json!({
            "item_id": ITEM,
            "field_id": field(),
            "field_key": "password",
            "label": "Password",
            "kind": "sealed",
            "changed": true,
            "value": ciphertext,
            "key_id": key_id
        }),
        "locker-history-update",
    );
    let seq = reader(&handle)
        .run(&EARLIER_VERSIONS, &Args::new().text("id", ITEM))
        .expect("earlier versions")
        .rows
        .first()
        .expect("a historical revision")
        .seq;
    (handle, seq)
}

fn versions_key() -> String {
    format!("locker/item/{ITEM}/versions")
}

#[test]
fn earlier_and_live_values_are_masked_once_covered_and_a_preview_never_offers_a_reveal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, seq) = seeded(dir.path(), "locker-history-masks");
    let field = field();

    let detail = open(&handle, &format!("locker/item/{ITEM}"), true);
    let live = first(tap(
        &handle,
        detail.instance,
        &format!("field/{field}/reveal"),
    ));
    assert!(text(&live).contains(NEW));

    let versions = open(&handle, &versions_key(), false);
    assert!(
        !text(&versions).contains(NEW),
        "covering the item masks its live reveal"
    );
    let back = first(tap(&handle, versions.instance, "back"));
    assert!(!text(&back).contains(NEW), "coming back stays masked");

    let versions = open(&handle, &versions_key(), false);
    let listed = text(&versions);
    assert!(listed.contains("Password changed"), "{listed}");
    assert!(
        !listed.contains(OLD),
        "an earlier value is not listed in the clear"
    );
    let ask = tap(
        &handle,
        versions.instance,
        &format!("history/{seq}/{field}/reveal"),
    );
    let effect = owner_prompt(&ask).expect("an earlier secret asks for a fresh owner check");
    let shown = owner_answer(&handle, versions.instance, effect, passed());
    assert!(text(&first(shown.clone())).contains(OLD));
    assert!(
        !format!("{shown:?}").contains(NEW),
        "the live value stays out of the history"
    );

    let preview = first(tap(&handle, versions.instance, &format!("rev/{seq}")));
    let preview_text = text(&preview);
    assert!(!preview_text.contains(OLD));
    assert!(!preview_text.contains(NEW));
    assert!(!preview_text.contains("Reveal"));
    let Some(wire::room::State::Ready(ready)) = preview.room.as_ref().unwrap().state.as_ref()
    else {
        panic!("the preview is ready");
    };
    for block in &ready.blocks {
        if let Some(wire::room_block::Kind::Section(section)) = block.kind.as_ref() {
            for inner in &section.blocks {
                if let Some(wire::room_block::Kind::Facts(facts)) = inner.kind.as_ref() {
                    assert!(
                        facts
                            .facts
                            .iter()
                            .all(|fact| fact.reveal_selector_id.is_empty()),
                        "a full-version preview carries no reveal action"
                    );
                }
            }
        }
    }

    let list = first(tap(&handle, preview.instance, "back"));
    assert!(
        !text(&list).contains(OLD),
        "leaving the preview masks the earlier value"
    );
    let detail = first(tap(&handle, list.instance, "back"));
    assert!(!text(&detail).contains(NEW));

    let again = first(tap(
        &handle,
        detail.instance,
        &format!("field/{field}/reveal"),
    ));
    assert!(text(&again).contains(NEW));
    open(&handle, "chat", true);
    open(&handle, "home", true);
    let after_tab = open(&handle, &format!("locker/item/{ITEM}"), false);
    assert!(
        !text(&after_tab).contains(NEW),
        "another tab masks the reveal"
    );

    first(tap(
        &handle,
        after_tab.instance,
        &format!("field/{field}/reveal"),
    ));
    let backgrounded = background(&handle);
    assert!(
        backgrounded
            .shown
            .iter()
            .any(|shown| { key_of(shown) == "locker" && !text(shown).contains(NEW) })
    );
    foreground(&handle);
    handle
        .locker_unlock()
        .expect("a fresh unlock after background");
    let reopened = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert!(!text(&reopened).contains(NEW));
}

#[test]
fn leaving_with_an_earlier_value_prompt_pending_cancels_it_and_ignores_its_late_success() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, seq) = seeded(dir.path(), "locker-history-cover");
    let detail = open(&handle, &format!("locker/item/{ITEM}"), true);
    let versions = open(&handle, &versions_key(), false);
    let prompt = tap(
        &handle,
        versions.instance,
        &format!("history/{seq}/{}/reveal", field()),
    );
    let pending = owner_prompt(&prompt).expect("owner prompt");

    let covered = room_call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: format!("locker/item/{ITEM}/versions/{seq}"),
            tab: "home".to_owned(),
            root: false,
            ..Default::default()
        }),
    );
    assert!(
        cancels_owner_prompt(&covered, pending),
        "covering the list cancels the prompt"
    );
    let late = owner_answer(&handle, versions.instance, pending, passed());
    assert!(late.shown.is_empty(), "a late success is discarded");

    let list = first(tap(&handle, covered.shown[0].instance, "back"));
    assert!(!text(&list).contains(OLD));
    let returned = first(tap(&handle, list.instance, "back"));
    assert_eq!(key_of(&detail), key_of(&returned));
    assert!(!text(&returned).contains(OLD));
}

#[test]
fn an_accepted_earlier_value_is_wiped_by_background_and_not_brought_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, seq) = seeded(dir.path(), "locker-history-background");
    let detail = open(&handle, &format!("locker/item/{ITEM}"), true);
    let versions = open(&handle, &versions_key(), false);
    let prompt = tap(
        &handle,
        versions.instance,
        &format!("history/{seq}/{}/reveal", field()),
    );
    let effect = owner_prompt(&prompt).expect("owner prompt");
    let accepted = first(owner_answer(&handle, versions.instance, effect, passed()));
    assert!(text(&accepted).contains(OLD));

    let backgrounded = background(&handle);
    assert!(!format!("{backgrounded:?}").contains(OLD));
    assert!(backgrounded.shown.iter().any(|shown| {
        shown
            .room
            .as_ref()
            .is_some_and(|room| room.key == "locker" && room.secure)
    }));
    foreground(&handle);
    handle.locker_unlock().expect("fresh unlock");
    let reopened = open(&handle, &format!("locker/item/{ITEM}"), true);
    assert_eq!(key_of(&reopened), key_of(&detail));
    let versions = open(&handle, &versions_key(), false);
    assert!(
        !text(&versions).contains(OLD),
        "the earlier value does not come back"
    );
}
