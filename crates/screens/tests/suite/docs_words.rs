//! No typed word is lost in Docs: words autosave without a save action, an untouched editor
//! writes nothing, a typing session keeps one earlier version, a stale save is refused, a file
//! with no text is left byte for byte, the title sort pages every document, a draft survives.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::{docs as doc_reads, entity as entity_reads};
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    command, last, open, phone, read, rendered, send, stage_bytes, tap, text_change,
};

pub fn doc_detail(handle: &Handle, id: &str) -> doc_reads::DocDetail {
    read(handle, &doc_reads::BY_ID, &Args::new().text("id", id))
        .into_iter()
        .next()
        .expect("the document exists")
}

pub fn edit_words(handle: &Handle, page: &wire::RoomShown) -> wire::RoomShown {
    let editor = send(handle, page, tap("body/edit"))
        .shown
        .last()
        .expect("the editing page")
        .clone();
    assert!(
        editor
            .room
            .as_ref()
            .is_some_and(|room| room.key.ends_with("/editing")),
        "{}",
        rendered(&editor)
    );
    editor
}

pub fn body_edit(body: &str, seq: u64) -> wire::room_event::Kind {
    super::notes_words::note_edit("", body, seq)
}

fn text_document(handle: &Handle, id: &str, title: &str, body: &str) {
    command(
        handle,
        "document.create_text",
        json!({ "id": id, "title": title, "body_text": body, "media_type": "text/plain" }),
        &format!("create-text-document-{id}"),
    );
}

fn head(handle: &Handle, id: &str) -> entity_reads::RevisionHead {
    read(
        handle,
        &entity_reads::REVISION_HEAD,
        &Args::new().text("id", id),
    )
    .into_iter()
    .next()
    .expect("a revision head")
}

fn document_rows_and_more(shown: &wire::RoomShown) -> (Vec<(String, String)>, String) {
    let Some(wire::room::State::Ready(ready)) =
        shown.room.as_ref().and_then(|room| room.state.as_ref())
    else {
        panic!("the Docs list is ready");
    };
    let section = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section))
                if section.selector_id == "section/documents" =>
            {
                Some(section)
            }
            _ => None,
        })
        .expect("the documents section is drawn");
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
fn a_title_only_document_with_no_text_is_left_untouched_by_opening_its_words() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-no-derivative");
    let id = "01900000-0000-7000-8000-000000000401";
    let bytes = stage_bytes(
        &handle,
        "text/plain",
        b"Original bytes with no extracted text derivative.",
    );
    let blob = bytes.content_hash.clone();
    command(
        &handle,
        "document.add",
        json!({
            "id": id,
            "title": "Original document",
            "blob": blob.as_str(),
            "size": bytes.byte_size,
            "media_type": "text/plain"
        }),
        "create-document",
    );
    let original = doc_detail(&handle, id);
    assert_eq!(original.blob, blob);
    assert_eq!(original.body_text, None);

    let editor = edit_words(&handle, &open(&handle, &format!("docs/doc/{id}")));
    send(&handle, &editor, body_edit("", 1));
    let stored = doc_detail(&handle, id);
    assert_eq!(stored.title, "Original document");
    assert_eq!(stored.blob, blob);
    assert_eq!(stored.body_text, None);
}

#[test]
fn a_text_document_autosaves_with_no_save_action_and_writes_nothing_until_an_edit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-autosave");
    let id = "01900000-0000-7000-8000-000000000402";
    text_document(&handle, id, "Trip plan", "Lisbon, 12 December.");
    let revision = head(&handle, id).seq;

    let editor = edit_words(&handle, &open(&handle, &format!("docs/doc/{id}")));
    let before = rendered(&editor);
    assert!(!before.contains("explicit"), "{before}");
    assert!(!before.contains("form/save"), "{before}");

    send(&handle, &editor, body_edit("Lisbon, 12 December.", 1));
    assert_eq!(
        head(&handle, id).seq,
        revision,
        "echoing the same words writes nothing"
    );

    let edited = send(&handle, &editor, body_edit("Lisbon, 12 to 18 December.", 2));
    let stored = doc_detail(&handle, id);
    assert_eq!(stored.title, "Trip plan");
    assert_eq!(
        stored.body_text.as_deref(),
        Some("Lisbon, 12 to 18 December.")
    );
    assert!(
        head(&handle, id).seq > revision,
        "an edit keeps the earlier words"
    );
    let after = rendered(edited.shown.last().expect("the editor after the edit"));
    assert!(after.contains("title=\"Saved\""), "{after}");
    assert!(!after.contains("form/save"), "{after}");
}

