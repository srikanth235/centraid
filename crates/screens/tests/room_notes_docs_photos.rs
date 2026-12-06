use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

const BOOK_ID: &str = "01900000-0000-7000-8000-000000001010";
const NOTE_STARRED_ID: &str = "01900000-0000-7000-8000-000000001020";
const NOTE_PLAIN_ID: &str = "01900000-0000-7000-8000-000000001030";
const NOTE_JOURNAL_ID: &str = "01900000-0000-7000-8000-000000001040";
const PERSON_ID: &str = "01900000-0000-7000-8000-000000001050";

const FOLDER_ID: &str = "01900000-0000-7000-8000-000000002010";
const SUBFOLDER_ID: &str = "01900000-0000-7000-8000-000000002020";
const DOC_TOP_ID: &str = "01900000-0000-7000-8000-000000002030";
const DOC_FOLDER_ID: &str = "01900000-0000-7000-8000-000000002040";
const DOC_HOMED_CAPTURE_ID: &str = "01900000-0000-7000-8000-000000002050";

const PHOTO_LIB_ID: &str = "01900000-0000-7000-8000-000000003010";
const PHOTO_STORED_ID: &str = "01900000-0000-7000-8000-000000003011";
const PHOTO_VIDEO_ID: &str = "01900000-0000-7000-8000-000000003020";
const PHOTO_HOMED_CAPTURE_ID: &str = "01900000-0000-7000-8000-000000003030";
const ALBUM_ID: &str = "01900000-0000-7000-8000-000000003040";
const PLACE_A_ID: &str = "01900000-0000-7000-8000-000000003050";
const PLACE_B_ID: &str = "01900000-0000-7000-8000-000000003060";
const EVENT_AT_PLACE_ID: &str = "01900000-0000-7000-8000-000000003070";

const SMALL_PNG: &[u8] = &[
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
                Arc::new(SeededIds::new("notes-docs-photos")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("the byte store opens");
    centraid_screens::attach(&handle);
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    room_response(handle, kind).shown
}

fn room_response(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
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
        wire::response::Kind::Room(resp) => resp,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str, tab: &str, root: bool) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> Vec<wire::RoomShown> {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

fn tap(id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: id.to_owned(),
    })
}

fn text_change(id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Text(value.to_owned())),
    })
}

fn cmd(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn ready_blocks(room: &wire::Room) -> &[wire::RoomBlock] {
    match room.state.as_ref() {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("room should be ready: {other:?}"),
    }
}

fn stage_bytes(handle: &Handle, media_type: &str, bytes: &[u8]) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("stage frame");
        let wire::response::Kind::Stage(stage) = answer.kind.expect("stage answer") else {
            panic!("stage response");
        };
        stage.kind.expect("stage kind")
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

fn seed_all(handle: &Handle) -> String {
    // The Vault now refuses document rows that point at bytes the local store does not hold.
    // Keep these valid fixture claims backed by real content-store entries.
    let blob_a = stage_bytes(handle, "text/plain", &vec![b'A'; 1_024]);
    let blob_b = stage_bytes(handle, "text/plain", &vec![b'B'; 1_280]);
    let photo_c = stage_bytes(handle, "image/jpeg", &vec![0x43; 120_000]);
    let photo_d = stage_bytes(handle, "video/mp4", &vec![0x44; 520_000]);
    cmd(
        handle,
        "person.add",
        json!({ "id": PERSON_ID, "title": "Priya Nair" }),
        "seed-person",
    );
    cmd(
        handle,
        "container.create",
        json!({ "id": BOOK_ID, "kind": "notebook", "title": "Field Notes" }),
        "seed-book",
    );
    cmd(
        handle,
        "note.create",
        json!({
            "id": NOTE_STARRED_ID,
            "title": "Trip Plan",
            "body": "Pack boots and call [[Priya Nair]].",
            "notebook_id": BOOK_ID
        }),
        "seed-note-1",
    );
    cmd(
        handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [NOTE_STARRED_ID] }),
        "seed-pin-1",
    );
    cmd(
        handle,
        "note.edit",
        json!({
            "id": NOTE_STARRED_ID,
            "body": "Pack boots, map, and call [[Priya Nair]]."
        }),
        "seed-note-1-v2",
    );
    cmd(
        handle,
        "note.create",
        json!({
            "id": NOTE_PLAIN_ID,
            "title": "Reading List",
            "body": "See [[Trip Plan]] for travel books.",
            "notebook_id": BOOK_ID
        }),
        "seed-note-2",
    );
    cmd(
        handle,
        "note.create",
        json!({
            "id": NOTE_JOURNAL_ID,
            "title": "Morning Walk",
            "body": "Clear sky over the harbour.",
            "journal_on": "2026-11-26"
        }),
        "seed-note-3",
    );
    cmd(
        handle,
        "tag.add",
        json!({ "ids": [NOTE_STARRED_ID], "label": "Travel" }),
        "seed-tag-1",
    );
    cmd(
        handle,
        "tag.add",
        json!({ "ids": [NOTE_PLAIN_ID], "label": "Trips" }),
        "seed-tag-2",
    );

    cmd(
        handle,
        "container.create",
        json!({ "id": FOLDER_ID, "kind": "folder", "title": "Tax 2026" }),
        "seed-folder",
    );
    cmd(
        handle,
        "container.create",
        json!({
            "id": SUBFOLDER_ID,
            "kind": "folder",
            "title": "Receipts",
            "parent": FOLDER_ID
        }),
        "seed-subfolder",
    );
    cmd(
        handle,
        "document.add",
        json!({
            "id": DOC_TOP_ID,
            "title": "Lease Summary",
            "blob": blob_a.content_hash.as_str(),
            "size": blob_a.byte_size,
            "media_type": "text/plain",
            "text": "Monthly rent due on the first."
        }),
        "seed-doc-top",
    );
    cmd(
        handle,
        "document.replace",
        json!({
            "id": DOC_TOP_ID,
            "blob": blob_b.content_hash.as_str(),
            "size": blob_b.byte_size,
            "media_type": "text/plain",
            "text": "Monthly rent due on the first. Renewal in May."
        }),
        "seed-doc-top-v2",
    );
    cmd(
        handle,
        "document.add",
        json!({
            "id": DOC_FOLDER_ID,
            "title": "W-2 Form.pdf",
            "blob": blob_a.content_hash.as_str(),
            "size": blob_a.byte_size,
            "media_type": "application/pdf",
            "folder_id": FOLDER_ID
        }),
        "seed-doc-folder",
    );
    // S12: a document captured inside a note must stay out of top-level Docs.
    cmd(
        handle,
        "document.add",
        json!({
            "id": DOC_HOMED_CAPTURE_ID,
            "title": "Homed Receipt Capture.pdf",
            "blob": blob_b.content_hash.as_str(),
            "size": blob_b.byte_size,
            "media_type": "application/pdf",
            "home": NOTE_STARRED_ID
        }),
        "seed-doc-homed",
    );

    cmd(
        handle,
        "place.add",
        json!({
            "id": PLACE_A_ID,
            "title": "Baker Beach",
            "address": "Gibson Rd, San Francisco"
        }),
        "seed-place-a",
    );
    cmd(
        handle,
        "place.add",
        json!({
            "id": PLACE_B_ID,
            "title": "Baker Beach North"
        }),
        "seed-place-b",
    );
    cmd(
        handle,
        "photo.add",
        json!({
            "id": PHOTO_LIB_ID,
            "title": "Golden Gate Fog",
            "blob": photo_c.content_hash.as_str(),
            "size": photo_c.byte_size,
            "media_type": "image/jpeg",
            "form": "photo",
            "taken_at": "2026-11-26T10:15:00.000Z",
            "width": 4000,
            "height": 3000,
            "place_id": PLACE_A_ID
        }),
        "seed-photo-lib",
    );
    cmd(
        handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [PHOTO_LIB_ID] }),
        "seed-star-photo",
    );
    cmd(
        handle,
        "photo.add",
        json!({
            "id": PHOTO_VIDEO_ID,
            "title": "Harbour Waves",
            "blob": photo_d.content_hash.as_str(),
            "size": photo_d.byte_size,
            "media_type": "video/mp4",
            "form": "video",
            "taken_at": "2026-10-12T16:00:00.000Z",
            "width": 1920,
            "height": 1080,
            "duration_s": 14.0
        }),
        "seed-photo-video",
    );
    // S12: a photo captured inside a note must NEVER appear in any Photos read.
    cmd(
        handle,
        "photo.add",
        json!({
            "id": PHOTO_HOMED_CAPTURE_ID,
            "title": "Homed Whiteboard Snap",
            "blob": photo_c.content_hash.as_str(),
            "size": photo_c.byte_size,
            "media_type": "image/jpeg",
            "form": "photo",
            "home": NOTE_STARRED_ID
        }),
        "seed-photo-homed",
    );
    cmd(
        handle,
        "container.create",
        json!({ "id": ALBUM_ID, "kind": "album", "title": "Coastline" }),
        "seed-album",
    );
    cmd(
        handle,
        "edge.add",
        json!({ "from": ALBUM_ID, "rel": "contains", "to": PHOTO_LIB_ID }),
        "seed-album-member",
    );
    cmd(
        handle,
        "event.propose",
        json!({
            "id": EVENT_AT_PLACE_ID,
            "title": "Sunset Picnic",
            "starts": "2026-11-26T17:00",
            "ends": "2026-11-26T19:00",
            "timing": "floating",
            "place_id": PLACE_A_ID
        }),
        "seed-event-place",
    );
    photo_d.content_hash
}

