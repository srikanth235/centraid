//! Home counts are global live counts, not the contents of one parent or one recent page.

use crate::common;

use centraid_domain::apps::entity;
use centraid_domain::read::Args;
use centraid_vault::Principal;
use centraid_vault::commands::{Command, CommandStatus};
use common::World;
use serde_json::json;

#[test]
fn live_home_counts_cover_all_parents_and_exclude_the_actual_owner_starters_and_trash() {
    let world = World::new("home-live-counts");
    let notebook = world.notebook("A notebook");
    for index in 0..60 {
        world.ok(
            "note.create",
            json!({
                "title": format!("Ordinary note {index:02}"),
                "body": "fixture body",
                "notebook_id": (index < 20).then_some(notebook.as_str())
            }),
        );
    }
    for title in ["This note is yours", "Link with [["] {
        let outcome = world
            .vault
            .execute(
                &world.registry,
                &Principal::owner("founding"),
                &Command::teaching_starter_note(json!({
                    "title": title,
                    "body": "A trusted teaching note"
                })),
            )
            .expect("trusted starter note executes");
        assert_eq!(outcome.status, CommandStatus::Executed);
    }
    for title in ["This note is yours", "Link with [["] {
        world.ok(
            "note.create",
            json!({
                "title": title,
                "body": "A trusted teaching note",
                "notebook_id": notebook.as_str()
            }),
        );
    }
    let person = world.made("person.add", json!({ "title": "Member added" }));

    let reader = world.reader();
    let answer = reader
        .run(&entity::LIVE_COUNTS_BY_KIND, &Args::new())
        .expect("registered Home count read");
    let count = |kind: &str| {
        answer
            .rows
            .iter()
            .find(|row| row.kind == kind)
            .map_or(0, |row| row.count)
    };
    assert_eq!(
        count("note"),
        62,
        "same-title member notes count, while marked teaching notes do not"
    );
    assert_eq!(
        count("person"),
        1,
        "only the actual founding owner is excluded"
    );

    world.ok("entity.trash", json!({ "id": person }));
    let after_trash = world
        .reader()
        .run(&entity::LIVE_COUNTS_BY_KIND, &Args::new())
        .expect("updated Home counts");
    assert_eq!(
        after_trash
            .rows
            .iter()
            .find(|row| row.kind == "person")
            .map_or(0, |row| row.count),
        0,
        "trash is outside the live count"
    );
}
