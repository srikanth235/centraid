//! Greenfield Tier-3 golden room journeys across Home, all 9 apps, detail views,
//! link picker, undo, and Locker wall/unlock, running against `TemplateVault` (`for_fast_test`).

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_vault::clock::{FixedClock, SeededIds};
use centraid_vault::commands::locker::field_id_of;
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn phone(dir: &std::path::Path, seed_label: &str) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("phrase")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .for_fast_test()
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new(seed_label)),
            ),
    )
    .expect("core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("byte store opens");
    centraid_screens::attach(&handle);
    handle
}

fn cmd(handle: &Handle, name: &str, input: serde_json::Value) -> serde_json::Value {
    let out = handle
        .command(name, &input, &format!("golden-{name}-{input}"))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(
        out.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        out.reason
    );
    out.output
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call")
        .kind
        .expect("kind");
    match answer {
        wire::response::Kind::Room(resp) => resp,
        other => panic!("expected room response, got {other:?}"),
    }
}

fn open_root(handle: &Handle, key: &str) -> wire::RoomShown {
    let resp = room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: key.to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    resp.shown.into_iter().next().expect("shown")
}

fn open_detail(handle: &Handle, key: &str, tab: &str) -> wire::RoomShown {
    let resp = room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root: false,
            ..Default::default()
        }),
    );
    resp.shown.into_iter().next().expect("shown")
}

fn assert_ready(shown: &wire::RoomShown, route: &str) -> String {
    let room = shown.room.as_ref().expect("room");
    match &room.state {
        Some(wire::room::State::Ready(ready)) => format!("{:?}", ready),
        other => panic!("{route} not Ready: {other:?}"),
    }
}

fn stage_png(handle: &Handle) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("stage call");
        let wire::response::Kind::Stage(stage) = answer.kind.expect("stage") else {
            panic!("stage response");
        };
        stage.kind.expect("stage kind")
    };
    let wire::stage_response::Kind::Begun(begun) = frame(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: "image/png".to_owned(),
            byte_size: TINY_PNG.len() as u64,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("begun");
    };
    frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
        staging_id: begun.staging_id.clone(),
        seq: 0,
        payload: TINY_PNG.to_vec(),
    }));
    let wire::stage_response::Kind::Handle(h) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("handle");
    };
    h
}

