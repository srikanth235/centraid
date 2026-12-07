//! No typed word is lost in Notes: autosave never overwrites newer words, a title comes from the
//! body when none is typed, undo stays with the write that made it, lists page past the read cap,
//! a draft survives reopening and a mention keeps the editor open.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::notes as note_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, tap, text_change,
};

pub fn note_edit(title: &str, body: &str, seq: u64) -> wire::room_event::Kind {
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

fn note_detail(handle: &Handle, id: &str) -> note_reads::NoteDetail {
    read(handle, &note_reads::BY_ID, &Args::new().text("id", id))
        .into_iter()
        .next()
        .expect("the note exists")
}

fn header_title(shown: &wire::RoomShown) -> Option<&str> {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .map(|header| header.title.as_str())
}

fn has_undo(shown: &wire::RoomShown) -> bool {
    shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .is_some_and(|status| !status.action_selector_id.is_empty())
}

#[test]
fn a_stale_autosave_is_refused_and_the_newer_words_stay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-stale");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Original", "body": "Original words" }),
        "create-note",
    );
    let id = note["id"].as_str().expect("note id");
    let editor = open(&handle, &format!("notes/note/{id}"));
    command(
        &handle,
        "note.edit",
        json!({ "id": id, "title": "Newer title", "body": "Newer words", "expected_rev": 0 }),
        "concurrent-note-edit",
    );

    let response = send(&handle, &editor, note_edit("Stale title", "Stale words", 1));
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
fn a_body_only_title_is_derived_every_time_and_never_stored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-derived-title");
    let editor = open(&handle, "notes/new");
    let first = send(
        &handle,
        &editor,
        note_edit("", "First body line\nMore text", 1),
    );
    let editor = first.shown.last().expect("the saved body-only note");
    let id = read(&handle, &note_reads::LIST, &Args::new())
        .into_iter()
        .find(|note| note.title == "First body line")
        .expect("the new body-only note is listed")
        .id;
    assert_eq!(header_title(editor), Some("First body line"));
    assert_eq!(note_detail(&handle, &id).title, "");

    let changed = send(
        &handle,
        editor,
        note_edit("", "Updated first line\nMore text", 2),
    );
    assert_eq!(
        header_title(changed.shown.last().expect("the edited note")),
        Some("Updated first line")
    );
    let saved = note_detail(&handle, &id);
    assert_eq!(saved.title, "");
    assert_eq!(saved.body, "Updated first line\nMore text");
    assert!(
        rendered(&open(&handle, "notes")).contains("Updated first line"),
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
    assert!(
        rendered(&open(&handle, "notes")).contains("Untitled"),
        "an empty first line gets the same placeholder in the list"
    );
    assert_eq!(
        header_title(&open(&handle, &format!("notes/note/{empty_id}"))),
        Some("Untitled")
    );
}

#[test]
fn a_save_that_changed_nothing_does_not_borrow_an_earlier_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-undo-owner");
    let other = command(
        &handle,
        "note.create",
        json!({ "title": "Existing", "body": "Already saved" }),
        "existing-note",
    );
    let other_id = other["id"].as_str().expect("other note id");
    let document_id = "01900000-0000-7000-8000-000000000499";
    let bytes =
        super::promise_support::stage_bytes(&handle, "text/plain", b"Existing document bytes.");
    command(
        &handle,
        "document.add",
        json!({
            "id": document_id,
            "title": "Existing document",
            "blob": bytes.content_hash.as_str(),
            "size": bytes.byte_size,
            "media_type": "text/plain"
        }),
        "existing-document",
    );

    let created = send(
        &handle,
        &open(&handle, "notes/new"),
        note_edit("Undo owner", "This write owns the undo", 1),
    );
    let first = created.shown.last().expect("the created note editor");
    let undo_note_id = first
        .room
        .as_ref()
        .and_then(|room| room.key.strip_prefix("notes/note/"))
        .expect("the created note key")
        .to_owned();
    assert!(has_undo(first));

    let second = push(&handle, &format!("notes/note/{other_id}"));
    let unchanged = send(&handle, &second, note_edit("Existing", "Already saved", 1));
    let second = unchanged.shown.last().expect("the unchanged note editor");
    assert!(!has_undo(second));

    let back = second
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("a back control");
    let returned = send(&handle, second, tap(&back.selector_id));
    let first = returned.shown.last().expect("the first note after back");
    assert!(has_undo(first), "the first write's undo survives the visit");

    let page = push(&handle, &format!("docs/doc/{document_id}"));
    let document = super::docs_words::edit_words(&handle, &page);
    let unchanged = send(&handle, &document, super::docs_words::body_edit("", 1));
    let document = unchanged.shown.last().expect("the document editor");
    let done = document
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("the document's Done control");
    let page = send(&handle, document, tap(&done.selector_id));
    let document = page.shown.last().expect("the document page after Done");
    let back = document
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("the document's back control");
    let returned = send(&handle, document, tap(&back.selector_id));
    let returned = returned
        .shown
        .last()
        .expect("the note after a no-op document save");
    assert_eq!(
        returned.room.as_ref().map(|room| room.key.as_str()),
        first.room.as_ref().map(|room| room.key.as_str())
    );
    let undo_selector = returned
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .filter(|status| !status.action_selector_id.is_empty())
        .map(|status| status.action_selector_id.clone())
        .expect("the first note's undo remains");
    let undone = send(&handle, returned, tap(&undo_selector));
    assert!(
        read(
            &handle,
            &note_reads::BY_ID,
            &Args::new().text("id", undo_note_id)
        )
        .is_empty(),
        "undo took the created note away"
    );
    let document = super::docs_words::doc_detail(&handle, document_id);
    assert_eq!(document.title, "Existing document");
    assert_eq!(document.body_text, None);
    assert!(undone.shown.last().is_some());
}

