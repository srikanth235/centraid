use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const ITEM: &str = "019a7711-1111-7111-8111-000000000101";
// The built-in field's id: `field_id_of(item, key)`, which a write checks it against.
const FIELD: &str = "36a6ea37-2cce-888a-bdcb-5da01f274c8a";
const OLD: &str = "HISTORICAL-SECRET-OLD-4x9p";
const NEW: &str = "HISTORICAL-SECRET-NEW-7k2m";

fn phone(path: &std::path::Path) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("locker-history")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("founded vault");
    centraid_screens::attach(&handle);
    handle
}

fn seeded_phone(path: &std::path::Path) -> Handle {
    let handle = phone(path);
    handle.locker_unlock().expect("unlock for test fixture");
    let (old_ciphertext, key_id) = handle
        .locker_seal_field(FIELD, OLD)
        .expect("seal original value");
    let created = handle
        .command(
            "locker.add_item",
            &json!({
                "item_id": ITEM,
                "type": "login",
                "title": "History mailbox",
                "fields": [{
                    "field_id": FIELD,
                    "field_key": "password",
                    "label": "Password",
                    "kind": "sealed",
                    "value": old_ciphertext,
                    "key_id": key_id
                }]
            }),
            "locker-history-create",
        )
        .expect("create item");
    assert_eq!(
        created.status,
        centraid_vault::CommandStatus::Executed,
        "locker.add_item failed: {:?}",
        created.reason
    );
    let (new_ciphertext, new_key_id) = handle
        .locker_seal_field(FIELD, NEW)
        .expect("seal replacement value");
    let updated = handle
        .command(
            "locker.set_field",
            &json!({
                "item_id": ITEM,
                "field_id": FIELD,
                "field_key": "password",
                "label": "Password",
                "kind": "sealed",
                "changed": true,
                "value": new_ciphertext,
                "key_id": new_key_id
            }),
            "locker-history-update",
        )
        .expect("replace item value");
    assert_eq!(updated.status, centraid_vault::CommandStatus::Executed);
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room request")
        .kind
        .expect("response kind");
    match answer {
        wire::response::Kind::Room(response) => response,
        other => panic!("unexpected response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str, tab: &str, root: bool) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root,
            ..Default::default()
        }),
    )
    .shown
    .remove(0)
}

fn tap(handle: &Handle, instance: u64, selector_id: &str) -> wire::RoomResponse {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector_id.to_owned(),
                })),
            }),
        }),
    )
}

fn owner_result(
    handle: &Handle,
    instance: u64,
    effect_id: u64,
    passed: bool,
) -> wire::RoomResponse {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Owner(
                            wire::ShellOwner {
                                passed,
                                ..Default::default()
                            },
                        )),
                    },
                )),
            }),
        }),
    )
}

fn latest_earlier_seq(handle: &Handle) -> i64 {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    centraid_domain::read::Reader::open(path)
        .expect("reader")
        .run(
            &centraid_domain::apps::entity::EARLIER_VERSIONS,
            &centraid_domain::read::Args::new().text("id", ITEM),
        )
        .expect("earlier versions")
        .rows
        .first()
        .expect("historical revision")
        .seq
}