#[test]
fn notes_list_editor_notebooks_journal_and_tag_merge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let _video_hash = seed_all(&handle);

    let shown = open(&handle, "notes", "home", true);
    let room = shown.room.expect("notes room");
    snapshot::assert_room("notes_list", &room);

    let journal = open(&handle, "notes/journal", "home", true);
    snapshot::assert_room("notes_journal", &journal.room.expect("journal room"));

    let nb_trash = open(
        &handle,
        &format!("notes/notebook/{BOOK_ID}/trash-confirm"),
        "home",
        false,
    );
    let nb_room = nb_trash.room.expect("notebook trash confirm");
    let nb_text = snapshot::render(&nb_room);
    assert!(
        nb_text.contains("2 notes"),
        "N11/V2 confirm names held note count:\n{nb_text}"
    );
    snapshot::assert_room("notes_notebook_trash_confirm", &nb_room);

    let editor_shown = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}"),
        "home",
        false,
    );
    let editor_room = editor_shown.room.expect("editor room");
    snapshot::assert_room("notes_editor", &editor_room);

    // Live [[ and @ mention trigger returns candidates, and note_edit autosaves.
    let after_trigger = send(
        &handle,
        editor_shown.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteTrigger(
                wire::RoomNoteTriggered {
                    trigger: "@".to_owned(),
                    query: "Tri".to_owned(),
                },
            )),
        }),
    );
    let trig_text = snapshot::render(after_trigger[0].room.as_ref().expect("triggered room"));
    assert!(
        trig_text.contains("Priya Nair"),
        "live @ trigger suggests Priya Nair:\n{trig_text}"
    );

    let after_edit = send(
        &handle,
        editor_shown.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: "Trip Plan".to_owned(),
                    body: "Updated body text.".to_owned(),
                    seq: 1,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        }),
    );
    let edited_text = snapshot::render(after_edit[0].room.as_ref().expect("edited room"));
    assert!(
        edited_text.contains("Updated body text."),
        "autosave updated body:\n{edited_text}"
    );

    // Tags list -> pick Travel and Trips -> outlined merge confirm -> concept.merge.
    let tags_shown = open(&handle, "notes/tags", "home", false);
    let tags_room = tags_shown.room.expect("tags room");
    let tags_text = snapshot::render(&tags_room);
    assert!(tags_text.contains("Travel") && tags_text.contains("Trips"));

    let mut tag_ids = Vec::new();
    if let Some(wire::room::State::Ready(ready)) = &tags_room.state {
        for block in &ready.blocks {
            if let Some(wire::room_block::Kind::Section(sec)) = &block.kind {
                for inner in &sec.blocks {
                    if let Some(wire::room_block::Kind::Row(row)) = &inner.kind
                        && let Some(id) = row.selector_id.strip_prefix("tag/")
                    {
                        tag_ids.push(id.to_owned());
                    }
                }
            }
        }
    }
    assert_eq!(tag_ids.len(), 2);

    let merge_shown = open(
        &handle,
        &format!("notes/tag/{}/merge/{}", tag_ids[1], tag_ids[0]),
        "home",
        false,
    );
    let merge_room = merge_shown.room.expect("tag merge confirm");
    snapshot::assert_room("notes_tag_merge_confirm", &merge_room);

    let after_merge = send(&handle, merge_shown.instance, tap("confirm/yes"));
    let post_merge_text = snapshot::render(after_merge[0].room.as_ref().expect("tags after merge"));
    assert!(
        post_merge_text.contains("Travel") && !post_merge_text.contains("Trips"),
        "concept.merge merged Trips into Travel:\n{post_merge_text}"
    );
}

