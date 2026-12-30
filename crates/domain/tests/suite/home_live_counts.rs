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
fn every_kind_can_coexist_without_losing_home_or_replacement_counts() {
    let world = World::new("all-live-kinds");
    world.ok("note.create", json!({"title":"Member note"}));
    let db = rusqlite::Connection::open(world.vault.path()).unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO entity(id,kind,title,created_at,updated_at)
         SELECT randomblob(16), code, CASE WHEN may_be_named THEN code ELSE '' END, 1, 1
         FROM entity_kind WHERE may_be_top AND code <> 'note';
         INSERT INTO entity(id,kind,title,created_at,updated_at,parent_id,parent_kind)
         SELECT randomblob(16), k.code, k.code, 1, 1,
                (SELECT id FROM entity WHERE kind=s.home_kind LIMIT 1), s.home_kind
         FROM entity_kind k JOIN home_shape s ON s.kind=k.code WHERE NOT k.may_be_top;",
    )
    .expect("one live entity of every kind");
    let expected: Vec<(String, i64)> = db
        .prepare(
            "SELECT kind,count(*) FROM entity WHERE deleted_at IS NULL
             AND kind <> 'cycle_day' AND id <> (SELECT self_id FROM vault WHERE id=1)
             GROUP BY kind ORDER BY kind",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(expected.len() + 1, centraid_vault::model::Kind::ALL.len());
    let reader = world.reader();
    let shown = reader
        .run(&entity::LIVE_COUNTS_BY_KIND, &Args::new())
        .unwrap();
    assert_eq!(reader.answered(), 1);
    assert_eq!(
        shown
            .rows
            .iter()
            .map(|row| row.kind.as_str())
            .collect::<Vec<_>>(),
        [
            "account",
            "document",
            "event",
            "locker_item",
            "note",
            "person",
            "photo",
            "reading",
            "task",
            "touch",
            "txn",
            "workout"
        ],
    );
    let other = reader
        .run(&entity::OTHER_LIVE_COUNTS_BY_KIND, &Args::new())
        .unwrap();
    let mut held: Vec<_> = shown
        .rows
        .into_iter()
        .chain(other.rows)
        .map(|row| (row.kind, row.count))
        .collect();
    held.sort_unstable();
    assert_eq!(held, expected);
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
