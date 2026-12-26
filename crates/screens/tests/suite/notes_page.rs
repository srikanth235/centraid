//! What a note and the list of notes say: true counts, no actions without a note, a journal entry
//! that needs no mood, tags that never write into the words, and a link that follows its item.

use centraid_core::Handle;
use centraid_domain::apps::notes as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};

fn note(handle: &Handle, title: &str, body: &str) -> String {
    command(
        handle,
        "note.create",
        json!({ "title": title, "body": body, "format": "markdown" }),
        &format!("note-{title}"),
    )["id"]
        .as_str()
        .expect("the note's id")
        .to_owned()
}

fn held(handle: &Handle, id: &str) -> reads::NoteDetail {
    read(handle, &reads::BY_ID, &Args::new().text("id", id)).remove(0)
}

#[test]
fn markdown_snippets_read_as_words_and_plain_notes_keep_literal_asterisks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-snippets");
    let body =
        "**Museum 0401** and *parks* with `code` and [[Ada]] #travel\n\nWalking route and stops.";
    let id = note(&handle, "Field notes Museum 0401", body);
    note(&handle, "Itinerary", "**Itinerary**\nSecond stop");
    note(&handle, "Unfinished", "Keep **unpaired and 3 * 4");
    command(
        &handle,
        "note.create",
        json!({"title":"Plain", "body":"**Asterisks** here", "format":"plain"}),
        "plain",
    );
    let shown = rendered(&open(&handle, "notes"));
    for snippet in [
        "Museum 0401 and parks with code and Ada",
        "Second stop",
        "**Asterisks** here",
        "Keep **unpaired and 3 * 4",
    ] {
        assert!(shown.contains(snippet), "{snippet}: {shown}");
    }
    assert!(!shown.contains("**Museum"), "{shown}");
    assert_eq!(held(&handle, &id).body, body);
}

#[test]
fn with_no_note_there_is_only_the_way_to_write_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-none");
    for (page, offer) in [("notes", "New note"), ("notes/tags", "New note")] {
        let shown = rendered(&open(&handle, page));
        assert!(shown.contains(offer), "{page}: {shown}");
        for gone in ["Select", "Sort", "Filter"] {
            assert!(!shown.contains(gone), "{page} still offers {gone}: {shown}");
        }
    }
    let more = |handle: &Handle| {
        rendered(&open(handle, "notes"))
            .lines()
            .filter(|line| line.contains("Export"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(more(&handle), "", "nothing to export");
    note(&handle, "Trip", "Packing");
    assert!(
        more(&handle).contains("Export"),
        "{}",
        rendered(&open(&handle, "notes"))
    );
}

#[test]
fn the_count_under_the_title_is_every_note() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-count");
    for at in 0..53 {
        note(&handle, &format!("Note {at}"), "Words");
    }
    let shown = rendered(&open(&handle, "notes"));
    assert!(shown.contains("53 notes"), "{shown}");
}

#[test]
fn a_journal_entry_saves_without_a_mood() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-journal");
    let shown = open(&handle, "notes/new/journal/2026-02-26");
    let shown = last(send(
        &handle,
        &shown,
        text_change("field/entry", 1, "A long walk"),
    ));
    let done = send(&handle, &shown, tap("form/save"));
    let entries = read(&handle, &reads::JOURNAL, &Args::new());
    assert_eq!(entries.len(), 1, "{done:?}");
    assert_eq!(entries[0].mood.as_deref().unwrap_or_default(), "");
}

#[test]
fn a_tag_put_on_by_hand_neither_writes_in_the_note_nor_edits_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-tag");
    let id = note(&handle, "Trip", "Pack for #lisbon today");
    let before = held(&handle, &id);
    let page = format!("notes/note/{id}");
    command(
        &handle,
        "tag.add",
        json!({ "ids": [id], "label": "family" }),
        "family",
    );
    let tagged = held(&handle, &id);
    assert_eq!(tagged.body, before.body);
    assert_eq!(
        tagged.updated_at, before.updated_at,
        "tagging is not an edit"
    );
    let shown = rendered(&open(&handle, &page));
    assert_eq!(
        shown.matches("\"#lisbon\" x#tag-field").count(),
        1,
        "one tag is one chip: {shown}"
    );
}

#[test]
fn a_link_to_a_note_in_trash_says_so_and_mends_when_it_is_restored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-trashed-link");
    let target = note(&handle, "Lisbon", "Itinerary");
    let id = note(&handle, "Trip", "See [[Lisbon]].");
    let page = format!("notes/note/{id}");
    let written = held(&handle, &id);
    command(&handle, "entity.trash", json!({ "ids": [target] }), "trash");
    let shown = open(&handle, &page);
    let text = rendered(&shown);
    let link = text
        .split_once("trashed \"Lisbon\" #")
        .and_then(|(_, rest)| rest.lines().next())
        .unwrap_or_else(|| panic!("the link says it is in Trash: {text}"))
        .to_owned();
    let there = rendered(&last(send(&handle, &shown, tap(&link))));
    assert!(there.contains("Restore"), "{there}");

    let shown = open(&handle, &page);
    let text = rendered(&last(send(&handle, &shown, tap("editor/missing"))));
    assert!(text.contains("link \"Lisbon\""), "{text}");
    let after = held(&handle, &id);
    assert_eq!(
        (after.body, after.updated_at),
        (written.body, written.updated_at)
    );
}