#[test]
fn notes_import_uses_catalogue_title_when_picker_has_no_display_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("content store opens for the staged import");
    let opened = room_response(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "notes".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let instance = opened.shown.first().expect("notes room").instance;
    let picker = room_response(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("more/import")),
            }),
        }),
    );
    let effect = picker.effects.first().expect("picker effect");
    let staged = stage_bytes(
        &handle,
        "text/markdown",
        b"A note from a provider with no name.",
    );
    let imported = room_response(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: effect.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Picked(
                            wire::ShellPicked {
                                items: vec![wire::ShellPickedItem {
                                    name: String::new(),
                                    media_type: "text/markdown".to_owned(),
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
    assert!(
        imported.effects.is_empty(),
        "import does not ask the shell again"
    );
    let notes = Reader::open(dir.path().join("vault.db"))
        .expect("reader opens")
        .run(&centraid_domain::apps::notes::LIST, &Args::new())
        .expect("notes list reads");
    assert!(
        notes.rows.iter().any(|note| note.title == "Untitled"),
        "missing picker display name imports through the Rust catalogue fallback: {:?}",
        notes
            .rows
            .iter()
            .map(|note| &note.title)
            .collect::<Vec<_>>()
    );
}

#[test]
fn docs_s12_isolation_folders_add_sheet_and_versions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let _video_hash = seed_all(&handle);

    let shown = open(&handle, "docs", "home", true);
    let room = shown.room.expect("docs room");
    let text = snapshot::render(&room);
    assert!(text.contains("Lease Summary"), "top-level doc shown");
    assert!(
        !text.contains("Homed Receipt Capture"),
        "S12: homed capture never appears in top-level Docs:\n{text}"
    );
    assert!(
        text.contains("W-2 Form"),
        "Recents lists a document filed in a folder too:\n{text}"
    );
    snapshot::assert_room("docs_list", &room);

    let add_shown = open(&handle, "docs/add", "home", false);
    let add_room = add_shown.room.expect("add sheet");
    let add_text = snapshot::render(&add_room);
    assert!(add_text.contains("Scan") && add_text.contains("Choose file"));
    snapshot::assert_room("docs_add_sheet", &add_room);

    let folder_trash = open(
        &handle,
        &format!("docs/folder/{FOLDER_ID}/trash-confirm"),
        "home",
        false,
    );
    let ft_room = folder_trash.room.expect("folder trash confirm");
    let ft_text = snapshot::render(&ft_room);
    assert!(
        ft_text.contains("2 items"),
        "N11/V2 folder trash confirm names held count:\n{ft_text}"
    );
    snapshot::assert_room("docs_folder_trash_confirm", &ft_room);

    let detail = open(&handle, &format!("docs/doc/{DOC_TOP_ID}"), "home", false);
    let detail_room = detail.room.expect("doc detail");
    let detail_text = snapshot::render(&detail_room);
    assert!(
        detail_text.contains("1 earlier version"),
        "doc detail shows earlier_versions footer:\n{detail_text}"
    );
    snapshot::assert_room("docs_detail", &detail_room);
}

#[test]
fn docs_boards_band_filters_folder_path_detail_and_editor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let _video_hash = seed_all(&handle);

    let recents = open(&handle, "docs", "home", true);
    let text = snapshot::render(recents.room.as_ref().expect("recents"));
    assert!(text.contains("tab \"Recents\""), "{text}");
    assert!(text.contains("tab \"Browse\""), "{text}");
    assert!(text.contains("tab \"Starred\""), "{text}");
    assert!(
        text.contains("Changed lately · 2 documents in Docs"),
        "{text}"
    );

    let pdfs = send(&handle, recents.instance, tap("type/pdf"));
    let pdf_text = snapshot::render(pdfs.last().and_then(|s| s.room.as_ref()).expect("pdfs"));
    assert!(pdf_text.contains("W-2 Form"), "{pdf_text}");
    assert!(!pdf_text.contains("Lease Summary"), "{pdf_text}");
    assert!(pdf_text.contains("Type · PDFs"), "{pdf_text}");

    let sub = open(
        &handle,
        &format!("docs/folder/{SUBFOLDER_ID}"),
        "docs",
        false,
    );
    let sub_text = snapshot::render(sub.room.as_ref().expect("subfolder"));
    assert!(
        sub_text.contains("subtitle=\"Docs › Tax 2026 › Receipts\""),
        "{sub_text}"
    );
    assert!(sub_text.contains("back \"Tax 2026\""), "{sub_text}");
    assert!(sub_text.contains("key add"), "{sub_text}");
    assert!(sub_text.contains("This folder is empty."), "{sub_text}");

    let folder = open(&handle, &format!("docs/folder/{FOLDER_ID}"), "docs", false);
    let folder_text = snapshot::render(folder.room.as_ref().expect("folder"));
    assert!(
        folder_text.contains("trailing=\"PDF · 1 KB\""),
        "{folder_text}"
    );
    assert!(
        folder_text.contains("2 documents") || folder_text.contains("1 document"),
        "{folder_text}"
    );

    let pdf = open(&handle, &format!("docs/doc/{DOC_FOLDER_ID}"), "docs", false);
    let pdf_detail = snapshot::render(pdf.room.as_ref().expect("pdf detail"));
    assert!(
        pdf_detail.contains("title=\"W-2 Form.pdf\""),
        "{pdf_detail}"
    );
    assert!(pdf_detail.contains("back \"Tax 2026\""), "{pdf_detail}");
    assert!(
        pdf_detail.contains("fact \"PDF · 1 KB\" \"Changed today\""),
        "{pdf_detail}"
    );

    assert!(!pdf_detail.contains("body/edit"), "{pdf_detail}");

    let page = open(&handle, &format!("docs/doc/{DOC_TOP_ID}"), "docs", false);
    let page_text = snapshot::render(page.room.as_ref().expect("text page"));
    assert!(page_text.contains("body/edit"), "{page_text}");
    assert!(!page_text.contains("row \"Edit\""), "{page_text}");
    let editing = send(&handle, page.instance, tap("body/edit"));
    let editing = snapshot::render(
        editing
            .last()
            .and_then(|shown| shown.room.as_ref())
            .expect("editing page"),
    );
    assert!(editing.contains("title=\"Saved\""), "{editing}");
    assert!(editing.contains("back \"Done\""), "{editing}");
}

#[test]
fn photos_s12_zoom_viewer_slideshow_albums_places_and_unbacked_warning() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let video_hash = seed_all(&handle);

    let shown = open(&handle, "photos", "home", true);
    let room = shown.room.expect("photos library");
    let text = snapshot::render(&room);
    assert!(text.contains("Golden Gate Fog"));
    assert!(text.contains("Harbour Waves"));
    assert!(
        text.contains(&format!("thumb={PHOTO_LIB_ID:?}")),
        "the snapshot exposes the photo owner ID used by ContentUrls, not its blob hash:\n{text}"
    );
    assert!(
        !text.contains("Homed Whiteboard Snap"),
        "S12: homed capture never appears in Photos library:\n{text}"
    );
    snapshot::assert_room("photos_library", &room);

    let collections = open(&handle, "photos/collections", "photos", true);
    let collections = collections.room.expect("photos collections");
    let collections_text = snapshot::render(&collections);
    assert!(
        collections_text.contains("tab \"Collections\""),
        "{collections_text}"
    );
    snapshot::assert_room("photos_collections", &collections);

    // Persist zoom in D3 view.photos.
    let zoomed = send(
        &handle,
        shown.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "photo-grid-zoom".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::PhotoZoom(
                wire::RoomPhotoZoomed {
                    zoom: wire::RoomPhotoZoom::Years as i32,
                },
            )),
        }),
    );
    let zoomed_text = snapshot::render(zoomed[0].room.as_ref().expect("zoomed library"));
    assert!(zoomed_text.contains("photo_grid years"), "{zoomed_text}");
    let reopened = open(&handle, "photos", "home", true);
    let reopened_text = snapshot::render(reopened.room.as_ref().expect("reopened library"));
    assert!(
        reopened_text.contains("photo_grid years"),
        "D3 view.photos persisted zoom across reopen:\n{reopened_text}"
    );

    // Viewer & STAGE slideshow.
    let viewer = open(
        &handle,
        &format!("photos/photo/{PHOTO_LIB_ID}"),
        "home",
        false,
    );
    let viewer_room = viewer.room.expect("photo viewer");
    let viewer_text = snapshot::render(&viewer_room);
    assert!(
        viewer_text.contains(&format!("next={PHOTO_VIDEO_ID:?}")),
        "viewer neighbours are owner photo IDs, not blob hashes:\n{viewer_text}"
    );
    assert!(
        !viewer_text.contains(&video_hash),
        "the raw video blob hash is not a viewer neighbour reference"
    );
    snapshot::assert_room("photos_viewer", &viewer_room);

    cmd(
        &handle,
        "entity.retitle",
        json!({ "id": PHOTO_LIB_ID, "title": "Evening fog" }),
        "edit-photo-before-version-restore",
    );
    let versions = open(
        &handle,
        &format!("photos/photo/{PHOTO_LIB_ID}/versions"),
        "home",
        false,
    );
    assert!(snapshot::render(versions.room.as_ref().unwrap()).contains("Restore"));
    let preview = send(&handle, versions.instance, tap("version/1")).remove(0);
    let restored = send(&handle, preview.instance, tap("version/restore")).remove(0);
    assert_eq!(
        restored
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );
    let restored_photo = open(
        &handle,
        &format!("photos/photo/{PHOTO_LIB_ID}"),
        "home",
        false,
    );
    assert!(snapshot::render(restored_photo.room.as_ref().unwrap()).contains("Golden Gate Fog"));

    let stage = open(
        &handle,
        &format!("photos/slideshow/{PHOTO_LIB_ID}"),
        "home",
        false,
    );
    let stage_room = stage.room.expect("slideshow stage");
    assert_eq!(stage_room.kind, wire::RoomKind::Stage as i32);

    // Album delete confirm (N12: photos stay in library).
    let album_trash = open(
        &handle,
        &format!("photos/album/{ALBUM_ID}/trash-confirm"),
        "home",
        false,
    );
    let at_room = album_trash.room.expect("album trash confirm");
    let at_text = snapshot::render(&at_room);
    assert!(
        at_text.contains("stay in your library"),
        "N12 album confirm reassures members stay:\n{at_text}"
    );
    snapshot::assert_room("photos_album_trash_confirm", &at_room);

    // Place detail ("At this place") + Place rename + Place merge (V5/N17).
    let place_detail = open(
        &handle,
        &format!("photos/place/{PLACE_A_ID}"),
        "home",
        false,
    );
    let pd_room = place_detail.room.expect("place detail");
    let pd_text = snapshot::render(&pd_room);
    assert!(pd_text.contains("Golden Gate Fog") && pd_text.contains("Sunset Picnic"));
    snapshot::assert_room("photos_place_detail", &pd_room);

    let rename = open(
        &handle,
        &format!("photos/place/{PLACE_B_ID}/rename"),
        "home",
        false,
    );
    let _ = send(
        &handle,
        rename.instance,
        text_change("field/name", 1, "Baker Beach West"),
    );
    let _ = send(&handle, rename.instance, tap("form/save"));

    let merge_confirm = open(
        &handle,
        &format!("photos/place/{PLACE_B_ID}/merge/{PLACE_A_ID}"),
        "home",
        false,
    );
    let mc_room = merge_confirm.room.expect("place merge confirm");
    snapshot::assert_room("photos_place_merge_confirm", &mc_room);
    let after_merge = send(&handle, merge_confirm.instance, tap("confirm/yes"));
    let places_text = snapshot::render(after_merge[0].room.as_ref().expect("places after merge"));
    assert!(
        places_text.contains("Baker Beach") && !places_text.contains("Baker Beach West"),
        "place.merge merged loser into winner:\n{places_text}"
    );

    // Trash a photo and verify #1209 unbacked-up warning before Delete forever.
    cmd(
        &handle,
        "entity.trash",
        json!({ "ids": [PHOTO_VIDEO_ID] }),
        "trash-photo",
    );
    let purge_confirm = open(
        &handle,
        &format!("photos/trash/purge/{PHOTO_VIDEO_ID}"),
        "home",
        false,
    );
    let pc_room = purge_confirm.room.expect("purge confirm");
    let pc_text = snapshot::render(&pc_room);
    assert!(
        pc_text.contains("isn't backed up yet"),
        "#1209 unbacked-up warning shown:\n{pc_text}"
    );
    snapshot::assert_room("photos_trash_purge_confirm", &pc_room);
}

