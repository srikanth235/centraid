//! Notes autosave uses the revision it opened, and a title-only document edit preserves bytes.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::{docs as doc_reads, entity as entity_reads, notes as note_reads};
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
                Arc::new(SeededIds::new("notes-docs-data-loss")),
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

fn text_change(selector_id: &str, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector_id.to_owned(),
        seq: 1,
        value: Some(wire::room_change::Value::Text(value.to_owned())),
    })
}

fn note_detail(handle: &Handle, id: &str) -> note_reads::NoteDetail {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("registered note reader")
        .run(&note_reads::BY_ID, &Args::new().text("id", id))
        .expect("note detail read")
        .rows
        .into_iter()
        .next()
        .expect("note exists")
}

fn doc_detail(handle: &Handle, id: &str) -> doc_reads::DocDetail {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("registered document reader")
        .run(&doc_reads::BY_ID, &Args::new().text("id", id))
        .expect("document detail read")
        .rows
        .into_iter()
        .next()
        .expect("document exists")
}

fn document_rows_and_more(shown: &wire::RoomShown) -> (Vec<(String, String)>, String) {
    let blocks = shown
        .room
        .as_ref()
        .and_then(|room| room.state.as_ref())
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(ready.blocks.as_slice()),
            _ => None,
        })
        .expect("Docs list is ready");
    let section = blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section))
                if section.selector_id == "section/documents" =>
            {
                Some(section)
            }
            _ => None,
        })
        .expect("documents section is rendered");
    let rows = section
        .blocks
        .iter()
        .flat_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::DocCards(cards)) => cards
                .cards
                .iter()
                .filter(|card| card.selector_id.starts_with("doc/"))
                .map(|card| (card.selector_id.clone(), card.title.clone()))
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    (rows, section.next_page_selector_id.clone())
}

#[test]
fn note_autosave_refuses_a_stale_editor_without_overwriting_newer_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Original", "body": "Original words" }),
        "create-note",
    );
    let id = note["id"].as_str().expect("note id");
    let editor = open(&handle, format!("notes/note/{id}"));
    command(
        &handle,
        "note.edit",
        json!({ "id": id, "title": "Newer title", "body": "Newer words", "expected_rev": 0 }),
        "concurrent-note-edit",
    );

    let response = send(
        &handle,
        &editor,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: "Stale title".to_owned(),
                    body: "Stale words".to_owned(),
                    seq: 1,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        }),
    );
    let stored = note_detail(&handle, id);
    assert_eq!(stored.title, "Newer title");
    assert_eq!(stored.body, "Newer words");
    assert!(
        response
            .shown
            .iter()
            .any(|shown| shown.room.as_ref().is_some_and(|room| room
                .status_line
                .as_ref()
                .is_some_and(|line| line.sentence.contains("changed"))))
    );
}

