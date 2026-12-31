//! A tag's page: everything that wears the tag, by app, opened by a chip anywhere, without Locker.

use centraid_core::Handle;
use serde_json::{Value, json};

use super::promise_support::{command, last, open, phone, push, rendered, send, tap, text_change};
use super::search_rows::add_photo;

fn made(handle: &Handle, name: &str, input: Value, key: &str) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn wear(handle: &Handle, ids: &[&str], label: &str) {
    command(
        handle,
        "tag.add",
        json!({ "ids": ids, "label": label }),
        &format!("{label}-{}", ids.join("")),
    );
}

fn tag_named(handle: &Handle, title: &str) -> Option<String> {
    super::promise_support::read(
        handle,
        &centraid_domain::apps::notes::TAGS,
        &centraid_domain::read::Args::new(),
    )
    .into_iter()
    .find(|tag| tag.title == title)
    .map(|tag| tag.id)
}

struct World {
    _dir: tempfile::TempDir,
    handle: Handle,
    note: String,
    task: String,
    tag: String,
}

fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "tag-page");
    let photos: Vec<String> = (1..=7)
        .map(|n| add_photo(&handle, &format!("Tram {n}"), n).0)
        .collect();
    let note = made(
        &handle,
        "note.add",
        json!({ "title": "Lisbon plans", "body": "Rooftops first", "format": "plain" }),
        "note",
    );
    let task = made(
        &handle,
        "task.add",
        json!({ "title": "Buy a plug adapter", "due": "2026-11-06" }),
        "task",
    );
    let person = made(
        &handle,
        "person.add",
        json!({ "title": "Lia Moreno", "role": "Architect" }),
        "person",
    );
    let account = made(
        &handle,
        "account.add",
        json!({ "title": "Card", "type": "checking", "currency": "USD" }),
        "account",
    );
    let txn = made(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "title": "Trattoria Roma", "posted_on": "2026-11-20", "amount": "24.00", "flow": "out"}),
        "txn",
    );
    let secret = "018f0000-0000-7000-8000-000000000001";
    command(
        &handle,
        "locker.add_item",
        json!({ "id": secret, "title": "Hotel login", "type": "login" }),
        "locker",
    );
    let mut worn: Vec<&str> = photos.iter().map(String::as_str).collect();
    worn.extend([&note, &task, &person, &txn].map(String::as_str));
    wear(&handle, &worn, "lisbon");
    wear(&handle, &[secret], "lisbon");
    let tag = tag_named(&handle, "lisbon").expect("the tag");
    World {
        _dir: dir,
        handle,
        note,
        task,
        tag,
    }
}

fn line_of<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle} in {text}"))
}

#[test]
fn a_tag_page_shows_every_app_that_wears_it_as_its_own_list_does_and_never_locker() {
    let world = world();
    let page = rendered(&open(&world.handle, &format!("notes/tag/{}", world.tag)));
    assert!(page.contains("title=\"#lisbon\""), "{page}");
    assert!(page.contains("11 items in 5 apps"), "{page}");
    assert!(
        !page.contains("Hotel login") && !page.contains("Locker"),
        "{page}"
    );
    let at = |needle: &str| {
        page.find(needle)
            .unwrap_or_else(|| panic!("no {needle} in {page}"))
    };
    let order = [
        "section #section/photos",
        "section #section/reminders",
        "section #section/notes",
        "section #section/people",
        "section #section/money",
    ]
    .map(at);
    assert!(order.is_sorted(), "{page}");
    assert!(page.contains("See all 7"), "{page}");
    assert_eq!(page.matches("See all").count(), 1, "{page}");
    assert_eq!(page.matches("tile kind=photo").count(), 5, "{page}");
    assert!(
        page.contains(&format!("item/{}/check", world.task)),
        "a reminder keeps its circle: {page}"
    );
    assert!(line_of(&page, "Lia Moreno").contains("Architect"), "{page}");
    assert!(
        line_of(&page, "Trattoria Roma").contains("Fri 20 Nov"),
        "{page}"
    );
    assert!(page.contains("$24.00"), "{page}");
}

#[test]
fn see_all_lists_the_rest_of_one_app() {
    let world = world();
    let page = open(&world.handle, &format!("notes/tag/{}", world.tag));
    let all = rendered(&last(send(&world.handle, &page, tap("all/photos"))));
    assert_eq!(all.matches("tile kind=photo").count(), 7, "{all}");
    assert!(
        all.contains("title=\"Photos\"") && all.contains("#lisbon"),
        "{all}"
    );
}

#[test]
fn a_chip_on_any_item_opens_the_tag() {
    let world = world();
    for page in [
        format!("notes/note/{}", world.note),
        format!("reminders/task/{}", world.task),
    ] {
        open(&world.handle, "home");
        let shown = push(&world.handle, &page);
        let chip = format!("tag-field/{}", world.tag);
        let opened = rendered(&last(send(&world.handle, &shown, tap(&chip))));
        assert!(opened.contains("11 items in 5 apps"), "{page}: {opened}");
    }
}

