use centraid_api_proto::core_v1 as wire;
use serde_json::{Value, json};

use super::room_support::{command, first, open, phone, status_of, tap, text};

const LONG: &str = "Everything the plumber said about the boiler in the cellar";

fn made(handle: &centraid_core::handle::Handle, name: &str, input: Value) -> String {
    command(handle, name, input.clone(), &format!("{name}{input}"))["id"]
        .as_str()
        .expect("id")
        .to_owned()
}

fn press(
    handle: &centraid_core::handle::Handle,
    shown: &wire::RoomShown,
    ending: &str,
) -> wire::RoomShown {
    let drawn = text(shown);
    let selector = drawn
        .split_whitespace()
        .filter_map(|word| word.strip_prefix('#'))
        .find(|selector| selector.ends_with(ending))
        .unwrap_or_else(|| panic!("nothing ends with {ending}: {drawn}"));
    first(tap(handle, shown.instance, selector))
}

fn said(shown: &wire::RoomShown) -> String {
    status_of(shown)
        .unwrap_or_else(|| panic!("nothing said: {}", text(shown)))
        .sentence
        .clone()
}

#[test]
fn an_action_from_a_list_names_the_thing_it_was_done_to() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "said-one");
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Rent", "body": "", "format": "plain" }),
    );
    let bare = made(
        &handle,
        "note.create",
        json!({ "title": "", "body": "", "format": "plain" }),
    );
    let long = made(
        &handle,
        "note.create",
        json!({ "title": LONG, "body": "", "format": "plain" }),
    );
    let mut list = open(&handle, "notes", true);
    for (id, verb, sentence) in [
        (&note, "star", "“Rent” starred"),
        (&note, "star", "“Rent” unstarred"),
        (&note, "trash", "“Rent” moved to trash"),
        (&bare, "trash", "Note moved to trash"),
        (
            &long,
            "trash",
            "“Everything the plumber said…” moved to trash",
        ),
    ] {
        list = press(&handle, &list, &format!("{id}/menu/{verb}"));
        assert_eq!(said(&list), sentence);
    }
}

#[test]
fn an_action_on_several_counts_them_by_what_they_are() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "said-many");
    let tasks: Vec<String> = ["Bins", "Rent", "Plants"]
        .iter()
        .map(|title| made(&handle, "task.add", json!({ "title": title })))
        .collect();
    let mut list = open(&handle, "reminders/inbox", false);
    list = press(&handle, &list, &format!("{}/menu/select", tasks[0]));
    for id in &tasks[1..] {
        list = press(&handle, &list, id);
    }
    let gone = press(&handle, &list, "selection/trash");
    assert_eq!(said(&gone), "3 reminders moved to trash");
}

#[test]
fn what_comes_back_from_the_trash_is_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "said-restored");
    let list = made(
        &handle,
        "container.create",
        json!({ "kind": "task_list", "title": "Errands" }),
    );
    command(
        &handle,
        "entity.trash",
        json!({ "ids": [list] }),
        "trash-list",
    );
    let page = open(&handle, "reminders/trash", false);
    let page = press(&handle, &page, &format!("trash/{list}"));
    let back = press(&handle, &page, "trash/restore");
    assert_eq!(said(&back), "“Errands” restored");
}

#[test]
fn an_apps_first_page_has_the_apps_name_and_every_other_page_its_own() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "titles");
    made(&handle, "person.add", json!({ "title": "Ana" }));
    let list = made(
        &handle,
        "container.create",
        json!({ "kind": "task_list", "title": "Errands" }),
    );
    made(
        &handle,
        "task.add",
        json!({ "title": "Rent", "parent_id": list }),
    );
    for (route, title, subtitle) in [
        ("docs", "Docs", ""),
        ("docs/starred", "Starred", ""),
        ("health", "Health", ""),
        ("notes/journal", "Journal", ""),
        ("people", "People", "1 person"),
        ("people/touch", "Activity", ""),
    ] {
        let shown = open(&handle, route, true);
        let room = shown.room.as_ref().expect("room");
        let header = room.header.as_ref().expect("header");
        assert_eq!(header.title, title, "{route}");
        if !subtitle.is_empty() {
            assert_eq!(header.subtitle, subtitle, "{route}");
        }
    }
    let page = open(&handle, &format!("reminders/list/{list}"), false);
    let header = page.room.as_ref().and_then(|room| room.header.clone());
    assert_eq!(header.expect("header").subtitle, "1 to do");
}
