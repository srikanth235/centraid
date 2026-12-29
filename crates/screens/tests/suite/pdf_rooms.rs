//! Working inside a PDF: its pages, and several files as one document.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::docs::{self, DocDetail};
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, stage_bytes, tap, text_change,
};

fn made(spec: Value) -> Vec<u8> {
    centraid_demo::blobs::make(&json!({ "pdf": spec }))
        .expect("a pdf")
        .bytes
}

fn pages_of(names: &[&str]) -> Value {
    json!({ "size": 0, "pages": names.iter().map(|name| json!([name])).collect::<Vec<_>>() })
}

fn add(handle: &Handle, title: &str, media_type: &str, bytes: &[u8]) -> String {
    let staged = stage_bytes(handle, media_type, bytes);
    let command_name = if media_type.starts_with("image/") {
        "photo.add"
    } else {
        "document.add"
    };
    let mut input = json!({ "title": title, "blob": staged.content_hash, "size": staged.byte_size, "media_type": media_type });
    if command_name == "photo.add" {
        input.as_object_mut().expect("fields").remove("title");
    }
    command(handle, command_name, input, title)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn lease(handle: &Handle) -> String {
    let bytes = made(pages_of(&["One", "Two", "Three", "Four"]));
    add(handle, "Lease 2026", "application/pdf", &bytes)
}

fn doc(handle: &Handle, id: &str) -> DocDetail {
    read(handle, &docs::BY_ID, &Args::new().text("id", id))
        .into_iter()
        .next()
        .expect("the document")
}

/// The first words of each page of the document as it is now, and how far each is turned.
fn stands(handle: &Handle, id: &str) -> Vec<(String, i64)> {
    use lopdf::{Document, Object};
    let hash = doc(handle, id).blob;
    let bytes = handle
        .with_vault(|vault| Ok(vault.blobs().expect("bytes").get(&hash).expect("held")))
        .expect("the file");
    let file = Document::load_mem(&bytes).expect("a pdf");
    file.get_pages()
        .values()
        .map(|&page| {
            let content = String::from_utf8_lossy(&file.get_page_content(page)).into_owned();
            let word = content
                .split_once('(')
                .and_then(|(_, rest)| rest.split_once(')'))
                .map_or("picture", |(word, _)| word)
                .to_owned();
            let turn = file
                .get_dictionary(page)
                .ok()
                .and_then(|page| page.get(b"Rotate").and_then(Object::as_i64).ok())
                .unwrap_or_default();
            (word, turn)
        })
        .collect()
}

fn words(handle: &Handle, id: &str) -> Vec<String> {
    stands(handle, id)
        .into_iter()
        .map(|(word, _)| word)
        .collect()
}

fn drop_on(selector: &str, before: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector.to_owned(),
        seq: 0,
        value: Some(wire::room_change::Value::Option(before.to_owned())),
    })
}

fn work(handle: &Handle, mut room: wire::RoomShown, taps: &[&str]) -> wire::RoomShown {
    for selector in taps {
        room = last(send(handle, &room, tap(selector)));
    }
    room
}

#[test]
fn pages_turn_move_and_leave_in_one_version_with_one_undo() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-pages");
    let id = lease(&handle);
    open(&handle, "docs");
    push(&handle, &format!("docs/doc/{id}"));
    let room = push(&handle, &format!("docs/doc/{id}/pages"));
    let text = rendered(&room);
    assert!(
        text.contains("Lease 2026") && text.contains("4 pages"),
        "{text}"
    );

    let room = last(send(&handle, &room, drop_on("page/4/move", "page/1")));
    let room = work(
        &handle,
        room,
        &[
            "page/2",
            "pages/tool/turn",
            "page/2",
            "page/3",
            "pages/tool/remove",
        ],
    );
    assert_eq!(words(&handle, &id), ["One", "Two", "Three", "Four"]);
    let closed = work(&handle, room, &["header/verb"]);
    assert_eq!(
        closed.room.as_ref().expect("a room").key,
        format!("docs/doc/{id}")
    );
    assert_eq!(
        stands(&handle, &id),
        [("Four", 0), ("One", 0), ("Two", 90)].map(|(word, turn)| (word.to_owned(), turn))
    );

    let undone = work(&handle, closed, &["status/undo"]);
    assert_eq!(
        words(&handle, &id),
        ["One", "Two", "Three", "Four"],
        "{}",
        rendered(&undone)
    );
}

