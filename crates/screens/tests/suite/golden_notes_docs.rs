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
        assert_eq!(
            list.contains("section #section/starters"),
            expected == 0,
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
    assert!(span("Old plan").selector_id.is_empty());
    let checkbox = rich
        .iter()
        .find(|line| !line.toggle_selector_id.is_empty())
        .expect("check");
    send(&handle, &shown, tap(&checkbox.toggle_selector_id));
    let reopened = open(&handle, &route);
    assert!(editor(&reopened).rich.iter().any(|line| line.done));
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
        .find(|line| line.contains("Packing list.txt"))
        .unwrap_or_else(|| panic!("{tiles}"));
    assert!(tile.contains("meta=\"Today · 17 bytes\""), "{tile}");
}

fn byline_of(page: &str) -> Option<String> {
    page.lines()
        .find_map(|line| line.trim().strip_prefix("byline "))
        .map(|rest| rest.trim_matches('"').to_owned())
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
fn a_long_text_document_shows_a_short_card_that_opens_the_viewer() {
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
        prose.contains('…') && prose.contains("#body/open"),
        "{prose}"
    );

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
fn a_tag_page_shares_its_notes_and_deletes_its_tag() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-page");
    let note = command(
        &handle,
        "note.create",
        json!({ "title": "Packing", "body": "Boots" }),
        "note",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    command(
        &handle,
        "tag.add",
        json!({ "ids": [note], "label": "trip" }),
        "tag",
    );
    open(&handle, "notes");
    let tags = push(&handle, "notes/tags");
    let drawn = rendered(&tags);
    let row = drawn
        .lines()
        .find(|line| line.contains("trip"))
        .and_then(|line| line.split('#').nth(1))
        .and_then(|id| id.split_whitespace().next())
        .unwrap_or_else(|| panic!("{drawn}"));
    let page = last(send(&handle, &tags, tap(row)));
    let shared = send(&handle, &page, tap(&format!("note/{note}/menu/share")));
    assert!(!shared.effects.is_empty(), "{}", rendered(&page));
    let id = page.room.as_ref().expect("a room").key.rsplit('/').next();
    let id = id.expect("a tag id").to_owned();
    let drawn = rendered(&page);
    assert!(drawn.contains("Delete tag"), "{drawn}");
    let delete = drawn
        .lines()
        .find(|line| line.contains("Delete tag"))
        .and_then(|line| line.split('#').nth(1))
        .and_then(|id| id.split_whitespace().next())
        .expect("a selector");
    let after = last(send(&handle, &page, tap(delete)));
    let drawn = rendered(&after);
    assert_eq!(
        after.room.as_ref().expect("a room").key,
        "notes/tags",
        "{id}"
    );
    assert!(!drawn.contains("trip"), "{drawn}");
    assert!(drawn.contains("#status/undo"), "{drawn}");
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
