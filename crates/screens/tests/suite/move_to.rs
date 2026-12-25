//! "Move to…" is one sheet for every app: a new place first, the present one marked, none at all
//! where that is allowed, and one Undo for whatever it did.

use centraid_core::Handle;
use centraid_domain::apps::entity as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, tap, text_change,
};

fn made(handle: &Handle, name: &str, input: Value) -> String {
    command(handle, name, input.clone(), &input.to_string())["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn place(handle: &Handle, kind: &str, title: &str) -> String {
    made(
        handle,
        "container.create",
        json!({ "kind": kind, "title": title }),
    )
}

fn parent(handle: &Handle, id: &str) -> Option<String> {
    read(handle, &reads::META_BY_ID, &Args::new().text("id", id))
        .remove(0)
        .parent_id
}

fn row<'a>(text: &'a str, id: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(&format!("#organize/move/{id} ")))
        .unwrap_or_else(|| panic!("no place {id}: {text}"))
}

#[test]
fn the_sheet_marks_the_present_place_and_counts_what_each_one_holds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-present");
    let travel = place(&handle, "notebook", "Travel");
    let work = place(&handle, "notebook", "Work");
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Lisbon trip", "notebook_id": travel }),
    );
    let text = rendered(&open(&handle, &format!("move-to/{note}")));
    assert!(text.contains("\"Move to\""), "{text}");
    assert!(
        text.contains("row #organize/new \"New notebook\""),
        "{text}"
    );
    assert!(row(&text, &travel).contains("selected"), "{text}");
    assert!(row(&text, &travel).contains("1 note"), "{text}");
    assert!(!row(&text, &work).contains("selected"), "{text}");
    assert!(row(&text, "none").contains("No notebook"), "{text}");
}

#[test]
fn moving_names_the_item_and_the_place_and_one_undo_puts_it_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-says");
    let travel = place(&handle, "notebook", "Travel");
    let work = place(&handle, "notebook", "Work");
    let note = made(
        &handle,
        "note.create",
        json!({ "title": "Lisbon trip", "notebook_id": travel }),
    );
    let go = |to: &str| {
        open(&handle, &format!("notes/note/{note}"));
        let sheet = push(&handle, &format!("move-to/{note}"));
        last(send(&handle, &sheet, tap(&format!("organize/move/{to}"))))
    };
    let moved = go(&work);
    let text = rendered(&moved);
    assert!(text.contains("“Lisbon trip” moved to Work"), "{text}");
    assert_eq!(parent(&handle, &note), Some(work.clone()));
    let _ = last(send(&handle, &moved, tap("status/undo")));
    assert_eq!(parent(&handle, &note), Some(travel));

    let out = rendered(&go("none"));
    assert!(
        out.contains("“Lisbon trip” moved out of its notebook"),
        "{out}"
    );
    assert_eq!(parent(&handle, &note), None);
}

#[test]
fn a_new_place_is_named_in_the_sheet_and_undone_with_the_move() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-new");
    for (kind, app, label, add, input) in [
        (
            "notebook",
            "notes",
            "New notebook",
            "note.create",
            json!({ "title": "One" }),
        ),
        (
            "task_list",
            "reminders",
            "New list",
            "task.add",
            json!({ "title": "One" }),
        ),
        (
            "folder",
            "docs",
            "New folder",
            "container.create",
            json!({ "kind": "folder", "title": "One" }),
        ),
    ] {
        let item = made(&handle, add, input);
        open(&handle, app);
        let sheet = push(&handle, &format!("move-to/{item}"));
        let named = last(send(&handle, &sheet, tap("organize/new")));
        let text = rendered(&named);
        assert!(text.contains(&format!("\"{label}\"")), "{text}");
        let named = last(send(
            &handle,
            &named,
            text_change("field/name", 1, "Autumn"),
        ));
        let moved = last(send(&handle, &named, tap("form/save")));
        let text = rendered(&moved);
        assert!(text.contains("“One” moved to Autumn"), "{kind}: {text}");
        let into = parent(&handle, &item).expect("filed");
        let _ = last(send(&handle, &moved, tap("status/undo")));
        assert_eq!(parent(&handle, &item), None, "{kind}");
        assert!(
            read(&handle, &reads::META_BY_ID, &Args::new().text("id", &into)).is_empty(),
            "{kind}: the new place goes with it"
        );
    }
}

#[test]
fn a_new_place_with_a_name_that_exists_uses_the_one_there_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-exists");
    let travel = place(&handle, "notebook", "Travel");
    let note = made(&handle, "note.create", json!({ "title": "Lisbon trip" }));
    open(&handle, "notes");
    let sheet = push(&handle, &format!("move-to/{note}"));
    let named = last(send(&handle, &sheet, tap("organize/new")));
    let named = last(send(
        &handle,
        &named,
        text_change("field/name", 1, " travel "),
    ));
    let text = rendered(&named);
    assert!(text.contains("“Travel” already exists."), "{text}");
    let moved = rendered(&last(send(&handle, &named, tap("name/exists"))));
    assert!(moved.contains("“Lisbon trip” moved to Travel"), "{moved}");
    assert_eq!(parent(&handle, &note), Some(travel));
}

#[test]
fn several_items_from_different_places_move_together() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-many");
    let travel = place(&handle, "notebook", "Travel");
    let work = place(&handle, "notebook", "Work");
    let one = made(
        &handle,
        "note.create",
        json!({ "title": "One", "notebook_id": travel }),
    );
    let two = made(&handle, "note.create", json!({ "title": "Two" }));
    open(&handle, "notes");
    let sheet = push(&handle, &format!("move-to/{one},{two}"));
    let text = rendered(&sheet);
    assert!(!row(&text, &travel).contains("selected"), "{text}");
    assert!(!row(&text, "none").contains("selected"), "{text}");
    let moved = rendered(&last(send(
        &handle,
        &sheet,
        tap(&format!("organize/move/{work}")),
    )));
    assert!(moved.contains("2 notes moved to Work"), "{moved}");
    assert_eq!(parent(&handle, &one), Some(work.clone()));
    assert_eq!(parent(&handle, &two), Some(work));
}

#[test]
fn the_items_own_menu_offers_move_to() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-menu");
    let note = made(&handle, "note.create", json!({ "title": "Note" }));
    let task = made(&handle, "task.add", json!({ "title": "Reminder" }));
    let home = place(&handle, "calendar", "Home");
    let event = made(
        &handle,
        "event.propose",
        json!({ "title": "Dinner", "calendar_id": home, "timing": "floating",
                "starts": "2026-11-25T18:00", "ends": "2026-11-25T19:00" }),
    );
    for (route, selector) in [
        (format!("notes/note/{note}"), "header/menu/move"),
        (format!("reminders/task/{task}"), "menu/move"),
        (format!("calendar/event/{event}"), "menu/move"),
    ] {
        let page = open(&handle, &route);
        let sheet = rendered(&last(send(&handle, &page, tap(selector))));
        assert!(sheet.contains("\"Move to\""), "{route}: {sheet}");
    }
}
