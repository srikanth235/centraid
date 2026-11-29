//! A fresh install holds no vault: Home shows Welcome, Get started founds one, Restore restores,
//! and a vault that cannot be read is still "Couldn't read this".

mod vault_support;

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::custody::routes;
use centraid_screens::room::{RoomRuntime, shell, snapshot};
use centraid_screens::testing::Driver;
use centraid_screens::{Registry, Runtime};
use vault_support::{Phone, scratch};

fn call_room(handle: &centraid_core::Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("the core handles the room request");
    match response.kind {
        Some(wire::response::Kind::Room(answer)) => answer,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open_home(handle: &centraid_core::Handle) -> wire::RoomShown {
    call_room(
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
    .expect("Home opens")
}

fn tap(handle: &centraid_core::Handle, instance: u64, selector_id: &str) -> wire::RoomResponse {
    call_room(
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

fn sheet(route: wire::Route) -> wire::Route {
    wire::Route {
        sheet: true,
        ..route
    }
}

fn unfounded() -> Driver {
    let driver = Driver::unfounded(Runtime::new(Registry::default(), Vec::new()));
    driver
        .handle
        .attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));
    driver
}

#[test]
fn a_phone_with_no_vault_opens_welcome_not_a_read_failure() {
    let driver = unfounded();
    let home = open_home(&driver.handle);
    let room = home.room.as_ref().expect("a room");
    assert_eq!(room.key, "welcome");
    assert!(matches!(room.state, Some(wire::room::State::Ready(_))));
    snapshot::assert_room("first_run_no_vault_welcome", room);
}

#[test]
fn get_started_opens_the_make_flow_and_welcome_stays_until_a_vault_exists() {
    let driver = unfounded();
    let home = open_home(&driver.handle);
    let answer = tap(&driver.handle, home.instance, "welcome/start");
    assert_eq!(opened_route(&answer), sheet(routes::make()));
    let again = open_home(&driver.handle);
    assert_eq!(again.room.as_ref().expect("a room").key, "welcome");
}

#[test]
fn the_first_vault_made_from_welcome_opens_day_one_home_not_a_second_welcome() {
    let dir = scratch();
    let mut phone = Phone::on(&dir, None);
    phone.launch();
    let handle = phone.driver.handle.clone();
    handle.attach_rooms(Arc::new(RoomRuntime::new(shell::registry())));

    let welcome = open_home(&handle);
    assert_eq!(welcome.room.as_ref().expect("a room").key, "welcome");
    let answer = tap(&handle, welcome.instance, "welcome/start");
    assert_eq!(opened_route(&answer), sheet(routes::make()));

    let founded = phone.shelf.found(None, "Family");
    phone.apply(&founded.writes);
    let home = open_home(&handle);
    let room = home.room.as_ref().expect("a room");
    assert_eq!(room.key, "home");
    assert!(matches!(room.state, Some(wire::room::State::Ready(_))));
}

#[test]
fn restore_opens_the_restore_flow() {
    let driver = unfounded();
    let home = open_home(&driver.handle);
    let answer = tap(&driver.handle, home.instance, "welcome/restore");
    assert_eq!(opened_route(&answer), sheet(routes::restore()));
}