#[test]
fn body_only_note_title_is_derived_each_time_and_never_persisted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let editor = open(&handle, "notes/new".to_owned());
    let first = send(
        &handle,
        &editor,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: String::new(),
                    body: "First body line\nMore text".to_owned(),
                    seq: 1,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        }),
    );
    let editor = first.shown.last().expect("saved body-only note");
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let id = Reader::open(path)
        .expect("registered note reader")
        .run(&note_reads::LIST, &Args::new())
        .expect("notes list read")
        .rows
        .into_iter()
        .find(|note| note.title == "First body line")
        .expect("new body-only note is listed")
        .id;
    let displayed = editor
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .map(|header| header.title.as_str());
    assert_eq!(displayed, Some("First body line"));
    assert_eq!(note_detail(&handle, &id).title, "");

    let changed = send(
        &handle,
        editor,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: String::new(),
                    body: "Updated first line\nMore text".to_owned(),
                    seq: 2,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        }),
    );
    let room = changed.shown.last().and_then(|shown| shown.room.as_ref());
    assert_eq!(
        room.and_then(|room| room.header.as_ref())
            .map(|header| header.title.as_str()),
        Some("Updated first line")
    );
    let saved = note_detail(&handle, &id);
    assert_eq!(saved.title, "");
    assert_eq!(saved.body, "Updated first line\nMore text");
    let list = open(&handle, "notes".to_owned());
    assert!(
        snapshot::render(list.room.as_ref().expect("notes list")).contains("Updated first line"),
        "the list title is derived from the current body at read time"
    );

    let empty_first_line = command(
        &handle,
        "note.create",
        json!({ "title": "", "body": "\nA later line" }),
        "empty-first-line-note",
    );
    let empty_id = empty_first_line["id"].as_str().expect("note id");
    assert_eq!(note_detail(&handle, empty_id).title, "");
    let list = open(&handle, "notes".to_owned());
    assert!(
        snapshot::render(list.room.as_ref().expect("notes list")).contains("Untitled"),
        "empty first lines use the same placeholder in the list"
    );
    let editor = open(&handle, format!("notes/note/{empty_id}"));
    assert_eq!(
        editor
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref())
            .map(|header| header.title.as_str()),
        Some("Untitled")
    );
}

#[test]
fn no_op_note_autosave_does_not_borrow_an_unrelated_undo_status() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let other = command(
        &handle,
        "note.create",
        json!({ "title": "Existing", "body": "Already saved" }),
        "existing-note",
    );
    let other_id = other["id"].as_str().expect("other note id");
    let document_id = "01900000-0000-7000-8000-000000000499";
    let document_bytes = stage_bytes(&handle, "text/plain", b"Existing document bytes.");
    command(
        &handle,
        "document.add",
        json!({
            "id": document_id,
            "title": "Existing document",
            "blob": document_bytes.content_hash.as_str(),
            "size": document_bytes.byte_size,
            "media_type": "text/plain"
        }),
        "existing-document",
    );

    let first = open(&handle, "notes/new".to_owned());
    let created = send(
        &handle,
        &first,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: "Undo owner".to_owned(),
                    body: "This write owns the undo".to_owned(),
                    seq: 1,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        }),
    );
    let first = created.shown.last().expect("created note editor");
    let undo_note_id = first
        .room
        .as_ref()
        .and_then(|room| room.key.strip_prefix("notes/note/"))
        .expect("created note key")
        .to_owned();
    assert!(
        first
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|status| !status.action_selector_id.is_empty())
    );

    let second = push(&handle, format!("notes/note/{other_id}"));
    let unchanged = send(
        &handle,
        &second,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: "Existing".to_owned(),
                    body: "Already saved".to_owned(),
                    seq: 1,
                    base_revision_id: String::new(),
                    caret: 0,
                },
            )),
        }),
    );
    let second = unchanged.shown.last().expect("unchanged note editor");
    assert!(
        second
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_none_or(|status| status.action_selector_id.is_empty())
    );

    let back = second
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("back control");
    let returned = send(
        &handle,
        second,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: back.selector_id.clone(),
        }),
    );
    let first = returned.shown.last().expect("original context after back");
    assert!(
        first
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .is_some_and(|status| !status.action_selector_id.is_empty()),
        "returned rooms: {:?}",
        returned
            .shown
            .iter()
            .map(|shown| (
                shown.room.as_ref().map(|room| room.key.as_str()),
                shown
                    .room
                    .as_ref()
                    .and_then(|room| room.status_line.as_ref())
                    .map(|line| (&line.sentence, &line.action_selector_id)),
            ))
            .collect::<Vec<_>>()
    );

    let page = push(&handle, format!("docs/doc/{document_id}"));
    let document = edit_words(&handle, &page);
    let unchanged = send(&handle, &document, body_edit("", 1));
    let document = unchanged.shown.last().expect("document editor");
    let done = document
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("document done control");
    let page = send(
        &handle,
        document,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: done.selector_id.clone(),
        }),
    );
    let document = page.shown.last().expect("document page after done");
    let back = document
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("document back control");
    let unchanged_document = send(
        &handle,
        document,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: back.selector_id.clone(),
        }),
    );
    let returned = unchanged_document
        .shown
        .last()
        .expect("parent note after no-op document save");
    assert_eq!(
        returned.room.as_ref().map(|room| room.key.as_str()),
        Some(first.room.as_ref().expect("undo owner room").key.as_str())
    );
    let undo_selector = returned
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .filter(|status| !status.action_selector_id.is_empty())
        .map(|status| status.action_selector_id.clone())
        .expect("the original note undo remains available");
    let undone = send(
        &handle,
        returned,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: undo_selector,
        }),
    );
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    assert!(
        Reader::open(path)
            .expect("registered note reader")
            .run(&note_reads::BY_ID, &Args::new().text("id", undo_note_id))
            .expect("read after undo")
            .rows
            .is_empty()
    );
    assert_eq!(doc_detail(&handle, document_id).title, "Existing document");
    assert_eq!(doc_detail(&handle, document_id).body_text, None);
    assert!(undone.shown.last().is_some());
}

