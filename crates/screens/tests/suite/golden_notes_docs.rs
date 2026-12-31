//! One journey per app for what the member typed: nothing typed in Notes or Docs is lost by
//! leaving and reopening, a stale save never overwrites newer words, and in Docs "Discard changes?" is asked
//! once and clears the draft (Notes has no such sheet). Runs on the fast template vault like `golden_apps.rs`.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    command, last, open, phone, phone_without_bytes, push, read, rendered, send, stage_bytes, tap,
    text_change,
};

fn note_edit(title: &str, body: &str, seq: u64) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: "editor".to_owned(),
        kind: Some(wire::room_canvas_event::Kind::NoteEdit(
            wire::RoomNoteEdited {
                title: title.to_owned(),
                body: body.to_owned(),
                seq,
                rev: 0,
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
fn notes_and_home_agree_on_starters_after_saves_and_same_title_creates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-starters");
    let registry = centraid_vault::commands::Registry::with_system_commands().unwrap();
    let owner = centraid_vault::Principal::owner("founding");
    let written = handle
        .with_vault(|vault| Ok(centraid_core::starters::write(vault, &registry, &owner)))
        .unwrap();
    assert!(written.is_whole());
    let check = |expected| {
        let counts = read(&handle, &entity_reads::LIVE_COUNTS_BY_KIND, &Args::new());
        let notes = counts
            .iter()
            .find(|row| row.kind == "note")
            .map_or(0, |row| row.count);
        assert_eq!(notes, expected);
        let list = rendered(&open(&handle, "notes"));
        assert!(list.contains("section #section/starters"), "{list}");
        let examples = list.split_once("section #section/starters").unwrap().1;
        assert!(
            examples.contains("Examples · Edit to count as notes"),
            "{list}"
        );
        assert!(
            examples.contains(centraid_core::starters::NOTES[1].0),
            "{list}"
        );
        assert_eq!(
            list.contains("section #section/notes"),
            expected > 0,
            "{list}"
        );
    };
    check(0);
    let (title, body) = centraid_core::starters::NOTES[0];
    let starter = read(&handle, &centraid_domain::apps::notes::LIST, &Args::new())
        .into_iter()
        .find(|row| row.title == title)
        .unwrap();
    command(
        &handle,
        "note.edit",
        json!({"id":starter.id,"body":body}),
        "unchanged",
    );
    check(0);
    let own = command(
        &handle,
        "note.create",
        json!({"title":title,"body":body}),
        "mine",
    );
    check(1);
    command(&handle, "entity.trash", json!({"ids":[own["id"]]}), "trash");
    check(0);
    command(
        &handle,
        "note.edit",
        json!({"id":starter.id,"body":"My words"}),
        "edit-body",
    );
    check(1);
}

#[test]
fn an_unwritten_checklist_stays_in_the_editor_until_there_are_words() {
    use centraid_domain::apps::notes;
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "checklist-first-open");
    open(&handle, "notes");
    for body in ["- [ ] ", "   ", "  - [ ]\r\n\n* [ ] \n+ [ ]"] {
        let new = push(&handle, "notes/new");
        let draft = last(send(&handle, &new, note_edit("", body, 1)));
        let editor = note_editor(&draft);
        assert_eq!(editor.body, body);
        assert_eq!(editor.accepted_seq, 1);
        assert!(editor.focused && editor.autosave.is_none());
        let list = last(send(&handle, &draft, tap("back")));
        assert_eq!(list.room.as_ref().unwrap().key, "notes");
        assert!(read(&handle, &notes::LIST, &Args::new()).is_empty());
    }
    let new = push(&handle, "notes/new");
    let draft = last(send(&handle, &new, note_edit("", "- [ ] ", 1)));
    let body = "- [ ] **Milk**\n- [x] Oats";
    let saved = last(send(&handle, &draft, note_edit("", body, 2)));
    assert_eq!(note_editor(&saved).body, body);
    let page = rendered(&last(send(&handle, &saved, tap("back"))));
    assert!(
        page.contains("\"Milk\"") && page.contains("1 of 2 done"),
        "{page}"
    );
    assert!(!page.contains("- [ ]") && !page.contains("- [x]"), "{page}");
    drop(handle);

    let handle = super::room_support::restarted(dir.path(), "checklist-reopen");
    for list in [&notes::LIST, &notes::LIST_BY_TITLE] {
        let rows = read(&handle, list, &Args::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Milk");
        assert_eq!(rows[0].head, body);
    }
}

#[test]
fn a_checklist_keeps_checked_items_titles_tags_and_files() {
    use centraid_domain::apps::notes;
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "checklist-content");
    for (title, body) in [("", "- [x] "), ("Today", "- [ ] "), ("", "- [ ] #food")] {
        let new = open(&handle, "notes/new");
        let saved = last(send(&handle, &new, note_edit(title, body, 1)));
        assert!(note_editor(&saved).autosave.is_some());
    }
    let rows = read(&handle, &notes::LIST, &Args::new());
    assert_eq!(rows.len(), 3);
    let id = &rows.iter().find(|row| row.title == "Today").unwrap().id;
    let blob = stage_bytes(&handle, "text/plain", b"Remember the list");
    command(
        &handle,
        "note.asset_add",
        json!({"id":id,"name":"List.txt","media_type":"text/plain","blob":blob.content_hash}),
        "file",
    );
    command(
        &handle,
        "tag.add",
        json!({"ids":[id],"label":"home"}),
        "tag",
    );
    let key = format!("notes/note/{id}");
    let note = open(&handle, &key);
    let saved = last(send(&handle, &note, note_edit("", "- [ ] ", 1)));
    assert!(note_editor(&saved).autosave.is_some());
    let reopened = open(&handle, &key);
    assert_eq!(note_editor(&reopened).title, "");
    assert_eq!(note_editor(&reopened).body, "- [ ] ");
    assert!(rendered(&reopened).contains("#home"));
    assert_eq!(
        read(&handle, &notes::ASSETS, &Args::new().text("id", id)).len(),
        1
    );
}

#[test]
fn note_history_back_names_the_note() {
    for (seed, title, shown) in [
        ("history-short", "Lisbon trip", "Lisbon trip"),
        ("history-long", "Lunch with Ada", "Lunch"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), seed);
        let created = send(
            &handle,
            &open(&handle, "notes/new"),
            note_edit(title, "A note", 1),
        );
        let key = created
            .shown
            .last()
            .and_then(|shown| shown.room.as_ref())
            .expect("note editor")
            .key
            .clone();
        let history = push(&handle, &format!("{key}/versions"));
        let back = &history
            .room
            .as_ref()
            .expect("history page")
            .header
            .as_ref()
            .expect("header")
            .back
            .as_ref()
            .expect("back control");
        assert_eq!(back.label, title);
        assert_eq!(back.shown, shown);
    }
}

