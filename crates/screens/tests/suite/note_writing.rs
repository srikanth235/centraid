//! Writing a note with the keys above the keyboard: marks, lists, tables, links and pictures, from
//! the key pressed to the words the vault keeps.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::{entity, notes};
use centraid_domain::read::Args;
use serde_json::json;
use wire::RoomNoteFormat as Key;

use super::promise_support::{
    command, last, open, phone, read, rendered, send, stage_bytes, tap, text_change,
};

const CARET: char = '‸';

fn canvas(kind: wire::room_canvas_event::Kind) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: "editor".to_owned(),
        kind: Some(kind),
    })
}

fn units(text: &str) -> u32 {
    u32::try_from(text.encode_utf16().count()).unwrap()
}

struct Page<'a> {
    handle: &'a Handle,
    shown: wire::RoomShown,
    seq: u64,
}

impl Page<'_> {
    fn new<'a>(handle: &'a Handle, key: &str) -> Page<'a> {
        Page {
            handle,
            shown: open(handle, key),
            seq: 0,
        }
    }

    fn event(&mut self, kind: wire::room_event::Kind) -> wire::RoomResponse {
        let reply = send(self.handle, &self.shown, kind);
        self.shown = last(reply.clone());
        reply
    }

    /// Type so the page holds `text`, the caret at its mark.
    fn write(&mut self, text: &str) {
        self.seq += 1;
        let at = text.find(CARET).expect("a caret");
        let caret = units(&text[..at]);
        self.event(canvas(wire::room_canvas_event::Kind::NoteEdit(
            wire::RoomNoteEdited {
                title: self.editor().title.clone(),
                body: text.replace(CARET, ""),
                seq: self.seq,
                caret,
                rev: self.editor().rev,
            },
        )));
    }

    /// Type `words` a letter at a time where the caret is.
    fn letters(&mut self, words: &str) {
        for letter in words.chars() {
            let text = self.text();
            let text = if text.contains(CARET) {
                text
            } else {
                text + "‸"
            };
            self.write(&text.replace(CARET, &format!("{letter}{CARET}")));
        }
    }

    fn turn(&mut self, key: Key) -> String {
        let text = self.text();
        self.press(
            if text.contains(CARET) {
                text
            } else {
                text + "‸"
            }
            .as_str(),
            key,
        );
        self.text()
    }

    fn turns(&self) -> [bool; 2] {
        let editor = self.editor();
        [&editor.undo, &editor.redo]
            .map(|key| key.as_ref().unwrap().action.as_ref().unwrap().enabled)
    }

    /// Press `key` with `text`, already on the page, holding the caret or selection.
    fn press(&mut self, text: &str, key: Key) -> wire::RoomResponse {
        assert_eq!(self.editor().body, text.replace(CARET, ""));
        self.seq += 1;
        let start = text.find(CARET).expect("a caret");
        let end = text.rfind(CARET).unwrap();
        let start_units = units(&text[..start]);
        let end_units = units(&text[..end].replace(CARET, ""));
        let reply = self.event(canvas(wire::room_canvas_event::Kind::NoteFormat(
            wire::RoomNoteFormatted {
                format: key as i32,
                start: start_units,
                end: end_units,
                seq: self.seq,
                rev: self.editor().rev,
            },
        )));
        assert!(
            self.editor_opt()
                .is_none_or(|editor| editor.accepted_seq == self.seq)
        );
        reply
    }

    fn editor_opt(&self) -> Option<&wire::RoomNoteEditor> {
        let Some(wire::room::State::Ready(ready)) = &self.shown.room.as_ref()?.state else {
            return None;
        };
        ready.blocks.iter().find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::NoteEditor(editor)) => Some(&**editor),
            _ => None,
        })
    }

    fn editor(&self) -> &wire::RoomNoteEditor {
        self.editor_opt().expect("an editor")
    }

    /// The words with the caret or selection the core gave.
    fn text(&self) -> String {
        let editor = self.editor();
        let body: Vec<u16> = editor.body.encode_utf16().collect();
        let part = |from: usize, until: usize| String::from_utf16(&body[from..until]).unwrap();
        let Some(start) = editor.caret.map(|caret| caret as usize) else {
            return editor.body.clone();
        };
        let end = editor.caret_end.map_or(start, |end| end as usize);
        let mut out = part(0, start);
        out.push(CARET);
        out.push_str(&part(start, end));
        if end > start {
            out.push(CARET);
        }
        out + &part(end, body.len())
    }

    fn kept(&self) -> String {
        let id = self.id();
        read(self.handle, &notes::BY_ID, &Args::new().text("id", &id))
            .remove(0)
            .body
    }

    fn id(&self) -> String {
        let key = &self.shown.room.as_ref().unwrap().key;
        key.strip_prefix("notes/note/").expect("a note").to_owned()
    }

    fn undo(&mut self) {
        self.event(tap("status/undo"));
    }

    fn says(&self) -> String {
        let room = self.shown.room.as_ref().unwrap();
        room.status_line
            .as_ref()
            .map(|line| line.sentence.clone())
            .unwrap_or_default()
    }
}