#[test]
fn notes_show_more_reaches_past_five_hundred_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    for index in 0..600 {
        command(
            &handle,
            "note.create",
            json!({
                "title": format!("Page note {index:03}"),
                "body": "A bounded page fixture"
            }),
            &format!("seed-note-{index}"),
        );
    }

    let mut shown = open(&handle, "notes".to_owned());
    for _ in 0..11 {
        let response = send(
            &handle,
            &shown,
            wire::room_event::Kind::Tap(wire::RoomTap {
                selector_id: "section/notes/more".to_owned(),
            }),
        );
        shown = response.shown.last().expect("paged notes list").clone();
    }
    let rendered = snapshot::render(shown.room.as_ref().expect("notes list"));
    assert!(rendered.contains("Page note 599"), "{rendered}");
}

#[test]
fn docs_title_sort_pages_all_six_hundred_documents_without_gaps_or_duplicates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const DOCS: usize = 600;
    let mut id_by_title = std::collections::BTreeMap::new();

    for index in 0..DOCS {
        let title = format!("Document {:03}", DOCS - index - 1);
        let body = format!("Body for {title}");
        let created = command(
            &handle,
            "document.create_text",
            json!({
                "title": title.clone(),
                "body_text": body,
                "media_type": "text/plain"
            }),
            &format!("seed-doc-{index:03}"),
        );
        let id = created["id"]
            .as_str()
            .expect("created document id")
            .to_owned();
        assert!(id_by_title.insert(title, id).is_none());
    }

    let list = open(&handle, "docs".to_owned());
    let sorted = send(
        &handle,
        &list,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: "sort/name-az".to_owned(),
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("title-sorted Docs list");
    let (first_page, first_more) = document_rows_and_more(&sorted);
    assert_eq!(first_page.len(), 50);
    assert_eq!(first_more, "section/documents/more");
    assert_eq!(first_page[0].1, "Document 000");
    assert_eq!(first_page[49].1, "Document 049");

    let mut shown = sorted;
    let mut loaded = first_page;
    for page in 1..12 {
        let (_, more) = document_rows_and_more(&shown);
        assert_eq!(
            more, "section/documents/more",
            "page {page} has a next page"
        );
        shown = send(
            &handle,
            &shown,
            wire::room_event::Kind::Tap(wire::RoomTap { selector_id: more }),
        )
        .shown
        .into_iter()
        .last()
        .expect("next Docs page");
        let (rows, _) = document_rows_and_more(&shown);
        assert!(rows.len() > loaded.len(), "page {page} adds documents");
        assert_eq!(
            &rows[..loaded.len()],
            loaded.as_slice(),
            "page {page} retains the prior ordered rows"
        );
        loaded = rows;
    }

    let expected = (0..DOCS)
        .map(|index| {
            let title = format!("Document {index:03}");
            (format!("doc/{}", id_by_title[&title]), title)
        })
        .collect::<Vec<_>>();
    assert_eq!(loaded, expected, "all documents appear once in title order");
    assert!(
        document_rows_and_more(&shown).1.is_empty(),
        "the end of the registered read has no More selector"
    );
    let rendered = snapshot::render(shown.room.as_ref().expect("Docs list room"));
    assert!(rendered.contains("Document 000"), "{rendered}");
    assert!(rendered.contains("Document 599"), "{rendered}");
}