#[test]
fn notes_journey_typed_words_survive_leaving_and_stale_saves_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "golden-notes");

    let empty = open(&handle, "notes/new");
    let created = send(&handle, &empty, note_edit("", "First line\nMore words", 1));
    let editor = created.shown.last().expect("the saved note");
    let key = editor.room.as_ref().expect("a room").key.clone();
    assert!(key.starts_with("notes/note/"), "{key}");

    let list = open(&handle, "notes");
    assert!(
        rendered(&list).contains("First line"),
        "the typed words are listed after leaving"
    );
    let listed = rendered(&list);
    assert!(
        listed.contains("section #section/notes\n") || listed.contains("section #section/notes "),
        "the notes follow in a section: {listed}"
    );
    assert!(
        !listed.contains("section #section/notes \"Notes\""),
        "the notes list never repeats the page title as a heading: {listed}"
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
fn a_note_edited_somewhere_else_refuses_the_save_says_so_and_reload_reads_it_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-conflict");
    let created = send(
        &handle,
        &open(&handle, "notes/new"),
        note_edit("", "First line\nMore words", 1),
    );
    let key = created
        .shown
        .last()
        .and_then(|shown| shown.room.as_ref())
        .expect("the saved note")
        .key
        .clone();
    let id = key.trim_start_matches("notes/note/").to_owned();
    let editor = open(&handle, &key);
    let head = read(
        &handle,
        &entity_reads::REVISION_HEAD,
        &Args::new().text("id", &id),
    )[0]
    .seq;
    command(
        &handle,
        "note.edit",
        json!({ "id": id, "title": "Newer title", "body": "Newer words", "expected_rev": head }),
        "moved-head",
    );

    let stale = send(&handle, &editor, note_edit("Stale", "Stale words", 2));
    let conflicted = rendered(&last(stale));
    assert!(
        conflicted.contains("This note changed somewhere else.") && conflicted.contains("Reload"),
        "{conflicted}"
    );

    let reloaded = rendered(&last(send(&handle, &editor, tap("editor/reload"))));
    assert!(
        reloaded.contains("Newer words")
            && !reloaded.contains("Stale words")
            && !reloaded.contains("This note changed somewhere else."),
        "{reloaded}"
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
    let editor = last(send(&handle, &page, tap("header/menu/edit")));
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
    let bar = edited
        .shown
        .last()
        .and_then(|shown| shown.room.as_ref()?.header.as_ref())
        .expect("the editor's bar");
    assert_eq!(bar.title, "Trip plan");
    assert_eq!(bar.back.as_ref().expect("back").label, "Docs");
    let reopened = rendered(&open(&handle, &format!("docs/doc/{id}")));
    assert!(
        reopened.contains("12 to 18 December"),
        "the words survive leaving: {reopened}"
    );

    let editor = last(send(
        &handle,
        &open(&handle, &format!("docs/doc/{id}")),
        tap("header/menu/edit"),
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
    let stale = stale.shown.last().expect("the editor");
    assert!(rendered(stale).contains("Not saved"));
    let asked = last(send(&handle, stale, tap("back")));
    assert!(
        rendered(&asked).contains("Your latest changes will be lost."),
        "{}",
        rendered(&asked)
    );
    let kept = last(send(&handle, &asked, tap("confirm/no")));
    assert!(rendered(&kept).contains("Stale words"));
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

fn doc_with_bytes(handle: &centraid_core::Handle, title: &str, key: &str) -> String {
    let staged = stage_bytes(handle, "text/plain", b"Passport\nCharger\n");
    command(
        handle,
        "document.add",
        json!({ "title": title, "blob": staged.content_hash, "size": staged.byte_size, "media_type": "text/plain" }),
        key,
    )["id"]
        .as_str()
        .expect("a document id")
        .to_owned()
}

fn bar_ids(rendered: &str) -> Vec<String> {
    rendered
        .lines()
        .skip_while(|line| line.trim() != "action_bar")
        .skip(1)
        .take_while(|line| line.trim_start().starts_with("key "))
        .filter_map(|line| line.split('#').nth(1))
        .map(|id| id.split_whitespace().next().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn document_return_names_the_opening_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "doc-return");
    let id = doc_with_bytes(&handle, "Packing", "packing");
    let parent = open(&handle, "docs");
    let parent_title = &parent
        .room
        .as_ref()
        .expect("Docs")
        .header
        .as_ref()
        .expect("header")
        .title;
    let detail = push(&handle, &format!("docs/doc/{id}"));
    let header = detail
        .room
        .as_ref()
        .expect("document")
        .header
        .as_ref()
        .expect("header");
    assert_eq!(&header.back.as_ref().expect("return").label, parent_title);
    let returned = last(send(&handle, &detail, tap("back")));
    assert_eq!(returned.room.as_ref().expect("parent").key, "docs");
}

#[test]
fn health_metric_is_a_pushed_page_without_the_root_band() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-metric-chrome");
    open(&handle, "health");
    let detail = push(&handle, "health/metric/steps");
    let room = detail.room.as_ref().expect("metric");
    assert_eq!(room.kind, wire::RoomKind::PushedPage as i32);
    assert!(room.band.is_none());
    assert_eq!(
        room.header
            .as_ref()
            .expect("header")
            .back
            .as_ref()
            .expect("return")
            .label,
        "Health"
    );
}

#[test]
fn a_document_whose_bytes_are_here_offers_share_and_one_that_is_not_offers_download_instead() {
    let here_dir = tempfile::tempdir().expect("tempdir");
    let here = phone(here_dir.path(), "docs-here");
    let id = doc_with_bytes(&here, "Packing list.txt", "doc-here");
    let page = rendered(&open(&here, &format!("docs/doc/{id}")));
    assert_eq!(
        bar_ids(&page),
        ["bar/share", "bar/star", "bar/move", "bar/trash"],
        "{page}"
    );
    assert!(page.contains("header/menu/share"), "{page}");

    let gone_dir = tempfile::tempdir().expect("tempdir");
    let gone = phone_without_bytes(gone_dir.path(), "docs-gone");
    let id = command(
        &gone,
        "document.add",
        json!({ "title": "Packing list.txt", "blob": "a".repeat(64), "size": 122, "media_type": "text/plain" }),
        "doc-gone",
    )["id"]
        .as_str()
        .expect("a document id")
        .to_owned();
    let page = rendered(&open(&gone, &format!("docs/doc/{id}")));
    assert!(
        page.contains("This document isn’t on this phone yet."),
        "{page}"
    );
    assert_eq!(
        bar_ids(&page),
        ["bar/download", "bar/star", "bar/move", "bar/trash"],
        "{page}"
    );
    assert!(
        page.contains("key #bar/download \"Download original\""),
        "{page}"
    );
    assert!(!page.contains("header/menu/share"), "{page}");
}

#[test]
fn note_rich_links_distinguish_live_missing_and_trashed_targets() {
    fn editor(shown: &wire::RoomShown) -> &wire::RoomNoteEditor {
        let room = shown.room.as_ref().expect("room");
        let Some(wire::room::State::Ready(ready)) = &room.state else {
            panic!("ready note");
        };
        ready
            .blocks
            .iter()
            .find_map(|block| match &block.kind {
                Some(wire::room_block::Kind::NoteEditor(editor)) => Some(editor),
                _ => None,
            })
            .expect("editor")
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "rich-target-states");
    let live = command(
        &handle,
        "note.create",
        json!({"title": "Live plan", "body": "Here", "format": "markdown"}),
        "live",
    );
    let old = command(
        &handle,
        "note.create",
        json!({"title": "Old plan", "body": "Before", "format": "markdown"}),
        "old",
    );
    let note = command(
        &handle,
        "note.create",
        json!({"title": "Trip", "body": "Read [[Live plan]], [[Old plan]], and [[Unwritten]].\n- [ ] Pack", "format": "markdown"}),
        "trip",
    );
    command(
        &handle,
        "entity.trash",
        json!({"ids": [old["id"]]}),
        "trash-old",
    );
    let route = format!("notes/note/{}", note["id"].as_str().expect("id"));
    let shown = open(&handle, &route);
    let rich = &editor(&shown).rich;
    let span = |title: &str| {
        rich.iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.text == title)
            .expect("link span")
    };
    assert_eq!(span("Live plan").kind, wire::RoomRichSpanKind::Link as i32);
    assert!(
        span("Live plan")
            .selector_id
            .contains(live["id"].as_str().expect("id"))
    );
    assert_eq!(
        span("Unwritten").kind,
        wire::RoomRichSpanKind::Missing as i32
    );
    assert!(!span("Unwritten").selector_id.is_empty());
    assert_eq!(
        span("Old plan").kind,
        wire::RoomRichSpanKind::Trashed as i32
    );
    assert!(
        !span("Old plan").selector_id.is_empty(),
        "a tap on a link in Trash offers Restore"
    );
    let checkbox = rich
        .iter()
        .find(|line| !line.toggle_selector_id.is_empty())
        .expect("check");
    send(&handle, &shown, tap(&checkbox.toggle_selector_id));
    let reopened = open(&handle, &route);
    assert!(editor(&reopened).rich.iter().any(|line| line.done));
}

#[test]
fn imported_text_opens_with_its_words_and_an_unavailable_body_cannot_replace_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "document-text-open");
    let id = doc_with_bytes(&handle, "Contents.txt", "words");
    let page = open(&handle, &format!("docs/doc/{id}"));
    assert!(rendered(&page).contains("Passport"));
    let edited = last(send(&handle, &page, tap("header/menu/edit")));
    assert!(rendered(&edited).contains("Charger"));

    for (key, bytes) in [
        ("legacy", b"Unreadable original".to_vec()),
        ("long", b"Large file\n".repeat(7000)),
    ] {
        let blob = stage_bytes(&handle, "text/plain", &bytes);
        let mut input = json!({"title":key,"blob":blob.content_hash,"size":blob.byte_size,"media_type":"text/plain"});
        if key == "legacy" {
            input["extracted_text"] = json!("");
        }
        let added = command(&handle, "document.add", input, key);
        let id = added["id"].as_str().expect("document");
        for suffix in ["", "/edit"] {
            let view = rendered(&open(&handle, &format!("docs/doc/{id}{suffix}")));
            assert!(view.contains("doc/open"), "{view}");
            assert!(
                !view.contains("header/menu/edit") && !view.contains("body/open"),
                "{view}"
            );
        }
    }
}

