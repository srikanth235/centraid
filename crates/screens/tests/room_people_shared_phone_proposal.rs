use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::{
    apps::people as people_reads,
    read::{Args, Reader},
};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const VCARD: &[u8] = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Anna Smith\r\nORG:North Studio\r\nTEL:555-0199\r\nEMAIL:anna@example.com\r\nEND:VCARD\r\n";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("valid test recovery phrase")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("shared-phone-proposal")),
            ),
    )
    .expect("core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault exists");
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("owned byte store opens");
    centraid_screens::attach(&handle);
    handle
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call succeeds")
        .kind
        .expect("response has a kind");
    let wire::response::Kind::Room(response) = answer else {
        panic!("expected a Room response")
    };
    response
}

fn tap(selector_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector_id.to_owned(),
    })
}

fn stage(handle: &Handle, bytes: &[u8]) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("staging call succeeds")
            .kind
            .expect("staging response has a kind");
        let wire::response::Kind::Stage(response) = answer else {
            panic!("expected Stage response")
        };
        response.kind.expect("Stage response has a result")
    };
    let wire::stage_response::Kind::Begun(begun) = frame(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: "text/vcard".to_owned(),
            byte_size: bytes.len() as u64,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("stage did not begin")
    };
    for (seq, payload) in bytes.chunks(512 * 1024).enumerate() {
        let wire::stage_response::Kind::Chunked(_) =
            frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
                staging_id: begun.staging_id.clone(),
                seq: u64::try_from(seq).expect("few test chunks"),
                payload: payload.to_vec(),
            }))
        else {
            panic!("stage did not accept the bytes")
        };
    }
    let wire::stage_response::Kind::Handle(staged) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("stage did not produce a held handle")
    };
    staged
}

fn preview(handle: &Handle, instance: u64) -> wire::RoomResponse {
    let requested = call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("more/import")),
            }),
        }),
    );
    let picker = requested
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickFile(_))))
        .expect("import opens a native file picker");
    let staged = stage(handle, VCARD);
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: picker.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Picked(
                            wire::ShellPicked {
                                items: vec![wire::ShellPickedItem {
                                    name: "contacts.vcf".to_owned(),
                                    media_type: "text/vcard".to_owned(),
                                    size: staged.byte_size,
                                    stage_handle: Some(staged),
                                    ..Default::default()
                                }],
                            },
                        )),
                    },
                )),
            }),
        }),
    )
}

fn people(handle: &Handle) -> Vec<centraid_domain::apps::people::PersonSummary> {
    let reader = Reader::open(handle.path()).expect("reader opens");
    reader
        .run(&people_reads::LIST, &Args::new())
        .expect("people list reads")
        .rows
}

#[test]
fn shared_phone_match_is_named_in_preview_cancelled_without_writes_then_confirmed() {
    let dir = tempfile::tempdir().expect("temp directory");
    let handle = phone(dir.path());
    let existing = handle
        .command("person.add", &json!({ "title": "Bob Smith" }), "seed-bob")
        .expect("existing person is created")
        .output["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    handle
        .command(
            "person.save_contact_point",
            &json!({ "id": existing, "kind": "phone", "value": "555 0199" }),
            "seed-bob-phone",
        )
        .expect("phone is attached to the existing person");
    let people_before = people(&handle);

    let opened = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "people".to_owned(),
            tab: "people".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let root = opened.shown.last().expect("People root opens");
    let reviewed = preview(&handle, root.instance);
    let proposal = reviewed.shown.last().expect("review is shown");
    let text = snapshot::render(proposal.room.as_ref().expect("review room"));
    assert!(
        text.contains("Anna Smith → Bob Smith"),
        "review must identify both people in the proposed match: {text}"
    );
    assert!(
        reviewed.effects.is_empty(),
        "preview does not write to the OS or vault"
    );

    let cancelled = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: proposal.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("confirm/no")),
            }),
        }),
    );
    let cancelled_root = cancelled.shown.last().expect("cancel returns to People");
    let after_cancel = people(&handle);
    assert_eq!(after_cancel.len(), people_before.len());
    assert!(after_cancel.iter().any(|person| person.id == existing));
    let contacts = Reader::open(handle.path())
        .expect("reader opens")
        .run(
            &people_reads::CONTACT_POINTS,
            &Args::new().text("person", &existing),
        )
        .expect("contact points read");
    assert_eq!(contacts.rows.len(), 1, "cancel leaves the phone only");

    let reviewed = preview(&handle, cancelled_root.instance);
    let proposal = reviewed.shown.last().expect("second review is shown");
    let text = snapshot::render(proposal.room.as_ref().expect("review room"));
    assert!(text.contains("Anna Smith → Bob Smith"), "{text}");
    let confirmed = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: proposal.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("confirm/yes")),
            }),
        }),
    );
    let result = confirmed
        .shown
        .last()
        .expect("confirmation returns to People");
    let rows = people(&handle);
    assert_eq!(
        rows.len(),
        people_before.len(),
        "the match merges, it does not create Anna separately"
    );
    let bob = rows
        .iter()
        .find(|person| person.id == existing)
        .expect("existing person remains");
    assert_eq!(bob.org.as_deref(), Some("North Studio"));
    let contacts = Reader::open(handle.path())
        .expect("reader opens")
        .run(
            &people_reads::CONTACT_POINTS,
            &Args::new().text("person", &existing),
        )
        .expect("contact points read");
    assert!(
        contacts
            .rows
            .iter()
            .any(|row| row.value == "anna@example.com")
    );
    assert!(
        result.room.is_some(),
        "the confirmed import has a rendered result"
    );
}