#[test]
fn live_and_historical_reveals_are_masked_after_cover_and_full_preview_has_no_reveal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded_phone(dir.path());
    let seq = latest_earlier_seq(&handle);

    let detail = open(&handle, &format!("locker/item/{ITEM}"), "home", true);
    let live = tap(&handle, detail.instance, &format!("field/{FIELD}/reveal"));
    let live_room = live
        .shown
        .first()
        .and_then(|shown| shown.room.as_ref())
        .expect("detail");
    assert!(snapshot::render(live_room).contains(NEW));

    let versions = open(
        &handle,
        &format!("locker/item/{ITEM}/versions"),
        "home",
        false,
    );
    assert_eq!(
        versions.room.as_ref().expect("versions").key,
        format!("locker/item/{ITEM}/versions")
    );
    assert!(!snapshot::render(versions.room.as_ref().expect("versions")).contains(NEW));
    let returned_detail = tap(&handle, versions.instance, "back");
    let returned_room = returned_detail
        .shown
        .first()
        .and_then(|shown| shown.room.as_ref())
        .expect("back returns to detail");
    assert!(!snapshot::render(returned_room).contains(NEW));

    let versions = open(
        &handle,
        &format!("locker/item/{ITEM}/versions"),
        "home",
        false,
    );
    let list = versions.room.as_ref().expect("versions");
    let list_text = snapshot::render(list);
    assert!(list_text.contains("Password changed"), "{list_text}");
    assert!(!list_text.contains(OLD));
    let reveal = tap(
        &handle,
        versions.instance,
        &format!("history/{seq}/{FIELD}/reveal"),
    );
    let prompt = reveal
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(_))
            )
        })
        .expect("historical secret asks for a fresh owner check");
    let shown_secret = owner_result(&handle, versions.instance, prompt.effect_id, true);
    let revealed_room = shown_secret
        .shown
        .first()
        .and_then(|shown| shown.room.as_ref())
        .expect("accepted owner check rebuilds the versions list");
    assert!(snapshot::render(revealed_room).contains(OLD));
    assert!(!format!("{shown_secret:?}").contains(NEW));

    let preview = tap(&handle, versions.instance, &format!("rev/{seq}"));
    let preview_room = preview
        .shown
        .first()
        .and_then(|shown| shown.room.as_ref())
        .expect("version row opens full preview");
    let preview_text = snapshot::render(preview_room);
    assert!(!preview_text.contains(OLD));
    assert!(!preview_text.contains(NEW));
    assert!(!preview_text.contains("Reveal"));
    let Some(wire::room::State::Ready(ready)) = preview_room.state.as_ref() else {
        panic!("preview is ready");
    };
    for block in &ready.blocks {
        if let Some(wire::room_block::Kind::Section(section)) = block.kind.as_ref() {
            for fact_block in &section.blocks {
                if let Some(wire::room_block::Kind::Facts(facts)) = fact_block.kind.as_ref() {
                    assert!(
                        facts
                            .facts
                            .iter()
                            .all(|fact| fact.reveal_selector_id.is_empty())
                    );
                }
            }
        }
    }
    let preview_shown = preview
        .shown
        .first()
        .expect("preview response includes shown room");
    let returned_list = tap(&handle, preview_shown.instance, "back");
    let masked_list = returned_list
        .shown
        .first()
        .and_then(|shown| shown.room.as_ref())
        .expect("preview back returns to list");
    assert!(!snapshot::render(masked_list).contains(OLD));
    let returned_detail = tap(&handle, returned_list.shown[0].instance, "back");
    let masked_detail = returned_detail
        .shown
        .first()
        .and_then(|shown| shown.room.as_ref())
        .expect("list back returns to detail");
    assert!(!snapshot::render(masked_detail).contains(NEW));

    let revealed_again = tap(
        &handle,
        returned_detail.shown[0].instance,
        &format!("field/{FIELD}/reveal"),
    );
    assert!(snapshot::render(revealed_again.shown[0].room.as_ref().expect("detail")).contains(NEW));
    open(&handle, "chat", "chat", true);
    let home = open(&handle, "home", "home", true);
    let detail_after_tab = open(&handle, &format!("locker/item/{ITEM}"), "home", false);
    assert_eq!(home.tab, "home");
    assert!(!snapshot::render(detail_after_tab.room.as_ref().expect("detail")).contains(NEW));

    let revealed_before_background = tap(
        &handle,
        detail_after_tab.instance,
        &format!("field/{FIELD}/reveal"),
    );
    assert!(
        snapshot::render(
            revealed_before_background.shown[0]
                .room
                .as_ref()
                .expect("detail")
        )
        .contains(NEW)
    );
    let background = room_call(
        &handle,
        wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
            phase: wire::room_lifecycle::Phase::Background as i32,
        }),
    );
    assert!(background.shown.iter().any(|shown| {
        shown
            .room
            .as_ref()
            .is_some_and(|room| room.key == "locker" && !snapshot::render(room).contains(NEW))
    }));
    room_call(
        &handle,
        wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
            phase: wire::room_lifecycle::Phase::Foreground as i32,
        }),
    );
    handle
        .locker_unlock()
        .expect("fresh unlock after background");
    let detail_after_background = open(&handle, &format!("locker/item/{ITEM}"), "home", true);
    assert!(
        !snapshot::render(detail_after_background.room.as_ref().expect("detail")).contains(NEW)
    );
}