fn note(handle: &Handle, body: &str) -> String {
    let made = command(
        handle,
        "note.create",
        json!({ "title": "", "body": body }),
        body,
    );
    format!("notes/note/{}", made["id"].as_str().unwrap())
}

#[test]
fn a_key_changes_the_words_the_core_holds_and_says_where_the_caret_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-keys");
    let mut page = Page::new(&handle, "notes/new");
    page.write("Café 👋 plan‸");
    page.press("Café 👋 ‸plan‸", Key::Highlight);
    assert_eq!(page.text(), "Café 👋 ==‸plan‸==");
    assert_eq!(page.kept(), "Café 👋 ==plan==");

    page.write("Café 👋 ==plan==\n‸");
    page.press("Café 👋 ==plan==\n‸", Key::Bullets);
    page.write("Café 👋 ==plan==\n- one\n- two‸");
    page.press("Café 👋 ==plan==\n- one\n- two‸", Key::Indent);
    assert_eq!(page.text(), "Café 👋 ==plan==\n- one\n  - two‸");
    page.press("Café 👋 ==plan==\n- one\n  - two‸", Key::Indent);
    assert_eq!(page.text(), "Café 👋 ==plan==\n- one\n  - two‸");

    page.press("Café 👋 ==plan==\n- one\n  - two‸", Key::Mention);
    assert_eq!(page.text(), "Café 👋 ==plan==\n- one\n  - two @‸");
    assert_eq!(page.editor().suggest.as_ref().unwrap().trigger, "@");
    assert_eq!(page.editor().rev, 0, "nothing came from elsewhere");
}

#[test]
fn a_row_taken_out_of_a_table_comes_back_with_undo_and_the_words_before_it_stay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-table");
    let mut page = Page::new(&handle, "notes/new");
    page.write("Plan‸");
    page.press("Plan‸", Key::InsertTable);
    assert_eq!(page.text(), "Plan\n\n| ‸ |  |\n| --- | --- |\n|  |  |\n\n");
    page.write("Plan\n\n| Day ‸ |  |\n| --- | --- |\n|  |  |\n\n");
    let editor = page.editor();
    let kinds: Vec<_> = editor.parts.iter().map(|part| part.kind()).collect();
    assert_eq!(
        kinds,
        [
            wire::RoomNotePartKind::Text,
            wire::RoomNotePartKind::Table,
            wire::RoomNotePartKind::Text
        ]
    );
    let table = editor.parts[1].table.as_ref().unwrap();
    assert_eq!(table.rows[0].cells[0].text, "Day ");
    let typed = page.editor().body.clone();
    let caret = typed.find("|  |\n\n").unwrap() + 2;
    let (before, after) = typed.split_at(caret);
    page.write(&format!("{before}Mon‸{after}"));
    let full = page.editor().body.clone();
    page.press(&format!("{before}Mon‸{after}"), Key::RowDelete);
    assert_eq!(page.says(), "Row deleted");
    assert!(!page.kept().contains("Mon"));
    page.undo();
    assert_eq!(page.editor().body, full);
    assert_eq!(page.kept(), full);
    assert_eq!(page.text(), format!("{before}Mon‸{after}"));
    assert_eq!(page.editor().rev, 0, "the words the member had come back");

    page.press(&format!("{before}Mon‸{after}"), Key::TableDelete);
    assert_eq!(page.says(), "Table deleted");
    assert!(!page.kept().contains('|'));
}

fn fill(handle: &Handle, sheet: &wire::RoomShown, address: &str) -> wire::RoomShown {
    send(handle, sheet, text_change("field/address", 1, address));
    last(send(handle, sheet, tap("form/save")))
}