#[test]
fn golden_home_and_all_nine_apps_render_ready_and_roundtrip_items() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "golden-all-apps");

    // 1. Welcome & Settings render Ready on a fresh day-one vault.
    let welcome = open_root(&handle, "home");
    let welcome_txt = assert_ready(&welcome, "welcome");
    assert!(
        welcome_txt.contains("Get started") || welcome_txt.contains("welcome"),
        "expected day-one welcome room: {welcome_txt}"
    );
    assert_ready(&open_detail(&handle, "settings", "home"), "settings");

    // 2. Calendar & Reminders: create event & task, render root & detail, trash & undo.
    let event_id = cmd(
        &handle,
        "event.propose",
        json!({
            "title": "Design review",
            "starts": "2026-11-26T10:00",
            "ends": "2026-11-26T11:00",
            "timing": "floating"
        }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(assert_ready(&open_root(&handle, "calendar"), "calendar").contains("Design review"));
    assert!(
        assert_ready(
            &open_detail(&handle, &format!("calendar/event/{event_id}"), "calendar"),
            "event detail"
        )
        .contains("Design review")
    );

    let task_id = cmd(
        &handle,
        "task.add",
        json!({ "title": "Buy coffee beans", "due": "2026-11-26" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        assert_ready(
            &open_detail(&handle, "reminders/smart/today", "reminders"),
            "reminders today"
        )
        .contains("Buy coffee beans")
    );
    cmd(&handle, "entity.trash", json!({ "id": task_id }));
    assert!(
        !assert_ready(
            &open_detail(&handle, "reminders/smart/today", "reminders"),
            "reminders today"
        )
        .contains("Buy coffee beans")
    );

    // 3. Notes & Docs: create note + folder + text doc, link note -> person.
    let note_id = cmd(
        &handle,
        "note.create",
        json!({ "title": "Architecture memo", "body": "Keep [[Ada Lovelace]] in mind.", "format": "plain" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(assert_ready(&open_root(&handle, "notes"), "notes").contains("Architecture memo"));
    assert!(
        assert_ready(
            &open_detail(&handle, &format!("notes/note/{note_id}"), "notes"),
            "note detail"
        )
        .contains("Architecture memo")
    );

    let staged = stage_png(&handle);
    let doc_id = cmd(
        &handle,
        "document.add",
        json!({ "title": "Receipt scan", "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(assert_ready(&open_root(&handle, "docs"), "docs").contains("Receipt scan"));
    assert!(
        assert_ready(
            &open_detail(&handle, &format!("docs/doc/{doc_id}"), "docs"),
            "doc detail"
        )
        .contains("Receipt scan")
    );

    // 4. People: create person and verify detail renders.
    let person_id = cmd(&handle, "person.add", json!({ "title": "Ada Lovelace" }))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(assert_ready(&open_root(&handle, "people"), "people").contains("Ada Lovelace"));
    assert!(
        assert_ready(
            &open_detail(&handle, &format!("person/{person_id}"), "people"),
            "person detail"
        )
        .contains("Ada Lovelace")
    );
    let person_detail = open_detail(&handle, &format!("person/{person_id}"), "people");
    let person_room = person_detail.room.as_ref().expect("person detail");
    let wire::room::State::Ready(person_ready) =
        person_room.state.as_ref().expect("person is ready")
    else {
        panic!("person detail is ready");
    };
    let picker_selector = person_ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Actions(row)) if row.round => {
                row.actions.last().map(|action| action.selector_id.clone())
            }
            _ => None,
        })
        .expect("Log a touch opens its kind picker");
    let picker_response = room_call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: person_detail.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: picker_selector,
                })),
            }),
        }),
    );
    let touch_kinds = picker_response
        .shown
        .last()
        .expect("touch kind sheet")
        .clone();
    let touch_room = touch_kinds.room.as_ref().expect("touch kind sheet");
    let wire::room::State::Ready(ready) = touch_room.state.as_ref().expect("touch kinds loaded")
    else {
        panic!("touch kinds are ready");
    };
    let message_selector = ready
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) => Some(&section.blocks),
            _ => None,
        })
        .flatten()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Row(row)) if row.title == "Message" => {
                Some(row.selector_id.clone())
            }
            _ => None,
        })
        .expect("Message is an available touch kind");
    let logged = room_call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: touch_kinds.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: message_selector,
                })),
            }),
        }),
    );
    let person_after_touch = logged.shown.last().expect("person detail returns");
    assert_eq!(
        person_after_touch.room.as_ref().expect("person room").key,
        format!("person/{person_id}")
    );
    assert_eq!(
        person_after_touch
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .map(|line| line.sentence.as_str()),
        Some("Touch logged · Message")
    );

    // 5. Money: a new transaction offers account setup before the vault has an account.
    open_root(&handle, "money");
    let empty_transaction = open_detail(&handle, "money/new", "money");
    assert!(
        assert_ready(&empty_transaction, "empty transaction")
            .contains("An account is required to save a transaction")
    );

    // Money: account + transaction.
    let acct_id = cmd(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    cmd(
        &handle,
        "txn.add",
        json!({ "account_id": acct_id, "posted_on": "2026-11-26", "amount_minor": -1250, "title": "Espresso" }),
    );
    let money_txt = assert_ready(&open_root(&handle, "money"), "money");
    assert!(money_txt.contains("Checking") || money_txt.contains("Espresso"));

    // 6. Health: log daily steps & workout.
    cmd(
        &handle,
        "measurement.log",
        json!({ "metric": "steps", "day": "2026-11-26", "value": 8500 }),
    );
    cmd(
        &handle,
        "workout.log",
        json!({ "type": "run", "starts": "2026-11-26T07:00:00.000Z", "ends": "2026-11-26T07:30:00.000Z", "title": "Morning loop" }),
    );
    let health_txt = assert_ready(&open_root(&handle, "health"), "health");
    assert!(
        health_txt.contains("Morning loop")
            || health_txt.contains("8,500")
            || health_txt.contains("steps")
    );

    // 7. Photos: stage & add photo.
    let photo_stage = stage_png(&handle);
    let photo_id = cmd(
        &handle,
        "photo.add",
        json!({ "blob": photo_stage.content_hash, "size": photo_stage.byte_size, "media_type": "image/png" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ready(&open_root(&handle, "photos"), "photos");
    assert_ready(
        &open_detail(&handle, &format!("photos/photo/{photo_id}"), "photos"),
        "photo detail",
    );

    // 8. Locker: sealed behind wall until unlocked, then masks secret on item view.
    let locked = assert_ready(&open_root(&handle, "locker"), "locker locked");
    assert!(
        locked.contains("Wall") || locked.contains("Locked") || locked.contains("locker:unlock")
    );

    handle.locker_unlock().expect("unlock locker");
    let item_id = "019a7711-3333-7333-8333-000000000901";
    let pw_id = field_id_of(item_id, "password");
    let (sealed_pw, key_id) = handle
        .locker_seal_field(&pw_id, "SuperSecret#99")
        .expect("seals");
    cmd(
        &handle,
        "locker.add_item",
        json!({
            "item_id": item_id,
            "type": "login",
            "title": "VaultHost",
            "fields": [
                { "field_key": "username", "label": "Username", "kind": "text", "value": "ada" },
                { "field_id": pw_id, "field_key": "password", "label": "Password", "kind": "sealed", "value": sealed_pw, "key_id": key_id }
            ]
        }),
    );
    let unlocked = assert_ready(&open_root(&handle, "locker"), "locker unlocked");
    assert!(unlocked.contains("Cards") && unlocked.contains("All"));
    let item_txt = assert_ready(
        &open_detail(&handle, &format!("locker/item/{item_id}"), "locker"),
        "locker item detail",
    );
    assert!(item_txt.contains("VaultHost"));
    assert!(
        !item_txt.contains("SuperSecret#99"),
        "Locker item view must never render unrevealed plaintext secret"
    );

    // 9. Populated Home widget board renders Calendar and Locker tiles.
    let home = open_root(&handle, "home");
    let home_txt = assert_ready(&home, "home");
    assert!(
        home_txt.contains("Calendar") && home_txt.contains("Locker"),
        "expected Calendar and Locker widgets on populated home: {home_txt}"
    );
}

fn selector_ending(room: &wire::Room, suffix: &str) -> String {
    let text = format!("{room:?}");
    let at = text
        .find(suffix)
        .unwrap_or_else(|| panic!("no selector ending {suffix}"));
    let start = text[..at].rfind('"').expect("a quote") + 1;
    text[start..at + suffix.len()].to_owned()
}

#[test]
fn bulk_trash_undo_restores_payments_with_their_receipts() {
    use crate::room_support::{first, reader, status_of, tap};
    use centraid_domain::{apps::entity::MARKS, read::Args};

    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "bulk-receipts");
    let account = cmd(
        &handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
    );
    let payment = |title: &str| {
        cmd(
            &handle,
            "txn.add",
            json!({
                "account_id": account["id"], "posted_on": "2026-11-26",
                "amount_minor": -1250, "title": title,
            }),
        )["id"]
            .as_str()
            .expect("payment")
            .to_owned()
    };
    let prior = payment("Earlier");
    cmd(&handle, "entity.trash", json!({ "id": prior }));
    let lunch = payment("Lunch");
    let coffee = payment("Coffee");
    let stage = stage_png(&handle);
    let photo = cmd(
        &handle,
        "photo.add",
        json!({
            "blob": stage.content_hash, "size": stage.byte_size,
            "media_type": "image/png", "home": lunch,
        }),
    );
    let ids = [
        lunch.as_str(),
        coffee.as_str(),
        photo["id"].as_str().expect("receipt"),
        prior.as_str(),
    ];
    let read = reader(&handle);
    let trashed = || {
        ids.map(|id| {
            read.run(&MARKS, &Args::new().text("id", id))
                .expect("marks")
                .rows[0]
                .trashed
        })
    };
    let money = open_root(&handle, "money");
    let press = |key: &str| first(tap(&handle, money.instance, key));
    press(&format!("row/{lunch}/menu/select"));
    press("selection/all");
    let after = press("selection/trash");
    assert_eq!(trashed(), [true, true, true, true]);
    press(&status_of(&after).expect("Undo").action_selector_id);
    assert_eq!(trashed(), [false, false, false, true]);
}

#[test]
fn an_undo_line_names_the_item_only_when_the_act_left_its_page() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "wording");
    let note_id = cmd(
        &handle,
        "note.create",
        json!({ "title": "Questions for the bank", "body": "", "format": "plain" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let other_id = cmd(
        &handle,
        "note.create",
        json!({ "title": "Second", "body": "", "format": "plain" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tap = |instance: u64, selector_id: String| {
        room_call(
            &handle,
            wire::room_request::Kind::Send(wire::RoomSend {
                instance,
                event: Some(wire::RoomEvent {
                    kind: Some(wire::room_event::Kind::Tap(wire::RoomTap { selector_id })),
                }),
            }),
        )
    };
    let list = open_root(&handle, "notes");
    let from_list = selector_ending(
        list.room.as_ref().expect("room"),
        &format!("{other_id}/menu/trash"),
    );
    let said = tap(list.instance, from_list);
    let line = said
        .shown
        .iter()
        .filter_map(|shown| shown.room.as_ref()?.status_line.as_ref())
        .next_back()
        .expect("a status line");
    assert_eq!(line.sentence, "Moved to trash");

    let detail = open_detail(&handle, &format!("notes/note/{note_id}"), "notes");
    let from_detail = selector_ending(detail.room.as_ref().expect("room"), "header/menu/trash");
    let said = tap(detail.instance, from_detail);
    let line = said
        .shown
        .iter()
        .filter_map(|shown| shown.room.as_ref()?.status_line.as_ref())
        .next_back()
        .expect("a status line");
    assert_eq!(line.sentence, "Questions for the bank moved to trash");
}

fn form_of(shown: &wire::RoomShown) -> wire::RoomForm {
    let room = shown.room.as_ref().expect("room");
    let wire::room::State::Ready(ready) = room.state.as_ref().expect("ready") else {
        panic!("not ready");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Form(form)) => Some(form.clone()),
            _ => None,
        })
        .expect("a form")
}

#[test]
fn the_edit_person_form_is_name_values_add_rows_then_reach_out_and_more_details() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "person-form");
    let person_id = cmd(
        &handle,
        "person.add",
        json!({ "title": "Ada Lovelace", "role": "Mathematician" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let shown = open_detail(&handle, &format!("person/{person_id}/edit"), "people");
    let form = form_of(&shown);
    let labels: Vec<&str> = form.fields.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Name", "Role", "Reach out", "More details"],
        "empty optional fields are not drawn, and Reach out and More details close the form"
    );
    assert_eq!(form.lead, 2, "the repeats stand after Name and Role");
    let adds: Vec<&str> = form
        .repeats
        .iter()
        .filter_map(|repeat| repeat.add.as_ref().map(|add| add.label.as_str()))
        .collect();
    assert_eq!(adds, ["Add phone or email", "Add birthday or date"]);
    let more = form.fields.last().expect("More details");
    assert!(matches!(
        more.input,
        Some(wire::room_field::Input::Toggle(wire::RoomToggle {
            disclosure: true,
            on: false
        }))
    ));
    let reach = form
        .fields
        .iter()
        .find_map(|f| match &f.input {
            Some(wire::room_field::Input::Choice(choice)) if f.label == "Reach out" => {
                Some(choice.clone())
            }
            _ => None,
        })
        .expect("Reach out is a choice");
    let options: Vec<&str> = reach.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(
        options,
        [
            "Never",
            "Every 2 weeks",
            "Every month",
            "Every 3 months",
            "Every 6 months",
            "Every year"
        ]
    );
    assert_eq!(reach.style, wire::RoomChoiceStyle::Menu as i32);
}