#[test]
fn leaving_with_a_historical_owner_prompt_cancels_it_and_ignores_late_success() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded_phone(dir.path());
    let seq = latest_earlier_seq(&handle);
    let detail = open(&handle, &format!("locker/item/{ITEM}"), "home", true);
    let versions = open(
        &handle,
        &format!("locker/item/{ITEM}/versions"),
        "home",
        false,
    );
    let prompt = tap(
        &handle,
        versions.instance,
        &format!("history/{seq}/{FIELD}/reveal"),
    );
    let pending_id = prompt
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(_))
            )
        })
        .expect("owner prompt")
        .effect_id;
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
        covered.effects.iter().any(|effect| {
            effect.effect_id != pending_id
                && matches!(effect.kind.as_ref(), Some(wire::shell_effect::Kind::OwnerCheck(check)) if check.cancel)
        }),
        "covering the list cancels the suspended owner prompt"
    );
    let late = owner_result(&handle, versions.instance, pending_id, true);
    assert!(late.shown.is_empty(), "late success is discarded");
    let returned_list = tap(&handle, covered.shown[0].instance, "back");
    let masked_list = returned_list.shown[0].room.as_ref().expect("versions list");
    assert!(!snapshot::render(masked_list).contains(OLD));
    let returned_detail = tap(&handle, returned_list.shown[0].instance, "back");
    let returned = returned_detail.shown[0].room.as_ref().expect("detail");
    assert_eq!(detail.room.as_ref().expect("detail").key, returned.key);
    assert!(!snapshot::render(returned).contains(OLD));
}

#[test]
fn accepted_historical_reveal_is_wiped_by_background_and_not_restored_on_return() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = seeded_phone(dir.path());
    let seq = latest_earlier_seq(&handle);
    let detail = open(&handle, &format!("locker/item/{ITEM}"), "home", true);
    let versions = open(
        &handle,
        &format!("locker/item/{ITEM}/versions"),
        "home",
        false,
    );
    let prompt = tap(
        &handle,
        versions.instance,
        &format!("history/{seq}/{FIELD}/reveal"),
    );
    let effect = prompt
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(_))
            )
        })
        .expect("owner prompt")
        .effect_id;
    let accepted = owner_result(&handle, versions.instance, effect, true);
    assert!(snapshot::render(accepted.shown[0].room.as_ref().expect("versions")).contains(OLD));

    let background = room_call(
        &handle,
        wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
            phase: wire::room_lifecycle::Phase::Background as i32,
        }),
    );
    assert!(!format!("{background:?}").contains(OLD));
    assert!(background.shown.iter().any(|shown| {
        shown
            .room
            .as_ref()
            .is_some_and(|room| room.key == "locker" && room.secure)
    }));
    room_call(
        &handle,
        wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
            phase: wire::room_lifecycle::Phase::Foreground as i32,
        }),
    );
    handle.locker_unlock().expect("fresh unlock");
    let reopened = open(&handle, &format!("locker/item/{ITEM}"), "home", true);
    assert_eq!(
        reopened.room.as_ref().expect("detail").key,
        detail.room.as_ref().expect("detail").key
    );
    let versions = open(
        &handle,
        &format!("locker/item/{ITEM}/versions"),
        "home",
        false,
    );
    assert!(!snapshot::render(versions.room.as_ref().expect("versions")).contains(OLD));
}