#[test]
fn a_document_can_be_tagged_from_its_menu_and_its_tile_says_date_and_size() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-tag");
    let id = doc_with_bytes(&handle, "Packing list.txt", "doc-tag");
    let page = rendered(&open(&handle, &format!("docs/doc/{id}")));
    assert!(
        page.contains("item \"Tag\" sym=\"Tag\" #header/menu/tag"),
        "{page}"
    );
    assert!(
        page.contains("item \"Edit\" sym=\"Pencil\" #header/menu/edit"),
        "{page}"
    );
    assert!(
        !bar_ids(&page).contains(&"bar/organize".to_owned()),
        "{page}"
    );

    let tiles = rendered(&open(&handle, "docs"));
    let tile = tiles
        .lines()
        .find(|line| line.contains("Packing list"))
        .unwrap_or_else(|| panic!("{tiles}"));
    assert!(tile.contains("meta=\"Today\""), "{tile}");
}

#[test]
fn a_document_is_named_without_its_ending_and_a_size_under_a_kilobyte_is_left_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-names");
    let small = doc_with_bytes(&handle, "Packing list.txt", "doc-small");
    let pdf = stage_bytes(&handle, "application/pdf", &[b' '; 13_120]);
    command(
        &handle,
        "document.add",
        json!({ "title": "Ticket v1.2.pdf", "blob": pdf.content_hash, "size": pdf.byte_size, "media_type": "application/pdf" }),
        "doc-pdf",
    );
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [small] }),
        "star-small",
    );

    let tiles = rendered(&open(&handle, "docs"));
    let starred = rendered(&open(&handle, "docs/starred"));
    let page = rendered(&open(&handle, &format!("docs/doc/{small}")));
    let editor = rendered(&open(&handle, &format!("docs/doc/{small}/edit")));
    let asked = rendered(&open(&handle, &format!("docs/trash/move/{small}")));
    for drawn in [&tiles, &starred, &page, &editor, &asked] {
        assert!(drawn.contains("Packing list"), "{drawn}");
        assert!(!drawn.contains("Packing list.txt"), "{drawn}");
        assert!(!drawn.contains("bytes"), "{drawn}");
    }
    assert!(tiles.contains("\"Ticket v1.2\""), "{tiles}");
    assert!(tiles.contains("13\\u{a0}KB"), "{tiles}");
    assert!(starred.contains("TXT · Today"), "{starred}");
}

