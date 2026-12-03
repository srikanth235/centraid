//! Locker's shared-password filter and its password generator, through the real core.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::{RoomRuntime, snapshot};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const A: &str = "019a7711-2222-7222-8222-000000000a01";
const B: &str = "019a7711-2222-7222-8222-000000000a02";
const C: &str = "019a7711-2222-7222-8222-000000000a03";

fn phone(path: &std::path::Path) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("locker-shared")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    handle.attach_rooms(Arc::new(RoomRuntime::new(
        centraid_screens::room::shell::registry(),
    )));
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

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .find(|shown| shown.room.as_ref().is_some_and(|room| room.key == key))
    .unwrap_or_else(|| panic!("room {key} not shown"))
}

fn tap(handle: &Handle, shown: &wire::RoomShown, selector: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector.to_owned(),
                })),
            }),
        }),
    )
    .shown
    .into_iter()
    .next()
    .expect("a room is shown")
}

fn text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("a room"))
}

fn add(handle: &Handle, item: &str, title: &str, password: &str) {
    let field_id = centraid_vault::commands::locker::field_id_of(item, "password");
    let (ciphertext, key_id) = handle
        .locker_seal_field(&field_id, password)
        .expect("seal under the open session");
    let outcome = handle
        .command(
            "locker.add_item",
            &json!({
                "item_id": item,
                "type": "login",
                "title": title,
                "fields": [{
                    "field_id": field_id,
                    "field_key": "password",
                    "label": "Password",
                    "kind": "sealed",
                    "value": ciphertext,
                    "key_id": key_id
                }]
            }),
            &format!("add-{item}"),
        )
        .expect("command runs");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
}

#[test]
fn items_sharing_a_password_are_found_only_while_open_and_say_nothing_when_none_do() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    assert!(
        handle.locker_shared_password_items().is_err(),
        "a locked Locker compares nothing"
    );
    handle.locker_unlock().expect("unlock");

    add(&handle, A, "Bank", "same-password-1");
    add(&handle, C, "Mail", "another-password-2");
    assert!(handle.locker_shared_password_items().unwrap().is_empty());
    let home = text(&open(&handle, "locker"));
    assert!(
        !home.contains("share a password"),
        "no all-clear and no row: {home}"
    );

    add(&handle, B, "Forum", "same-password-1");
    let mut shared = handle.locker_shared_password_items().unwrap();
    shared.sort();
    assert_eq!(shared, [A, B]);

    let home = open(&handle, "locker");
    let shown = text(&home);
    assert!(shown.contains("2 logins share a password"), "{shown}");
    let filtered = text(&tap(&handle, &home, "row/shared"));
    assert!(
        filtered.contains("Bank") && filtered.contains("Forum"),
        "{filtered}"
    );
    assert!(!filtered.contains("Mail"), "{filtered}");

    handle.locker_lock().expect("lock");
    assert!(handle.locker_shared_password_items().is_err());
}

#[test]
fn the_editor_draws_a_password_of_the_chosen_length_and_never_judges_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    handle.locker_unlock().expect("unlock");
    let editor = open(&handle, "locker/new");
    let before = text(&editor);
    assert!(before.contains("Generate a password"), "{before}");
    assert!(!before.contains("Generated password"), "{before}");

    let drawn = tap(&handle, &editor, "gen/make");
    let shown = text(&drawn);
    let line = shown
        .lines()
        .find(|line| line.contains("Generated password"))
        .unwrap_or_else(|| panic!("{shown}"));
    let value = line.rsplit('"').nth(1).expect("the value is quoted");
    assert_eq!(value.chars().count(), 20, "{line}");
    for verdict in ["strong", "weak", "strength", "secure password"] {
        assert!(
            !shown.to_lowercase().contains(verdict),
            "{verdict}: {shown}"
        );
    }
}

fn edit_password(handle: &Handle, item: &str, password: &str, key: &str) {
    let field_id = centraid_vault::commands::locker::field_id_of(item, "password");
    let (ciphertext, key_id) = handle
        .locker_seal_field(&field_id, password)
        .expect("seal under the open session");
    let outcome = handle
        .command(
            "locker.edit_item",
            &json!({
                "item_id": item,
                "fields": [{
                    "field_id": field_id,
                    "field_key": "password",
                    "value": ciphertext,
                    "key_id": key_id,
                    "changed": true
                }]
            }),
            key,
        )
        .expect("command runs");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
}

#[test]
fn the_comparison_is_made_once_per_session_and_again_only_when_a_password_or_the_item_set_changes()
{
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    handle.locker_unlock().expect("unlock");
    add(&handle, A, "Bank", "same-password-1");
    add(&handle, B, "Forum", "same-password-1");
    add(&handle, C, "Mail", "another-password-2");

    open(&handle, "locker");
    assert_eq!(
        handle.locker_password_opens(),
        3,
        "the first build opens each password once"
    );
    open(&handle, "locker");
    open(&handle, "locker");
    assert_eq!(
        handle.locker_password_opens(),
        3,
        "later builds open nothing"
    );

    edit_password(&handle, C, "same-password-1", "edit-c");
    let home = text(&open(&handle, "locker"));
    assert!(home.contains("3 logins share a password"), "{home}");
    assert_eq!(
        handle.locker_password_opens(),
        6,
        "an edit is one new comparison"
    );
    open(&handle, "locker");
    assert_eq!(handle.locker_password_opens(), 6);

    let outcome = handle
        .command("entity.trash", &json!({ "id": C }), "trash-c")
        .expect("trash");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
    let home = text(&open(&handle, "locker"));
    assert!(home.contains("2 logins share a password"), "{home}");
    assert_eq!(
        handle.locker_password_opens(),
        8,
        "an item leaving is one new comparison"
    );

    handle.locker_lock().expect("lock");
    handle.locker_unlock().expect("unlock again");
    open(&handle, "locker");
    assert_eq!(
        handle.locker_password_opens(),
        10,
        "a relock drops the comparison"
    );
}