#[test]
fn a_page_moves_without_a_drag_and_undo_steps_back_in_the_room() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-keys");
    let id = lease(&handle);
    open(&handle, "docs");
    let room = push(&handle, &format!("docs/doc/{id}/pages"));
    let room = work(
        &handle,
        room,
        &["page/1", "pages/later", "pages/later", "pages/undo"],
    );
    let room = work(&handle, room, &["page/4/earlier"]);
    work(&handle, room, &["header/verb"]);
    assert_eq!(words(&handle, &id), ["Two", "One", "Four", "Three"]);
}

#[test]
fn the_last_page_stays_and_closing_asks_before_changes_are_lost() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-last");
    let id = lease(&handle);
    open(&handle, "docs");
    let room = push(&handle, &format!("docs/doc/{id}/pages"));
    let room = work(
        &handle,
        room,
        &["page/1", "page/2", "page/3", "page/4", "pages/tool/remove"],
    );
    let text = rendered(&room);
    assert!(text.contains("Keep at least one page"), "{text}");
    let room = work(&handle, room, &["page/4", "pages/tool/remove", "back"]);
    let text = rendered(&room);
    assert!(text.contains("Discard"), "{text}");
    assert_eq!(words(&handle, &id).len(), 4);
}

#[test]
fn pages_copied_out_make_another_document_and_leave_this_one_alone() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-copy");
    let id = lease(&handle);
    open(&handle, "docs");
    let room = push(&handle, &format!("docs/doc/{id}/pages"));
    let room = work(&handle, room, &["page/2", "page/4", "pages/tool/copy"]);
    let text = rendered(&room);
    assert!(
        text.contains("Lease 2026, 2 pages") && text.contains("4 pages"),
        "{text}"
    );
    let copy = read(
        &handle,
        &docs::LIBRARY,
        &Args::new().int("since", 0).text("mt", "").text("label", ""),
    )
    .into_iter()
    .find(|row| row.id != id)
    .expect("the copy");
    assert_eq!(words(&handle, &copy.id), ["Two", "Four"]);
    assert_eq!(words(&handle, &id).len(), 4);
}

#[test]
fn pages_come_in_from_another_pdf_and_a_photo_after_the_picked_page() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-add");
    let id = lease(&handle);
    let other = add(
        &handle,
        "Annex",
        "application/pdf",
        &made(pages_of(&["Annex A", "Annex B"])),
    );
    let picture =
        centraid_demo::blobs::make(&json!({ "image": { "w": 40, "h": 30 } })).expect("a picture");
    let photo = add(&handle, "Photo", picture.media_type, &picture.bytes);
    open(&handle, "docs");
    let room = push(&handle, &format!("docs/doc/{id}/pages"));
    let picker = work(&handle, room, &["page/1", "pages/tool/add"]);
    let text = rendered(&picker);
    assert!(
        text.contains("Annex") && text.contains("section/photos"),
        "{text}"
    );
    let room = work(&handle, picker, &[&format!("source/{other}")]);
    assert!(
        rendered(&room).contains("from Annex"),
        "{}",
        rendered(&room)
    );
    let picker = work(&handle, room, &["pages/add"]);
    let room = work(
        &handle,
        picker,
        &[&format!("source/{photo}"), "header/verb"],
    );
    assert_eq!(
        words(&handle, &id),
        [
            "One", "Annex A", "Annex B", "picture", "Two", "Three", "Four"
        ],
        "{}",
        rendered(&room)
    );
}

#[test]
fn a_file_that_cannot_change_says_so_and_stays_readable() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-shut");
    let mut bytes = made(pages_of(&["One"]));
    let end = bytes.len() - 60;
    bytes.splice(end..end, b"/Encrypt 9 0 R".iter().copied());
    let id = add(&handle, "Payslip", "application/pdf", &bytes);
    open(&handle, "docs");
    let page = push(&handle, &format!("docs/doc/{id}"));
    assert!(rendered(&page).contains("Open PDF"));
    let room = push(&handle, &format!("docs/doc/{id}/pages"));
    let text = rendered(&room);
    assert!(
        text.contains("can’t be edited") && text.contains("still open and read"),
        "{text}"
    );
}

