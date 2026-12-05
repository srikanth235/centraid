//! The Notes audit against Apple Notes (#1219): search says why a note matched, tags are reachable
//! and can be deleted, lists continue on Return, the back key names the page below, trashing the
//! open notebook leaves its page, the selection verbs carry glyphs, a notebook can be renamed and
//! the Notebooks list counts each one's notes.

#[path = "support/search.rs"]
mod search_support;

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const BOOK: &str = "018f0000-0000-7000-8000-00000000b00c";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("notes-audit")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("the vault is founded");
    centraid_screens::attach(&handle);
    handle
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    match handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("the room call answers")
        .kind
    {
        Some(wire::response::Kind::Room(response)) => response
            .shown
            .into_iter()
            .map(|shown| search_support::settle(handle, shown))
            .collect(),
        other => panic!("unexpected response {other:?}"),
    }
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "main".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, event: wire::room_event::Kind) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(event) }),
        }),
    )
    .into_iter()
    .next()
    .expect("a room is shown")
}

fn tap(handle: &Handle, shown: &wire::RoomShown, selector: &str) -> wire::RoomShown {
    send(
        handle,
        shown.instance,
        wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector.to_owned(),
        }),
    )
}

fn text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("a room"))
}

fn room(shown: &wire::RoomShown) -> &wire::Room {
    shown.room.as_ref().expect("a room")
}

fn back(shown: &wire::RoomShown) -> (String, String) {
    let back = room(shown)
        .header
        .as_ref()
        .and_then(|header| header.back.as_ref())
        .expect("a back key");
    (back.label.clone(), back.shown.clone())
}

fn command(handle: &Handle, name: &str, input: &serde_json::Value, key: &str) -> serde_json::Value {
    let outcome = handle.command(name, input, key).expect("the command runs");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
    outcome.output
}

fn note(handle: &Handle, title: &str, body: &str, book: Option<&str>) -> String {
    let mut input = json!({ "title": title, "body": body });
    if let Some(book) = book {
        input["notebook_id"] = json!(book);
    }
    command(handle, "note.create", &input, &format!("note-{title}"))["id"]
        .as_str()
        .expect("the note id")
        .to_owned()
}

fn notebook(handle: &Handle, title: &str) {
    command(
        handle,
        "container.create",
        &json!({ "id": BOOK, "kind": "notebook", "title": title }),
        "book",
    );
}

fn find_selector(text: &str, prefix: &str) -> String {
    text.split_whitespace()
        .find_map(|word| word.strip_prefix('#').filter(|id| id.starts_with(prefix)))
        .unwrap_or_else(|| panic!("no selector starting {prefix}:\n{text}"))
        .to_owned()
}

fn edit(handle: &Handle, shown: &wire::RoomShown, body: &str, caret: u32, seq: u64) -> String {
    let next = send(
        handle,
        shown.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: "List".to_owned(),
                    body: body.to_owned(),
                    seq,
                    base_revision_id: String::new(),
                    caret,
                },
            )),
        }),
    );
    let Some(wire::room::State::Ready(ready)) = &room(&next).state else {
        panic!("the editor is ready");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::NoteEditor(editor)) => Some(editor.body.clone()),
            _ => None,
        })
        .expect("the editor is shown")
}

#[test]
fn a_body_match_shows_its_line_with_the_term_bold() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    note(
        &handle,
        "AUDITFiled note",
        "Filed in a notebook.\nThe zebra crossed the road today.",
        None,
    );
    let notes = open(&handle, "notes");
    let band = room(&notes)
        .band
        .as_ref()
        .expect("a band")
        .search_selector_id
        .clone();
    let opened = tap(&handle, &notes, &band);
    let field = room(&opened)
        .search
        .as_ref()
        .expect("search")
        .selector_id
        .clone();
    let found = send(
        &handle,
        opened.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field,
            seq: 1,
            value: Some(wire::room_change::Value::Text("Zebr".to_owned())),
        }),
    );
    let said = text(&found);
    assert!(
        said.contains("snippet=\"…in a notebook. The ⟦zebra⟧ crossed the road today.\""),
        "the matching line, the term bold:\n{said}"
    );
}

#[test]
fn the_back_key_names_the_page_below() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    notebook(&handle, "Travel");
    let id = note(&handle, "Lisbon", "Flights", Some(BOOK));

    let book = open(&handle, &format!("notes/notebook/{BOOK}"));
    let editor = tap(&handle, &book, &format!("note/{id}"));
    assert_eq!(back(&editor), ("Travel".to_owned(), "Travel".to_owned()));

    let history = tap(&handle, &editor, "header/menu/versions");
    assert_eq!(back(&history), ("Lisbon".to_owned(), "Lisbon".to_owned()));

    let alone = open(&handle, &format!("notes/note/{id}"));
    assert!(
        room(&alone)
            .header
            .as_ref()
            .and_then(|h| h.back.as_ref())
            .is_none()
            || back(&alone).0 == "Notes"
    );
}