#[test]
fn a_typing_session_keeps_one_earlier_version_not_one_per_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-one-version");
    let id = "01900000-0000-7000-8000-000000000405";
    text_document(&handle, id, "Packing list", "Passport");

    let editor = edit_words(&handle, &open(&handle, &format!("docs/doc/{id}")));
    let before = head(&handle, id).count;
    for (seq, body) in (1_u64..).zip([
        "Passport,",
        "Passport, char",
        "Passport, charger",
        "Passport, charger, socks",
    ]) {
        send(&handle, &editor, body_edit(body, seq));
    }
    assert_eq!(
        doc_detail(&handle, id).body_text.as_deref(),
        Some("Passport, charger, socks")
    );
    assert_eq!(head(&handle, id).count, before + 1);
}

#[test]
fn a_stale_document_autosave_is_refused_and_the_newer_words_stay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-stale");
    let id = "01900000-0000-7000-8000-000000000404";
    text_document(&handle, id, "Shared list", "Original words");
    let editor = edit_words(&handle, &open(&handle, &format!("docs/doc/{id}")));
    command(
        &handle,
        "document.edit",
        json!({ "id": id, "body_text": "Newer words", "expected_rev": head(&handle, id).seq }),
        "concurrent-document-edit",
    );

    let response = send(&handle, &editor, body_edit("Stale words", 1));
    assert_eq!(
        doc_detail(&handle, id).body_text.as_deref(),
        Some("Newer words")
    );
    let after = rendered(
        response
            .shown
            .last()
            .expect("the editor after the stale edit"),
    );
    assert!(after.contains("title=\"Not saved\""), "{after}");
}

#[test]
fn title_sort_pages_all_six_hundred_documents_without_gaps_or_repeats() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-title-sort");
    const DOCS: usize = 600;
    let mut id_by_title = std::collections::BTreeMap::new();
    for index in 0..DOCS {
        let title = format!("Document {:03}", DOCS - index - 1);
        let created = command(
            &handle,
            "document.create_text",
            json!({ "title": title.clone(), "body_text": format!("Body for {title}"), "media_type": "text/plain" }),
            &format!("seed-doc-{index:03}"),
        );
        let id = created["id"]
            .as_str()
            .expect("created document id")
            .to_owned();
        assert!(id_by_title.insert(title, id).is_none());
    }

    let sorted = last(send(&handle, &open(&handle, "docs"), tap("sort/name-az")));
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
        shown = last(send(&handle, &shown, tap(&more)));
        let (rows, _) = document_rows_and_more(&shown);
        assert!(rows.len() > loaded.len(), "page {page} adds documents");
        assert_eq!(
            &rows[..loaded.len()],
            loaded.as_slice(),
            "page {page} keeps the earlier rows"
        );
        loaded = rows;
    }

    let expected = (0..DOCS)
        .map(|index| {
            let title = format!("Document {index:03}");
            (format!("doc/{}", id_by_title[&title]), title)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        loaded, expected,
        "every document appears once, in title order"
    );
    assert!(
        document_rows_and_more(&shown).1.is_empty(),
        "the end has no More"
    );
    let text = rendered(&shown);
    assert!(text.contains("Document 000"), "{text}");
    assert!(text.contains("Document 599"), "{text}");
}

#[test]
fn a_new_text_document_keeps_its_typed_words_when_reopened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-draft");
    let form = open(&handle, "docs/new-text");
    send(&handle, &form, text_change("field/name", 1, "Draft doc"));
    send(
        &handle,
        &form,
        text_change("field/body", 2, "Draft body survives reopening"),
    );
    let text = rendered(&open(&handle, "docs/new-text"));
    assert!(text.contains("Draft doc"), "{text}");
    assert!(text.contains("Draft body survives reopening"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}