#[test]
fn photo_grid_and_viewer_refs_resolve_through_content_urls() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let _video_hash = seed_all(&handle);

    let staged = stage_bytes(&handle, "image/png", SMALL_PNG);
    cmd(
        &handle,
        "photo.add",
        json!({
            "id": PHOTO_STORED_ID,
            "title": "Stored preview",
            "blob": staged.content_hash,
            "size": staged.byte_size,
            "media_type": "image/png",
            "form": "photo"
        }),
        "seed-photo-with-bytes",
    );

    let library = open(&handle, "photos", "home", true);
    let library_room = library.room.expect("photo library");
    let grid = ready_blocks(&library_room)
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid.as_ref()),
            _ => None,
        })
        .expect("photo grid");
    let tile = grid
        .sections
        .iter()
        .flat_map(|section| &section.tiles)
        .find(|tile| {
            tile.thumb
                .as_ref()
                .is_some_and(|thumb| thumb.r#ref == PHOTO_STORED_ID)
        })
        .expect("stored photo tile");
    assert_eq!(tile.thumb.as_ref().unwrap().r#ref, PHOTO_STORED_ID);

    let viewer = open(
        &handle,
        &format!("photos/photo/{PHOTO_STORED_ID}"),
        "home",
        false,
    );
    let viewer_grid = ready_blocks(viewer.room.as_ref().unwrap())
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some(grid.as_ref()),
            _ => None,
        })
        .expect("photo viewer grid");
    assert_eq!(
        viewer_grid
            .viewer
            .as_ref()
            .unwrap()
            .current
            .as_ref()
            .unwrap()
            .thumb
            .as_ref()
            .unwrap()
            .r#ref,
        PHOTO_STORED_ID
    );

    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                refs: vec![wire::ContentRef {
                    content_id: PHOTO_STORED_ID.to_owned(),
                    owner_type: "photo".to_owned(),
                    owner_id: PHOTO_STORED_ID.to_owned(),
                }],
            })),
        })
        .expect("content location");
    let wire::response::Kind::ContentUrls(urls) = answer.kind.expect("content urls") else {
        panic!("content URLs response");
    };
    let url = urls.urls.first().expect("one content location");
    assert_eq!(url.content_id, PHOTO_STORED_ID);
    assert_eq!(url.source, wire::ContentSource::Store as i32);
    assert_eq!(url.media_type, "image/png");
    assert!(url.embeddable);
    let path = url.path.as_ref().expect("local image path");
    assert!(std::path::Path::new(path).is_file());
    assert_eq!(std::fs::read(path).expect("stored PNG bytes"), SMALL_PNG);
}

