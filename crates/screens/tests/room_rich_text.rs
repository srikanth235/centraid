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

const PERSON_ID: &str = "01900000-0000-7000-8000-000000004010";
const TARGET_ID: &str = "01900000-0000-7000-8000-000000004020";
const NOTE_ID: &str = "01900000-0000-7000-8000-000000004030";
const DOC_ID: &str = "01900000-0000-7000-8000-000000004040";

const BODY: &str = "# Lisbon trip\n\
    Day by day is in [[Lisbon itinerary]]\n\
    Still to write: [[Packing list]].\n\
    - [x] Book the flights\n\
    - [ ] Ask [[Ana Díaz]] to water the plants";

fn ready(room: &wire::Room) -> &[wire::RoomBlock] {
    match room.state.as_ref() {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("room should be ready: {other:?}"),
    }
}

fn editor(shown: &wire::RoomShown) -> &wire::RoomNoteEditor {
    let room = shown.room.as_ref().expect("a room");
    ready(room)
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::NoteEditor(editor)) => Some(editor),
            _ => None,
        })
        .expect("a note editor")
}

fn seed(handle: &Handle) {
    cmd(
        handle,
        "person.add",
        json!({ "id": PERSON_ID, "title": "Ana Díaz" }),
        "p",
    );
    cmd(
        handle,
        "note.create",
        json!({ "id": TARGET_ID, "title": "Lisbon itinerary", "body": "Day one" }),
        "t",
    );
    cmd(
        handle,
        "note.create",
        json!({ "id": NOTE_ID, "title": "", "body": BODY }),
        "n",
    );
}

#[test]
fn a_note_reads_as_lines_with_chips_and_live_checkboxes() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let handle = phone(dir.path());
    seed(&handle);

    let shown = open(&handle, &format!("notes/note/{NOTE_ID}"), "notes", false);
    let rich = &editor(&shown).rich;
    assert!(!editor(&shown).focused, "a written note opens to read");
    assert_eq!(rich[0].kind(), wire::RoomRichLineKind::Heading);
    assert_eq!(rich[0].spans[0].text, "Lisbon trip");
    let link = &rich[1].spans[1];
    assert_eq!(
        (link.kind(), link.text.as_str(), link.hue_key.as_str()),
        (wire::RoomRichSpanKind::Link, "Lisbon itinerary", "notes")
    );
    assert!(!link.selector_id.is_empty(), "a resolved link opens");
    assert_eq!(rich[2].spans[1].kind(), wire::RoomRichSpanKind::Missing);
    let mention = &rich[4].spans[1];
    assert_eq!(
        (mention.kind(), mention.hue_key.as_str()),
        (wire::RoomRichSpanKind::Mention, "people")
    );
    assert!(rich[3].done && !rich[4].done);
    assert_eq!(
        rich[4].a11y_label,
        "Ask Ana Díaz to water the plants, not done"
    );
    snapshot::assert_room("notes_note_rich", shown.room.as_ref().expect("a room"));

    let toggle = rich[4].toggle_selector_id.clone();
    let after = send(&handle, shown.instance, tap(&toggle));
    let edited = after
        .iter()
        .find(|s| s.instance == shown.instance)
        .expect("the editor redraws");
    assert_eq!(
        editor(edited).body,
        BODY.replace("- [ ] Ask", "- [x] Ask"),
        "only the tapped line flips"
    );
    assert!(editor(edited).rich[4].done);

    let reopened = open(&handle, &format!("notes/note/{NOTE_ID}"), "notes", false);
    assert_eq!(
        editor(&reopened).body,
        BODY.replace("- [ ] Ask", "- [x] Ask"),
        "the flip is saved"
    );
}

#[test]
fn a_markdown_document_reads_first_and_its_checkboxes_save() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let handle = phone(dir.path());
    cmd(
        &handle,
        "document.create_text",
        json!({
            "id": DOC_ID,
            "title": "Plan.md",
            "media_type": "text/markdown",
            "body_text": "# Plan\n- [ ] Pack\n- [ ] Go"
        }),
        "d",
    );
    let shown = open(&handle, &format!("docs/doc/{DOC_ID}"), "docs", false);
    let prose = match ready(shown.room.as_ref().expect("a room"))[0].kind.as_ref() {
        Some(wire::room_block::Kind::Prose(prose)) => prose.clone(),
        other => panic!("the text comes first: {other:?}"),
    };
    assert_eq!(prose.rich.len(), 3);
    assert_eq!(prose.rich[0].kind(), wire::RoomRichLineKind::Heading);
    let toggle = prose.rich[2].toggle_selector_id.clone();
    assert!(!toggle.is_empty());
    send(&handle, shown.instance, tap(&toggle));
    let reopened = open(&handle, &format!("docs/doc/{DOC_ID}"), "docs", false);
    match ready(reopened.room.as_ref().expect("a room"))[0]
        .kind
        .as_ref()
    {
        Some(wire::room_block::Kind::Prose(prose)) => {
            assert_eq!(prose.text, "# Plan\n- [ ] Pack\n- [x] Go");
        }
        other => panic!("prose first: {other:?}"),
    }
}

#[test]
fn a_plain_text_document_stays_as_written() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let handle = phone(dir.path());
    cmd(
        &handle,
        "document.create_text",
        json!({ "id": DOC_ID, "title": "Packing list.txt", "body_text": "# Notes\n- [ ] a" }),
        "d",
    );
    let shown = open(&handle, &format!("docs/doc/{DOC_ID}"), "docs", false);
    match ready(shown.room.as_ref().expect("a room"))[0].kind.as_ref() {
        Some(wire::room_block::Kind::Prose(prose)) => assert!(prose.rich.is_empty()),
        other => panic!("prose first: {other:?}"),
    }
}

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("rich-text")),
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

fn cmd(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}
