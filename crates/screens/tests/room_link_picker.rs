use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::notes as note_reads;
use centraid_domain::apps::photos as photo_reads;
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const PERSON: &str = "01900000-0000-7000-8000-000000009010";
const NOTE: &str = "01900000-0000-7000-8000-000000009020";
const BOOK: &str = "01900000-0000-7000-8000-000000009030";
const PHOTO_SOURCE: &str = "01900000-0000-7000-8000-000000009040";
const PHOTO_PLACE: &str = "01900000-0000-7000-8000-000000009050";
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("link-picker")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .unwrap();
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("the byte store opens");
    centraid_screens::attach(&handle);
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(resp) => resp.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn stage(handle: &Handle, media_type: &str, bytes: &[u8]) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                })),
            })
            .expect("stage frame");
        let wire::response::Kind::Stage(stage) = answer.kind.expect("stage answer") else {
            panic!("stage response");
        };
        stage.kind.expect("stage kind")
    };
    let wire::stage_response::Kind::Begun(begun) =
        frame(wire::stage_request::Kind::Begin(wire::StageBegin {
            media_type: media_type.to_owned(),
            byte_size: bytes.len() as u64,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        }))
    else {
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

fn send_response(
    handle: &Handle,
    instance: u64,
    kind: wire::room_event::Kind,
) -> wire::RoomResponse {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance,
                    event: Some(wire::RoomEvent { kind: Some(kind) }),
                })),
            })),
        })
        .expect("room event");
    let wire::response::Kind::Room(response) = answer.kind.expect("room response") else {
        panic!("room response");
    };
    response
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "people".to_owned(),
            root: false,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn open_photo(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "photos".to_owned(),
            root,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
    .remove(0)
}

fn tap(selector_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector_id.to_owned(),
    })
}

#[test]
fn link_picker_adds_a_search_result_and_undoes_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    for (command, input, key) in [
        (
            "person.add",
            json!({"id": PERSON, "title": "Priya Nair"}),
            "person",
        ),
        (
            "container.create",
            json!({"id": BOOK, "kind": "notebook", "title": "General"}),
            "notebook",
        ),
        (
            "note.create",
            json!({"id": NOTE, "title": "Kitchen plans", "body": "Ideas", "notebook_id": BOOK}),
            "note",
        ),
    ] {
        let done = handle.command(command, &input, key).expect("seed command");
        assert_eq!(done.status, centraid_vault::CommandStatus::Executed);
    }

    let detail = open(&handle, &format!("person/{PERSON}"));
    let picker = send(&handle, detail.instance, tap("footer/linked/add"));
    let searched = send(
        &handle,
        picker.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/query".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Text("Kitchen".to_owned())),
        }),
    );
    let room = searched.room.as_ref().expect("link picker is shown");
    assert!(snapshot::render(room).contains(&format!("target/{NOTE}")));

    let added = send(&handle, searched.instance, tap(&format!("target/{NOTE}")));
    let rendered = snapshot::render(added.room.as_ref().expect("person detail returns"));
    assert!(rendered.contains("Kitchen plans"), "{rendered}");
    assert!(
        rendered.contains("Undo"),
        "the link action offers Undo: {rendered}"
    );

    let undone = send(&handle, added.instance, tap("status/undo"));
    let rendered = snapshot::render(undone.room.as_ref().expect("person detail returns"));
    // The note is dated the same day, so Around this may still list it; the link itself is gone.
    let connected = rendered
        .split("mentioned_in \"Around this\"")
        .next()
        .unwrap_or("");
    assert!(!connected.contains("Kitchen plans"), "{rendered}");

    let relinked = send(&handle, undone.instance, tap("footer/linked/add"));
    let searched = send(
        &handle,
        relinked.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/query".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Text("Kitchen".to_owned())),
        }),
    );
    let added_again = send(&handle, searched.instance, tap(&format!("target/{NOTE}")));
    let removed = send(
        &handle,
        added_again.instance,
        tap(&format!("linked/{NOTE}/remove")),
    );
    let rendered = snapshot::render(removed.room.as_ref().expect("person detail returns"));
    let connected = rendered
        .split("mentioned_in \"Around this\"")
        .next()
        .unwrap_or("");
    assert!(
        !connected.contains("Kitchen plans"),
        "unlink removes the target: {rendered}"
    );
    assert!(rendered.contains("Undo"), "unlink offers Undo: {rendered}");
    let restored = send(&handle, removed.instance, tap("status/undo"));
    let rendered = snapshot::render(restored.room.as_ref().expect("person detail returns"));
    assert!(
        rendered.contains("Kitchen plans"),
        "Undo restores the link: {rendered}"
    );
}

