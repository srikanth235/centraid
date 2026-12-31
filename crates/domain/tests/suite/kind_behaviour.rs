//! The promise charter as behaviour, beside the declarations `kind_action_registry.rs` holds: for
//! every kind in the registry, one real item is made, trashed, restored and deleted forever
//! through the registered commands and read back through the registered reads. A kind whose trash
//! support is removed, or that has no way to be made here, fails.

use crate::common::World;

use std::collections::BTreeMap;

use centraid_domain::KINDS;
use centraid_domain::apps::{self, Trashed, entity as entity_reads};
use centraid_domain::kind::Trash;
use centraid_domain::read::{Args, Read};
use serde_json::{Value, json};

fn trash_read(name: &str) -> &'static Read<Trashed> {
    match name {
        "calendar.trash" => &apps::calendar::TRASH,
        "docs.trash" => &apps::docs::TRASH,
        "health.trash" => &apps::health::TRASH,
        "locker.trash" => &apps::locker::TRASH,
        "money.trash" => &apps::money::TRASH,
        "notes.trash" => &apps::notes::TRASH,
        "people.trash" => &apps::people::TRASH,
        "photos.trash" => &apps::photos::TRASH,
        "reminders.trash" => &apps::reminders::TRASH,
        "shared.trash" => &apps::shared::TRASH,
        "widgets.trash" => &apps::widgets::TRASH,
        other => panic!("a Trash read this test does not know: {other}"),
    }
}

fn container(world: &World, kind: &str) -> String {
    world.made(
        "container.add",
        json!({ "kind": kind, "title": format!("Charter {kind}") }),
    )
}

/// One live item of `kind`, made the way a member makes it.
fn make(world: &World, kind: &str) -> Option<String> {
    Some(match kind {
        "person" => world.made("person.add", json!({ "title": "Charter Person" })),
        "touch" => {
            let person = world.made("person.add", json!({ "title": "Touch Person" }));
            world.made(
                "touch.add",
                json!({ "people": [person], "kind": "Met up", "starts": "2026-06-14T10:00:00Z" }),
            )
        }
        "document" => world.made(
            "document.add",
            json!({
                "title": "Charter document", "blob": "b".repeat(64), "size": 5,
                "media_type": "text/plain"
            }),
        ),
        "folder" | "album" | "notebook" | "list" | "task_list" | "calendar" => container(world, kind),
        "widget" => world.made("vault.add_item",json!({"title":"My glass","recipe":{"size":"small","layout":"single","look":"own","parts":[{"source":"water"}]}})),
        "task_filter" => world.made("task_filter.add", json!({ "title": "Charter filter" })),
        "photo" => world.made(
            "photo.add",
            json!({
                "title": "Charter photo", "blob": "a".repeat(64), "size": 1024,
                "media_type": "image/jpeg", "form": "photo"
            }),
        ),
        "place" => world.made("place.add", json!({ "title": "Charter place" })),
        "goal" => {
            let account = world.made("account.add", json!({ "title":"Savings","type":"checking","currency":"USD"}));
            world.made("goal.add",json!({"id":world.vault.ids().next(),"account_id":account,"title":"Trip","target": "500.00","currency":"USD","starting": "0.00"}))
        }
        "account" => world.made(
            "account.add",
            json!({ "title": "Charter account", "type": "checking", "currency": "USD" }),
        ),
        "transaction" => {
            let account = world.made(
                "account.add",
                json!({ "title": "Txn account", "type": "checking", "currency": "USD" }),
            );
            world.made(
                "transaction.add",
                json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "12.50", "flow": "out", "title": "Espresso" }),
            )
        }
        "task" => world.made("task.add", json!({ "title": "Charter task" })),
        "workout" => world.made(
            "workout.add",
            json!({ "starts": "2026-11-27T07:00:00Z", "title": "Charter walk", "type": "walking", "distance_m": 1200 }),
        ),
        "medicine" => world.made("medicine.add",json!({"id":world.vault.ids().next(),"title":"Audit tablets","plan":{"starts_on":"2026-01-01","dose":"1 tablet","rule":"FREQ=DAILY","times":["08:00"]}})),
        "cycle_day" => world.made("cycle_day.add",json!({"id":world.vault.ids().next(),"day":"2026-06-15","bleeding":"light","note":"Audit marker"})),
        "food_entry" => world.made("food_entry.add",json!({"id":world.vault.ids().next(),"title":"Audit banana","day":"2026-06-15","meal":"snacks"})),
        "reading" => world.made(
            "reading.add",
            json!({ "metric": "weight_kg", "at": "2026-11-27T07:00:00Z", "value": 70.5 }),
        ),
        "event" => world.made(
            "event.add",
            json!({ "title": "Charter event", "starts": "2026-11-26T10:00", "ends": "2026-11-26T11:00", "timing": "floating" }),
        ),
        "note" => world.made("note.add", json!({ "title": "Charter note", "body": "Words" })),
        "thread" => world.ok(
            "thread.save_turn",
            json!({
                "scope_app": "reminders",
                "turn": {
                    "question": { "text": "What is due today?" },
                    "answer": { "outcome": "answered", "text": "Nothing due." }
                }
            }),
        )["thread_id"]
            .as_str()
            .expect("a thread id")
            .to_owned(),
        "locker_item" => {
            let item = "019a7711-3333-7333-8333-000000000901";
            world.ok(
                "locker.add_item",
                json!({
                    "id": item, "type": "login", "title": "Charter login",
                    "fields": [{"field_key": "username", "value": "ada"}]
                }),
            );
            item.to_owned()
        }
        _ => return None,
    })
}