#[test]
fn title_sort_merges_named_and_body_titles_across_the_page_boundary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    for index in 0..30 {
        command(
            &handle,
            "note.create",
            json!({
                "title": format!("Aardvark {index:03}"),
                "body": "Explicit title"
            }),
            &format!("title-sort-named-{index}"),
        );
    }
    for index in 0..30 {
        let title = if index == 0 {
            "Aardvark 015a".to_owned()
        } else {
            format!("Mango body {index:03}")
        };
        command(
            &handle,
            "note.create",
            json!({ "title": "", "body": format!("{title}\nbody") }),
            &format!("title-sort-body-{index}"),
        );
    }

    let list = open(&handle, "notes".to_owned());
    let sorted = send(
        &handle,
        &list,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: "sort/title".to_owned(),
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("sorted list");
    let first_page = snapshot::render(sorted.room.as_ref().expect("notes list"));
    assert!(first_page.contains("Aardvark 015a"), "{first_page}");
    assert!(first_page.contains("Aardvark 029"), "{first_page}");
    assert!(first_page.contains("Mango body 019"), "{first_page}");
    assert!(!first_page.contains("Mango body 020"), "{first_page}");
    let middle = first_page.find("Aardvark 015a").expect("body title");
    let later = first_page
        .find("Aardvark 016")
        .expect("next explicit title");
    assert!(middle < later, "{first_page}");

    let second = send(
        &handle,
        &sorted,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: "section/notes/more".to_owned(),
        }),
    )
    .shown
    .into_iter()
    .last()
    .expect("second page");
    let all_loaded = snapshot::render(second.room.as_ref().expect("notes list"));
    assert!(all_loaded.contains("Aardvark 029"), "{all_loaded}");
    assert!(all_loaded.contains("Mango body 029"), "{all_loaded}");
    let last_explicit = all_loaded.find("Aardvark 029").expect("last explicit");
    let body_last = all_loaded.find("Mango body 029").expect("body-only last");
    assert!(last_explicit < body_last, "{all_loaded}");
}

#[test]
fn new_note_and_document_forms_persist_their_drafts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());

    let notebook = open(&handle, "notes/notebooks/new".to_owned());
    send(
        &handle,
        &notebook,
        text_change("field/name", "Field notebook"),
    );
    let reopened = open(&handle, "notes/notebooks/new".to_owned());
    let notebook_text = snapshot::render(reopened.room.as_ref().expect("notebook form"));
    assert!(notebook_text.contains("Field notebook"), "{notebook_text}");
    assert!(notebook_text.contains("drafted"), "{notebook_text}");

    let folder = open(&handle, "docs/folders/new".to_owned());
    send(&handle, &folder, text_change("field/name", "Field folder"));
    let reopened = open(&handle, "docs/folders/new".to_owned());
    let folder_text = snapshot::render(reopened.room.as_ref().expect("folder form"));
    assert!(folder_text.contains("Field folder"), "{folder_text}");
    assert!(folder_text.contains("drafted"), "{folder_text}");

    let doc = open(&handle, "docs/new-text".to_owned());
    send(&handle, &doc, text_change("field/name", "Draft doc"));
    send(
        &handle,
        &doc,
        text_change("field/body", "Draft body survives reopening"),
    );
    let reopened = open(&handle, "docs/new-text".to_owned());
    let doc_text = snapshot::render(reopened.room.as_ref().expect("text document form"));
    assert!(doc_text.contains("Draft doc"), "{doc_text}");
    assert!(
        doc_text.contains("Draft body survives reopening"),
        "{doc_text}"
    );
    assert!(doc_text.contains("drafted"), "{doc_text}");
}