#[test]
fn a_mention_comes_off_a_page_with_its_remove_key_and_undo_puts_the_brackets_back() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    for (command, input, key) in [
        (
            "person.add",
            json!({"id": PERSON, "title": "Priya Nair"}),
            "person",
        ),
        (
            "note.create",
            json!({"id": NOTE, "title": "Kitchen plans", "body": "Ask [[Priya Nair]] about the oven."}),
            "note",
        ),
    ] {
        let done = handle.command(command, &input, key).expect("seed command");
        assert_eq!(done.status, centraid_vault::CommandStatus::Executed);
    }
    let body = |handle: &Handle| -> String {
        let vault_path = handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("vault path");
        let reader = Reader::open(vault_path).expect("the note reads");
        let answer = reader
            .run(&note_reads::BY_ID, &Args::new().text("id", NOTE))
            .expect("the note reads");
        answer.rows.into_iter().next().expect("a note").body
    };

    let detail = open(&handle, &format!("person/{PERSON}"));
    let shown = snapshot::render(detail.room.as_ref().expect("person detail"));
    assert!(
        shown.contains(&format!("#backlink/{NOTE}/remove")),
        "a Mentioned in row carries its remove key: {shown}"
    );
    let removed = send(
        &handle,
        detail.instance,
        tap(&format!("backlink/{NOTE}/remove")),
    );
    let rendered = snapshot::render(removed.room.as_ref().expect("person detail returns"));
    assert!(
        !rendered.contains(&format!("#backlink/{NOTE}")),
        "the mention is gone from the page: {rendered}"
    );
    assert!(
        rendered.contains("Undo"),
        "removing offers Undo: {rendered}"
    );
    assert_eq!(body(&handle), "Ask Priya Nair about the oven.");

    let restored = send(&handle, removed.instance, tap("status/undo"));
    let rendered = snapshot::render(restored.room.as_ref().expect("person detail returns"));
    assert!(
        rendered.contains(&format!("#backlink/{NOTE}")),
        "Undo puts the mention back: {rendered}"
    );
    assert_eq!(body(&handle), "Ask [[Priya Nair]] about the oven.");
}

#[test]
fn staged_file_picker_adds_a_real_homed_attachment_with_undo() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    for (command, input, key) in [
        (
            "container.create",
            json!({"id": BOOK, "kind": "notebook", "title": "General"}),
            "notebook",
        ),
        (
            "note.create",
            json!({"id": NOTE, "title": "Kitchen plans", "body": "Ideas", "notebook_id": BOOK}),
            "note",
        ),
    ] {
        let done = handle.command(command, &input, key).expect("seed command");
        assert_eq!(done.status, centraid_vault::CommandStatus::Executed);
    }
    let note = open(&handle, &format!("notes/note/{NOTE}/attachments"));
    let chosen = send_response(&handle, note.instance, tap("attach/add/file"));
    let effect = chosen
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::PickFile(_))
            )
        })
        .expect("the attachment menu opens the native file picker");
    let bytes = b"%PDF-1.7\nreceipt bytes";
    let staged = stage(&handle, "application/pdf", bytes);
    let staged_hash = staged.content_hash.clone();
    let attached = send_response(
        &handle,
        note.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "Receipt.pdf".to_owned(),
                        media_type: "application/pdf".to_owned(),
                        size: staged.byte_size,
                        stage_handle: Some(staged),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    let shown = attached.shown.first().expect("note detail returns");
    let text = snapshot::render(shown.room.as_ref().expect("note room"));
    assert!(text.contains("Receipt.pdf"), "{text}");
    assert_eq!(
        shown
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );

    let vault_path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let reader = Reader::open(vault_path).expect("note assets are readable");
    let asset = reader
        .run(&note_reads::ASSETS, &Args::new().text("id", NOTE))
        .expect("asset read")
        .rows
        .into_iter()
        .find(|asset| asset.name == "Receipt.pdf")
        .expect("the attachment belongs to this note");
    assert_eq!(asset.blob, staged_hash);
    assert_eq!(asset.media_type, "application/pdf");

    let urls = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                refs: vec![wire::ContentRef {
                    content_id: staged_hash.clone(),
                    ..Default::default()
                }],
            })),
        })
        .expect("ContentUrls resolves the staged blob")
        .kind
        .expect("ContentUrls response");
    let wire::response::Kind::ContentUrls(urls) = urls else {
        panic!("ContentUrls response");
    };
    let location = urls.urls.first().expect("one local attachment");
    assert_eq!(location.content_id, staged_hash);
    assert_eq!(location.media_type, "application/pdf");
    assert_eq!(
        location.byte_size,
        i64::try_from(bytes.len()).expect("fixture size fits i64")
    );
    assert_eq!(location.source, wire::ContentSource::Store as i32);
    let path = location.path.as_ref().expect("attachment path");
    assert_eq!(std::fs::read(path).expect("attachment bytes"), bytes);
}

