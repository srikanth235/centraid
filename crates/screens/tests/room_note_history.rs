//! A note's and a document's History: one version for each editing session, a row for each
//! version worded by what it changed, the version page with its changes marked, and Restore.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::{entity as entity_reads, notes as note_reads};
use centraid_domain::read::{Args, Reader};
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::{Value, json};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

fn phone(path: &std::path::Path) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("room-note-history")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("founded vault");
    handle
        .open_own_bytes(path.join("vault.bytes"))
        .expect("content store");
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
        .expect("room request");
    match answer.kind {
        Some(wire::response::Kind::Room(response)) => response,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: String) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key,
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("opened room")
}

fn push(handle: &Handle, key: String) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key,
            tab: "home".to_owned(),
            root: false,
            ..Default::default()
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("pushed room")
}

fn send(
    handle: &Handle,
    shown: &wire::RoomShown,
    event: wire::room_event::Kind,
) -> wire::RoomResponse {
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: shown.instance,
            event: Some(wire::RoomEvent { kind: Some(event) }),
        }),
    )
}

fn command(handle: &Handle, name: &str, input: Value, key: &str) -> Value {
    let outcome = handle.command(name, &input, key).expect("command");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
    outcome.output
}

fn reader(handle: &Handle) -> Reader {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path).expect("registered reader")
}

fn versions(handle: &Handle, id: &str) -> Vec<entity_reads::EarlierVersionRow> {
    reader(handle)
        .run(&entity_reads::EARLIER_VERSIONS, &Args::new().text("id", id))
        .expect("earlier versions read")
        .rows
}

fn note_body(handle: &Handle, id: &str) -> String {
    reader(handle)
        .run(&note_reads::BY_ID, &Args::new().text("id", id))
        .expect("note read")
        .rows
        .remove(0)
        .body
}

fn tap(selector_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector_id.to_owned(),
    })
}

fn note_edit(title: &str, body: &str, seq: u64) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: "editor".to_owned(),
        kind: Some(wire::room_canvas_event::Kind::NoteEdit(
            wire::RoomNoteEdited {
                title: title.to_owned(),
                body: body.to_owned(),
                seq,
                base_revision_id: String::new(),
                caret: 0,
            },
        )),
    })
}

fn text_of(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("room"))
}

fn trip(handle: &Handle) -> String {
    let note = command(
        handle,
        "note.create",
        json!({
            "title": "Trip plan",
            "body": "- [ ] Book the flights\n- [ ] Book the flat",
        }),
        "create-trip",
    );
    let id = note["id"].as_str().expect("note id").to_owned();
    for (n, (title, body)) in [
        ("Trip plan", "- [x] Book the flights\n- [ ] Book the flat"),
        (
            "Trip plan",
            "- [x] Book the flights\n- [ ] Book the flat\n- [ ] Ask Ana Díaz to water the plants",
        ),
        (
            "Lisbon trip",
            "- [x] Book the flights\n- [ ] Book the flat\n- [ ] Ask Ana Díaz to water the plants",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        command(
            handle,
            "note.edit",
            json!({ "id": id, "title": title, "body": body }),
            &format!("edit-trip-{n}"),
        );
    }
    id
}

#[test]
fn one_editing_visit_is_one_version_however_many_things_it_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Draft", "body": "original words" }),
        "create-draft",
    );
    let id = note["id"].as_str().expect("note id");
    let editor = open(&handle, format!("notes/note/{id}"));
    assert_eq!(versions(&handle, id).len(), 0);

    for (seq, (title, body)) in [
        ("Draft 2", "original words"),
        ("Draft 2", "original words, then more"),
        ("Draft 2", "original words, then more and more"),
        ("Draft 3", "original words, then more and more."),
    ]
    .into_iter()
    .enumerate()
    {
        send(&handle, &editor, note_edit(title, body, seq as u64 + 1));
    }

    let kept = versions(&handle, id);
    assert_eq!(kept.len(), 1, "a visit is one version, not one per save");
    assert_eq!(
        kept[0].body.as_deref(),
        Some("original words"),
        "the version holds the words the visit began with"
    );
    assert_eq!(
        note_body(&handle, id),
        "original words, then more and more."
    );
}