#[test]
fn a_link_is_asked_for_in_a_sheet_and_changed_from_its_menu() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-link");
    let mut page = Page::new(&handle, "notes/new");
    page.write("The train times change‸");
    let sheet = last(page.press("The ‸train times‸ change", Key::Link));
    assert!(
        rendered(&sheet).contains("\"train times\""),
        "{}",
        rendered(&sheet)
    );
    let refused = fill(&handle, &sheet, "javascript:alert(1)");
    assert!(rendered(&refused).contains("Enter a web address"));
    let sheet = refused;
    send(&handle, &sheet, text_change("field/address", 2, "cp.pt/en"));
    page.shown = last(send(&handle, &sheet, tap("form/save")));
    assert_eq!(page.text(), "The [train times](https://cp.pt/en)‸ change");
    assert_eq!(page.kept(), page.editor().body);

    let span = page.editor().rich[0]
        .spans
        .iter()
        .find(|span| span.kind() == wire::RoomRichSpanKind::Web)
        .unwrap()
        .clone();
    let opened = send(&handle, &page.shown, tap(&span.selector_id));
    let Some(wire::shell_effect::Kind::OpenUrl(url)) = &opened.effects[0].kind else {
        panic!("an address to open")
    };
    assert_eq!(url.url, "https://cp.pt/en");
    let items = &span.menu.as_ref().unwrap().sections[0].items;
    let sheet = last(page.event(tap(&items[2].selector_id)));
    assert!(rendered(&sheet).contains("https://cp.pt/en"));
    page.shown = fill(&handle, &sheet, "https://cp.pt/pt");
    assert_eq!(page.kept(), "The [train times](https://cp.pt/pt) change");
    page.event(tap("words/web/0/remove"));
    assert_eq!(page.kept(), "The train times change");
}

fn pick(page: &mut Page<'_>, asked: &wire::RoomResponse) {
    let effect = &asked.effects[0];
    assert!(matches!(
        effect.kind,
        Some(wire::shell_effect::Kind::PickPhoto(_))
    ));
    let bytes = b"\x89PNG\r\n\x1a\n";
    page.event(wire::room_event::Kind::EffectResult(
        wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "dock.png".to_owned(),
                        media_type: "image/png".to_owned(),
                        size: bytes.len() as u64,
                        stage_handle: Some(stage_bytes(page.handle, "image/png", bytes)),
                        ..Default::default()
                    }],
                },
            )),
        },
    ));
}

#[test]
fn a_photo_goes_in_the_words_and_leaves_with_its_line_or_its_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-photo");
    let mut page = Page::new(&handle, "notes/new");
    let asked = page.press("‸", Key::InsertPhoto);
    pick(&mut page, &asked);
    let asset = read(&handle, &notes::ASSETS, &Args::new().text("id", page.id())).remove(0);
    let line = format!("![](asset:{})", asset.id);
    assert_eq!(page.text(), format!("{line}\n‸"));
    assert_eq!(page.kept(), format!("{line}\n"));
    let editor = page.editor();
    assert!(editor.assets.is_empty(), "it is drawn once");
    let picture = editor.parts[0].picture.as_ref().unwrap();
    let media = picture.media.as_ref().unwrap();
    assert_eq!(media.thumb.as_ref().unwrap().r#ref, asset.blob);

    page.write(&format!("{line}\nAfter‸"));
    page.event(tap("picture/0/caption"));
    let sheet = page.shown.clone();
    send(
        &handle,
        &sheet,
        text_change("field/caption", 1, "The [old] dock"),
    );
    page.shown = last(send(&handle, &sheet, tap("form/save")));
    let line = format!("![The \\[old\\] dock](asset:{})", asset.id);
    assert_eq!(page.kept(), format!("{line}\nAfter"));
    assert_eq!(
        page.editor().rich[0].picture.as_ref().unwrap().caption,
        "The [old] dock"
    );
    page.event(tap("picture/0/down"));
    assert_eq!(page.kept(), format!("After\n{line}"));

    page.event(tap("picture/1/remove"));
    assert_eq!(page.says(), "Picture removed");
    assert_eq!(page.kept(), "After");
    assert_eq!(
        page.editor().assets.len(),
        1,
        "the file stays with the note"
    );
    page.undo();
    assert_eq!(page.kept(), format!("After\n{line}"));

    command(
        &handle,
        "note.asset_remove",
        json!({ "id": page.id(), "asset_id": asset.id }),
        "gone",
    );
    assert_eq!(page.kept(), "After");
}