#[test]
fn starred_says_the_same_date_as_recents() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-star-date");
    let id = doc_with_bytes(&handle, "Lease.txt", "doc-lease");
    let changed = read(
        &handle,
        &centraid_domain::apps::docs::TOP_LEVEL,
        &Args::new(),
    )
    .remove(0)
    .at;
    std::thread::sleep(std::time::Duration::from_millis(5));
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [id] }),
        "star-lease",
    );
    let starred = read(&handle, &centraid_domain::apps::docs::STARRED, &Args::new());
    let library = read(
        &handle,
        &centraid_domain::apps::docs::TOP_LEVEL,
        &Args::new(),
    );
    assert_eq!(starred[0].at, library[0].at);
    assert_eq!(
        starred[0].at, changed,
        "a star is no change to the document"
    );

    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Lisbon trip", "body": "Flights" }),
        "note-star-date",
    );
    std::thread::sleep(std::time::Duration::from_millis(5));
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [note["id"]] }),
        "star-note",
    );
    let listed = read(&handle, &centraid_domain::apps::notes::LIST, &Args::new());
    let starred = read(
        &handle,
        &centraid_domain::apps::notes::STARRED,
        &Args::new(),
    );
    let by_title = read(
        &handle,
        &centraid_domain::apps::notes::STARRED_BY_TITLE,
        &Args::new(),
    );
    assert_eq!(starred[0].at, listed[0].at);
    assert_eq!(by_title[0].at, listed[0].at);
}

#[test]
fn a_row_shows_a_small_picture_for_an_image_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-marks");
    for (title, media_type) in [
        ("Boarding pass.png", "image/png"),
        ("Ticket.pdf", "application/pdf"),
        ("Packing.txt", "text/plain"),
    ] {
        let staged = stage_bytes(&handle, media_type, title.as_bytes());
        let id = command(
            &handle,
            "document.add",
            json!({ "title": title, "blob": staged.content_hash, "size": staged.byte_size, "media_type": media_type }),
            title,
        )["id"]
            .as_str()
            .expect("id")
            .to_owned();
        command(
            &handle,
            "flag.set",
            json!({ "flag": "starred", "ids": [id] }),
            &format!("star {title}"),
        );
    }
    let starred = rendered(&open(&handle, "docs/starred"));
    let row = |name: &str| {
        starred
            .lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("{starred}"))
            .to_owned()
    };
    assert!(row("Boarding pass").contains("thumb:"), "{starred}");
    assert!(row("Ticket").contains("FileText"), "{starred}");
    assert!(row("Packing").contains("FileText"), "{starred}");
}

fn crumbs(shown: &wire::RoomShown) -> Vec<&str> {
    let header = shown.room.as_ref().and_then(|room| room.header.as_ref());
    header
        .expect("header")
        .crumbs
        .iter()
        .map(|crumb| crumb.label.as_str())
        .collect()
}

#[test]
fn a_folder_is_renamed_from_its_page_and_its_row_and_names_its_path_only_when_nested() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-folder-menu");
    let folder = |title: &str, parent: Option<&str>, key: &str| {
        let mut input = json!({ "kind": "folder", "title": title });
        if let Some(parent) = parent {
            input["parent"] = json!(parent);
        }
        command(&handle, "container.create", input, key)["id"]
            .as_str()
            .expect("folder id")
            .to_owned()
    };
    let taxes = folder("Taxes", None, "folder-taxes");
    let year = folder("2025", Some(&taxes), "folder-year");

    let browse = rendered(&open(&handle, "docs/folders"));
    assert!(
        browse.contains(&format!("folder/{taxes}/menu/rename")),
        "{browse}"
    );
    assert!(browse.contains("\"1 folder\""), "{browse}");
    let first = open(&handle, &format!("docs/folder/{taxes}"));
    let page = rendered(&first);
    assert!(
        page.contains("item \"Rename\" sym=\"Pencil\" #header/menu/rename"),
        "{page}"
    );
    assert!(!page.contains("Docs ›"), "{page}");
    assert!(crumbs(&first).is_empty(), "{page}");
    let sheet = last(send(&handle, &first, tap("header/menu/rename")));
    assert!(
        rendered(&sheet).contains("Rename folder"),
        "{}",
        rendered(&sheet)
    );

    let nested = open(&handle, &format!("docs/folder/{year}"));
    assert_eq!(crumbs(&nested), ["Docs", "Taxes", "2025"]);
}

