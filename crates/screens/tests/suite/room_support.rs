//! The shell's side of a room conversation against the real Core on a fast, pre-founded vault.

use std::path::Path;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::rooms::RoomCtx as _;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::Reader;
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::snapshot;
use centraid_vault::CommandStatus;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::{Value, json};

pub const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                         abandon abandon abandon abandon abandon abandon abandon abandon \
                         abandon abandon abandon abandon abandon abandon abandon art";
pub const NOW: i64 = 1_795_687_200_000;

pub fn phone(dir: &Path, ids: &str) -> Handle {
    phone_at(dir, ids, Arc::new(FixedClock::at(NOW)))
}

pub fn phone_at(dir: &Path, ids: &str, clock: Arc<FixedClock>) -> Handle {
    let handle = bare_phone(dir, ids, clock);
    centraid_screens::attach(&handle);
    handle
}

/// A founded Core with no rooms attached, for a test that brings its own registry.
pub fn bare_phone(dir: &Path, ids: &str, clock: Arc<FixedClock>) -> Handle {
    let handle = core(dir, ids, clock);
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    handle
}

/// The app started again over the vault in `dir`.
pub fn restarted(dir: &Path, ids: &str) -> Handle {
    let handle = core(dir, ids, Arc::new(FixedClock::at(NOW)));
    centraid_screens::attach(&handle);
    handle
}

fn core(dir: &Path, ids: &str, clock: Arc<FixedClock>) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .for_fast_test()
            .with_seed(seed, 0)
            .with_clock(clock, Arc::new(SeededIds::new(ids))),
    )
    .expect("core opens")
}

pub fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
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

pub fn open(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            ..Default::default()
        }),
    )
    .shown
    .remove(0)
}

/// Opens `key` on a phone that says it can do each of `can`.
pub fn open_with(handle: &Handle, key: &str, can: &[wire::RoomShellCan]) -> wire::RoomShown {
    first(room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root: true,
            platform: "android".to_owned(),
            can: can.iter().map(|what| *what as i32).collect(),
            ..Default::default()
        }),
    ))
}

pub fn shown_at(response: &wire::RoomResponse, key: &str) -> wire::RoomShown {
    response
        .shown
        .iter()
        .find(|shown| shown.room.as_ref().is_some_and(|room| room.key == key))
        .cloned()
        .unwrap_or_else(|| panic!("room {key} not shown: {response:?}"))
}

pub fn first(response: wire::RoomResponse) -> wire::RoomShown {
    let debug = format!("{response:?}");
    response
        .shown
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no room shown: {debug}"))
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> wire::RoomResponse {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

pub fn tap(handle: &Handle, instance: u64, selector_id: &str) -> wire::RoomResponse {
    send(
        handle,
        instance,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector_id.to_owned(),
            ..Default::default()
        }),
    )
}

pub fn change_text_seq(
    handle: &Handle,
    instance: u64,
    selector_id: &str,
    seq: u64,
    value: &str,
) -> wire::RoomResponse {
    send(
        handle,
        instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector_id.to_owned(),
            seq,
            value: Some(wire::room_change::Value::Text(value.to_owned())),
        }),
    )
}

pub fn change_text(
    handle: &Handle,
    instance: u64,
    selector_id: &str,
    value: &str,
) -> wire::RoomResponse {
    change_text_seq(handle, instance, selector_id, 1, value)
}

pub fn change_option(
    handle: &Handle,
    instance: u64,
    selector_id: &str,
    value: &str,
) -> wire::RoomResponse {
    send(
        handle,
        instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector_id.to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Option(value.to_owned())),
        }),
    )
}

pub fn change_moment(
    handle: &Handle,
    instance: u64,
    selector_id: &str,
    value: &str,
) -> wire::RoomResponse {
    send(
        handle,
        instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector_id.to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Moment(value.to_owned())),
        }),
    )
}

pub fn change_integer(
    handle: &Handle,
    instance: u64,
    selector_id: &str,
    seq: u64,
    value: i64,
) -> wire::RoomResponse {
    send(
        handle,
        instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector_id.to_owned(),
            seq,
            value: Some(wire::room_change::Value::Integer(value)),
        }),
    )
}