fn find_selector(text: &str, prefix: &str) -> String {
    text.split_whitespace()
        .find_map(|word| word.strip_prefix('#').filter(|id| id.starts_with(prefix)))
        .unwrap_or_else(|| panic!("no selector starting {prefix}:\n{text}"))
        .to_owned()
}

#[test]
fn note_menu_carries_attachments_and_links_as_counted_sheets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_all(&handle);

    let editor = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}"),
        "home",
        false,
    );
    let text = snapshot::render(editor.room.as_ref().expect("editor"));
    assert!(
        text.contains(r#"item "Attachments" secondary="2""#),
        "the menu counts attachments:\n{text}"
    );
    assert!(
        text.contains(r#"item "Linked to""#),
        "the menu offers Linked to:\n{text}"
    );
    assert!(
        text.contains(r#"item "History" secondary="1""#),
        "the menu counts the versions in History:\n{text}"
    );
    assert!(
        !text.contains("attachments \"Attachments"),
        "attachments and links live behind the menu, not in the editor body:\n{text}"
    );
    assert!(
        !text.contains("earlier_versions"),
        "a note's history is a row of its menu, not a row in the page:\n{text}"
    );

    let sheet = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}/attachments"),
        "home",
        false,
    );
    let sheet_room = sheet.room.expect("attachments sheet");
    assert_eq!(sheet_room.kind(), wire::RoomKind::Sheet);
    let sheet_text = snapshot::render(&sheet_room);
    assert!(sheet_text.contains("Attachments · 2"), "{sheet_text}");

    let linked = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}/linked"),
        "home",
        false,
    );
    let linked_room = linked.room.expect("linked sheet");
    assert_eq!(linked_room.kind(), wire::RoomKind::Sheet);
    let linked_text = snapshot::render(&linked_room);
    assert!(!linked_text.contains("Add link"), "{linked_text}");
}