#[test]
fn the_editor_has_no_earlier_versions_row_and_says_when_it_was_last_edited() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = trip(&handle);
    let editor = open(&handle, format!("notes/note/{id}"));
    let text = text_of(&editor);
    assert!(!text.contains("earlier_versions"), "{text}");
    assert!(!text.contains("Earlier versions"), "{text}");
    assert!(text.contains(r#"item "History" secondary="3""#), "{text}");
    assert!(text.contains("Saved · Edited"), "{text}");
}

#[test]
fn history_lists_a_row_for_each_version_in_plain_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = trip(&handle);
    let page = push(&handle, format!("notes/note/{id}/versions"));
    snapshot::assert_room("notes_history", page.room.as_ref().expect("history"));
    let text = text_of(&page);
    assert!(text.contains(r#""History""#), "{text}");
    assert!(
        text.contains("One version for each time you edit"),
        "{text}"
    );
    for words in [
        "Renamed from “Trip plan”",
        "Added “Ask Ana Díaz to water the plants”",
        "Ticked “Book the flights”",
        "Started the note",
        "Current version",
        "Today",
    ] {
        assert!(text.contains(words), "{words}:\n{text}");
    }
    assert!(
        text.find("Renamed from").expect("renamed")
            < text.find("Started the note").expect("started"),
        "newest first:\n{text}"
    );
}

#[test]
fn a_version_page_marks_its_changes_and_restore_puts_it_back_with_an_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = trip(&handle);
    let kept = versions(&handle, &id);
    let added = kept.first().expect("newest kept version").seq;
    let page = push(&handle, format!("notes/note/{id}/versions/{added}"));
    snapshot::assert_room("notes_version", page.room.as_ref().expect("version"));
    let text = text_of(&page);
    assert!(text.contains("Changes since the version before"), "{text}");
    assert!(
        text.contains("Restoring saves a new version, so it can be undone."),
        "{text}"
    );
    assert!(
        text.contains(r#"actions"#) && text.contains(r#""Copy text""#),
        "{text}"
    );
    assert!(
        text.contains(r#""Restore""#) && text.contains("primary"),
        "{text}"
    );
    assert!(
        text.contains(r#"added "Ask Ana Díaz to water the plants""#),
        "{text}"
    );

    let earlier = push(&handle, format!("notes/note/{id}/versions/{}", kept[1].seq));
    let restored = send(&handle, &earlier, tap("version/restore"));
    assert_eq!(
        note_body(&handle, &id),
        "- [x] Book the flights\n- [ ] Book the flat"
    );
    let status = restored
        .shown
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .filter_map(|room| room.status_line.as_ref())
        .next_back()
        .expect("a status line after restoring");
    assert!(
        !status.action_selector_id.is_empty(),
        "restoring offers Undo: {status:?}"
    );
}

#[test]
fn a_documents_history_says_what_happened_to_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000501";
    command(
        &handle,
        "document.create_text",
        json!({ "id": id, "title": "Packing list", "body_text": "Passport", "media_type": "text/plain" }),
        "create-text-document",
    );
    command(
        &handle,
        "document.edit",
        json!({ "id": id, "body_text": "Passport, charger" }),
        "edit-text-document",
    );
    let page = push(&handle, format!("docs/doc/{id}/versions"));
    snapshot::assert_room("docs_history", page.room.as_ref().expect("history"));
    let text = text_of(&page);
    assert!(text.contains(r#""History""#), "{text}");
    assert!(
        text.contains("One version for each time the file changes"),
        "{text}"
    );
    assert!(
        text.contains("Replaced the file · 8 bytes → 17 bytes")
            || text.contains("Replaced the file"),
        "{text}"
    );
    assert!(text.contains("Added the file"), "{text}");
    assert!(text.contains("Current version"), "{text}");

    let kept = versions(&handle, id);
    let version = push(&handle, format!("docs/doc/{id}/versions/{}", kept[0].seq));
    let text = text_of(&version);
    assert!(
        text.contains("A file can’t show changes. This is the file as it was."),
        "{text}"
    );
    assert!(
        text.contains("Restoring saves a new version, so it can be undone."),
        "{text}"
    );
    send(&handle, &version, tap("version/restore"));
    assert_eq!(
        reader(&handle)
            .run(
                &centraid_domain::apps::docs::BY_ID,
                &Args::new().text("id", id)
            )
            .expect("document read")
            .rows
            .remove(0)
            .body_text
            .as_deref(),
        Some("Passport")
    );
}
