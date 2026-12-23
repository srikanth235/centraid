//! One fast phone and the calls a shell makes on it, shared by the promise modules.

use std::path::Path;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::{Args, Read, Reader};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::Value;

pub const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                         abandon abandon abandon abandon abandon abandon abandon abandon \
                         abandon abandon abandon abandon abandon abandon abandon art";
pub const NOW: i64 = 1_795_687_200_000;

pub fn bare_phone(dir: &Path, ids: &str) -> Handle {
    bare_phone_at(dir, ids, clock())
}

fn bare_phone_at(dir: &Path, ids: &str, clock: Arc<FixedClock>) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .for_fast_test()
            .with_seed(seed, 0)
            .with_clock(clock, Arc::new(SeededIds::new(ids))),
    )
    .expect("the core opens")
}

pub fn phone_without_bytes(dir: &Path, ids: &str) -> Handle {
    let handle = bare_phone(dir, ids);
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("the vault is founded");
    centraid_screens::attach(&handle);
    handle
}

pub fn phone(dir: &Path, ids: &str) -> Handle {
    phone_at(dir, ids, Arc::new(FixedClock::at(NOW)))
}

pub const A_SITTING: i64 = 11 * 60_000;

pub fn clock() -> Arc<FixedClock> {
    Arc::new(FixedClock::at(NOW))
}

pub fn phone_at(dir: &Path, ids: &str, clock: Arc<FixedClock>) -> Handle {
    let handle = bare_phone_at(dir, ids, clock);
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("the vault is founded");
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("the byte store opens");
    centraid_screens::attach(&handle);
    handle
}

pub fn command(handle: &Handle, name: &str, input: Value, key: &str) -> Value {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
    outcome.output
}

pub fn call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("the room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(response) => response,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open_as(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("the room is shown")
}

pub fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    open_as(handle, key, true)
}

pub fn push(handle: &Handle, key: &str) -> wire::RoomShown {
    open_as(handle, key, false)
}

pub fn send_all(
    handle: &Handle,
    instance: u64,
    kind: wire::room_event::Kind,
) -> wire::RoomResponse {
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

pub fn send(
    handle: &Handle,
    shown: &wire::RoomShown,
    kind: wire::room_event::Kind,
) -> wire::RoomResponse {
    send_all(handle, shown.instance, kind)
}

pub fn tap(selector: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector.to_owned(),
        ..Default::default()
    })
}

pub fn text_change(selector_id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector_id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Text(value.to_owned())),
    })
}

pub fn last(response: wire::RoomResponse) -> wire::RoomShown {
    response.shown.into_iter().last().expect("a room is shown")
}

pub fn rendered(shown: &wire::RoomShown) -> String {
    centraid_screens::room::snapshot::render(shown.room.as_ref().expect("a room"))
}

pub fn read<R>(handle: &Handle, read: &Read<R>, args: &Args) -> Vec<R> {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("the vault path");
    Reader::open(path)
        .expect("a registered reader")
        .run(read, args)
        .expect("the read answers")
        .rows
}

pub fn stage_bytes(handle: &Handle, media_type: &str, bytes: &[u8]) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("a stage frame answers");
        let wire::response::Kind::Stage(stage) = answer.kind.expect("a stage answer") else {
            panic!("not a stage response");
        };
        stage.kind.expect("a stage kind")
    };
    let wire::stage_response::Kind::Begun(begun) = frame(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: media_type.to_owned(),
            byte_size: bytes.len() as u64,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("stage begin");
    };
    let wire::stage_response::Kind::Chunked(_) =
        frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }))
    else {
        panic!("stage chunk");
    };
    let wire::stage_response::Kind::Handle(staged) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("stage end");
    };
    staged
}

pub fn open_tab(handle: &Handle, key: &str, tab: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("the room is shown")
}