#[test]
fn files_combine_in_the_order_given_into_a_new_document() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-combine");
    let folder = command(
        &handle,
        "container.create",
        json!({ "kind": "folder", "title": "Taxes 2025" }),
        "folder",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let one = add(
        &handle,
        "Form 16",
        "application/pdf",
        &made(pages_of(&["Form A", "Form B"])),
    );
    let two = add(
        &handle,
        "Rent receipts",
        "application/pdf",
        &made(pages_of(&["Rent"])),
    );
    let three = add(
        &handle,
        "Broken",
        "application/pdf",
        b"%PDF-1.4 nothing here",
    );
    open(&handle, "docs");
    let sheet = push(&handle, &format!("docs/combine/{one},{two},{three}"));
    let text = rendered(&sheet);
    assert!(
        text.contains("3 pages") && text.contains("PDF · 2 pages"),
        "{text}"
    );
    assert!(text.contains("appears damaged"), "{text}");
    let stuck = work(&handle, sheet, &["form/save"]);
    assert_eq!(read_all(&handle).len(), 3, "{}", rendered(&stuck));

    let sheet = work(&handle, stuck, &["part/3/remove", "part/2/up"]);
    let sheet = last(send(&handle, &sheet, drop_on("part/2/move", "")));
    let sheet = last(send(&handle, &sheet, drop_on("part/2/move", "part/1")));
    let folders = work(&handle, sheet, &["folder"]);
    let sheet = work(&handle, folders, &[&format!("folder/{folder}")]);
    assert!(
        rendered(&sheet).contains("Taxes 2025"),
        "{}",
        rendered(&sheet)
    );
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/name", 1, "Tax papers 2025"),
    ));
    let page = work(&handle, sheet, &["form/save"]);
    let made = read_all(&handle)
        .into_iter()
        .find(|row| row.title == "Tax papers 2025")
        .expect("the new document");
    assert_eq!(
        page.room.as_ref().expect("a room").key,
        format!("docs/doc/{}", made.id)
    );
    assert_eq!(made.parent_id.as_deref(), Some(folder.as_str()));
    assert_eq!(words(&handle, &made.id), ["Rent", "Form A", "Form B"]);
    assert_eq!(words(&handle, &one), ["Form A", "Form B"]);
}

fn read_all(handle: &Handle) -> Vec<docs::DocRow> {
    read(
        handle,
        &docs::LIBRARY,
        &Args::new().int("since", 0).text("mt", "").text("label", ""),
    )
}

#[test]
fn combine_stands_in_the_selection_only_when_every_pick_gives_pages() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-select");
    let one = lease(&handle);
    let two = add(
        &handle,
        "Annex",
        "application/pdf",
        &made(pages_of(&["Annex"])),
    );
    let note = add(&handle, "Readme", "text/plain", b"words");
    let list = open(&handle, "docs");
    let list = work(
        &handle,
        list,
        &[&format!("doc/{one}/menu/select"), &format!("doc/{two}")],
    );
    assert!(
        rendered(&list).contains("selection/combine"),
        "{}",
        rendered(&list)
    );
    let list = work(&handle, list, &[&format!("doc/{note}")]);
    assert!(!rendered(&list).contains("selection/combine"));
}

fn canvas(selector: &str, kind: wire::room_canvas_event::Kind) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: selector.to_owned(),
        kind: Some(kind),
    })
}