#[test]
fn a_missing_link_offers_to_create_the_note() {
    const NOTE_ID: &str = "01900000-0000-7000-8000-000000001060";
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    cmd(
        &handle,
        "note.create",
        json!({ "id": NOTE_ID, "title": "Lisbon trip", "body": "Still to write: [[Packing list]]." }),
        "seed-missing",
    );
    let editor = open(&handle, &format!("notes/note/{NOTE_ID}"), "home", false);
    let text = snapshot::render(editor.room.as_ref().expect("editor"));
    let missing = find_selector(&text, "missing/");

    let shown = send(&handle, editor.instance, tap(&missing));
    let sheet = shown.last().and_then(|s| s.room.as_ref()).expect("sheet");
    let sheet_text = snapshot::render(sheet);
    assert!(
        sheet_text.contains("No note called Packing list"),
        "{sheet_text}"
    );
    let instance = shown.last().expect("shown").instance;
    let created = send(&handle, instance, tap("create"));
    let back = created
        .last()
        .and_then(|s| s.room.as_ref())
        .expect("the sheet closes onto the note");
    assert_eq!(
        back.key,
        format!("notes/note/{NOTE_ID}"),
        "Create note closes the sheet and keeps the note's back key"
    );
    let back_text = snapshot::render(back);
    assert!(
        back_text.contains(r#"link "Packing list" hue=notes"#),
        "the link now opens the new note:\n{back_text}"
    );
}

#[test]
fn autosave_says_saved_without_a_status_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_all(&handle);
    let editor = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}"),
        "home",
        false,
    );
    let after = send(
        &handle,
        editor.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: "Trip Plan".to_owned(),
                    body: "New words.".to_owned(),
                    seq: 1,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        }),
    );
    let room = after[0].room.as_ref().expect("edited");
    assert!(
        room.status_line.is_none(),
        "an autosave toast covers the note's last line: {:?}",
        room.status_line
    );
    assert!(snapshot::render(room).contains("autosave saved"));
}

#[test]
fn journal_entries_live_in_journal_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_all(&handle);
    let list = open(&handle, "notes", "home", true);
    let text = snapshot::render(list.room.as_ref().expect("notes"));
    assert!(
        !text.contains("Morning Walk"),
        "a journal entry is not a note in the main list:\n{text}"
    );
    assert!(
        !text.contains(r#""Journal" #filter/journal"#),
        "the Journal tab replaces the Journal filter:\n{text}"
    );
    let journal = open(&handle, "notes/journal", "home", true);
    let journal_text = snapshot::render(journal.room.as_ref().expect("journal"));
    assert!(journal_text.contains("Morning Walk"), "{journal_text}");
}

#[test]
fn an_empty_journal_says_so_without_a_button() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let journal = open(&handle, "notes/journal", "home", true);
    let room = journal.room.expect("journal");
    let text = snapshot::render(&room);
    assert_eq!(
        room.header.as_ref().map(|h| h.title.as_str()),
        Some("Notes")
    );
    assert!(text.contains("No journal entries yet"), "{text}");
    assert!(
        text.contains("A mood and a few lines about your day."),
        "{text}"
    );
    assert!(
        !text.contains("#empty/add"),
        "no button on the empty journal:\n{text}"
    );
}

#[test]
fn a_new_journal_entry_asks_for_a_mood_and_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let journal = open(&handle, "notes/journal", "home", true);
    let shown = send(&handle, journal.instance, tap("header/add"));
    let form = shown.last().expect("shown");
    let room = form.room.as_ref().expect("entry form");
    let text = snapshot::render(room);
    assert_eq!(
        room.kind(),
        wire::RoomKind::Editor,
        "{} shown:\n{text}",
        shown.len()
    );
    assert!(text.contains("Mood"), "{text}");
    assert!(text.contains("Entry"), "{text}");

    send(&handle, form.instance, text_change("field/mood", 1, "Calm"));
    send(
        &handle,
        form.instance,
        text_change("field/entry", 2, "Swam at the lido."),
    );
    let saved = send(&handle, form.instance, tap("form/save"));
    let after = saved
        .last()
        .and_then(|s| s.room.as_ref())
        .expect("after save");
    assert_ne!(
        after.kind(),
        wire::RoomKind::Editor,
        "{}",
        snapshot::render(after)
    );

    let again = open(&handle, "notes/journal", "home", true);
    let journal_text = snapshot::render(again.room.as_ref().expect("journal"));
    assert!(journal_text.contains("Swam at the lido."), "{journal_text}");
    assert!(
        journal_text.contains("Calm"),
        "the row shows the mood:\n{journal_text}"
    );
}

#[test]
fn first_open_puts_the_card_above_the_starter_notes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    for (n, (title, body)) in [
        ("This note is yours", "Change it, or move it to trash."),
        ("Link with [[", "Type [[ in a note to link to another one."),
    ]
    .into_iter()
    .enumerate()
    {
        cmd(
            &handle,
            "note.create",
            json!({ "id": format!("01900000-0000-7000-8000-00000000107{n}"), "title": title, "body": body }),
            &format!("seed-starter-{n}"),
        );
    }
    let list = open(&handle, "notes", "home", true);
    let text = snapshot::render(list.room.as_ref().expect("notes"));
    let card = text
        .find("Write down what you want to keep.")
        .unwrap_or_else(|| panic!("the first-open card shows:\n{text}"));
    let eyebrow = text
        .find("To get you started")
        .unwrap_or_else(|| panic!("the starter notes sit under an eyebrow:\n{text}"));
    let starter = text
        .find("This note is yours")
        .unwrap_or_else(|| panic!("the starter notes show:\n{text}"));
    assert!(card < eyebrow && eyebrow < starter, "{text}");
}

#[test]
fn a_note_about_someone_says_so_and_filters_by_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_all(&handle);
    cmd(
        &handle,
        "edge.add",
        json!({ "from": NOTE_PLAIN_ID, "rel": "about", "to": PERSON_ID }),
        "seed-about",
    );
    let list = open(&handle, "notes", "home", true);
    let text = snapshot::render(list.room.as_ref().expect("notes"));
    assert!(
        text.contains("About · Priya Nair"),
        "the row names who it is about:\n{text}"
    );

    let filtered = send(&handle, list.instance, tap("filter/about-people"));
    let filtered_text = snapshot::render(filtered[0].room.as_ref().expect("filtered"));
    assert!(filtered_text.contains("Reading List"), "{filtered_text}");
    assert!(
        !filtered_text.contains(r#""Trip Plan" snippet"#),
        "a note about no one is not listed:\n{filtered_text}"
    );

    let editor = open(
        &handle,
        &format!("notes/note/{NOTE_PLAIN_ID}"),
        "home",
        false,
    );
    let header = editor
        .room
        .as_ref()
        .and_then(|r| r.header.clone())
        .expect("header");
    assert!(
        header.subtitle.starts_with("About · Priya Nair"),
        "{}",
        header.subtitle
    );
}