#[test]
fn opening_a_note_changes_none_of_its_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-open");
    for body in [
        "a\r\n| x | y |\r\n|-|:-:|\r\n| 1 |\r\n| 1 | 2 | 3 \\| |\r\n",
        "```\nleft open\n| a | b |",
        "text\n| a | b |\n| - | - |\nmore\n![gone](asset:01900000-0000-7000-8000-000000000999)",
    ] {
        let key = note(&handle, body);
        let mut page = Page::new(&handle, &key);
        assert_eq!(page.editor().body, body);
        let parts = &page.editor().parts;
        let joined: Vec<String> = {
            let units: Vec<u16> = body.encode_utf16().collect();
            parts
                .iter()
                .map(|part| {
                    String::from_utf16(&units[part.start as usize..part.end as usize]).unwrap()
                })
                .collect()
        };
        assert_eq!(joined.join("\n"), body);
        page.write(&format!("{body}{CARET}"));
        assert_eq!(page.kept(), body);
    }
    let key = note(
        &handle,
        "![gone](asset:01900000-0000-7000-8000-000000000999)",
    );
    let page = Page::new(&handle, &key);
    let picture = page.editor().parts[0].picture.as_ref().unwrap();
    assert!(picture.media.as_ref().unwrap().thumb.is_none());
    let menu = picture.menu.as_ref().unwrap();
    let items = menu.sections.iter().flat_map(|section| &section.items);
    assert!(items.clone().count() > 0);
    assert!(items.clone().all(|item| item.label != "Share"));
}

#[test]
fn a_document_is_written_with_the_same_keys_and_no_insert() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-doc");
    for (title, kind, parts) in [
        ("Trip.md", "text/markdown", 2),
        ("Trip.txt", "text/plain", 1),
    ] {
        let made = command(
            &handle,
            "document.create_text",
            json!({ "title": title, "body_text": "| a | b |\n| - | - |\nand", "media_type": kind }),
            title,
        );
        let id = made["id"].as_str().unwrap();
        let mut page = Page::new(&handle, &format!("docs/doc/{id}"));
        page.event(tap("body/open"));
        let editor = page.editor();
        assert_eq!(editor.parts.len(), parts, "{title}");
        let keys: Vec<_> = editor.keys[0]
            .keys
            .iter()
            .map(|key| key.action.as_ref().unwrap().label.as_str())
            .collect();
        assert_eq!(
            keys,
            ["Checklist", "Text style", "Mention an item", "Add a tag"]
        );
        page.press("| a | b |\n| - | - |\n‸and‸", Key::Strike);
        assert_eq!(page.text(), "| a | b |\n| - | - |\n~~‸and‸~~");
        assert_eq!(page.turn(Key::Undo), "| a | b |\n| - | - |\n‸and‸");
        assert_eq!(page.turns(), [false, true]);
    }
}

fn delayed_input(page: &mut Page<'_>) {
    let early = canvas(wire::room_canvas_event::Kind::NoteEdit(
        wire::RoomNoteEdited {
            title: page.editor().title.clone(),
            body: "Old".to_owned(),
            seq: 1,
            rev: page.editor().rev,
            caret: 3,
        },
    ));
    page.seq = 1;
    page.write("Now‸");
    page.event(early);
    assert_eq!(page.editor().body, "Now");
    assert_eq!(page.editor().accepted_seq, 2);

    let key = canvas(wire::room_canvas_event::Kind::NoteFormat(
        wire::RoomNoteFormatted {
            format: Key::Strike as i32,
            start: 0,
            end: 3,
            seq: 3,
            rev: page.editor().rev,
        },
    ));
    page.event(key.clone());
    page.event(key);
    assert_eq!(page.editor().body, "~~Now~~");
    assert_eq!(page.editor().accepted_seq, 3);
    page.seq = page.editor().accepted_seq;
    page.write("~~Now~~ and later‸");
    assert_eq!(page.editor().accepted_seq, 4);
}

#[test]
fn delayed_input_cannot_replace_newer_words_in_a_note() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "late-note");
    let key = note(&handle, "First");
    let mut page = Page::new(&handle, &key);
    delayed_input(&mut page);
    assert_eq!(page.kept(), "~~Now~~ and later");
}

#[test]
fn delayed_input_cannot_replace_newer_words_in_a_document() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "late-doc");
    let made = command(
        &handle,
        "document.create_text",
        json!({ "title": "Trip.md", "body_text": "First", "media_type": "text/markdown" }),
        "doc",
    );
    let key = format!("docs/doc/{}", made["id"].as_str().unwrap());
    let mut page = Page::new(&handle, &key);
    page.event(tap("body/open"));
    delayed_input(&mut page);
    let mut reopened = Page::new(&handle, &key);
    reopened.event(tap("body/open"));
    assert_eq!(reopened.editor().body, "~~Now~~ and later");
    assert_eq!(reopened.editor().accepted_seq, 0);
    reopened.write("Another day‸");
    assert_eq!(reopened.editor().body, "Another day");
}