#[test]
fn show_more_reaches_notes_past_the_five_hundred_row_cap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-past-cap");
    for index in 0..600 {
        command(
            &handle,
            "note.create",
            json!({ "title": format!("Page note {index:03}"), "body": "A bounded page fixture" }),
            &format!("seed-note-{index}"),
        );
    }
    let mut shown = open(&handle, "notes");
    for _ in 0..11 {
        shown = last(send(&handle, &shown, tap("section/notes/more")));
    }
    let text = rendered(&shown);
    assert!(text.contains("Page note 599"), "{text}");
}

#[test]
fn title_sort_merges_named_and_body_titles_across_the_page_boundary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-title-sort");
    for index in 0..30 {
        command(
            &handle,
            "note.create",
            json!({ "title": format!("Aardvark {index:03}"), "body": "Explicit title" }),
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

    let sorted = last(send(&handle, &open(&handle, "notes"), tap("sort/title")));
    let first_page = rendered(&sorted);
    assert!(first_page.contains("Aardvark 015a"), "{first_page}");
    assert!(first_page.contains("Aardvark 029"), "{first_page}");
    assert!(first_page.contains("Mango body 019"), "{first_page}");
    assert!(!first_page.contains("Mango body 020"), "{first_page}");
    let middle = first_page.find("Aardvark 015a").expect("the body title");
    let later = first_page
        .find("Aardvark 016")
        .expect("the next explicit title");
    assert!(middle < later, "{first_page}");

    let second = last(send(&handle, &sorted, tap("section/notes/more")));
    let all_loaded = rendered(&second);
    assert!(all_loaded.contains("Aardvark 029"), "{all_loaded}");
    assert!(all_loaded.contains("Mango body 029"), "{all_loaded}");
    let last_explicit = all_loaded.find("Aardvark 029").expect("the last explicit");
    let body_last = all_loaded
        .find("Mango body 029")
        .expect("the body-only last");
    assert!(last_explicit < body_last, "{all_loaded}");
}

#[test]
fn a_mention_suggestion_replaces_the_typed_trigger_in_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-mention");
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
    let editor = open(&handle, &format!("notes/note/{note_id}"));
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
    let offered = suggestions
        .shown
        .last()
        .expect("the editor with suggestions");
    assert!(
        rendered(offered).contains("Priya Nair"),
        "the person is suggested"
    );
    let inserted = send(&handle, offered, tap(&format!("suggest/{person_id}")));
    let saved = note_detail(&handle, note_id);
    assert_eq!(saved.body, "I met [[Priya Nair]] yesterday.");
    assert!(!saved.body.contains("@Pri"));
    assert!(
        inserted
            .shown
            .last()
            .and_then(|shown| shown.room.as_ref())
            .is_some_and(|room| room.key == format!("notes/note/{note_id}")),
        "the editor stays open after the insertion"
    );
}

#[test]
fn new_notebook_and_folder_forms_keep_their_typed_words_when_reopened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-drafts");

    let notebook = open(&handle, "notes/notebooks/new");
    send(
        &handle,
        &notebook,
        text_change("field/name", 1, "Field notebook"),
    );
    let text = rendered(&open(&handle, "notes/notebooks/new"));
    assert!(text.contains("Field notebook"), "{text}");
    assert!(text.contains("drafted"), "{text}");

    let folder = open(&handle, "docs/folders/new");
    send(
        &handle,
        &folder,
        text_change("field/name", 1, "Field folder"),
    );
    let text = rendered(&open(&handle, "docs/folders/new"));
    assert!(text.contains("Field folder"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}