#[test]
fn trashing_the_open_notebook_returns_to_the_notebooks_list_with_undo() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    notebook(&handle, "Travel");
    note(&handle, "Lisbon", "Flights", Some(BOOK));

    let list = open(&handle, "notes/notebooks");
    let book = tap(&handle, &list, &format!("book/{BOOK}"));
    let confirm = tap(&handle, &book, "header/menu/trash");
    let gone = tap(&handle, &confirm, "confirm/yes");
    assert_eq!(room(&gone).key, "notes/notebooks");
    let line = room(&gone).status_line.as_ref().expect("a status line");
    assert!(!line.action_selector_id.is_empty(), "the line carries Undo");
}

#[test]
fn notebooks_count_their_notes_and_can_be_renamed() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    notebook(&handle, "Travel");
    note(&handle, "Lisbon", "Flights", Some(BOOK));
    note(&handle, "Porto", "Train", Some(BOOK));

    let list = open(&handle, "notes/notebooks");
    let said = text(&list);
    assert!(said.contains("\"Travel\""), "{said}");
    assert!(
        said.contains("trailing=\"2\""),
        "the count of notes:\n{said}"
    );
    assert!(
        said.contains(&format!("#book/{BOOK}/menu/rename")),
        "{said}"
    );

    let book = tap(&handle, &list, &format!("book/{BOOK}"));
    assert!(text(&book).contains("#header/menu/rename"));
    let rename = tap(&handle, &book, "header/menu/rename");
    let field = find_selector(&text(&rename), "field/name");
    let typed = send(
        &handle,
        rename.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field,
            seq: 1,
            value: Some(wire::room_change::Value::Text("Trips".to_owned())),
        }),
    );
    let saved = tap(&handle, &typed, "form/save");
    assert_eq!(
        room(&saved).header.as_ref().expect("a header").title,
        "Trips"
    );
}

#[test]
fn tags_are_reachable_from_a_note_and_deleting_one_keeps_its_notes() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());

    let empty = open(&handle, "notes/tags");
    let select = tap(&handle, &empty, "empty/select");
    assert_eq!(room(&select).key, "notes");
    assert!(room(&select).selection.as_ref().is_some_and(|s| s.on));

    let id = note(&handle, "Lisbon", "Flights", None);
    command(
        &handle,
        "tag.add",
        &json!({ "ids": [&id], "label": "travel" }),
        "tag",
    );
    let editor = open(&handle, &format!("notes/note/{id}"));
    let said = text(&editor);
    assert!(said.contains("\"Tags\" secondary=\"1\""), "{said}");
    let tags_sheet = tap(&handle, &editor, "header/menu/tags");
    assert!(room(&tags_sheet).key.starts_with("organize/"));
    assert_eq!(back(&tags_sheet).0, "Lisbon");

    let tags = open(&handle, "notes/tags");
    let tag = find_selector(&text(&tags), "tag/");
    let tag = tag.split('/').nth(1).expect("the tag id").to_owned();
    let confirm = tap(&handle, &tags, &format!("tag/{tag}/menu/delete"));
    assert!(text(&confirm).contains("The notes stay. This cannot be undone."));
    let deleted = tap(&handle, &confirm, "confirm/yes");
    let said = text(&deleted);
    assert_eq!(room(&deleted).key, "notes/tags");
    assert!(!said.contains("\"travel\""), "the tag is gone:\n{said}");
    assert!(said.contains("Tag deleted"), "{said}");
    assert!(
        text(&open(&handle, "notes")).contains("\"Lisbon\""),
        "the note stays"
    );
}

#[test]
fn return_in_a_list_continues_it_and_on_an_empty_item_ends_it() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let id = note(&handle, "List", "- milk", None);
    let editor = open(&handle, &format!("notes/note/{id}"));
    assert_eq!(edit(&handle, &editor, "- milk\n", 7, 1), "- milk\n- ");
    assert_eq!(edit(&handle, &editor, "- milk\n- \n", 10, 2), "- milk\n");
    assert_eq!(edit(&handle, &editor, "- milk\n\n", 8, 3), "- milk\n\n");
    assert_eq!(
        edit(&handle, &editor, "- milk\n\n1. one", 14, 4),
        "- milk\n\n1. one"
    );
    assert_eq!(
        edit(&handle, &editor, "- milk\n\n1. one\n", 15, 5),
        "- milk\n\n1. one\n2. "
    );
}

#[test]
fn the_selection_verbs_carry_glyphs_with_trash_last() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let handle = phone(dir.path());
    let id = note(&handle, "Lisbon", "Flights", None);
    let notes = open(&handle, "notes");
    let selecting = tap(&handle, &notes, &format!("note/{id}/menu/select"));
    let picked = tap(&handle, &selecting, &format!("note/{id}"));
    let actions: Vec<(String, bool)> = room(&picked)
        .selection
        .as_ref()
        .expect("selecting")
        .actions
        .iter()
        .map(|action| (action.icon.clone(), action.destructive))
        .collect();
    assert_eq!(
        actions,
        [
            ("Folder".to_owned(), false),
            ("Star".to_owned(), false),
            ("Trash".to_owned(), true)
        ]
    );
}