#[test]
fn mention_suggestion_replaces_the_typed_trigger_in_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let person = command(
        &handle,
        "person.add",
        json!({ "title": "Priya Nair" }),
        "mention-person",
    );
    let person_id = person["id"].as_str().expect("person id");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Meeting", "body": "I met @Pri yesterday." }),
        "mention-note",
    );
    let note_id = note["id"].as_str().expect("note id");
    let editor = open(&handle, format!("notes/note/{note_id}"));
    let suggestions = send(
        &handle,
        &editor,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteTrigger(
                wire::RoomNoteTriggered {
                    trigger: "@".to_owned(),
                    query: "Pri".to_owned(),
                },
            )),
        }),
    );
    let room = suggestions
        .shown
        .last()
        .and_then(|shown| shown.room.as_ref());
    assert!(
        room.is_some_and(|room| snapshot::render(room).contains("Priya Nair")),
        "the person suggestion is available"
    );
    let inserted = send(
        &handle,
        suggestions.shown.last().expect("editor with suggestions"),
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: format!("suggest/{person_id}"),
        }),
    );
    let saved = note_detail(&handle, note_id);
    assert_eq!(saved.body, "I met [[Priya Nair]] yesterday.");
    assert!(!saved.body.contains("@Pri"));
    assert!(
        inserted
            .shown
            .last()
            .and_then(|shown| shown.room.as_ref())
            .is_some_and(|room| room.key == format!("notes/note/{note_id}")),
        "the editor remains open after insertion"
    );
}

#[test]
fn opening_words_with_no_text_derivative_and_leaving_them_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000401";
    let document_bytes = stage_bytes(
        &handle,
        "text/plain",
        b"Original bytes with no extracted text derivative.",
    );
    let original_blob = document_bytes.content_hash.clone();
    command(
        &handle,
        "document.add",
        json!({
            "id": id,
            "title": "Original document",
            "blob": original_blob.as_str(),
            "size": document_bytes.byte_size,
            "media_type": "text/plain"
        }),
        "create-document",
    );
    // A file may have bytes without a text derivative (for example, extraction was unavailable).
    let original = doc_detail(&handle, id);
    assert_eq!(original.blob, original_blob);
    assert_eq!(original.body_text, None);

    let page = open(&handle, format!("docs/doc/{id}"));
    let editor = edit_words(&handle, &page);
    send(&handle, &editor, body_edit("", 1));
    let stored = doc_detail(&handle, id);
    assert_eq!(stored.title, "Original document");
    assert_eq!(stored.blob, original_blob);
    assert_eq!(stored.body_text, None);
}

/// The page's words opened for editing in place: the tap on them.
fn edit_words(handle: &Handle, page: &wire::RoomShown) -> wire::RoomShown {
    let response = send(
        handle,
        page,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: "body/edit".to_owned(),
        }),
    );
    let editor = response.shown.last().expect("the editing page").clone();
    assert!(
        editor
            .room
            .as_ref()
            .is_some_and(|room| room.key.ends_with("/editing")),
        "{}",
        snapshot::render(editor.room.as_ref().expect("a room"))
    );
    editor
}

fn body_edit(body: &str, seq: u64) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: "editor".to_owned(),
        kind: Some(wire::room_canvas_event::Kind::NoteEdit(
            wire::RoomNoteEdited {
                title: String::new(),
                body: body.to_owned(),
                seq,
                base_revision_id: String::new(),
                caret: 0,
            },
        )),
    })
}