#[test]
fn an_at_typed_after_an_edit_still_suggests() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_all(&handle);
    let shown = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}"),
        "home",
        false,
    );
    let canvas = |kind| {
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(kind),
        })
    };
    send(
        &handle,
        shown.instance,
        canvas(wire::room_canvas_event::Kind::NoteEdit(
            wire::RoomNoteEdited {
                title: "Trip Plan".to_owned(),
                body: "See [[Trip Plan]]. Ask @Tri".to_owned(),
                seq: 1,
                base_revision_id: String::new(),
                caret: 0,
            },
        )),
    );
    let after = send(
        &handle,
        shown.instance,
        canvas(wire::room_canvas_event::Kind::NoteTrigger(
            wire::RoomNoteTriggered {
                trigger: "@".to_owned(),
                query: "Tri".to_owned(),
            },
        )),
    );
    let text = after
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .map(snapshot::render)
        .collect::<Vec<_>>()
        .join("\n---\n");
    assert!(text.contains("Trip Plan"), "{text}");
    let pick = find_selector(&text, "suggest/");
    let picked = send(&handle, shown.instance, tap(&pick));
    let text = picked
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .map(snapshot::render)
        .collect::<Vec<_>>()
        .join("\n---\n");
    assert!(
        text.contains("See [[Trip Plan]]. Ask [[Trip Plan]]"),
        "{text}"
    );
}

#[test]
fn every_at_query_keeps_the_editor_readable() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_all(&handle);
    for n in 0..25 {
        cmd(
            &handle,
            "person.add",
            json!({ "id": format!("01900000-0000-7000-8000-0000000097{n:02}"), "title": format!("Lia {n:02}") }),
            &format!("seed-lia-{n}"),
        );
    }
    let shown = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}"),
        "home",
        false,
    );
    let canvas = |kind| {
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(kind),
        })
    };
    for (seq, query) in ["", "L", "Li"].into_iter().enumerate() {
        send(
            &handle,
            shown.instance,
            canvas(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: "Trip Plan".to_owned(),
                    body: format!("Ask @{query}"),
                    seq: seq as u64 + 1,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        );
        let after = send(
            &handle,
            shown.instance,
            canvas(wire::room_canvas_event::Kind::NoteTrigger(
                wire::RoomNoteTriggered {
                    trigger: "@".to_owned(),
                    query: query.to_owned(),
                },
            )),
        );
        let text = after
            .iter()
            .filter_map(|shown| shown.room.as_ref())
            .map(snapshot::render)
            .collect::<Vec<_>>()
            .join("\n---\n");
        assert!(!text.contains("Couldn't read"), "query {query:?}:\n{text}");
        assert!(text.contains("suggest"), "query {query:?}:\n{text}");
    }
}

#[test]
fn a_pdf_shows_itself_on_its_card_and_page_and_opens_full_screen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let _video_hash = seed_all(&handle);

    let recents = open(&handle, "docs", "home", true);
    let cards: Vec<&wire::RoomDocCard> = ready_blocks(recents.room.as_ref().expect("recents"))
        .iter()
        .flat_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) => section.blocks.iter().collect(),
            _ => vec![block],
        })
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::DocCards(cards)) => Some(&cards.cards),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        cards.iter().any(|card| card.title.ends_with(".pdf")),
        "recents draws a PDF's card"
    );
    for card in &cards {
        let pdf = card.title.ends_with(".pdf");
        assert_eq!(
            card.thumb.is_some(),
            pdf,
            "{}: {:?}",
            card.title,
            card.thumb
        );
    }

    let detail = open(&handle, &format!("docs/doc/{DOC_FOLDER_ID}"), "docs", false);
    let media = match ready_blocks(detail.room.as_ref().expect("pdf detail"))
        .first()
        .and_then(|block| block.kind.as_ref())
    {
        Some(wire::room_block::Kind::Media(media)) => media.clone(),
        other => panic!("the page leads with the document itself: {other:?}"),
    };
    assert_eq!(media.kind, wire::RoomMediaKind::File as i32);
    assert_eq!(
        media.thumb.as_ref().map(|thumb| thumb.r#ref.as_str()),
        Some(DOC_FOLDER_ID)
    );

    let opened = room_response(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: detail.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap(&media.selector_id)),
            }),
        }),
    );
    let Some(wire::shell_effect::Kind::PreviewFile(preview)) = opened
        .effects
        .first()
        .and_then(|effect| effect.kind.clone())
    else {
        panic!("a tap asks the phone's viewer: {:?}", opened.effects);
    };
    assert_eq!(preview.name, "W-2 Form.pdf");
    assert_eq!(preview.media_type, "application/pdf");
    assert!(
        std::path::Path::new(&preview.path).is_file(),
        "{}",
        preview.path
    );

    let text = open(&handle, &format!("docs/doc/{DOC_TOP_ID}"), "docs", false);
    assert!(
        !ready_blocks(text.room.as_ref().expect("text detail"))
            .iter()
            .any(|block| matches!(block.kind, Some(wire::room_block::Kind::Media(_)))),
        "a text document draws its words, not a preview"
    );
}

fn rendered(shown: &[wire::RoomShown]) -> String {
    shown
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .map(snapshot::render)
        .collect::<Vec<_>>()
        .join("\n---\n")
}

