use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const VCARD: &[u8] = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Existing Contact\r\nEMAIL:existing@example.com\r\nTITLE:Designer\r\nEND:VCARD\r\nBEGIN:VCARD\r\nVERSION:3.0\r\nFN:Imported Contact\r\nN:Contact;Imported;;;\r\nEND:VCARD\r\n";
const UPDATE_ONLY_VCARD: &[u8] =
    b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Existing Contact\r\nEMAIL:existing@example.com\r\nTITLE:Researcher\r\nEND:VCARD\r\n";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("valid test recovery phrase")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("people-import")),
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

fn tap(selector_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector_id.to_owned(),
    })
}

fn import_vcard(handle: &Handle, instance: u64, bytes: &[u8]) -> wire::RoomResponse {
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
    let staged = stage(handle, bytes);
    let result = wire::ShellEffectResult {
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
    };
    let preview = call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(result)),
            }),
        }),
    );
    let review = preview.shown.last().expect("People review is shown");
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: review.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("confirm/yes")),
            }),
        }),
    )
}

fn preview_vcard(handle: &Handle, instance: u64, bytes: &[u8]) -> wire::RoomResponse {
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
    let staged = stage(handle, bytes);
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

#[test]
fn staged_vcard_is_previewed_before_confirmed_import() {
    let dir = tempfile::tempdir().expect("temp directory");
    let handle = phone(dir.path());
    let seeded = handle
        .command(
            "person.add",
            &serde_json::json!({ "title": "Existing Contact" }),
            "seed-existing-contact",
        )
        .expect("existing contact is created for the merge fixture");
    let existing_id = seeded.output["id"].as_str().expect("existing id");
    handle
        .command(
            "person.save_contact_point",
            &serde_json::json!({
                "id": existing_id,
                "kind": "email",
                "value": "existing@example.com"
            }),
            "seed-existing-contact-email",
        )
        .expect("existing contact email");
    let opened = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "people".to_owned(),
            tab: "people".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let root = opened.shown.last().expect("People root is open");

    let requested = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: root.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("more/import")),
            }),
        }),
    );
    let pick = requested
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickFile(_))))
        .unwrap_or_else(|| {
            panic!(
                "import did not request a picker: {requested:?}; root={:?}",
                root.room.as_ref().map(snapshot::render)
            )
        });
    let staged = stage(&handle, VCARD);
    let preview = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: root.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: pick.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Picked(
                            wire::ShellPicked {
                                items: vec![wire::ShellPickedItem {
                                    // A provider may omit the display name; MIME still identifies
                                    // this as a VCF and the preview remains explicit.
                                    name: String::new(),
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
    );
    let review = preview.shown.last().expect("People review is shown");
    let review_text = snapshot::render(review.room.as_ref().expect("review room exists"));
    assert!(review_text.contains("\"Import people\""), "{review_text}");
    assert!(review_text.contains("New people · 1"), "{review_text}");
    assert!(review_text.contains("Import 2 people"), "{review_text}");
    assert!(review_text.contains("Choose again"), "{review_text}");
    assert!(review_text.contains("confirm/yes"), "{review_text}");
    assert!(
        preview.effects.is_empty(),
        "preview does not write to the OS"
    );

    let confirmed = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: review.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("confirm/yes")),
            }),
        }),
    );
    let result = confirmed.shown.last().expect("People root returns");
    assert!(
        snapshot::render(result.room.as_ref().expect("room exists")).contains("Imported Contact"),
        "only the explicit confirmation imports the contact"
    );
    assert!(
        result
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|line| !line.action_label.is_empty()),
        "the import command reports its undo action"
    );
    let undone = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: result.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("status/undo")),
            }),
        }),
    );
    let after_undo = undone.shown.last().expect("undo refreshes People");
    let text = snapshot::render(after_undo.room.as_ref().expect("room exists"));
    assert!(!text.contains("Imported Contact"), "{text}");
    assert!(text.contains("Existing Contact"), "{text}");
    assert!(
        !text.contains("Designer"),
        "the existing row's imported edit was restored: {text}"
    );

    let updated = import_vcard(&handle, after_undo.instance, UPDATE_ONLY_VCARD);
    let updated = updated.shown.last().expect("updated People root returns");
    let text = snapshot::render(updated.room.as_ref().expect("room exists"));
    assert!(
        text.contains("Researcher"),
        "the existing row was updated: {text}"
    );
    assert!(
        updated
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|line| !line.action_label.is_empty()),
        "an update-only import has one Undo"
    );
    let undone = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: updated.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("status/undo")),
            }),
        }),
    );
    let undone = undone.shown.last().expect("update Undo refreshes People");
    let text = snapshot::render(undone.room.as_ref().expect("room exists"));
    assert!(text.contains("Existing Contact"), "{text}");
    assert!(
        !text.contains("Researcher"),
        "update-only Undo restores prior state: {text}"
    );
}