#[test]
fn a_tag_is_renamed_merged_and_removed_from_its_page() {
    let world = world();
    let page = open(&world.handle, &format!("notes/tag/{}", world.tag));
    let form = last(send(&world.handle, &page, tap("header/menu/rename")));
    let form = last(send(
        &world.handle,
        &form,
        text_change("field/name", 1, "Portugal"),
    ));
    let renamed = rendered(&last(send(&world.handle, &form, tap("form/save"))));
    assert!(renamed.contains("title=\"#Portugal\""), "{renamed}");
    assert!(tag_named(&world.handle, "lisbon").is_none());

    let extra = made(
        &world.handle,
        "note.add",
        json!({ "title": "Pack", "body": "Socks", "format": "plain" }),
        "extra",
    );
    wear(&world.handle, &[&extra], "travel");
    let into = tag_named(&world.handle, "travel").expect("travel");
    open(&world.handle, "home");
    push(&world.handle, &format!("notes/note/{}", world.note));
    let page = push(&world.handle, &format!("notes/tag/{}", world.tag));
    let pick = last(send(&world.handle, &page, tap("header/menu/merge")));
    let confirm = last(send(&world.handle, &pick, tap(&format!("target/{into}"))));
    assert!(
        rendered(&confirm).contains("#Portugal becomes #travel on 11 items. This can’t be undone."),
        "{}",
        rendered(&confirm)
    );
    let back = rendered(&last(send(&world.handle, &confirm, tap("confirm/yes"))));
    assert!(back.contains("Merged into #travel"), "{back}");
    assert!(
        back.contains(&format!("key=\"notes/note/{}\"", world.note)),
        "the merged tag's own page is gone from under it: {back}"
    );
    let merged = open(&world.handle, &format!("notes/tag/{into}"));
    assert!(rendered(&merged).contains("12 items in 5 apps"));

    let removed = last(send(&world.handle, &merged, tap("header/menu/remove")));
    let text = rendered(&removed);
    assert!(text.contains("#travel removed"), "{text}");
    assert!(tag_named(&world.handle, "travel").is_none());
    let undo = text
        .split_whitespace()
        .find(|word| word.contains("status/undo"))
        .map(|word| word.trim_start_matches('#').to_owned())
        .expect("Undo");
    send(&world.handle, &removed, tap(&undo));
    let again = tag_named(&world.handle, "travel").expect("the tag is back");
    let page = rendered(&open(&world.handle, &format!("notes/tag/{again}")));
    assert!(page.contains("12 items in 5 apps"), "{page}");
}

#[test]
fn a_tag_on_more_items_than_one_command_takes_is_removed_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "wide-tag");
    let total = centraid_domain::action::MAX_TARGETS + 1;
    let ids: Vec<String> = (0..total)
        .map(|n| {
            made(
                &handle,
                "note.add",
                json!({ "title": format!("Note {n}"), "body": "x", "format": "plain" }),
                &format!("n{n}"),
            )
        })
        .collect();
    for part in ids.chunks(centraid_domain::action::MAX_TARGETS) {
        let part: Vec<&str> = part.iter().map(String::as_str).collect();
        wear(&handle, &part, "wide");
    }
    let tag = tag_named(&handle, "wide").expect("the tag");
    let page = open(&handle, &format!("notes/tag/{tag}"));
    assert!(
        rendered(&page).contains(&format!("{total} items in 1 app")),
        "{}",
        rendered(&page)
    );
    let removed = last(send(&handle, &page, tap("header/menu/remove")));
    let text = rendered(&removed);
    assert!(text.contains("#wide removed"), "{text}");
    assert!(tag_named(&handle, "wide").is_none());
    let undo = text
        .split_whitespace()
        .find(|word| word.contains("status/undo"))
        .map(|word| word.trim_start_matches('#').to_owned())
        .expect("one Undo for all of it");
    send(&handle, &removed, tap(&undo));
    let again = tag_named(&handle, "wide").expect("the tag is back");
    let page = rendered(&open(&handle, &format!("notes/tag/{again}")));
    assert!(page.contains(&format!("{total} items in 1 app")), "{page}");
}

#[test]
fn a_chip_in_the_note_editor_names_the_note_that_back_reopens() {
    let world = world();
    let note = format!("notes/note/{}", world.note);
    open(&world.handle, "notes");
    let editor = push(&world.handle, &note);
    let tag = last(send(
        &world.handle,
        &editor,
        tap(&format!("tag-field/{}", world.tag)),
    ));
    let back = tag
        .room
        .as_ref()
        .unwrap()
        .header
        .as_ref()
        .unwrap()
        .back
        .as_ref()
        .unwrap();
    assert_eq!(back.label, "Lisbon plans");
    let returned = last(send(&world.handle, &tag, tap(&back.selector_id)));
    assert_eq!(returned.instance, editor.instance);
    assert_eq!(returned.room.unwrap().key, note);
}

#[test]
fn a_chip_under_a_reminder_title_returns_to_that_reminder() {
    let world = world();
    let task = format!("reminders/task/{}", world.task);
    open(&world.handle, &format!("notes/tag/{}", world.tag));
    let page = push(&world.handle, &task);
    let tag = last(send(
        &world.handle,
        &page,
        tap(&format!("tag-field/{}", world.tag)),
    ));
    let back = tag
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.back.as_ref())
        .expect("back to the task");
    assert_eq!(back.label, "Buy a plug adapter");
    let returned = last(send(&world.handle, &tag, tap(&back.selector_id)));
    assert_eq!(page.instance, returned.instance);
    assert_eq!(returned.room.expect("task").key, task);
}
