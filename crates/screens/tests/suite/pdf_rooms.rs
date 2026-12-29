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