#[test]
fn touch_tab_import_uses_the_same_picker_preview_and_confirm_flow() {
    let dir = tempfile::tempdir().expect("temp directory");
    let handle = phone(dir.path());
    let other = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "photos".to_owned(),
            tab: "photos".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let other_tab = other.shown.last().expect("Photos tab is open");
    let opened = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "people/touch".to_owned(),
            tab: "people".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let lists = opened.shown.last().expect("Touch tab is open");
    let requested = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: lists.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("more/import")),
            }),
        }),
    );
    let picker = requested
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickFile(_))))
        .expect("Lists import opens a picker");
    let staged = stage(&handle, VCARD);
    let picked = wire::ShellEffectResult {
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
    };
    let foreign = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: other_tab.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(picked.clone())),
            }),
        }),
    );
    assert!(
        foreign.effects.is_empty(),
        "a different room cannot consume the result"
    );
    let preview = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: lists.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(picked.clone())),
            }),
        }),
    );
    let review = preview
        .shown
        .last()
        .unwrap_or_else(|| panic!("import result did not update Lists: {preview:?}"));
    let stale = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: lists.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(picked)),
            }),
        }),
    );
    assert!(
        stale.effects.is_empty(),
        "a consumed result cannot be replayed"
    );
    let review_text = snapshot::render(review.room.as_ref().expect("review room exists"));
    assert!(review_text.contains("Import"), "{review_text}");
    assert!(review_text.contains("New people · 2"), "{review_text}");
    assert!(review_text.contains("#confirm/yes"), "{review_text}");
    assert!(
        preview.effects.is_empty(),
        "file selection only prepares the dry-run preview"
    );

    let confirmed = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: review.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("confirm/yes")),
            }),
        }),
    );
    let result = confirmed.shown.last().expect("Lists returns after import");
    assert!(
        result
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|line| !line.action_label.is_empty()),
        "successful import reports its Undo"
    );
    let people = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: result.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("tab/people")),
            }),
        }),
    );
    let people = people.shown.last().expect("People tab opens after import");
    let text = snapshot::render(people.room.as_ref().expect("People room exists"));
    assert!(
        text.contains("Imported Contact"),
        "confirmed import creates data: {text}"
    );
}

#[test]
fn vcard_preview_reports_cards_beyond_the_import_limit() {
    let dir = tempfile::tempdir().expect("temp directory");
    let handle = phone(dir.path());
    let opened = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "people".to_owned(),
            tab: "people".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let root = opened.shown.last().expect("People root is open");
    let mut vcard = Vec::with_capacity(800_000);
    for index in 0..20_001 {
        vcard.extend_from_slice(
            format!("BEGIN:VCARD\r\nFN:Contact {index}\r\nEND:VCARD\r\n").as_bytes(),
        );
    }

    let preview = preview_vcard(&handle, root.instance, &vcard);
    let review = preview.shown.last().expect("review is shown");
    let text = snapshot::render(review.room.as_ref().expect("review room exists"));
    assert!(
        text.contains("1 contact was omitted by the import limit."),
        "{text}"
    );
    assert!(text.contains("confirm/yes"), "{text}");
    assert!(
        preview.effects.is_empty(),
        "preview does not commit the import"
    );
    assert!(
        review
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_none_or(|line| line.action_selector_id.is_empty()),
        "preview does not offer an Undo before confirmation"
    );
}