fn sheet(room: &wire::RoomShown) -> wire::RoomPdfPage {
    let shown = room.room.as_ref().expect("a room");
    let Some(wire::room::State::Ready(ready)) = &shown.state else {
        panic!("{}", rendered(room))
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::PdfPage(page)) => Some(page.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{}", rendered(room)))
}

fn bar(room: &wire::RoomShown) -> wire::RoomFloatBar {
    room.room
        .as_ref()
        .and_then(|room| room.float_bar.clone())
        .expect("a bar")
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> wire::RoomPdfRect {
    wire::RoomPdfRect { x, y, w, h }
}

fn stroke(points: &[[f64; 2]]) -> Option<wire::RoomPdfStroke> {
    Some(wire::RoomPdfStroke {
        points: points
            .iter()
            .map(|&[x, y]| wire::RoomPdfPoint { x, y })
            .collect(),
    })
}

/// The kinds of the marks on one page of the document as it is saved.
fn annotations(handle: &Handle, id: &str, page: u32) -> Vec<(String, String)> {
    use lopdf::{Document, Object};
    let hash = doc(handle, id).blob;
    let bytes = handle
        .with_vault(|vault| Ok(vault.blobs().expect("bytes").get(&hash).expect("held")))
        .expect("the file");
    let file = Document::load_mem(&bytes).expect("a pdf");
    let page = file
        .get_dictionary(file.get_pages()[&page])
        .expect("the page");
    let Ok(annots) = page.get(b"Annots") else {
        return Vec::new();
    };
    let (_, annots) = file.dereference(annots).expect("the marks");
    annots
        .as_array()
        .expect("a list")
        .iter()
        .map(|mark| {
            let mark = file
                .get_dictionary(mark.as_reference().expect("a reference"))
                .expect("a mark");
            let words = mark
                .get(b"Contents")
                .or_else(|_| mark.get(b"V"))
                .ok()
                .and_then(|words| match words {
                    Object::String(words, _) | Object::Name(words) => {
                        Some(String::from_utf8_lossy(words).into_owned())
                    }
                    _ => None,
                })
                .unwrap_or_default();
            let kind = mark
                .get(b"Subtype")
                .and_then(Object::as_name)
                .expect("a kind");
            (String::from_utf8_lossy(kind).into_owned(), words)
        })
        .collect()
}

#[test]
fn find_goes_from_match_to_match_and_the_phone_corrects_the_count() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-find");
    let id = lease(&handle);
    let hash = doc(&handle, &id).blob;
    open(&handle, "docs");
    let room = push(&handle, &format!("docs/doc/{id}/find"));
    assert!(
        sheet(&room).caption.contains("hasn’t read"),
        "{}",
        rendered(&room)
    );
    handle
        .with_vault(|vault| {
            Ok(vault.accept_document_text(
                &hash,
                "The deposit is paid.\nA Dépo\u{301}sit, twice\u{c}Nothing\u{c}the  deposit\nis kept\u{c}End",
            )?)
        })
        .expect("the words");
    let page = push(&handle, &format!("docs/doc/{id}"));
    assert!(rendered(&page).contains("Find in document"));
    let room = push(&handle, &format!("docs/doc/{id}/find"));
    let type_in = |room: &wire::RoomShown, seq, words| {
        last(send(&handle, room, text_change("field/find", seq, words)))
    };
    let room = type_in(&room, 1, "DEPOSIT");
    assert_eq!(bar(&room).label, "1 of 3");
    let room = work(&handle, room, &["find/next", "find/next"]);
    let shown = sheet(&room);
    assert_eq!((shown.page, shown.find_current), (3, 1));
    assert_eq!(bar(&room).label, "3 of 3");
    let room = work(&handle, room, &["find/next", "find/previous"]);
    assert_eq!(sheet(&room).page, 3, "it goes round");

    let found = |page, count| {
        canvas(
            "page",
            wire::room_canvas_event::Kind::PdfFound(wire::RoomPdfFound {
                page,
                find: "DEPOSIT".to_owned(),
                count,
            }),
        )
    };
    let room = last(send(&handle, &room, found(3, 2)));
    assert_eq!(bar(&room).label, "3 of 4");
    let room = last(send(&handle, &room, found(3, 0)));
    let shown = sheet(&room);
    assert!(shown.caption.contains("in a picture"), "{}", shown.caption);

    let room = type_in(&room, 2, "deposit is kept");
    assert_eq!(bar(&room).label, "1 of 1", "over a line's end");
    let room = work(&handle, room, &["page/previous"]);
    assert_eq!(bar(&room).label, "1 found");
    let room = type_in(&room, 3, "garage");
    assert_eq!(bar(&room).label, "None found");
}

fn form_file(handle: &Handle) -> String {
    let bytes = made(json!({
        "size": 0,
        "pages": [["Permission form"], ["Second"]],
        "fields": [
            { "name": "Child", "value": "Maya", "at": [72, 700, 400, 724] },
            { "name": "Phone", "at": [72, 640, 400, 664] },
            { "name": "Class", "kind": "choice", "options": ["5A", "5B"], "at": [72, 580, 400, 604] },
            { "name": "Agree", "kind": "tick", "at": [72, 520, 90, 538] }
        ],
    }));
    add(handle, "School trip form", "application/pdf", &bytes)
}

#[test]
fn a_form_is_filled_where_it_stands_and_saved_in_one_version() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-fill");
    let id = form_file(&handle);
    open(&handle, "docs");
    push(&handle, &format!("docs/doc/{id}"));
    let room = push(&handle, &format!("docs/doc/{id}/fill"));
    assert!(
        rendered(&room).contains("1 of 4 filled"),
        "{}",
        rendered(&room)
    );
    assert_eq!(bar(&room).label, "Field 2 of 4");
    let shown = sheet(&room);
    assert!(shown.fields[1].current && shown.fields[1].entry.is_some());

    let room = last(send(
        &handle,
        &room,
        text_change("field/fill/1", 1, "98450 日"),
    ));
    let refused = work(&handle, room, &["header/verb"]);
    assert!(
        rendered(&refused).contains("Western European"),
        "{}",
        rendered(&refused)
    );
    let room = last(send(
        &handle,
        &refused,
        text_change("field/fill/1", 2, "98450"),
    ));
    let list = work(&handle, room, &["fields/next", "field/2/0"]);
    let room = work(&handle, list, &["option/1", "field/3/0"]);
    let shown = sheet(&room);
    assert_eq!(shown.fields[2].value, "5B");
    assert!(shown.fields[3].on && shown.fields[3].changed && !shown.fields[0].changed);
    assert!(
        rendered(&room).contains("4 of 4 filled"),
        "{}",
        rendered(&room)
    );
    let closed = work(&handle, room, &["header/verb"]);
    let values = |handle: &Handle| -> Vec<String> {
        annotations(handle, &id, 1)
            .into_iter()
            .map(|(_, value)| value)
            .collect()
    };
    assert_eq!(values(&handle), ["Maya", "98450", "5B", "Yes"]);
    work(&handle, closed, &["status/undo"]);
    assert_eq!(values(&handle), ["Maya", "", "", "Off"]);
}