fn text_document(handle: &Handle, id: &str, title: &str, body: &str) {
    command(
        handle,
        "document.create_text",
        json!({ "id": id, "title": title, "body_text": body, "media_type": "text/plain" }),
        &format!("create-text-document-{id}"),
    );
}

fn editor_text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("document editor room"))
}

fn revision_head(handle: &Handle, id: &str) -> i64 {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("registered entity reader")
        .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id))
        .expect("revision head read")
        .rows
        .first()
        .expect("revision head row")
        .seq
}

fn revision_count(handle: &Handle, id: &str) -> i64 {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("registered entity reader")
        .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id))
        .expect("revision head read")
        .rows
        .first()
        .expect("revision head row")
        .count
}

#[test]
fn text_document_body_edit_autosaves_without_a_save_action() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000402";
    text_document(&handle, id, "Trip plan", "Lisbon, 12 December.");

    let editor = edit_words(&handle, &open(&handle, format!("docs/doc/{id}")));
    let before = editor_text(&editor);
    assert!(!before.contains("explicit"), "{before}");
    assert!(!before.contains("form/save"), "{before}");

    let edited = send(&handle, &editor, body_edit("Lisbon, 12 to 18 December.", 1));
    let stored = doc_detail(&handle, id);
    assert_eq!(stored.title, "Trip plan");
    assert_eq!(
        stored.body_text.as_deref(),
        Some("Lisbon, 12 to 18 December.")
    );
    let after = editor_text(edited.shown.last().expect("editor after body edit"));
    assert!(after.contains("title=\"Saved\""), "{after}");
    assert!(!after.contains("form/save"), "{after}");
}

#[test]
fn text_document_editor_writes_nothing_until_an_edit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000403";
    text_document(&handle, id, "Trip plan", "Lisbon, 12 December.");
    let head = revision_head(&handle, id);

    let editor = edit_words(&handle, &open(&handle, format!("docs/doc/{id}")));
    send(&handle, &editor, body_edit("Lisbon, 12 December.", 1));
    assert_eq!(revision_head(&handle, id), head);
}

#[test]
fn text_document_autosave_keeps_earlier_versions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000403";
    text_document(&handle, id, "Packing list", "Passport");

    let editor = edit_words(&handle, &open(&handle, format!("docs/doc/{id}")));
    let before = revision_head(&handle, id);
    send(&handle, &editor, body_edit("Passport, charger", 1));
    assert!(revision_head(&handle, id) > before);
}

#[test]
fn a_typing_session_keeps_one_earlier_version_not_one_per_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000405";
    text_document(&handle, id, "Packing list", "Passport");

    let editor = edit_words(&handle, &open(&handle, format!("docs/doc/{id}")));
    let before = revision_count(&handle, id);
    let bodies = [
        "Passport,",
        "Passport, char",
        "Passport, charger",
        "Passport, charger, socks",
    ];
    for (seq, body) in (1_u64..).zip(bodies) {
        send(&handle, &editor, body_edit(body, seq));
    }
    assert_eq!(
        doc_detail(&handle, id).body_text.as_deref(),
        Some("Passport, charger, socks")
    );
    assert_eq!(revision_count(&handle, id), before + 1);
}

#[test]
fn text_document_autosave_refuses_a_stale_editor_without_overwriting_newer_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000404";
    text_document(&handle, id, "Shared list", "Original words");
    let editor = edit_words(&handle, &open(&handle, format!("docs/doc/{id}")));
    command(
        &handle,
        "document.edit",
        json!({ "id": id, "body_text": "Newer words", "expected_rev": revision_head(&handle, id) }),
        "concurrent-document-edit",
    );

    let response = send(&handle, &editor, body_edit("Stale words", 1));
    assert_eq!(
        doc_detail(&handle, id).body_text.as_deref(),
        Some("Newer words")
    );
    let after = editor_text(response.shown.last().expect("editor after stale edit"));
    assert!(after.contains("title=\"Not saved\""), "{after}");
}
