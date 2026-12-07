//! A note's and a document's History: one version for each editing session, a row for each
//! version worded by what it changed, the version page with its changes marked, and Restore with
//! an Undo.

use centraid_core::Handle;
use centraid_domain::apps::{docs as doc_reads, entity as entity_reads, notes as note_reads};
use centraid_domain::read::Args;
use centraid_screens::room::snapshot;
use serde_json::json;

use super::notes_words::note_edit;
use super::promise_support::{command, open, phone, push, read, rendered, send, tap};

fn versions(handle: &Handle, id: &str) -> Vec<entity_reads::EarlierVersionRow> {
    read(
        handle,
        &entity_reads::EARLIER_VERSIONS,
        &Args::new().text("id", id),
    )
}

fn note_body(handle: &Handle, id: &str) -> String {
    read(handle, &note_reads::BY_ID, &Args::new().text("id", id))
        .remove(0)
        .body
}

fn trip(handle: &Handle) -> String {
    let note = command(
        handle,
        "note.create",
        json!({ "title": "Trip plan", "body": "- [ ] Book the flights\n- [ ] Book the flat" }),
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
    let handle = phone(dir.path(), "note-history-visit");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Draft", "body": "original words" }),
        "create-draft",
    );
    let id = note["id"].as_str().expect("note id");
    let editor = open(&handle, &format!("notes/note/{id}"));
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
fn history_lists_a_row_for_each_version_in_plain_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "room-note-history");
    let id = trip(&handle);

    let page = push(&handle, &format!("notes/note/{id}/versions"));
    snapshot::assert_room("notes_history", page.room.as_ref().expect("history"));
    let text = rendered(&page);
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

    let editor = rendered(&open(&handle, &format!("notes/note/{id}")));
    assert!(!editor.contains("Earlier versions"), "{editor}");
    assert!(
        editor.contains(r#"item "History" secondary="3""#),
        "{editor}"
    );
}

#[test]
fn restoring_a_version_puts_it_back_and_offers_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "room-note-history");
    let id = trip(&handle);
    let kept = versions(&handle, &id);
    let added = kept.first().expect("the newest kept version").seq;
    let page = push(&handle, &format!("notes/note/{id}/versions/{added}"));
    snapshot::assert_room("notes_version", page.room.as_ref().expect("version"));
    let text = rendered(&page);
    assert!(text.contains("Changes since the version before"), "{text}");
    assert!(
        text.contains("Restoring saves a new version, so it can be undone."),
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

    let earlier = push(
        &handle,
        &format!("notes/note/{id}/versions/{}", kept[1].seq),
    );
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
fn a_documents_history_says_what_happened_to_the_file_and_restore_puts_it_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "doc-history");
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
    let page = push(&handle, &format!("docs/doc/{id}/versions"));
    snapshot::assert_room("docs_history", page.room.as_ref().expect("history"));
    let text = rendered(&page);
    assert!(
        text.contains("One version for each time the file changes"),
        "{text}"
    );
    assert!(text.contains("Replaced the file"), "{text}");
    assert!(text.contains("Added the file"), "{text}");
    assert!(text.contains("Current version"), "{text}");

    let kept = versions(&handle, id);
    let version = push(&handle, &format!("docs/doc/{id}/versions/{}", kept[0].seq));
    let text = rendered(&version);
    assert!(
        text.contains("A file can’t show changes. This is the file as it was."),
        "{text}"
    );
    assert!(
        text.contains("Restoring saves a new version, so it can be undone."),
        "{text}"
    );
    send(&handle, &version, tap("version/restore"));
    let restored = read(&handle, &doc_reads::BY_ID, &Args::new().text("id", id)).remove(0);
    assert_eq!(restored.body_text.as_deref(), Some("Passport"));
}