#[test]
fn undo_takes_back_a_sentence_a_return_and_a_run_of_deleting_and_redo_brings_them_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-undo");
    let mut page = Page::new(&handle, "notes/new");
    assert_eq!(page.turns(), [false, false]);
    page.letters("Milk is low. no");
    page.write("Milk is low. n‸");
    page.write("Milk is low. ‸");
    page.write("Milk is low.‸");
    page.write("Milk is low.\n‸");
    page.letters("- Oat");
    page.write("Milk is low.\n- Oat\n‸");
    assert_eq!(page.text(), "Milk is low.\n- Oat\n- ‸");
    assert_eq!(page.turns(), [true, false]);

    let back = [
        "Milk is low.\n- Oat‸",
        "Milk is low.\n‸",
        "Milk is low.‸",
        "Milk is low. no‸",
        "Milk is low. ‸",
        "‸",
    ];
    for words in back {
        assert_eq!(page.turn(Key::Undo), words);
    }
    assert_eq!(page.turns(), [false, true]);
    assert_eq!(page.turn(Key::Undo), "‸", "nothing is left to take back");
    for words in back.iter().rev().skip(1) {
        assert_eq!(page.turn(Key::Redo), *words);
        assert_eq!(page.kept(), words.replace(CARET, ""));
    }
    page.letters(" milk");
    assert_eq!(
        page.turns(),
        [true, false],
        "typing ends what could come back"
    );
}

#[test]
fn undo_reaches_the_title_a_table_a_link_a_tick_and_a_picture() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-undo-all");
    let id = note(&handle, "- [ ] Pack\n");
    let mut page = Page::new(&handle, &id);
    let mut seen = Vec::new();
    let words = |page: &Page<'_>| (page.editor().title.clone(), page.editor().body.clone());
    seen.push(words(&page));

    for title in ["T", "Tr", "Trip"] {
        page.seq += 1;
        page.event(canvas(wire::room_canvas_event::Kind::NoteEdit(
            wire::RoomNoteEdited {
                title: title.to_owned(),
                body: "- [ ] Pack\n".to_owned(),
                seq: page.seq,
                ..Default::default()
            },
        )));
    }
    seen.push(words(&page));
    page.event(tap("check/0"));
    seen.push(words(&page));
    page.press("- [x] Pack\n‸", Key::InsertTable);
    seen.push(words(&page));
    let grown = page.text();
    page.press(&grown, Key::RowBelow);
    seen.push(words(&page));
    let end = format!("{}‸", page.editor().body);
    let sheet = last(page.press(&end, Key::Link));
    page.shown = fill(&handle, &sheet, "https://cp.pt/en");
    seen.push(words(&page));
    let end = page.text();
    let asked = page.press(&end, Key::InsertPhoto);
    pick(&mut page, &asked);
    seen.push(words(&page));

    assert!(seen.windows(2).all(|pair| pair[0] != pair[1]), "{seen:#?}");
    for before in seen.iter().rev().skip(1) {
        page.turn(Key::Undo);
        assert_eq!(words(&page), *before);
    }
    assert_eq!(page.turns(), [false, true]);
    for after in &seen[1..] {
        page.turn(Key::Redo);
        assert_eq!(words(&page), *after);
    }
    assert_eq!(page.kept(), seen.last().unwrap().1);
}

#[test]
fn either_undo_takes_a_removal_back_once_and_words_from_elsewhere_end_the_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "writing-undo-removal");
    let mut page = Page::new(&handle, "notes/new");
    page.write("Plan‸");
    page.press("Plan‸", Key::InsertTable);
    let table = page.text();
    page.press(&table, Key::TableDelete);
    assert_eq!(page.says(), "Table deleted");
    page.undo();
    assert_eq!(page.text(), table);
    assert_eq!(page.turn(Key::Undo), "Plan‸", "the step before the removal");
    page.turn(Key::Redo);

    page.press(&table, Key::TableDelete);
    assert_eq!(page.says(), "Table deleted");
    assert_eq!(page.turn(Key::Undo), table);
    assert_eq!(page.says(), "", "the status line has nothing left to undo");
    assert_eq!(page.kept(), table.replace(CARET, ""));

    let id = page.id();
    let rev = page.editor().rev;
    let head = read(
        &handle,
        &entity::REVISION_HEAD,
        &Args::new().text("id", &id),
    )
    .remove(0);
    command(
        &handle,
        "note.edit",
        json!({ "id": id, "title": "", "body": "Other words", "expected_rev": head.seq }),
        "elsewhere",
    );
    page.event(canvas(wire::room_canvas_event::Kind::NoteTrigger(
        wire::RoomNoteTriggered {
            trigger: "@".to_owned(),
            ..Default::default()
        },
    )));
    assert_eq!(page.editor().body, "Other words");
    assert_eq!(page.editor().rev, rev + 1);
    assert_eq!(page.turns(), [false, false]);
}