#[test]
fn a_persons_prose_takes_a_mention_and_their_name_does_not() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_all(&handle);
    let ada = "01900000-0000-7000-8000-000000009801";
    cmd(
        &handle,
        "person.add",
        json!({ "id": ada, "title": "Ada Lindell" }),
        "seed-ada",
    );
    let editor = open(&handle, &format!("person/{ada}/edit"), "home", false);

    let named = rendered(&send(
        &handle,
        editor.instance,
        text_change("field/name", 1, "Ada @Pri"),
    ));
    assert!(!named.contains("mention:"), "{named}");
    send(
        &handle,
        editor.instance,
        text_change("field/name", 2, "Ada Lindell"),
    );

    let typed = rendered(&send(
        &handle,
        editor.instance,
        text_change("field/role", 1, "Friend of @Pri"),
    ));
    let pick = find_selector(&typed, "mention:role/");
    assert!(typed.contains("Priya Nair"), "{typed}");
    let picked = rendered(&send(&handle, editor.instance, tap(&pick)));
    assert!(picked.contains("Friend of [[Priya Nair]]"), "{picked}");
    assert!(!picked.contains("mention:role/"), "{picked}");
    send(&handle, editor.instance, tap("form/save"));

    let priya = open(&handle, &format!("person/{PERSON_ID}"), "home", false);
    let page = snapshot::render(priya.room.as_ref().expect("person page"));
    assert!(page.contains("Ada Lindell"), "{page}");
}

#[test]
fn a_text_document_is_edited_in_place_and_its_words_take_a_mention() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_all(&handle);
    let page = open(&handle, &format!("docs/doc/{DOC_TOP_ID}"), "docs", false);
    let editing = send(&handle, page.instance, tap("body/edit"));
    let text = rendered(&editing);
    assert!(text.contains("body_only"), "{text}");
    let canvas = |kind| {
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(kind),
        })
    };
    send(
        &handle,
        page.instance,
        canvas(wire::room_canvas_event::Kind::NoteEdit(
            wire::RoomNoteEdited {
                title: String::new(),
                body: "Monthly rent due on the first. Ask @Pri".to_owned(),
                seq: 1,
                base_revision_id: String::new(),
                caret: 0,
            },
        )),
    );
    let sheet = rendered(&send(
        &handle,
        page.instance,
        canvas(wire::room_canvas_event::Kind::NoteTrigger(
            wire::RoomNoteTriggered {
                trigger: "@".to_owned(),
                query: "Pri".to_owned(),
            },
        )),
    ));
    let pick = find_selector(&sheet, "suggest/");
    let picked = rendered(&send(&handle, page.instance, tap(&pick)));
    assert!(
        picked.contains("Ask [[Priya Nair]]"),
        "the pick is saved in the words: {picked}"
    );
    let done = rendered(&send(&handle, page.instance, tap("back")));
    assert!(done.contains("#body/edit"), "{done}");

    let priya = open(&handle, &format!("person/{PERSON_ID}"), "home", false);
    let person_page = snapshot::render(priya.room.as_ref().expect("person page"));
    assert!(person_page.contains("Lease Summary"), "{person_page}");
}

#[test]
fn note_properties_doc_created_and_photo_companion_surface_in_rooms() {
    const DOC_CREATED_ID: &str = "01900000-0000-7000-8000-000000002099";
    const PHOTO_RAW_ID: &str = "01900000-0000-7000-8000-000000003099";
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_all(&handle);

    let pdf_blob = stage_bytes(&handle, "application/pdf", b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n");
    cmd(
        &handle,
        "document.add",
        json!({
            "id": DOC_CREATED_ID,
            "title": "Tax Return.pdf",
            "blob": pdf_blob.content_hash.as_str(),
            "size": pdf_blob.byte_size,
            "media_type": "application/pdf",
            "file_created_at": "2026-11-01T10:00:00Z"
        }),
        "seed-doc-created",
    );
    let doc_page = rendered(&[open(&handle, &format!("docs/doc/{DOC_CREATED_ID}"), "docs", false)]);
    assert!(doc_page.contains("\"Details\""), "{doc_page}");
    assert!(doc_page.contains("fact \"Created\""), "{doc_page}");

    let raw_blob = stage_bytes(&handle, "image/x-sony-arw", &vec![0x55; 1024]);
    let jpg_blob = stage_bytes(&handle, "image/jpeg", SMALL_PNG);
    cmd(
        &handle,
        "photo.add",
        json!({
            "id": PHOTO_RAW_ID,
            "title": "Harbour RAW",
            "blob": raw_blob.content_hash.as_str(),
            "size": raw_blob.byte_size,
            "media_type": "image/x-sony-arw",
            "form": "photo",
            "taken_at": "2026-11-26T10:15:00.000Z",
            "width": 6000,
            "height": 4000,
            "companion_blob": jpg_blob.content_hash.as_str(),
            "companion_media_type": "image/jpeg",
            "companion_size": jpg_blob.byte_size
        }),
        "seed-photo-raw",
    );
    let photo_page = rendered(&[open(
        &handle,
        &format!("photos/photo/{PHOTO_RAW_ID}"),
        "photos",
        false,
    )]);
    assert!(
        photo_page.contains("fact \"Paired copy\" \"JPEG\""),
        "{photo_page}"
    );
    assert!(photo_page.contains("format=\"ARW + JPEG\""), "{photo_page}");

    let editor = open(&handle, &format!("notes/note/{NOTE_STARRED_ID}"), "notes", false);
    let editor_text = snapshot::render(editor.room.as_ref().expect("note editor"));
    assert!(
        editor_text.contains("#header/menu/properties"),
        "{editor_text}"
    );
    let props_sheet = open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}/properties"),
        "notes",
        false,
    );
    send(&handle, props_sheet.instance, text_change("field/key", 1, "status"));
    send(
        &handle,
        props_sheet.instance,
        text_change("field/value", 2, "draft"),
    );
    let saved_sheet = rendered(&send(&handle, props_sheet.instance, tap("form/save")));
    assert!(saved_sheet.contains("Properties saved"), "{saved_sheet}");

    let updated_editor = rendered(&[open(
        &handle,
        &format!("notes/note/{NOTE_STARRED_ID}"),
        "notes",
        false,
    )]);
    assert!(
        updated_editor.contains("fact \"status\" \"draft\""),
        "{updated_editor}"
    );
}
