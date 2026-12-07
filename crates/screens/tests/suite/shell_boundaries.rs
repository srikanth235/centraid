//! The shell's first-run and vault-boundary promises: a phone with no vault opens Welcome and not
//! a failure; Get started and Restore open their flows; the first vault made from Welcome opens
//! Home; leaving a vault deletes its drafts and never reuses a room instance; a link for one vault
//! never routes in another.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Handle, vaults::Vaults as _};
use centraid_screens::custody::routes;
use centraid_screens::room::{RoomRuntime, shell, snapshot};
use centraid_screens::testing::Driver;
use centraid_screens::{Registry, Runtime};
use serde_json::json;

use super::promise_support::{call, last, send_all, tap, text_change};
use super::vault_support::{Phone, lay_down, scratch};

fn open_home(handle: &Handle) -> wire::RoomShown {
    last(call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "home".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    ))
}

fn tapped(handle: &Handle, instance: u64, selector: &str) -> wire::RoomResponse {
    send_all(handle, instance, tap(selector))
}

fn opened_route(response: &wire::RoomResponse) -> wire::Route {
    response
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::OpenScreen(open)) => open.route.clone(),
            _ => None,
        })
        .expect("the tap asks the shell to open a screen")
}

fn unfounded() -> Driver {
    let driver = Driver::unfounded(Runtime::new(Registry::default(), Vec::new()));
    driver
        .handle
        .attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
    driver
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

fn open_new_person_and_type(front: &Handle, name: &str) {
    let form = last(call(
        front,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "people/new".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    ));
    let response = send_all(front, form.instance, text_change("field/name", 1, name));
    assert!(!response.shown.is_empty(), "the room event is rendered");
}

#[test]
fn a_phone_with_no_vault_opens_welcome_and_not_a_read_failure() {
    let driver = unfounded();
    let home = open_home(&driver.handle);
    let room = home.room.as_ref().expect("a room");
    assert_eq!(room.key, "welcome");
    assert!(matches!(room.state, Some(wire::room::State::Ready(_))));
    snapshot::assert_room("first_run_no_vault_welcome", room);
}

#[test]
fn get_started_and_restore_open_their_flows_and_welcome_stays_until_a_vault_exists() {
    let driver = unfounded();
    let home = open_home(&driver.handle);
    let started = tapped(&driver.handle, home.instance, "welcome/start");
    assert_eq!(opened_route(&started), routes::make());
    let again = open_home(&driver.handle);
    assert_eq!(again.room.as_ref().expect("a room").key, "welcome");

    let restore = tapped(&driver.handle, again.instance, "welcome/restore");
    assert_eq!(opened_route(&restore), routes::restore());
}

#[test]
fn the_first_vault_made_from_welcome_opens_day_one_home_and_not_a_second_welcome() {
    let dir = scratch();
    let mut phone = Phone::on(&dir, None);
    phone.launch();
    let handle = phone.driver.handle.clone();
    handle.attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));

    let welcome = open_home(&handle);
    assert_eq!(welcome.room.as_ref().expect("a room").key, "welcome");
    let answer = tapped(&handle, welcome.instance, "welcome/start");
    assert_eq!(opened_route(&answer), routes::make());

    let founded = phone.shelf.found(None, "Family");
    phone.apply(&founded.writes);
    let home = open_home(&handle);
    let room = home.room.as_ref().expect("a room");
    assert_eq!(room.key, "home");
    assert!(matches!(room.state, Some(wire::room::State::Ready(_))));
}

#[test]
fn changing_the_foreground_vault_drops_the_old_drafts_and_never_reuses_a_room_instance() {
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
    front.attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
    let first = phone
        .shelf
        .core_of(&first_id)
        .expect("the first child is open");
    let second = phone
        .shelf
        .core_of(&second_id)
        .expect("the second child is open");

    let first_home = open_home(&front);
    let first_draft = format!("draft.{}.person", first.device_vault_id());
    open_new_person_and_type(&front, "First vault draft");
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
    open_new_person_and_type(&front, "Second vault draft");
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
fn a_link_for_another_vault_never_opens_a_note_with_the_same_id_here() {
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
    front.attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
    let first = phone
        .shelf
        .core_of(&first_id)
        .expect("the first child is open");
    let second = phone
        .shelf
        .core_of(&second_id)
        .expect("the second child is open");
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

    let open_link = |deep_link: String, owner_vault_id: String| {
        front.call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: "home".to_owned(),
                    tab: "home".to_owned(),
                    deep_link,
                    owner_vault_id,
                    ..Default::default()
                })),
            })),
        })
    };
    assert!(
        open_link(
            format!("centraid://open/note/{SHARED_NOTE_ID}"),
            second.device_vault_id()
        )
        .is_err(),
        "a link for vault B must not route in vault A"
    );
    assert!(
        open_link(
            format!(
                "centraid://open/note/{SHARED_NOTE_ID}?owner_vault_id={}",
                second.device_vault_id()
            ),
            first.device_vault_id(),
        )
        .is_err(),
        "a conflicting explicit and URL owner must refuse before routing"
    );

    let right_owner = call(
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
    let room = last(right_owner).room.expect("the note room is shown");
    let title = room.header.as_ref().expect("a header").title.as_str();
    assert!(title.contains("First vault copy"), "{room:?}");
    assert!(!title.contains("Second vault copy"), "{room:?}");
}