#[test]
fn docs_scan_sheet_imports_the_staged_capture_as_a_scan() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let add = open(&handle, "docs/add");
    let picker = send_response(&handle, add.instance, tap("add/scan"));
    let effect = picker
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::ScanDocument(_))
            )
        })
        .expect("Docs starts the document scanner");
    let staged = stage(&handle, "application/pdf", b"%PDF-1.7\nscanned page");
    let added = send_response(
        &handle,
        add.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "Lease scan.pdf".to_owned(),
                        media_type: "application/pdf".to_owned(),
                        size: staged.byte_size,
                        stage_handle: Some(staged),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    assert!(
        added.shown.iter().any(|shown| shown
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|line| line.action_label == "Undo")),
        "scan import should be an undoable document.add: {:#?}",
        added.shown
    );
    let docs = open(&handle, "docs");
    let rendered = snapshot::render(docs.room.as_ref().unwrap());
    assert!(
        rendered.contains("Lease scan.pdf"),
        "scanned document is imported: {rendered}"
    );
}

#[test]
fn photo_picker_saves_an_edited_copy_with_source_moment_place_and_cancel_safety() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let place = handle
        .command(
            "place.add",
            &serde_json::json!({"id": PHOTO_PLACE, "title": "Baker Beach"}),
            "photo-place",
        )
        .expect("place command");
    assert_eq!(place.status, centraid_vault::CommandStatus::Executed);
    let source_bytes = stage(&handle, "image/png", TINY_PNG);
    let source_hash = source_bytes.content_hash.clone();
    let source = handle
        .command(
            "photo.add",
            &serde_json::json!({
                "id": PHOTO_SOURCE,
                "title": "Original beach photo",
                "blob": source_hash,
                "size": source_bytes.byte_size,
                "media_type": "image/png",
                "form": "photo",
                "taken_at": "2026-11-20T10:15:00.000Z",
                "place_id": PHOTO_PLACE
            }),
            "photo-source",
        )
        .expect("source photo command");
    assert_eq!(source.status, centraid_vault::CommandStatus::Executed);

    let viewer = open_photo(&handle, &format!("photos/photo/{PHOTO_SOURCE}"), false);
    let sheet = send(&handle, viewer.instance, tap("viewer/menu/edited-copy"));
    assert_eq!(
        sheet.room.as_ref().unwrap().key,
        format!("photos/photo/{PHOTO_SOURCE}/edited-copy")
    );
    let picker = send_response(&handle, sheet.instance, tap("edited-copy/choose"));
    let effect = picker
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::PickPhoto(_))
            )
        })
        .expect("the route asks the native photo picker for the finished edit");
    let cancelled = send_response(
        &handle,
        sheet.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Failed(
                wire::ShellFailed {
                    cancelled: true,
                    ..Default::default()
                },
            )),
        }),
    );
    assert!(
        cancelled
            .shown
            .last()
            .unwrap()
            .room
            .as_ref()
            .unwrap()
            .status_line
            .is_none()
    );

    let picker = send_response(&handle, sheet.instance, tap("edited-copy/choose"));
    let effect = picker
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::PickPhoto(_))
            )
        })
        .expect("picker can be retried after cancellation");
    let failed = send_response(
        &handle,
        sheet.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Failed(
                wire::ShellFailed {
                    reason: "UNAVAILABLE".to_owned(),
                    cancelled: false,
                    ..Default::default()
                },
            )),
        }),
    );
    assert!(
        failed
            .shown
            .last()
            .unwrap()
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .is_some_and(|line| line.refused)
    );

    let picker = send_response(&handle, sheet.instance, tap("edited-copy/choose"));
    let effect = picker
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::PickPhoto(_))
            )
        })
        .expect("the picker can be opened again after cancel");
    let staged = stage(&handle, "image/png", b"member finished image bytes");
    let expected_blob = staged.content_hash.clone();
    let added = send_response(
        &handle,
        sheet.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "finished-edit.png".to_owned(),
                        media_type: "image/png".to_owned(),
                        size: staged.byte_size,
                        stage_handle: Some(staged),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    assert_eq!(
        added
            .shown
            .last()
            .unwrap()
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );

    let library = open_photo(&handle, "photos", true);
    let ready = match library.room.as_ref().unwrap().state.as_ref().unwrap() {
        wire::room::State::Ready(ready) => ready,
        other => panic!("Photos library is ready: {other:?}"),
    };
    let photo_ids = ready
        .blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid),
            _ => None,
        })
        .flat_map(|grid| grid.sections.iter())
        .flat_map(|section| section.tiles.iter())
        .filter_map(|tile| tile.thumb.as_ref().map(|thumb| thumb.r#ref.clone()))
        .collect::<Vec<_>>();
    let content = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                refs: photo_ids
                    .iter()
                    .map(|id| wire::ContentRef {
                        content_id: id.clone(),
                        owner_type: "photo".to_owned(),
                        owner_id: id.clone(),
                    })
                    .collect(),
            })),
        })
        .expect("the photo locations resolve");
    let wire::response::Kind::ContentUrls(content) = content.kind.expect("content URLs") else {
        panic!("content URL response");
    };
    let location = content
        .urls
        .iter()
        .find(|location| {
            location.path.as_ref().is_some_and(|path| {
                std::fs::read(path).is_ok_and(|bytes| bytes == b"member finished image bytes")
            })
        })
        .expect("the independent photo has the picked bytes");
    let edited_id = location.content_id.clone();
    assert_ne!(edited_id, PHOTO_SOURCE);
    assert_eq!(location.source, wire::ContentSource::Store as i32);
    assert_eq!(location.media_type, "image/png");
    assert!(location.embeddable);
    let vault_path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("the vault path is available");
    let reader = Reader::open(vault_path).expect("photo rows are readable");
    let photo = |id: &str| {
        reader
            .run(&photo_reads::BY_ID, &Args::new().text("id", id))
            .expect("photo read succeeds")
            .rows
            .into_iter()
            .next()
            .expect("photo row exists")
    };
    let source = photo(PHOTO_SOURCE);
    let edited_row = photo(&edited_id);
    assert_eq!(
        source.blob, source_bytes.content_hash,
        "source blob is read from the vault"
    );
    assert_eq!(
        edited_row.blob, expected_blob,
        "edited blob matches staged bytes"
    );
    assert_ne!(
        edited_row.blob, source.blob,
        "editing creates independent bytes"
    );
    let bytes = std::fs::read(location.path.as_ref().expect("edited photo path"))
        .expect("the edited photo bytes are present");
    assert_eq!(bytes, b"member finished image bytes");

    let edited = open_photo(&handle, &format!("photos/photo/{edited_id}"), false);
    let details = send(&handle, edited.instance, tap("viewer/media"));
    let rendered = snapshot::render(details.room.as_ref().unwrap());
    assert!(
        rendered.contains("Edited from"),
        "lineage is visible: {rendered}"
    );
    assert!(
        rendered.contains("Original beach photo"),
        "source photo is named: {rendered}"
    );
    assert!(
        rendered.contains("Baker Beach"),
        "source place is inherited: {rendered}"
    );
    assert!(
        rendered.contains("20 November 2026"),
        "source moment is inherited: {rendered}"
    );

    let unchanged = open_photo(&handle, &format!("photos/photo/{PHOTO_SOURCE}"), false);
    let unchanged = send(&handle, unchanged.instance, tap("viewer/media"));
    let rendered = snapshot::render(unchanged.room.as_ref().unwrap());
    assert!(
        rendered.contains("Original beach photo"),
        "the original remains: {rendered}"
    );
    assert!(
        !rendered.contains("Edited from"),
        "the original has no parent lineage: {rendered}"
    );
}
