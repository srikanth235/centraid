//! A shelf foreground change drops the old room state and its vault-scoped drafts.

mod vault_support;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Handle, vaults::Vaults as _};
use centraid_screens::room::{RoomRuntime, shell};
use serde_json::json;
use vault_support::{Phone, lay_down, scratch};

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("the front core answers room requests");
    match answer.kind {
        Some(wire::response::Kind::Room(response)) => response,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open_home(handle: &Handle) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "home".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("Home opens in the foreground vault")
}

fn device_get(handle: &Handle, key: &str) -> wire::DeviceResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Device(wire::DeviceRequest {
                kind: Some(wire::device_request::Kind::Get(wire::DeviceGet {
                    key: key.to_owned(),
                })),
            })),
        })
        .expect("the child device store answers");
    match answer.kind {
        Some(wire::response::Kind::Device(response)) => response,
        other => panic!("not a device response: {other:?}"),
    }
}

fn send(handle: &Handle, instance: u64, event: wire::room_event::Kind) {
    let response = room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(event) }),
        }),
    );
    assert!(!response.shown.is_empty(), "the room event is rendered");
}

fn type_into(handle: &Handle, instance: u64, selector_id: &str, value: &str) {
    send(
        handle,
        instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector_id.to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Text(value.to_owned())),
        }),
    );
}

#[test]
fn vault_changes_drop_old_drafts_and_never_reuse_room_instances() {
    let dir = scratch();
    let first_id = lay_down(&dir, "first", "First");
    let second_id = lay_down(&dir, "second", "Second");
    let mut phone = Phone::on(&dir, None);
    phone.keep_seed();
    phone.record_index(&first_id, 0);
    phone.record_index(&second_id, 1);
    phone.launch();
    assert!(phone.shelf.bring_to_front(&first_id));

    let front = phone.driver.handle.clone();
    front.attach_rooms(std::sync::Arc::new(RoomRuntime::new(shell::registry())));
    let first = phone.shelf.core_of(&first_id).expect("first child is open");
    let second = phone
        .shelf
        .core_of(&second_id)
        .expect("second child is open");

    let first_home = open_home(&front);
    let first_draft = format!("draft.{}.person", first.device_vault_id());
    let first_form = room_call(
        &front,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "people/new".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("new person editor opens in the foreground vault");
    type_into(
        &front,
        first_form.instance,
        "field/name",
        "First vault draft",
    );
    assert!(device_get(&first, &first_draft).found);

    assert!(phone.shelf.bring_to_front(&second_id));
    let second_home = open_home(&front);
    assert!(
        second_home.instance > first_home.instance,
        "a vault reset must preserve the monotonic room instance allocator"
    );
    assert!(
        !device_get(&first, &first_draft).found,
        "leaving a vault deletes its persisted editor drafts"
    );

    let second_draft = format!("draft.{}.person", second.device_vault_id());
    let second_form = room_call(
        &front,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "people/new".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("new person editor opens in the second foreground vault");
    type_into(
        &front,
        second_form.instance,
        "field/name",
        "Second vault draft",
    );
    assert!(device_get(&second, &second_draft).found);

    assert!(phone.shelf.bring_to_front(&first_id));
    let first_home_again = open_home(&front);
    assert!(first_home_again.instance > second_home.instance);
    assert!(
        !device_get(&second, &second_draft).found,
        "returning to a vault does not retain the outgoing vault's drafts"
    );
}

#[test]
fn notification_deep_link_owner_prevents_same_id_open_in_another_vault() {
    const SHARED_NOTE_ID: &str = "01900000-0000-7000-8000-000000000777";

    let dir = scratch();
    let first_id = lay_down(&dir, "first", "First");
    let second_id = lay_down(&dir, "second", "Second");
    let mut phone = Phone::on(&dir, None);
    phone.keep_seed();
    phone.record_index(&first_id, 0);
    phone.record_index(&second_id, 1);
    phone.launch();
    assert!(phone.shelf.bring_to_front(&first_id));

    let front = phone.driver.handle.clone();
    front.attach_rooms(std::sync::Arc::new(RoomRuntime::new(shell::registry())));
    let first = phone.shelf.core_of(&first_id).expect("first child is open");
    let second = phone
        .shelf
        .core_of(&second_id)
        .expect("second child is open");
    first
        .command(
            "note.create",
            &json!({"id": SHARED_NOTE_ID, "title": "First vault copy", "body": "A"}),
            "same-note-first",
        )
        .expect("the first vault note is created");
    second
        .command(
            "note.create",
            &json!({"id": SHARED_NOTE_ID, "title": "Second vault copy", "body": "B"}),
            "same-note-second",
        )
        .expect("the second vault note is created");

    let wrong_owner = front.call(&wire::Request {
        kind: Some(wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                key: "home".to_owned(),
                tab: "home".to_owned(),
                deep_link: format!("centraid://open/note/{SHARED_NOTE_ID}"),
                owner_vault_id: second.device_vault_id(),
                ..Default::default()
            })),
        })),
    });
    assert!(
        wrong_owner.is_err(),
        "a link for vault B must not route in vault A"
    );

    let owner_conflict = front.call(&wire::Request {
        kind: Some(wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                key: "home".to_owned(),
                tab: "home".to_owned(),
                deep_link: format!(
                    "centraid://open/note/{SHARED_NOTE_ID}?owner_vault_id={}",
                    second.device_vault_id()
                ),
                owner_vault_id: first.device_vault_id(),
                ..Default::default()
            })),
        })),
    });
    assert!(
        owner_conflict.is_err(),
        "a conflicting explicit and URL owner must refuse before routing"
    );

    let right_owner = room_call(
        &front,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "home".to_owned(),
            tab: "home".to_owned(),
            deep_link: format!(
                "centraid://open/note/{SHARED_NOTE_ID}?owner_vault_id={}",
                first.device_vault_id()
            ),
            ..Default::default()
        }),
    );
    let opened = right_owner
        .shown
        .into_iter()
        .last()
        .expect("the vault A deep link opens");
    let room = opened.room.expect("the note room is shown");
    let title = room.header.as_ref().expect("room header").title.as_str();
    assert!(title.contains("First vault copy"), "{room:?}");
    assert!(!title.contains("Second vault copy"), "{room:?}");
}