#[test]
fn a_file_without_fields_offers_mark_up_instead() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-nofields");
    let id = lease(&handle);
    open(&handle, "docs");
    let room = push(&handle, &format!("docs/doc/{id}/fill"));
    assert!(rendered(&room).contains("no fields to fill in"));
    let room = work(&handle, room, &["fields/mark"]);
    assert_eq!(
        room.room.as_ref().expect("a room").key,
        format!("docs/doc/{id}/mark")
    );
}

#[test]
fn marks_are_undone_one_by_one_and_saved_together() {
    use wire::room_canvas_event::Kind as Canvas;
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-mark");
    let id = lease(&handle);
    open(&handle, "docs");
    push(&handle, &format!("docs/doc/{id}"));
    let room = push(&handle, &format!("docs/doc/{id}/mark"));
    let washed = |words: &str, y| {
        canvas(
            "page",
            Canvas::PdfDrawn(wire::RoomPdfDrawn {
                page: 1,
                stroke: None,
                washes: vec![rect(72.0, y, 200.0, 14.0), rect(72.0, y + 16.0, 90.0, 14.0)],
                words: words.to_owned(),
            }),
        )
    };
    let penned = |points: &[[f64; 2]]| {
        canvas(
            "page",
            Canvas::PdfDrawn(wire::RoomPdfDrawn {
                page: 1,
                stroke: stroke(points),
                ..Default::default()
            }),
        )
    };
    let room = last(send(&handle, &room, washed("the deposit is paid", 80.0)));
    let green = wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: "marks/colour".to_owned(),
        seq: 0,
        value: Some(wire::room_change::Value::Option("green".to_owned())),
    });
    let room = last(send(&handle, &room, green));
    let room = last(send(&handle, &room, washed("", 140.0)));
    let labels = |room: &wire::RoomShown| -> Vec<String> {
        sheet(room)
            .marks
            .into_iter()
            .map(|mark| mark.label)
            .collect()
    };
    assert_eq!(
        labels(&room),
        [
            "Yellow highlight on “the deposit is paid”",
            "Green highlight"
        ]
    );
    let room = work(&handle, room, &["marks/undo", "marks/tool/pen"]);
    let room = last(send(&handle, &room, penned(&[[10.0, 10.0], [40.0, 30.0]])));
    let room = last(send(&handle, &room, penned(&[[-20.0, 60.0], [40.0, 80.0]])));
    let room = last(send(&handle, &room, penned(&[[50.0, 50.0]])));
    assert_eq!(labels(&room).len(), 3);
    let room = work(&handle, room, &["mark/3/remove"]);
    assert_eq!(
        labels(&room).len(),
        2,
        "one is taken off without a touch on it"
    );
    let room = work(&handle, room, &["marks/undo"]);

    let room = work(&handle, room, &["marks/tool/text"]);
    let at = canvas(
        "page",
        Canvas::PdfTap(wire::RoomPdfPoint { x: 300.0, y: 400.0 }),
    );
    let room = last(send(&handle, &room, at.clone()));
    assert!(
        sheet(&room).marks[3]
            .text
            .as_ref()
            .expect("words")
            .entry
            .is_some()
    );
    let room = last(send(&handle, &room, at.clone()));
    assert_eq!(labels(&room).len(), 3, "nothing typed leaves nothing");
    let room = last(send(&handle, &room, at.clone()));
    let words = sheet(&room).marks[3]
        .text
        .as_ref()
        .and_then(|text| text.entry.as_ref())
        .map(|entry| entry.selector_id.clone())
        .expect("a field");
    let room = last(send(
        &handle,
        &room,
        text_change(
            &words,
            1,
            "4 November 2026 in the presence of both of us and a witness",
        ),
    ));
    let room = last(send(&handle, &room, at));
    let typed = sheet(&room).marks[3].clone();
    let lines = typed.text.expect("words").words;
    assert!(lines.contains('\n'), "{lines}");
    let place = typed.r#box.expect("a box");
    assert!(place.x + place.w <= sheet(&room).width);

    let closed = work(&handle, room, &["header/verb"]);
    let kinds: Vec<_> = annotations(&handle, &id, 1)
        .into_iter()
        .map(|(kind, _)| kind)
        .collect();
    assert_eq!(kinds, ["Highlight", "Highlight", "Ink", "FreeText"]);
    work(&handle, closed, &["status/undo"]);
    assert!(annotations(&handle, &id, 1).is_empty());
}