#[test]
fn every_way_to_add_a_document_has_an_icon() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-add-icons");
    let sheet = rendered(&open(&handle, "docs/add"));
    let items: Vec<&str> = sheet
        .lines()
        .filter(|line| line.contains("#add/"))
        .filter(|line| line.trim_start().starts_with("item "))
        .collect();
    assert!(items.len() >= 3, "{sheet}");
    assert!(items.iter().all(|line| line.contains("sym=")), "{sheet}");
}

#[test]
fn a_tap_on_the_words_opens_the_editor_at_that_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-tapped-place");
    let id = "01900000-0000-7000-8000-000000000405";
    let body = "# Trip\n\n- [ ] Pack **the** 👋 charger\nLast words";
    command(
        &handle,
        "document.create_text",
        json!({ "id": id, "title": "Trip.md", "body_text": body, "media_type": "text/markdown" }),
        "doc-trip",
    );
    let at = |line: u32, within: u32| {
        let page = open(&handle, &format!("docs/doc/{id}"));
        let shown = last(send(
            &handle,
            &page,
            wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
                selector_id: "body/open".to_owned(),
                kind: Some(wire::room_canvas_event::Kind::ProseTap(
                    wire::RoomProseTapped { line, within },
                )),
            }),
        ));
        let editor = note_editor(&shown);
        assert!(editor.focused && !editor.read_only);
        let units: Vec<u16> = editor.body.encode_utf16().collect();
        let caret = editor.caret.expect("a place") as usize;
        String::from_utf16(&units[caret..]).expect("whole characters")
    };
    assert_eq!(at(0, 2), "ip\n\n- [ ] Pack **the** 👋 charger\nLast words");
    assert_eq!(at(2, 6), "he** 👋 charger\nLast words");
    assert_eq!(at(2, 11), " charger\nLast words");
    assert_eq!(at(3, 400), "");

    let page = open(&handle, &format!("docs/doc/{id}"));
    let shown = last(send(&handle, &page, tap("body/open")));
    assert_eq!(note_editor(&shown).caret, None, "no place was given");
}

fn byline_of(page: &str) -> Option<String> {
    page.lines()
        .find_map(|line| line.trim().strip_prefix("byline "))
        .map(|rest| rest.trim_matches('"').to_owned())
}

#[test]
fn notes_roll_over_in_place_without_editing_or_replacing_the_draft() {
    use super::promise_support::{clock, phone_at};
    let dir = tempfile::tempdir().expect("dir");
    let clock = clock();
    let handle = phone_at(dir.path(), "notes-midnight", clock.clone());
    let id = command(
        &handle,
        "note.create",
        json!({"title":"Spring","body":"Seedlings"}),
        "garden",
    )["id"]
        .as_str()
        .expect("note")
        .to_owned();
    let key = format!("notes/note/{id}");
    let shown = open(&handle, &key);
    let tick = |page: &wire::RoomShown| {
        send(
            &handle,
            page,
            wire::room_event::Kind::Minute(wire::RoomMinute {}),
        )
    };
    assert_eq!(note_editor(&shown).byline, "Edited today");
    assert!(shown.room.as_ref().expect("room").tells_time);
    assert!(tick(&shown).shown.is_empty());
    let mut expected = note_editor(&shown).clone();
    clock.advance_days(1);
    let older = last(tick(&shown));
    expected.byline = "Edited yesterday".into();
    assert_eq!(older.instance, shown.instance);
    assert_eq!(note_editor(&older), &expected);
    assert!(tick(&older).shown.is_empty());

    let saved = last(send(
        &handle,
        &older,
        note_edit("Spring", "Green shoots", 1),
    ));
    assert_eq!(note_editor(&saved).byline, "Edited today");
    let edit = note_editor(&saved).clone();
    assert_eq!(edit.body, "Green shoots");
    let mut expected = edit.clone();
    expected.byline = "Edited yesterday".into();
    clock.advance_days(1);
    let next = last(tick(&saved));
    assert_eq!(note_editor(&next), &expected);
    assert!(tick(&next).shown.is_empty());
    let list = open(&handle, "notes");
    assert!(rendered(&list).contains("Edited yesterday"));
    assert!(list.room.as_ref().expect("room").tells_time);
    clock.advance_days(1);
    let relabeled = last(tick(&list));
    assert!(!rendered(&relabeled).contains("Edited yesterday"));
    assert_eq!(list.instance, relabeled.instance);
    assert!(tick(&relabeled).shown.is_empty());
    assert_eq!(note_editor(&open(&handle, &key)).body, edit.body);
}

#[test]
fn a_note_says_where_it_lives_and_when_it_was_edited() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-byline");
    let created = send(
        &handle,
        &open(&handle, "notes/new"),
        note_edit("Lisbon trip", "Flights", 1),
    );
    let key = created
        .shown
        .last()
        .and_then(|shown| shown.room.as_ref())
        .expect("note editor")
        .key
        .clone();
    let page = rendered(&open(&handle, &key));
    let line = byline_of(&page).unwrap_or_else(|| panic!("{page}"));
    assert!(line.contains("Edited"), "{line}");
    assert!(!line.starts_with(" ·"), "{line}");
    assert!(!page.contains("Saved · Edited"), "{page}");

    let journal = rendered(&open(&handle, "notes/new/journal/2026-01-05"));
    let line = byline_of(&journal).unwrap_or_default();
    assert!(!line.contains("Journal"), "{journal}");
}