/// One live item of a kind that is purged outright, found after the member does what makes one.
fn make_purged(world: &World, kind: &str) -> Option<String> {
    match kind {
        "tag" => {
            let note = world.made("note.add", json!({ "title": "Tagged", "body": "Words" }));
            world.ok("tag.add", json!({ "id": note, "label": "charter" }));
        }
        "category" => {
            world.made("category.add", json!({ "title": "Charter category" }));
        }
        "relation" => {
            let person = world.made("person.add", json!({ "title": "Relative Person" }));
            world.ok(
                "person.add_relationship",
                json!({ "id": person, "name": "Sam", "kind": "friend" }),
            );
        }
        "touch_kind" => {
            make(world, "touch");
        }
        "workout_kind" => {}
        _ => return None,
    }
    live_ids(world, kind).into_iter().next()
}

fn live_ids(world: &World, kind: &str) -> Vec<String> {
    world
        .reader()
        .run(
            &entity_reads::TITLES_BY_KIND_PAGE,
            &Args::new().text("kind", kind),
        )
        .expect("the live list reads")
        .rows
        .into_iter()
        .map(|row| row.id)
        .collect()
}

fn trashed_ids(world: &World, list: &str) -> Vec<Trashed> {
    world
        .reader()
        .run(trash_read(list), &Args::new())
        .expect("the trash reads")
        .rows
}

fn refused(world: &World, name: &str, input: Value) -> bool {
    world.run(name, input).status != centraid_vault::CommandStatus::Executed
}

#[test]
fn every_kind_with_a_trash_trashes_restores_and_deletes_forever() {
    let world = World::new("kind-charter-trash");
    let mut checked = 0;
    for kind in KINDS {
        let Trash::Listed(list) = kind.trash else {
            continue;
        };
        let id = make(&world, kind.id).unwrap_or_else(|| panic!("no way to make a {}", kind.id));
        let what = |step: &str| format!("{} ({}): {step}", kind.id, kind.noun);

        assert!(
            live_ids(&world, kind.id).contains(&id),
            "{}",
            what("a new one is live")
        );
        assert!(
            trashed_ids(&world, list).iter().all(|row| row.id != id),
            "{}",
            what("not yet in Trash")
        );

        world.ok("entity.trash", json!({ "ids": [id] }));
        assert!(
            !live_ids(&world, kind.id).contains(&id),
            "{}",
            what("trashing takes it out of its list")
        );
        let row = trashed_ids(&world, list)
            .into_iter()
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("{}", what("the Trash read shows it")));
        assert_eq!(
            row.kind,
            kind.id,
            "{}",
            what("the Trash row names its kind")
        );
        assert!(
            row.purge_at > row.deleted_at,
            "{}",
            what("Trash says when it goes for good")
        );

        world.ok("entity.restore", json!({ "ids": [id] }));
        assert!(
            live_ids(&world, kind.id).contains(&id),
            "{}",
            what("restoring puts it back")
        );
        assert!(
            trashed_ids(&world, list).iter().all(|row| row.id != id),
            "{}",
            what("restored leaves Trash")
        );

        world.ok("entity.trash", json!({ "ids": [id] }));
        world.ok("entity.purge", json!({ "id": id }));
        assert!(
            !live_ids(&world, kind.id).contains(&id),
            "{}",
            what("delete forever leaves nothing live")
        );
        assert!(
            trashed_ids(&world, list).iter().all(|row| row.id != id),
            "{}",
            what("or in Trash")
        );
        assert!(
            refused(&world, "entity.restore", json!({ "ids": [id] })),
            "{}",
            what("a deleted-forever one cannot be restored")
        );
        checked += 1;
    }
    assert!(checked >= 20, "the charter reached only {checked} kinds");
}

#[test]
fn every_kind_purged_outright_refuses_the_trash_and_deletes_at_once() {
    let world = World::new("kind-charter-purged");
    let mut checked = 0;
    for kind in KINDS {
        let Trash::Purged(_) = kind.trash else {
            continue;
        };
        let id = make_purged(&world, kind.id)
            .unwrap_or_else(|| panic!("{}: no way to make one, or none was made", kind.id));
        assert!(
            refused(&world, "entity.trash", json!({ "ids": [id] })),
            "{}: no trash",
            kind.id
        );
        assert!(
            live_ids(&world, kind.id).contains(&id),
            "{}: a refused trash leaves it",
            kind.id
        );
        world.ok("entity.purge", json!({ "id": id }));
        assert!(
            !live_ids(&world, kind.id).contains(&id),
            "{}: delete takes it at once",
            kind.id
        );
        checked += 1;
    }
    assert_eq!(checked, 5);
}

#[test]
fn emptying_one_apps_trash_purges_its_kinds_and_keeps_every_other_apps() {
    let world = World::new("kind-charter-empty");
    let mut by_list: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for kind in KINDS {
        if let Trash::Listed(list) = kind.trash {
            by_list.entry(list).or_default().push(kind.id);
        }
    }
    let mut trashed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (list, kinds) in &by_list {
        for kind in kinds {
            let id = make(&world, kind).unwrap_or_else(|| panic!("no way to make a {kind}"));
            world.ok("entity.trash", json!({ "ids": [id] }));
            trashed.entry(list).or_default().push(id);
        }
    }
    for (list, kinds) in &by_list {
        world.ok("entity.empty_trash", json!({ "kinds": kinds }));
        assert!(trashed_ids(&world, list).is_empty(), "{list}: emptied");
        for (other, _) in by_list.iter().filter(|(other, _)| *other != list) {
            let expected = trashed[other].len();
            let left = trashed_ids(&world, other).len();
            let emptied_already = by_list
                .keys()
                .take_while(|name| *name != list)
                .any(|name| name == other);
            if !emptied_already {
                assert_eq!(left, expected, "{list} emptied {other}'s trash");
            }
        }
    }
}