fn signed(handle: &Handle, id: &str) -> wire::RoomShown {
    use wire::room_canvas_event::Kind as Canvas;
    let route = format!("docs/doc/{id}/mark/sign");
    let sheet = push(handle, &route);
    assert_eq!(sheet.room.as_ref().expect("a room").key, route);
    assert_eq!(self::sheet(&sheet).tool(), wire::RoomPdfTool::Place);
    let pad = work(handle, sheet, &["marks/tool/sign"]);
    let line = canvas(
        "pad",
        Canvas::PdfDrawn(wire::RoomPdfDrawn {
            stroke: stroke(&SIGNED),
            ..Default::default()
        }),
    );
    last(send(handle, &pad, line))
}

const SIGNED: [[f64; 2]; 4] = [
    [0.1375, 0.6125],
    [0.3625, 0.2875],
    [0.5875, 0.7125],
    [0.8125, 0.4375],
];

#[test]
fn a_signature_is_placed_moved_by_keys_and_saved_as_a_new_version() {
    use wire::room_canvas_event::Kind as Canvas;
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-sign");
    let id = lease(&handle);
    open(&handle, "docs");
    push(&handle, &format!("docs/doc/{id}"));
    let pad = signed(&handle, &id);
    let room = work(&handle, pad, &["keep", "header/verb"]);
    let first = sheet(&room);
    let mark = &first.marks[0];
    assert!(mark.picked && mark.label == "Your signature", "{first:?}");
    assert!(first.caption.starts_with("Drag to move"));
    let before = mark.r#box.expect("a box");
    let room = work(
        &handle,
        room,
        &["marks/left", "marks/left", "marks/up", "marks/larger"],
    );
    let after = sheet(&room).marks[0].r#box.expect("a box");
    assert!(after.x < before.x && after.y < before.y && after.w > before.w);
    let shape = |place: wire::RoomPdfRect| place.w / place.h;
    assert!((shape(after) - shape(before)).abs() < 1e-6);
    let room = work(&handle, room, &["marks/undo"]);
    assert_eq!(
        sheet(&room).marks[0].r#box.expect("a box"),
        before,
        "a run of keys is one Undo"
    );
    let far = canvas(
        "mark/1/move",
        Canvas::PdfMoved(rect(5000.0, 5000.0, 90.0, 20.0)),
    );
    let room = last(send(&handle, &room, far));
    let shown = sheet(&room);
    let place = shown.marks[0].r#box.expect("a box");
    assert!(place.x + place.w <= shown.width + 1e-6 && place.y + place.h <= shown.height + 1e-6);
    work(&handle, room, &["header/verb"]);
    assert_eq!(annotations(&handle, &id, 1)[0].0, "Ink");
    assert!(kept(&handle).is_none(), "it was not kept");
}

