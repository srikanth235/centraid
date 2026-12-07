//! One journey per app for what the member typed: nothing typed in Notes or Docs is lost by
//! leaving and reopening, a stale save never overwrites newer words, and in Docs "Discard changes?" is asked
//! once and clears the draft (Notes has no such sheet). Runs on the fast template vault like `golden_apps.rs`.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};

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

fn status_sentence(response: &wire::RoomResponse) -> String {
    response
        .shown
        .iter()
        .filter_map(|shown| shown.room.as_ref()?.status_line.as_ref())
        .map(|line| line.sentence.clone())
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn notes_journey_typed_words_survive_leaving_and_stale_saves_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "golden-notes");

    let created = send(
        &handle,
        &open(&handle, "notes/new"),
        note_edit("", "First line\nMore words", 1),
    );
    let editor = created.shown.last().expect("the saved note");
    let key = editor.room.as_ref().expect("a room").key.clone();
    assert!(key.starts_with("notes/note/"), "{key}");

    let list = open(&handle, "notes");
    assert!(
        rendered(&list).contains("First line"),
        "the typed words are listed after leaving"
    );
    let reopened = rendered(&open(&handle, &key));
    assert!(
        reopened.contains("First line"),
        "the editor reopens with the words: {reopened}"
    );

    let editor = open(&handle, &key);
    let id = key.trim_start_matches("notes/note/").to_owned();
    command(
        &handle,
        "note.edit",
        json!({ "id": id, "title": "Newer title", "body": "Newer words", "expected_rev": 0 }),
        "concurrent-edit",
    );
    let stale = send(&handle, &editor, note_edit("Stale", "Stale words", 2));
    assert!(
        status_sentence(&stale).contains("changed"),
        "{}",
        status_sentence(&stale)
    );
    let after = rendered(&open(&handle, &key));
    assert!(after.contains("Newer words"), "{after}");
    assert!(!after.contains("Stale words"), "{after}");

    let form = open(&handle, "notes/notebooks/new");
    send(
        &handle,
        &form,
        text_change("field/name", 1, "Field notebook"),
    );
    let reopened = open(&handle, "notes/notebooks/new");
    let text = rendered(&reopened);
    assert!(
        text.contains("Field notebook") && text.contains("drafted"),
        "{text}"
    );
}

#[test]
fn docs_journey_typed_words_autosave_survive_leaving_and_a_stale_save_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "golden-docs");
    let id = "01900000-0000-7000-8000-000000000402";
    command(
        &handle,
        "document.create_text",
        json!({ "id": id, "title": "Trip plan", "body_text": "Lisbon, 12 December.", "media_type": "text/plain" }),
        "create-doc",
    );

    let page = open(&handle, &format!("docs/doc/{id}"));
    let editor = last(send(&handle, &page, tap("body/edit")));
    assert!(
        editor
            .room
            .as_ref()
            .is_some_and(|room| room.key.ends_with("/editing"))
    );
    let before = rendered(&editor);
    assert!(
        !before.contains("form/save"),
        "words autosave with no save action: {before}"
    );

    let edited = send(
        &handle,
        &editor,
        note_edit("", "Lisbon, 12 to 18 December.", 1),
    );
    assert!(rendered(edited.shown.last().expect("the editor")).contains("title=\"Saved\""));
    let reopened = rendered(&open(&handle, &format!("docs/doc/{id}")));
    assert!(
        reopened.contains("12 to 18 December"),
        "the words survive leaving: {reopened}"
    );

    let editor = last(send(
        &handle,
        &open(&handle, &format!("docs/doc/{id}")),
        tap("body/edit"),
    ));
    let revision = read(
        &handle,
        &entity_reads::REVISION_HEAD,
        &Args::new().text("id", id),
    )[0]
    .seq;
    command(
        &handle,
        "document.edit",
        json!({ "id": id, "body_text": "Newer words", "expected_rev": revision }),
        "concurrent-doc-edit",
    );
    let stale = send(&handle, &editor, note_edit("", "Stale words", 2));
    assert!(rendered(stale.shown.last().expect("the editor")).contains("title=\"Not saved\""));
    let after = rendered(&open(&handle, &format!("docs/doc/{id}")));
    assert!(
        after.contains("Newer words") && !after.contains("Stale words"),
        "{after}"
    );

    let form = open(&handle, "docs/folders/new");
    send(&handle, &form, text_change("field/name", 1, "Field folder"));
    let text = rendered(&open(&handle, "docs/folders/new"));
    assert!(
        text.contains("Field folder") && text.contains("drafted"),
        "{text}"
    );
    let reopened = open(&handle, "docs/folders/new");
    let sheet = send(&handle, &reopened, tap("form/cancel")).shown.remove(0);
    assert!(
        rendered(&sheet).contains("Discard changes?"),
        "{}",
        rendered(&sheet)
    );
    send(&handle, &sheet, tap("confirm/yes"));
    assert!(
        !rendered(&open(&handle, "docs/folders/new")).contains("Field folder"),
        "Discard clears the draft"
    );
}