pub fn change_flag(
    handle: &Handle,
    instance: u64,
    selector_id: &str,
    on: bool,
) -> wire::RoomResponse {
    send(
        handle,
        instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: selector_id.to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Flag(on)),
        }),
    )
}

pub fn lifecycle(handle: &Handle, phase: wire::room_lifecycle::Phase) -> wire::RoomResponse {
    room_call(
        handle,
        wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
            phase: phase as i32,
            ..Default::default()
        }),
    )
}

pub fn background(handle: &Handle) -> wire::RoomResponse {
    lifecycle(handle, wire::room_lifecycle::Phase::Background)
}

pub fn foreground(handle: &Handle) -> wire::RoomResponse {
    lifecycle(handle, wire::room_lifecycle::Phase::Foreground)
}

pub fn text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("room"))
}

pub fn key_of(shown: &wire::RoomShown) -> &str {
    &shown.room.as_ref().expect("room").key
}

pub fn status_of(shown: &wire::RoomShown) -> Option<&wire::RoomStatusLine> {
    shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
}

pub fn owner_prompt(response: &wire::RoomResponse) -> Option<u64> {
    response.effects.iter().find_map(|effect| {
        matches!(
            effect.kind.as_ref(),
            Some(wire::shell_effect::Kind::OwnerCheck(check)) if !check.cancel
        )
        .then_some(effect.effect_id)
    })
}

pub fn cancels_owner_prompt(response: &wire::RoomResponse, other_than: u64) -> bool {
    response.effects.iter().any(|effect| {
        effect.effect_id != other_than
            && matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(check)) if check.cancel
            )
    })
}

pub fn owner_answer(
    handle: &Handle,
    instance: u64,
    effect_id: u64,
    owner: wire::ShellOwner,
) -> wire::RoomResponse {
    effect_answer(
        handle,
        instance,
        effect_id,
        wire::shell_effect_result::Outcome::Owner(owner),
    )
}

pub fn effect_answer(
    handle: &Handle,
    instance: u64,
    effect_id: u64,
    outcome: wire::shell_effect_result::Outcome,
) -> wire::RoomResponse {
    send(
        handle,
        instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id,
            outcome: Some(outcome),
        }),
    )
}

pub fn passed() -> wire::ShellOwner {
    wire::ShellOwner {
        passed: true,
        ..Default::default()
    }
}

pub fn cancelled() -> wire::ShellOwner {
    wire::ShellOwner {
        cancelled: true,
        ..Default::default()
    }
}

pub fn refused() -> wire::ShellOwner {
    wire::ShellOwner::default()
}

/// Taps the wall's Unlock and answers the phone-owner check it raises.
pub fn unlock_wall(
    handle: &Handle,
    wall: &wire::RoomShown,
    owner: wire::ShellOwner,
) -> wire::RoomShown {
    let ask = tap(handle, wall.instance, "wall/unlock");
    let effect = owner_prompt(&ask).expect("unlock asks the phone owner");
    first(owner_answer(handle, wall.instance, effect, owner))
}

pub fn command(handle: &Handle, name: &str, input: Value, key: &str) -> Value {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
    outcome.output
}

pub fn reader(handle: &Handle) -> Reader {
    Reader::open(
        handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("vault path"),
    )
    .expect("reader")
}

/// A login with one sealed password, sealed by the open Locker session against the field's own id.
pub fn add_login(handle: &Handle, item: &str, title: &str, field: &str, secret: &str) {
    let (ciphertext, key_id) = handle
        .locker_seal_field(field, secret)
        .expect("seal under the open session");
    command(
        handle,
        "locker.add_item",
        json!({
            "item_id": item,
            "type": "login",
            "title": title,
            "fields": [{
                "field_id": field,
                "field_key": "password",
                "label": "Password",
                "kind": "sealed",
                "value": ciphertext,
                "key_id": key_id
            }]
        }),
        &format!("seed-{item}"),
    );
}
