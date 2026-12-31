//! `concept.merge` and `place.merge` (#1214, V4, V5): two words or two places that are one. What
//! named the one that goes names the one that stays, what was homed in it is homed in the other,
//! and the one that goes is purged.

use crate::common;

use centraid_vault::model::Kind;
use common::world::World;
use serde_json::json;

fn world(seed: &str) -> World {
    World {
        scratch: common::Scratch::founded_with_blobs(seed).expect("a vault"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("a registry"),
    }
}

fn tag(w: &World, on: &str, label: &str) -> String {
    w.ok("tag.add", json!({ "id": on, "label": label }))["tag"]
        .as_str()
        .expect("a tag")
        .to_owned()
}

fn exists(w: &World, id: &str) -> bool {
    w.one::<i64>("SELECT COUNT(*) FROM entity WHERE id = ?1", &[id]) == 1
}

#[test]
fn a_tag_merged_into_another_puts_its_items_under_the_other_and_its_children_inside_it() {
    let w = World::new("merge_tags");
    let (one, two, both) = (w.note("One"), w.note("Two"), w.note("Both"));
    let (loser, winner) = (tag(&w, &one, "Trip"), tag(&w, &two, "Travel"));
    w.ok("tag.add", json!({ "id": &both, "label": "Trip" }));
    w.ok("tag.add", json!({ "id": &both, "label": "Travel" }));
    let child = tag(&w, &one, "Paris");
    w.ok("entity.move", json!({ "id": &child, "parent_id": &loser }));
    w.ok("concept.merge", json!({ "from": &loser, "into": &winner }));
    assert!(!exists(&w, &loser));
    assert_eq!(
        w.strings(
            "SELECT from_id FROM edge WHERE to_id = ?1 AND rel = 'tagged' ORDER BY from_id",
            &[&winner]
        )
        .len(),
        3,
        "each item is tagged once with the survivor"
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT parent_id FROM entity WHERE id = ?1", &[&child]),
        Some(winner.clone())
    );
}

#[test]
fn a_merge_inside_itself_or_across_kinds_is_refused() {
    let w = World::new("merge_refused");
    let note = w.note("N");
    let tag_id = tag(&w, &note, "A");
    let list = w.ok(
        "container.add",
        json!({ "kind": "list", "title": "Not a word" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert!(
        w.refused("concept.merge", json!({ "from": &tag_id, "into": &tag_id }))
            .contains("Choose two different items.")
    );
    assert!(
        w.refused("concept.merge", json!({ "from": &tag_id, "into": &list }))
            .contains("can only be merged into another")
    );
}

#[test]
fn a_kind_of_workout_and_a_kind_of_touch_merged_move_what_was_of_their_kind() {
    let w = World::new("merge_kinds");
    let (run, jog) = (
        w.made(Kind::WorkoutKind, "Run"),
        w.made(Kind::WorkoutKind, "Jog"),
    );
    let workout = w.bare(Kind::Workout, "", None);
    w.commit(|tx| {
        tx.connection().execute(
            "UPDATE activity SET type_id = ?2, starts = ?3 WHERE id = ?1",
            rusqlite::params![
                common::bind_param(&workout),
                common::bind_param(&jog),
                centraid_vault::time::recurrence::parse_instant_ms("2026-03-01T09:00:00.000Z")
                    .unwrap()
            ],
        )?;
        Ok(())
    });
    w.ok("concept.merge", json!({ "from": &jog, "into": &run }));
    assert_eq!(
        w.one::<String>("SELECT type_id FROM activity WHERE id = ?1", &[&workout]),
        run
    );
    assert!(!exists(&w, &jog));
}

#[test]
fn a_place_merged_into_another_takes_every_column_that_named_it() {
    let w = world("merge_places");
    let loser = w.ok("place.add", json!({ "title": "Cafe", "address": "1 Rue" }))["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let winner = w.ok(
        "place.add",
        json!({ "title": "The Cafe", "lat": 48.8, "lon": 2.3 }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let event = w.ok(
        "event.add",
        json!({ "title": "Coffee", "starts": "2026-03-05T10:00", "timing": "floating", "place_id": &loser }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let hash = w
        .scratch
        .vault
        .blobs()
        .expect("a store")
        .put(b"cafe")
        .expect("stored");
    w.ok("blob.stage", json!({ "hash": hash, "size": 4 }));
    let photo = w.ok(
        "photo.add",
        json!({ "blob": hash, "size": 4, "media_type": "image/jpeg", "place_id": &loser }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    w.ok("place.merge", json!({ "from": &loser, "into": &winner }));
    assert!(!exists(&w, &loser));
    assert_eq!(
        w.one::<String>("SELECT place_id FROM event WHERE id = ?1", &[&event]),
        winner
    );
    assert_eq!(
        w.one::<String>("SELECT place_id FROM photo WHERE id = ?1", &[&photo]),
        winner
    );
    assert_eq!(
        w.one::<String>("SELECT address FROM place WHERE id = ?1", &[&winner]),
        "1 Rue",
        "a blank is filled from the place that goes"
    );
    assert!(
        w.refused("place.merge", json!({ "from": &winner, "into": &event }))
            .contains("only places")
    );
}

#[test]
fn a_category_merged_into_another_files_its_parts_budget_and_rules_under_the_other() {
    let w = World::new("merge_category");
    let account = w.ok(
        "account.add",
        json!({ "title": "Everyday", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let line = w.ok(
        "transaction.add",
        json!({ "account_id": &account, "posted_on": "2026-03-02", "amount": "8.00", "flow": "out", "title": "Shop" }),
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    w.ok(
        "transaction.split",
        json!({ "id": &line, "splits": [
            { "category_id": "category:food.groceries", "amount": "5.00", "flow": "out"},
            { "category_id": "category:food.dining", "amount": "3.00", "flow": "out"} ] }),
    );
    w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": "category:food.groceries", "amount": "40.00"}),
    );
    w.ok(
        "rule.add",
        json!({ "match_mode": "contains", "match_text": "grocer", "category_id": "category:food.groceries" }),
    );
    w.ok(
        "concept.merge",
        json!({ "from": "category:food.groceries", "into": "category:food.dining" }),
    );
    assert!(!exists(&w, "category:food.groceries"));
    assert_eq!(
        w.strings(
            &format!(
                "SELECT {} || '|' || amount_minor FROM txn_split WHERE txn_id = ?1",
                common::uuid_sql("category_id")
            ),
            &[&line]
        ),
        [format!(
            "{}|-800",
            common::uuid_text("category:food.dining")
        )],
        "two parts under one category become one and the line still sums"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT amount_minor FROM budget WHERE category_id = ?1",
            &["category:food.dining"]
        ),
        4_000
    );
    assert_eq!(
        w.strings(
            &format!(
                "SELECT match_text || '|' || {} FROM rule ORDER BY position",
                common::uuid_sql("category_id")
            ),
            &[]
        ),
        [format!(
            "grocer|{}",
            common::uuid_text("category:food.dining")
        )],
        "the losing category's rule is refiled under the winner"
    );
}

#[test]
fn category_budget_overlaps_require_a_choice_before_any_merge_write_even_when_equal() {
    let w = World::new("merge_budget_equal_conflict");
    let source = "category:food.groceries";
    let destination = "category:food.dining";
    for category in [source, destination] {
        w.ok(
            "budget.set",
            json!({ "month": "2026-03", "category_id": category, "amount": "5.00", "carry": true }),
        );
    }
    let reason = w.refused(
        "concept.merge",
        json!({ "from": source, "into": destination }),
    );
    assert!(reason.contains("2026-03"), "{reason}");
    assert!(exists(&w, source) && exists(&w, destination));
    assert_eq!(
        {
            let mut rows = w.strings(
                &format!(
                    "SELECT {} || '|' || amount_minor || '|' || carry FROM budget",
                    common::uuid_sql("category_id")
                ),
                &[],
            );
            rows.sort();
            rows
        },
        {
            let mut rows = vec![
                format!("{}|500|1", common::uuid_text("category:food.dining")),
                format!("{}|500|1", common::uuid_text("category:food.groceries")),
            ];
            rows.sort();
            rows
        }
    );
}

#[test]
fn category_budget_source_and_destination_choices_keep_the_chosen_rows() {
    for (seed, choice, amount, carry) in [
        ("merge_budget_source", "source", 600, 1),
        ("merge_budget_destination", "destination", 400, 0),
    ] {
        let w = World::new(seed);
        let source = "category:food.groceries";
        let destination = "category:food.dining";
        w.ok(
            "budget.set",
            json!({ "month": "2026-03", "category_id": source, "amount": "6.00", "carry": true }),
        );
        w.ok(
            "budget.set",
            json!({ "month": "2026-03", "category_id": destination, "amount": "4.00", "carry": false }),
        );
        w.ok(
            "concept.merge",
            json!({
                "from": source,
                "into": destination,
                "budget_choices": [{ "month": "2026-03", "choice": choice }]
            }),
        );
        assert_eq!(
            w.one::<String>(
                "SELECT amount_minor || '|' || carry FROM budget WHERE category_id = ?1 AND month = '2026-03'",
                &[destination]
            ),
            format!("{amount}|{carry}")
        );
    }
}

#[test]
fn combining_conflicting_budget_carry_requires_choice_and_sums_once() {
    let w = World::new("merge_budget_combine");
    let source = "category:food.groceries";
    let destination = "category:food.dining";
    w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": source, "amount": "6.00", "carry": true }),
    );
    w.ok(
        "budget.set",
        json!({ "month": "2026-03", "category_id": destination, "amount": "4.00", "carry": false }),
    );
    let reason = w.refused(
        "concept.merge",
        json!({
            "from": source,
            "into": destination,
            "budget_choices": [{ "month": "2026-03", "choice": "combine" }]
        }),
    );
    assert!(reason.contains("carry"), "{reason}");
    assert!(exists(&w, source) && exists(&w, destination));
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM budget WHERE month = '2026-03'", &[]),
        2
    );

    w.ok(
        "concept.merge",
        json!({
            "from": source,
            "into": destination,
            "budget_choices": [{ "month": "2026-03", "choice": "combine", "carry": true }]
        }),
    );
    assert!(!exists(&w, source));
    assert_eq!(
        w.one::<String>(
            "SELECT amount_minor || '|' || carry FROM budget WHERE category_id = ?1 AND month = '2026-03'",
            &[destination]
        ),
        "1000|1"
    );
}

#[test]
fn a_task_list_merged_into_another_brings_its_tasks_and_headings() {
    let w = World::new("merge_task_lists");
    let list = |title: &str| {
        w.ok(
            "container.add",
            json!({ "kind": "task_list", "title": title }),
        )["id"]
            .as_str()
            .expect("a list")
            .to_owned()
    };
    let (loser, winner) = (list("Shops"), list("Groceries"));
    let heading = |list: &str, title: &str| {
        w.ok(
            "task_list.section_add",
            json!({ "id": list, "title": title }),
        );
    };
    heading(&winner, "Fruit");
    heading(&loser, "Bread");
    let bread = w.one::<String>("SELECT id FROM task_section WHERE title = 'Bread'", &[]);
    let task = w.ok(
        "task.add",
        json!({ "title": "Sourdough", "parent_id": &loser, "section_id": &bread }),
    )["id"]
        .as_str()
        .expect("a task")
        .to_owned();
    w.ok("concept.merge", json!({ "from": &loser, "into": &winner }));
    assert!(!exists(&w, &loser));
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&task]),
        winner
    );
    assert_eq!(
        w.one::<String>("SELECT section_id FROM task WHERE id = ?1", &[&task]),
        bread
    );
    assert_eq!(
        w.strings(
            "SELECT title FROM task_section WHERE list_id = ?1 ORDER BY position",
            &[&winner]
        ),
        ["Fruit", "Bread"]
    );
}

#[test]
fn a_name_already_in_the_same_place_is_refused_whatever_its_case() {
    let w = World::new("merge_names");
    let made = |kind: &str, title: &str| {
        w.ok("container.add", json!({ "kind": kind, "title": title }))["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let travel = made("notebook", "Travel");
    let trips = made("notebook", "Trips");
    for refused in [
        w.refused(
            "container.add",
            json!({ "kind": "notebook", "title": " travel " }),
        ),
        w.refused("entity.retitle", json!({ "id": &trips, "title": "TRAVEL" })),
    ] {
        assert!(refused.contains("“Travel” already exists."), "{refused}");
    }
    w.ok(
        "entity.retitle",
        json!({ "id": &travel, "title": "travel" }),
    );
    w.ok(
        "container.add",
        json!({ "kind": "notebook", "title": "Travel", "parent_id": &trips }),
    );
    made("list", "Travel");
    w.ok("place.add", json!({ "title": "Hampi" }));
    assert!(
        w.refused("place.add", json!({ "title": "hampi" }))
            .contains("“Hampi” already exists.")
    );
    w.ok("entity.trash", json!({ "id": &travel }));
    made("notebook", "Travel");
}
