//! `task_filter.create` and `task_filter.edit`: what a saved filter keeps, what it refuses, and
//! what becomes of it when a list or a tag it names goes.

use crate::common::world::World;
use serde_json::{Value, json};

fn made(w: &World, command: &str, input: Value) -> String {
    let made = w.ok(command, input);
    made["id"].as_str().expect("an id").to_owned()
}

fn tag(w: &World, label: &str) -> String {
    let on = made(w, "task.add", json!({ "title": label }));
    let made = w.ok("tag.add", json!({ "id": on, "label": label }));
    made["tag"].as_str().expect("a tag").to_owned()
}

fn picks(w: &World, filter: &str) -> Vec<String> {
    let mut picks = w.strings(
        "SELECT pick_id FROM task_filter_pick WHERE filter_id = ?1",
        &[filter],
    );
    picks.sort();
    picks
}

fn chosen(w: &World, filter: &str) -> (i64, i64) {
    let count = |column: &str| {
        w.one::<i64>(
            &format!("SELECT {column} FROM task_filter WHERE id = ?1"),
            &[filter],
        )
    };
    (count("lists"), count("tags"))
}

fn sorted(mut ids: Vec<&String>) -> Vec<String> {
    ids.sort();
    ids.into_iter().cloned().collect()
}

#[test]
fn a_filter_keeps_what_it_looks_for_and_an_edit_changes_only_what_it_names() {
    let w = World::new("filter_keeps");
    let (home, work) = (
        w.container("task_list", "Home"),
        w.container("task_list", "Work"),
    );
    let call = tag(&w, "call");
    let filter = made(
        &w,
        "task_filter.create",
        json!({
            "title": "This week at home", "lists": [home, work, home], "tags": [call],
            "due": "week", "starred": true, "sort": "priority",
        }),
    );
    assert_eq!(picks(&w, &filter), sorted(vec![&home, &work, &call]));
    assert_eq!(chosen(&w, &filter), (2, 1));
    w.ok(
        "task_filter.edit",
        json!({ "id": filter, "title": "Soon", "due": "today", "lists": [home] }),
    );
    let (due, sort, title) = (
        w.one::<String>("SELECT due FROM task_filter WHERE id = ?1", &[&filter]),
        w.one::<String>("SELECT sort FROM task_filter WHERE id = ?1", &[&filter]),
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&filter]),
    );
    assert_eq!(
        (due.as_str(), sort.as_str(), title.as_str()),
        ("today", "priority", "Soon")
    );
    assert_eq!(picks(&w, &filter), sorted(vec![&home, &call]));
    assert_eq!(chosen(&w, &filter), (1, 1));
    w.ok(
        "history.restore_many",
        json!({ "items": [{ "id": filter, "seq": 1, "expected_rev": 1 }] }),
    );
    assert_eq!(picks(&w, &filter), sorted(vec![&home, &work, &call]));
    assert_eq!(chosen(&w, &filter), (2, 1));
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&filter]),
        "This week at home"
    );
}

#[test]
fn a_filter_is_refused_before_anything_is_written() {
    let w = World::new("filter_refused");
    let home = w.container("task_list", "Home");
    let call = tag(&w, "call");
    w.ok("task_filter.create", json!({ "title": "Late" }));
    let before = w.one::<i64>("SELECT COUNT(*) FROM entity", &[]);
    for (input, why) in [
        (json!({ "title": "  " }), "Enter a name for the filter."),
        (json!({ "title": "late" }), "Late"),
        (json!({ "title": "A", "lists": [call] }), "not a task list"),
        (json!({ "title": "A", "tags": [home] }), "not a tag"),
    ] {
        let said = w.refused("task_filter.create", input);
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM entity", &[]), before);
}

#[test]
fn a_list_in_the_trash_keeps_its_place_in_a_filter_and_one_that_is_purged_leaves_it() {
    let w = World::new("filter_list_goes");
    let (home, work) = (
        w.container("task_list", "Home"),
        w.container("task_list", "Work"),
    );
    let filter = made(
        &w,
        "task_filter.create",
        json!({ "title": "Ours", "lists": [home, work] }),
    );
    w.ok("entity.trash", json!({ "ids": [home] }));
    assert_eq!(picks(&w, &filter), sorted(vec![&home, &work]));
    w.ok("entity.restore", json!({ "ids": [home] }));
    assert_eq!(picks(&w, &filter), sorted(vec![&home, &work]));
    w.ok("entity.trash", json!({ "ids": [home] }));
    w.ok("entity.purge", json!({ "id": home }));
    assert_eq!(picks(&w, &filter), [work]);
    assert_eq!(chosen(&w, &filter), (2, 0), "it still knows one is gone");
}

#[test]
fn a_filter_goes_to_the_trash_and_comes_back_whole_and_takes_nothing_with_it() {
    let w = World::new("filter_trash");
    let home = w.container("task_list", "Home");
    let task = made(
        &w,
        "task.add",
        json!({ "title": "Sweep", "parent_id": home }),
    );
    let filter = made(
        &w,
        "task_filter.create",
        json!({ "title": "Ours", "lists": [home] }),
    );
    w.ok("entity.trash", json!({ "ids": [filter] }));
    assert_eq!(
        w.strings("SELECT id FROM entity WHERE deleted_at IS NOT NULL", &[]),
        std::slice::from_ref(&filter)
    );
    w.ok("entity.restore", json!({ "ids": [filter] }));
    assert_eq!(picks(&w, &filter), [home]);
    w.ok("entity.trash", json!({ "ids": [filter] }));
    w.ok("entity.purge", json!({ "id": filter }));
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM task_filter_pick", &[]),
        0
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM entity WHERE id = ?1", &[&task]),
        1
    );
}

#[test]
fn a_merged_list_hands_its_filters_on_and_counts_once() {
    let w = World::new("filter_merge");
    let (one, two) = (
        w.container("task_list", "House"),
        w.container("task_list", "Home"),
    );
    let make = |title: &str, lists: Value| {
        made(
            &w,
            "task_filter.create",
            json!({ "title": title, "lists": lists }),
        )
    };
    let (both, only) = (make("Both", json!([one, two])), make("Only", json!([one])));
    w.ok("concept.merge", json!({ "from": one, "into": two }));
    assert_eq!(
        (picks(&w, &both), chosen(&w, &both)),
        (vec![two.clone()], (1, 0))
    );
    assert_eq!((picks(&w, &only), chosen(&w, &only)), (vec![two], (1, 0)));
}
