//! Home's results: one best match that is not said again, each app's own rows, and "See all" only
//! where there is more.

use centraid_core::Handle;
use serde_json::{Value, json};

use super::promise_support::{command, phone};
use super::search_rows::searched;

fn made(handle: &Handle, name: &str, input: Value) -> String {
    let key = format!("{name}-{input}");
    command(handle, name, input, &key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn plain(text: &str) -> String {
    text.replace(['⟦', '⟧'], "")
}

fn section<'a>(text: &'a str, app: &str) -> &'a str {
    let from = text
        .find(&format!("section #search/section/{app} "))
        .unwrap_or_else(|| panic!("no {app} in {text}"));
    let rest = &text[from..];
    let end = rest[1..].find("section #").map_or(rest.len(), |at| at + 1);
    &rest[..end]
}

#[test]
fn the_best_match_is_said_once_and_see_all_only_where_there_is_more() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-search");
    made(
        &handle,
        "person.add",
        json!({ "title": "Lisbon", "role": "Guide" }),
    );
    for n in 1..=6 {
        made(
            &handle,
            "note.add",
            json!({ "title": format!("Day {n}"), "body": format!("Morning in Lisbon, walk {n}"), "format": "plain" }),
        );
    }
    let list = made(
        &handle,
        "container.add",
        json!({ "kind": "task_list", "title": "Travel" }),
    );
    let adapter = made(
        &handle,
        "task.add",
        json!({ "title": "Plug adapter for Lisbon", "due": "2026-11-27", "parent_id": list }),
    );
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [adapter] }),
        "star",
    );
    let text = plain(&searched(&handle, "home", "lisbon"));
    assert_eq!(text.matches("section #search/top").count(), 1, "{text}");
    assert_eq!(
        text.lines()
            .filter(|line| line.contains("\"Lisbon\""))
            .count(),
        1,
        "the best match is not repeated under its app: {text}"
    );
    assert!(!text.contains("search/section/people"), "{text}");
    let top = text
        .lines()
        .find(|line| line.contains("#search/top/"))
        .expect("the best match");
    assert!(
        top.contains("meta=\"Person") && top.contains("initials:"),
        "{top}"
    );

    let notes = section(&text, "notes");
    assert_eq!(notes.matches("row #search/hit/").count(), 4, "{notes}");
    assert!(notes.contains("#search/all/notes"), "{notes}");
    assert!(notes.contains("snippet=\"Morning in Lisbon"), "{notes}");
    assert!(!notes.contains("Note ·"), "{notes}");

    let reminders = section(&text, "reminders");
    assert!(!reminders.contains("search/all"), "{reminders}");
    assert!(
        reminders.contains(&format!("search/hit/{adapter}/check")),
        "its circle: {reminders}"
    );
    assert!(reminders.contains("Travel"), "its list: {reminders}");
    assert!(reminders.contains("starred"), "its star: {reminders}");
    assert!(!text.contains("Task"), "{text}");
}

#[test]
fn the_best_match_says_what_it_is_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "home-search-album");
    made(
        &handle,
        "container.add",
        json!({ "kind": "album", "title": "Lisbon" }),
    );
    let text = plain(&searched(&handle, "home", "lisbon"));
    let top = text
        .lines()
        .find(|line| line.contains("#search/top/"))
        .expect("the best match");
    assert_eq!(top.matches("Album").count(), 1, "{top}");
}

#[test]
fn one_letter_lists_what_starts_with_it_and_calls_nothing_the_best() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "letter-search");
    for name in ["Zoe Park", "Zara Khan", "Lia Zeta"] {
        made(&handle, "person.add", json!({ "title": name }));
    }
    made(
        &handle,
        "note.add",
        json!({ "title": "Zoo trip", "body": "Tickets", "format": "plain" }),
    );
    let text = plain(&searched(&handle, "home", "z"));
    assert!(!text.contains("search/top"), "{text}");
    let people = section(&text, "people");
    let zara = people.find("Zara Khan").expect("Zara");
    let zoe = people.find("Zoe Park").expect("Zoe");
    assert!(zara < zoe, "names in order: {people}");
    assert!(!text.contains("Lia Zeta"), "{text}");
    assert!(section(&text, "notes").contains("Zoo trip"), "{text}");
}

#[test]
fn a_home_refresh_keeps_matches_from_every_app_as_the_index_catches_up() {
    use centraid_screens::room::Ui;
    use centraid_search::runner::{Batch, HOME_ROWS_PER_APP};
    use centraid_search::{Page, Target};

    let mut ui = Ui::default();
    ui.open_search();
    ui.set_term("Fjord");
    ui.begin_search("Fjord");
    let batch = |rows, indexing| Batch {
        page: Page { rows, next: None },
        corrected: String::new(),
        indexing,
        scope: String::new(),
    };
    let first = ui
        .next_search(true, &[], HOME_ROWS_PER_APP)
        .expect("first read");
    assert!(!first.refresh);
    ui.accept_search(batch(Vec::new(), true));
    assert!(ui.search_changed(centraid_vault::index::SEARCH_ANY));
    let again = ui
        .next_search(true, &[], HOME_ROWS_PER_APP)
        .expect("after indexing");
    assert!(again.refresh);
    let kinds = [
        "person",
        "photo",
        "document",
        "event",
        "task",
        "note",
        "transaction",
    ];
    let rows = kinds
        .iter()
        .map(|kind| Target {
            entity: (*kind).to_owned(),
            id: format!("id-{kind}"),
            ..Target::default()
        })
        .collect();
    ui.accept_search(batch(rows, false));
    assert_eq!(
        ui.search_hits()
            .iter()
            .map(|hit| hit.entity.as_str())
            .collect::<Vec<_>>(),
        kinds
    );
    assert!(!ui.search_indexing);
    assert!(
        !ui.has_more_search_hits(),
        "Home has no next page for grouped hits"
    );
}