fn kept(handle: &Handle) -> Option<centraid_vault::pdf::Drawing> {
    centraid_core::rooms::RoomCtx::pdf_signature(&**handle)
        .expect("the vault's key")
        .drawing
}

#[test]
fn a_kept_signature_is_used_with_one_tap_and_taken_out_again() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-kept");
    let id = lease(&handle);
    open(&handle, "docs");
    let pad = signed(&handle, &id);
    let room = work(&handle, pad, &["header/verb"]);
    assert_eq!(sheet(&room).marks.len(), 1);
    assert_eq!(kept(&handle).expect("kept").strokes, [SIGNED.to_vec()]);
    let room = work(&handle, room, &["marks/undo", "marks/tool/sign"]);
    assert!(
        rendered(&room).contains("Remove saved signature"),
        "{}",
        rendered(&room)
    );
    let room = work(&handle, room, &["saved"]);
    assert_eq!(sheet(&room).marks.len(), 1);
    let gone = work(&handle, room, &["marks/tool/sign", "saved/remove"]);
    assert!(kept(&handle).is_none());
    assert!(
        !rendered(&gone).contains("section/saved"),
        "{}",
        rendered(&gone)
    );
    work(&handle, gone, &["status/undo"]);
    assert!(kept(&handle).is_some());
}

fn exported(handle: &Handle) -> Vec<(String, Vec<u8>)> {
    use wire::vault_export_request::Action;
    let ask = |action: Action, job_id: &str| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::VaultExport(wire::VaultExportRequest {
                    action: action as i32,
                    job_id: job_id.to_owned(),
                    ..Default::default()
                })),
            })
            .expect("an answer");
        match answer.kind {
            Some(wire::response::Kind::VaultExport(answer)) => answer,
            other => panic!("not an export: {other:?}"),
        }
    };
    let job_id = ask(Action::Begin, "").job_id;
    ask(Action::Build, &job_id);
    ask(Action::Next, &job_id);
    let path = ask(Action::Finish, &job_id).path;
    let bytes = std::fs::read(path).expect("the archive");
    ask(Action::Release, &job_id);
    centraid_vault::portable::zip::stored_entries(&bytes).expect("a zip")
}

fn holds(bytes: &[u8], words: &str) -> bool {
    bytes
        .windows(words.len())
        .any(|part| part == words.as_bytes())
}

#[test]
fn a_kept_signature_is_in_no_search_photo_list_document_list_or_export() {
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path(), "pdf-private");
    let id = lease(&handle);
    open(&handle, "docs");
    let names = |entries: &[(String, Vec<u8>)]| -> Vec<String> {
        entries.iter().map(|(name, _)| name.clone()).collect()
    };
    let before = names(&exported(&handle));
    let pad = signed(&handle, &id);
    work(&handle, pad, &["header/verb"]);
    assert!(kept(&handle).is_some());
    let sealed: String = handle
        .with_vault(|vault| {
            Ok(vault.read(|db| {
                Ok(db.query_row("SELECT sealed FROM pdf_signature", [], |row| row.get(0))?)
            })?)
        })
        .expect("the sealed drawing");
    assert!(!holds(sealed.as_bytes(), "0.1375") && !sealed.contains("strokes"));

    for asked in [
        "signature",
        "Your signature",
        "0.1375",
        "strokes",
        &sealed[..12],
    ] {
        let text = super::search_rows::searched(&handle, "home", asked);
        assert!(
            !text.contains("search/hit/") && !text.contains("search/top/"),
            "{asked}: {text}"
        );
    }
    let text = super::search_rows::searched(&handle, "home", "Lease");
    assert!(
        text.contains("search/hit/") || text.contains("search/top/"),
        "{text}"
    );
    let photos = read(
        &handle,
        &centraid_domain::apps::photos::LIBRARY_GRID,
        &Args::new(),
    );
    assert!(photos.is_empty());
    let listed: Vec<_> = read_all(&handle).into_iter().map(|row| row.id).collect();
    assert_eq!(listed, [id]);

    let entries = exported(&handle);
    assert!(
        before.iter().any(|name| name.contains("Lease 2026")),
        "{before:?}"
    );
    assert_eq!(names(&entries), before);
    for (name, bytes) in &entries {
        for secret in ["0.1375", sealed.as_str(), "pdf_signature"] {
            assert!(!holds(bytes, secret), "{name} holds {secret}");
        }
    }
}