#[test]
fn notes_after_starred_are_headed_notes_and_alone_they_have_no_heading() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-heading");
    let first = command(
        &handle,
        "note.create",
        json!({"title":"Lisbon trip","body":"Flights"}),
        "note-1",
    );
    command(
        &handle,
        "note.create",
        json!({"title":"Groceries","body":"Milk"}),
        "note-2",
    );
    let alone = rendered(&open(&handle, "notes"));
    assert!(alone.contains("section #section/notes"), "{alone}");
    assert!(!alone.contains("section #section/starred"), "{alone}");
    assert!(!alone.contains("\"Notes\" #section/notes"), "{alone}");

    command(
        &handle,
        "flag.set",
        json!({"flag":"starred","ids":[first["id"]]}),
        "star-1",
    );
    let both = rendered(&open(&handle, "notes"));
    assert!(both.contains("#section/starred"), "{both}");
    assert!(
        both.contains("\"Notes\" #section/notes") || both.contains("\"Notes\""),
        "{both}"
    );
}

#[test]
fn a_long_text_document_shows_a_short_card_that_opens_its_editor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-card");
    let long_line = "word ".repeat(2000);
    let id = "01900000-0000-7000-8000-000000000403";
    command(
        &handle,
        "document.create_text",
        json!({ "id": id, "title": "Long.txt", "body_text": long_line, "media_type": "text/plain" }),
        "doc-long",
    );
    let page = rendered(&open(&handle, &format!("docs/doc/{id}")));
    let prose = page
        .lines()
        .find(|line| line.trim_start().starts_with("prose "))
        .unwrap_or_else(|| panic!("{page}"));
    assert!(prose.len() < 700, "{} {prose}", prose.len());
    assert!(
        prose.contains("word…") && prose.contains("#body/open"),
        "{prose}"
    );
    assert!(page.contains("row #doc/open \"Open\""), "{page}");
    assert!(!page.contains("Download original"), "{page}");

    let listed = "01900000-0000-7000-8000-000000000405";
    let items = format!("- {}\n- Milk and eggs\n- Bread", "word ".repeat(95).trim());
    command(
        &handle,
        "document.create_text",
        json!({ "id": listed, "title": "Shopping", "body_text": items, "media_type": "text/plain" }),
        "doc-listed",
    );
    let page = rendered(&open(&handle, &format!("docs/doc/{listed}")));
    let words = page
        .lines()
        .find(|line| line.trim_start().starts_with("prose "))
        .unwrap_or_else(|| panic!("{page}"));
    assert!(words.contains("word\\n…"), "{words}");

    let short = "01900000-0000-7000-8000-000000000404";
    command(
        &handle,
        "document.create_text",
        json!({ "id": short, "title": "Short.txt", "body_text": "Passport\nCharger", "media_type": "text/plain" }),
        "doc-short",
    );
    let page = rendered(&open(&handle, &format!("docs/doc/{short}")));
    let prose = page
        .lines()
        .find(|line| line.trim_start().starts_with("prose "))
        .unwrap_or_else(|| panic!("{page}"));
    assert!(
        prose.contains("Passport\\nCharger") && !prose.contains('…'),
        "{prose}"
    );
}

#[test]
fn back_from_a_note_whose_save_was_refused_asks_before_the_words_are_dropped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-unsaved");
    push(&handle, "notes");
    let created = last(send(
        &handle,
        &push(&handle, "notes/new"),
        note_edit("", "First line", 1),
    ));
    let key = created.room.as_ref().expect("a room").key.clone();
    let id = key.trim_start_matches("notes/note/").to_owned();
    command(
        &handle,
        "note.edit",
        json!({ "id": id, "title": "", "body": "Newer words", "expected_rev": 0 }),
        "moved-head",
    );
    send(&handle, &created, note_edit("", "Typed words", 2));

    let asked = last(send(&handle, &created, tap("back")));
    let question = rendered(&asked);
    assert!(
        question.contains("Your latest changes will be lost."),
        "{question}"
    );
    let swiped = last(send(
        &handle,
        &asked,
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    ));
    assert!(rendered(&swiped).contains("Typed words"), "{swiped:?}");

    let asked = last(send(&handle, &created, tap("back")));
    let left = last(send(&handle, &asked, tap("confirm/yes")));
    assert_eq!(left.room.as_ref().expect("a room").key, "notes");
}

#[test]
fn an_answer_names_the_edit_it_answers_and_counts_only_changes_from_outside() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-typing");
    let shown = open(&handle, "notes/new");
    let answered = |response: wire::RoomResponse| {
        let shown = last(response);
        let editor = note_editor(&shown);
        (editor.body.clone(), editor.accepted_seq, editor.rev)
    };

    let first = send(&handle, &shown, note_edit("Garden", "rake", 1));
    assert_eq!(answered(first), ("rake".to_owned(), 1, 0));
    let same = send(&handle, &shown, note_edit("Garden", "rake", 2));
    assert_eq!(answered(same), ("rake".to_owned(), 2, 0));
    send(
        &handle,
        &shown,
        note_edit("Garden", "- [ ] rake the bed", 3),
    );
    let ticked = send(&handle, &shown, tap("check/0"));
    assert_eq!(answered(ticked), ("- [x] rake the bed".to_owned(), 3, 0));

    let note = read(&handle, &centraid_domain::apps::notes::LIST, &Args::new())
        .into_iter()
        .find(|note| note.title == "Garden")
        .expect("the note");
    command(
        &handle,
        "note.edit",
        json!({"id": note.id, "body": "raked"}),
        "elsewhere",
    );
    let trigger = wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: "editor".to_owned(),
        kind: Some(wire::room_canvas_event::Kind::NoteTrigger(
            wire::RoomNoteTriggered::default(),
        )),
    });
    assert_eq!(
        answered(send(&handle, &shown, trigger)),
        ("raked".to_owned(), 3, 1)
    );

    let typed_on = send(
        &handle,
        &shown,
        note_edit("Garden", "- [x] rake the bed twice", 4),
    );
    assert_eq!(
        answered(typed_on),
        ("- [x] rake the bed twice".to_owned(), 4, 1)
    );
    let kept = read(&handle, &centraid_domain::apps::notes::LIST, &Args::new());
    assert!(
        kept.iter().any(|note| note.head == "raked"),
        "words typed over older ones must not overwrite the newer note"
    );
}

