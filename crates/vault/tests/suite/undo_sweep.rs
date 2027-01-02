//! Undo takes a change back exactly, for every kind of record: do something to it, take it back by
//! its inverse (`flag.clear`, `entity.restore`, or `history.undo` for a content change), and the
//! record is as it was. Swept over every kind in the model, so a new kind joins unasked.

use crate::common;

use centraid_vault::history;
use centraid_vault::model::Kind;
use common::world::World;
use serde_json::{Value, json};

/// The record's rows and the two marks that sit beside them on the entity.
fn state(world: &World, id: &str) -> (Value, i64, i64) {
    let rows = world
        .vault()
        .read(|c| history::current_state(c, id))
        .expect("state reads")
        .expect("the record exists");
    let mark = |column: &str| {
        world.one::<i64>(
            &format!("SELECT {column} IS NOT NULL FROM entity WHERE id = ?1"),
            &[id],
        )
    };
    (rows, mark("starred_at"), mark("deleted_at"))
}

fn sweep(
    label: &str,
    refuses: &[&str],
    apply: impl Fn(&World, &str) -> bool,
    undo: impl Fn(&World, &str),
) {
    let mut skipped = Vec::new();
    for kind in Kind::ALL {
        let world = World::new(&format!("undo-sweep-{label}-{}", kind.as_str()));
        let id = world.made(kind, "Subject");
        let before = state(&world, &id);
        if !apply(&world, &id) {
            skipped.push(kind.as_str());
            continue;
        }
        let changed = state(&world, &id);
        assert_ne!(
            changed,
            before,
            "{label} {}: the change did something",
            kind.as_str()
        );
        undo(&world, &id);
        assert_eq!(
            state(&world, &id),
            before,
            "{label} {}: undo puts the record back exactly",
            kind.as_str()
        );
    }
    assert_eq!(
        skipped, refuses,
        "{label}: exactly the kinds that legitimately refuse it are skipped"
    );
}

#[test]
fn undoing_a_star_puts_every_kind_back_exactly() {
    sweep(
        "star",
        &[],
        |world, id| {
            world
                .run("flag.set", json!({ "ids": [id], "flag": "starred" }))
                .status
                == centraid_vault::CommandStatus::Executed
        },
        |world, id| {
            world.ok("flag.clear", json!({ "ids": [id], "flag": "starred" }));
        },
    );
}

#[test]
fn undoing_a_trashing_puts_every_kind_back_exactly() {
    sweep(
        "trash",
        &["tag", "category", "workout_kind", "touch_kind", "relation"],
        |world, id| {
            world.run("entity.trash", json!({ "ids": [id] })).status
                == centraid_vault::CommandStatus::Executed
        },
        |world, id| {
            world.ok("entity.restore", json!({ "ids": [id] }));
        },
    );
}

#[test]
fn undoing_a_retitle_puts_every_named_kind_back_exactly() {
    sweep(
        "retitle",
        &["reading", "cycle_day"],
        |world, id| {
            world
                .run("entity.retitle", json!({ "id": id, "title": "Renamed" }))
                .status
                == centraid_vault::CommandStatus::Executed
        },
        |world, id| {
            world.ok("history.undo", json!({ "id": id }));
        },
    );
}
