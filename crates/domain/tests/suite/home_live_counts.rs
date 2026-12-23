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

#[test]
fn a_timed_reminder_counts_on_the_members_day_and_not_on_the_utc_one() {
    let world = World::new("reminder-local-day");
    world.ok(
        "task.add",
        json!({ "title": "Late call", "due": "2026-12-23T20:00:00.000Z", "zone": "Asia/Kolkata" }),
    );
    let reader = world.reader();
    let counts = |day: &str| {
        let zone = centraid_vault::time::FireZone::named("Asia/Kolkata").expect("zone");
        let args = centraid_domain::apps::reminders::day_args(&zone, day).expect("day");
        reader
            .run(&centraid_domain::apps::reminders::SMART_COUNTS, &args)
            .expect("counts")
            .rows[0]
    };
    let before = counts("2026-12-23");
    assert_eq!((before.today, before.overdue), (0, 0));
    let same = counts("2026-12-24");
    assert_eq!((same.today, same.overdue), (1, 0));
    let after = counts("2026-12-25");
    assert_eq!((after.today, after.overdue), (1, 1));
}

#[test]
fn a_vault_holds_something_of_the_members_own_once_they_wrote_kept_or_changed_it_here() {
    let own = |world: &World| {
        let answer = world.reader().run(&entity::HAS_OWN_ITEM, &Args::new());
        answer.expect("registered read").rows == [true]
    };
    let contacts = |world: &World| {
        world.ok(
            "follow.contacts",
            json!({
                "origin": { "ref": "contacts", "label": "Contacts", "device_id": "phone" },
                "records": [{
                    "external_id": "ada",
                    "device_id": "phone",
                    "fields": { "title": "Ada Example" }
                }],
                "complete": true,
            }),
        );
    };

    let new = World::new("own-nothing");
    new.notebook("A notebook alone is a place to put things");
    let starter = new
        .vault
        .execute(
            &new.registry,
            &Principal::owner("founding"),
            &Command::teaching_starter_note(json!({ "title": "Start here", "body": "Yours" })),
        )
        .expect("trusted starter note executes");
    assert_eq!(starter.status, CommandStatus::Executed);
    contacts(&new);
    assert!(
        !own(&new),
        "a new vault, its starter and the phone's contacts"
    );

    let person: String = new
        .vault
        .read(|db| {
            Ok::<_, centraid_vault::VaultError>(db.query_row(
                "SELECT entity_id FROM source WHERE entity_kind = 'person'",
                [],
                |row| centraid_vault::id::get_id(row, 0),
            )?)
        })
        .expect("the contact");
    new.ok("entity.retitle", json!({ "id": person, "title": "Ada E." }));
    assert!(own(&new), "a contact the member changed here");

    let written = World::new("own-note");
    let note = written.made("note.create", json!({ "title": "Mine" }));
    assert!(own(&written));
    written.ok("entity.trash", json!({ "id": note }));
    assert!(own(&written), "Trash still holds it");
}