fn note_editor(shown: &wire::RoomShown) -> &wire::RoomNoteEditor {
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("ready note");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::NoteEditor(editor)) => Some(editor),
            _ => None,
        })
        .expect("editor")
}

#[test]
fn a_note_and_its_attachments_page_both_show_files_beyond_the_first_fifty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-asset-pages");
    let id = command(
        &handle,
        "note.create",
        json!({"title":"Charts","body":"At sea"}),
        "new-note",
    )["id"]
        .as_str()
        .expect("note")
        .to_owned();
    let bytes = stage_bytes(&handle, "text/plain", b"Compass directions");
    for index in 0..51 {
        let name = format!("Points {index:02}.txt");
        command(
            &handle,
            "note.asset_add",
            json!({
                "id":id,
                "name":name,
                "blob":bytes.content_hash,
                "media_type":"text/plain"
            }),
            &name,
        );
    }
    for key in [
        format!("notes/note/{id}"),
        format!("notes/note/{id}/attachments"),
    ] {
        let shown = rendered(&open(&handle, &key));
        let first = shown.find("Points 00").expect("the first file");
        let last = shown.find("Points 50").expect("the last file");
        assert!(first < last, "{key}");
    }
}

#[test]
fn inline_and_list_note_files_open_the_owned_bytes_and_handle_preview_results() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-file-open");
    let note = command(
        &handle,
        "note.create",
        json!({"title":"Charts","body":"Anchor"}),
        "note",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let add = |name: &str, media: &str, bytes: &[u8]| {
        let staged = stage_bytes(&handle, media, bytes);
        let added = command(
            &handle,
            "note.asset_add",
            json!({"id":note,"name":name,"media_type":media,"blob":staged.content_hash}),
            name,
        );
        (
            added["asset_id"].as_str().unwrap().to_owned(),
            staged.content_hash,
        )
    };
    let (file, text) = add("File 050.txt", "text/plain", b"Compass directions");
    let (_, pdf) = add("Map.pdf", "application/pdf", b"%PDF-1.4");
    let (_, image) = add("Coast.png", "image/png", b"\x89PNG\r\n\x1a\n");
    add("Chart.zip", "application/zip", b"PK\x03\x04");
    let key = format!("notes/note/{note}");
    let inline = open(&handle, &key);
    let media = &note_editor(&inline).assets;
    assert_eq!(media.len(), 4);
    let thumb = |index: usize| media[index].thumb.as_ref().expect("thumbnail");
    assert_eq!(thumb(0).content_hash, text);
    assert_eq!(thumb(0).media_type, "text/plain");
    assert!(thumb(0).r#ref.is_empty());
    assert_eq!(thumb(1).content_hash, pdf);
    assert_eq!(thumb(1).media_type, "application/pdf");
    assert!(thumb(1).r#ref.is_empty());
    assert_eq!(thumb(2).r#ref, image);
    assert!(thumb(3).r#ref.is_empty() && thumb(3).content_hash.is_empty());
    for (route, selector, cancelled) in [
        (key.clone(), format!("asset/{file}"), true),
        (format!("{key}/attachments"), format!("att/{file}"), false),
    ] {
        let page = open(&handle, &route);
        let reply = send(&handle, &page, tap(&selector));
        assert_eq!(reply.effects.len(), 1);
        let effect = &reply.effects[0];
        let Some(wire::shell_effect::Kind::PreviewFile(preview)) = &effect.kind else {
            panic!("file preview")
        };
        assert_eq!(preview.name, "File 050.txt");
        assert_eq!(preview.media_type, "text/plain");
        assert_eq!(std::fs::read(&preview.path).unwrap(), b"Compass directions");
        let answer = send(
            &handle,
            &page,
            wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
                effect_id: effect.effect_id,
                outcome: Some(wire::shell_effect_result::Outcome::Failed(
                    wire::ShellFailed {
                        cancelled,
                        ..Default::default()
                    },
                )),
            }),
        );
        assert!(answer.effects.is_empty());
        assert_eq!(status_sentence(&answer).is_empty(), cancelled);
    }
}

#[test]
fn note_files_must_still_belong_to_the_open_live_note() {
    use centraid_domain::apps::notes;
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "note-file-owner");
    let create = |name: &str| {
        command(
            &handle,
            "note.create",
            json!({"title":name,"body":"Anchor"}),
            name,
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let note = create("East");
    let other = create("West");
    let staged = stage_bytes(&handle, "text/plain", b"Directions");
    let file = command(
        &handle,
        "note.asset_add",
        json!({"id":note,"name":"Wind.txt","media_type":"text/plain","blob":staged.content_hash}),
        "file",
    )["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let assets = |owner: &str| {
        read(
            &handle,
            &notes::ASSET,
            &Args::new().text("id", owner).text("asset", &file),
        )
    };
    assert_eq!(assets(&note).len(), 1);
    assert!(assets(&other).is_empty());
    let key = format!("notes/note/{note}");
    let page = open(&handle, &key);
    command(&handle, "entity.trash", json!({"ids":[note]}), "trash");
    assert!(assets(&note).is_empty());
    assert!(read(&handle, &notes::ASSETS, &Args::new().text("id", &note)).is_empty());
    assert!(
        send(&handle, &page, tap(&format!("asset/{file}")))
            .effects
            .is_empty()
    );
    command(&handle, "entity.restore", json!({"id":note}), "restore");
    let sheet = open(&handle, &format!("{key}/attachments"));
    assert_eq!(assets(&note).len(), 1);
    command(
        &handle,
        "note.asset_remove",
        json!({"id":note,"asset_id":file}),
        "remove",
    );
    assert!(
        send(&handle, &sheet, tap(&format!("att/{file}")))
            .effects
            .is_empty()
    );
    assert!(assets(&note).is_empty());
}

#[test]
fn the_first_page_identifies_the_pdf_reader_without_starting_playback() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "docs-pdf-preview");
    let staged = stage_bytes(&handle, "application/pdf", b"%PDF-1.4");
    let id = command(
        &handle,
        "document.add",
        json!({
            "title":"Annual.pdf", "media_type":"application/pdf",
            "blob":staged.content_hash, "size":staged.byte_size
        }),
        "pdf",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let detail = last(send(
        &handle,
        &open(&handle, "docs"),
        tap(&format!("doc/{id}")),
    ));
    assert!(
        rendered(&detail).contains("open=\"Open PDF\""),
        "{}",
        rendered(&detail)
    );
    let response = send(&handle, &detail, tap("doc/preview"));
    let Some(wire::shell_effect::Kind::PreviewFile(preview)) = &response.effects[0].kind else {
        panic!("expected PDF reader")
    };
    assert_eq!(preview.kind(), wire::ShellPreviewKind::Pdf);
    assert!(!preview.play_on_open);
}

#[test]
fn a_tap_plays_local_media_from_the_document_list_and_keeps_details_and_selection_separate() {
    use wire::shell_effect::Kind::PreviewFile;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-direct");
    let folder = command(
        &handle,
        "container.create",
        json!({"kind":"folder","title":"Studio"}),
        "studio",
    )["id"]
        .as_str()
        .expect("folder")
        .to_owned();
    for (title, media_type, kind, nested) in [
        (
            "Workshop.mp3",
            "audio/mpeg",
            wire::ShellPreviewKind::Audio,
            false,
        ),
        (
            "Movie.mp4",
            "video/mp4",
            wire::ShellPreviewKind::Video,
            true,
        ),
        (
            "Books.xlsx",
            "application/octet-stream",
            wire::ShellPreviewKind::Office,
            true,
        ),
        (
            "Notes.doc",
            "application/msword",
            wire::ShellPreviewKind::Office,
            false,
        ),
        (
            "Practice.WAV",
            "application/octet-stream",
            wire::ShellPreviewKind::Audio,
            true,
        ),
    ] {
        let bytes = [b"\x00\xff\x80\x00".as_slice(), title.as_bytes()].concat();
        let staged = stage_bytes(&handle, media_type, &bytes);
        let mut input = json!({"title":title,"media_type":media_type,"blob":staged.content_hash,"size":staged.byte_size});
        if nested {
            input["folder_id"] = json!(folder);
        }
        let id = command(&handle, "document.add", input, title)["id"]
            .as_str()
            .expect("doc")
            .to_owned();
        command(
            &handle,
            "flag.set",
            json!({"flag":"starred","ids":[id]}),
            &format!("star {title}"),
        );
        let row = format!("doc/{id}");
        let check = |page: &wire::RoomShown, selector: &str| {
            let response = send(&handle, page, tap(selector));
            let [effect] = response.effects.as_slice() else {
                panic!("expected one effect for {selector} on {}", rendered(page))
            };
            let Some(PreviewFile(file)) = &effect.kind else {
                panic!("expected file preview")
            };
            assert_eq!(file.kind(), kind);
            assert_eq!(file.name, title);
            assert!(file.play_on_open);
            if title == "Books.xlsx" {
                assert_eq!(
                    file.media_type,
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                );
            }
            assert_eq!(std::fs::read(&file.path).unwrap(), bytes);
            assert!(
                response
                    .shown
                    .iter()
                    .all(|shown| shown.instance == page.instance)
            );
            let answer = send(
                &handle,
                page,
                wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
                    effect_id: effect.effect_id,
                    outcome: Some(wire::shell_effect_result::Outcome::Done(wire::ShellDone {})),
                }),
            );
            assert!(answer.effects.is_empty());
            assert!(
                answer
                    .shown
                    .iter()
                    .all(|shown| shown.instance == page.instance)
            );
        };
        let docs = open(&handle, "docs");
        check(&docs, &row);
        let leave_player = |page: &wire::RoomShown, open_details| {
            let playback = send(&handle, page, tap(&row));
            send(
                &handle,
                page,
                wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
                    effect_id: playback.effects[0].effect_id,
                    outcome: Some(wire::shell_effect_result::Outcome::PreviewClosed(
                        wire::ShellPreviewClosed { open_details },
                    )),
                }),
            )
        };
        let details = last(leave_player(&docs, true));
        assert_eq!(details.room.as_ref().unwrap().key, format!("docs/doc/{id}"));
        let docs = open(&handle, "docs");
        let closed = leave_player(&docs, false);
        assert!(
            closed
                .shown
                .iter()
                .all(|shown| shown.instance == docs.instance)
        );
        let list = last(send(&handle, &docs, tap("view/list")));
        check(&list, &row);
        let grid = last(send(&handle, &list, tap("view/grid")));
        let page = last(send(&handle, &grid, tap(&format!("{row}/menu/details"))));
        assert_eq!(
            page.room.as_ref().expect("details").key,
            format!("docs/doc/{id}")
        );
        assert!(rendered(&page).contains("#doc/open"));
        check(&open(&handle, "docs/starred"), &row);
        let browse = if nested {
            format!("docs/folder/{folder}")
        } else {
            "docs/folders".to_owned()
        };
        check(&open(&handle, &browse), &row);
        let results = super::search_rows::results_from(
            &handle,
            &open(&handle, "docs"),
            title.split('.').next().unwrap(),
        );
        check(&results, &format!("search/hit/{id}"));
        let picking = last(send(
            &handle,
            &open(&handle, "docs"),
            tap(&format!("{row}/menu/select")),
        ));
        let picked = send(&handle, &picking, tap(&row));
        assert!(picked.effects.is_empty());
    }
}

#[test]
fn unavailable_media_still_opens_its_download_action() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone_without_bytes(dir.path(), "docs-away");
    let id = command(
        &handle,
        "document.add",
        json!({"title":"Away.mp4","media_type":"video/mp4","size":1024,"blob":"a".repeat(64)}),
        "away",
    )["id"]
        .as_str()
        .expect("doc")
        .to_owned();
    let response = send(&handle, &open(&handle, "docs"), tap(&format!("doc/{id}")));
    assert!(response.effects.is_empty());
    assert!(rendered(&last(response)).contains("#bar/download"));
}
