//! THE MEMBER'S FIRST ITEM (`first_item_at`): the earliest row they made or imported. The starter
//! notes are not theirs and nor is the founding person, so a founded vault with only those has no
//! first item; the first note they write is it, at that note's time.

mod common;

use centraid_vault::Principal;
use centraid_vault::commands::{Command, CommandStatus, Registry};
use centraid_vault::first_item::first_item_at;
use common::{Scratch, add_person, insert_note, self_person};
use serde_json::json;

const STARTERS: [&str; 2] = ["This note is yours", "Link with [["];

fn create_starter(scratch: &Scratch, title: &str) -> String {
    let registry = Registry::with_system_commands().expect("a command registry");
    let outcome = scratch
        .vault
        .execute(
            &registry,
            &Principal::owner("founding"),
            &Command::teaching_starter_note(json!({"title": title, "body": "Teaching"})),
        )
        .expect("starter command executes");
    assert_eq!(outcome.status, CommandStatus::Executed);
    outcome.output["id"]
        .as_str()
        .expect("starter id")
        .to_owned()
}

#[test]
fn starters_and_the_founding_person_alone_are_no_first_item() {
    let scratch = Scratch::founded("first-item-starters").expect("a founded vault");
    assert!(
        self_person(&scratch.vault).is_ok(),
        "the founding person exists"
    );
    assert_eq!(
        first_item_at(&scratch.vault, &STARTERS),
        None,
        "founded, nothing else"
    );
    for title in STARTERS {
        create_starter(&scratch, title);
    }
    assert_eq!(
        first_item_at(&scratch.vault, &STARTERS),
        None,
        "the starters are not the member's"
    );
}

#[test]
fn the_first_note_is_the_first_item_at_the_notes_time() {
    let scratch = Scratch::founded("first-item-note").expect("a founded vault");
    for title in STARTERS {
        create_starter(&scratch, title);
    }
    scratch.clock.advance_days(3);
    let written = scratch.vault.clock().now_text();
    insert_note(&scratch.vault, "Groceries").expect("the member's note");
    scratch.clock.advance_days(2);
    insert_note(&scratch.vault, "A later note").expect("a later note");
    assert_eq!(
        first_item_at(&scratch.vault, &STARTERS),
        Some(written),
        "the earliest of the member's own rows, not the starters' or a later note's"
    );
}

#[test]
fn member_note_with_a_teaching_title_counts_but_no_op_starter_save_does_not() {
    let scratch = Scratch::founded("first-item-starter-provenance").expect("a founded vault");
    let starter = create_starter(&scratch, "This note is yours");
    let registry = Registry::with_system_commands().expect("a command registry");
    let member = scratch.vault.ids().next();
    let now = scratch.vault.clock().now_text();
    scratch
        .vault
        .commit(|tx| {
            tx.insert_entity(
                &member,
                centraid_vault::model::Kind::Note,
                "This note is yours",
                &now,
            )?;
            tx.connection().execute(
                "INSERT INTO note (id, body) VALUES (?1, 'Teaching')",
                [&member],
            )?;
            Ok(())
        })
        .expect("a member note with the same title");
    assert_eq!(
        first_item_at(&scratch.vault, &STARTERS),
        Some(now.clone()),
        "the member's same-title note is not mistaken for a starter"
    );

    let no_op = scratch
        .vault
        .execute(
            &registry,
            &Principal::owner("founding"),
            &Command::new(
                "note.edit",
                json!({"id": starter.as_str(), "body": "Teaching"}),
            ),
        )
        .expect("no-op starter save");
    assert_eq!(no_op.status, CommandStatus::Executed);
    let no_op_title = scratch
        .vault
        .execute(
            &registry,
            &Principal::owner("founding"),
            &Command::new(
                "entity.retitle",
                json!({"id": starter.as_str(), "title": "This note is yours"}),
            ),
        )
        .expect("no-op generic title save");
    assert_eq!(no_op_title.status, CommandStatus::Executed);
    assert!(
        scratch
            .vault
            .commit(|tx| {
                tx.connection().execute(
                    "UPDATE note SET teaching_starter = 2 WHERE id = ?1",
                    [&starter],
                )?;
                Ok(())
            })
            .is_err(),
        "the marker column rejects values outside its closed vocabulary"
    );
    let marker: i64 = scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT teaching_starter FROM note WHERE id = ?1",
                [&starter],
                |row| row.get(0),
            )?)
        })
        .expect("read starter marker");
    assert_eq!(marker, 1, "no-op save retains starter provenance");
}

#[test]
fn generic_retitle_of_a_teaching_note_clears_provenance_only_when_changed() {
    let scratch = Scratch::founded("first-item-retitled-starter").expect("a founded vault");
    let starter = create_starter(&scratch, "This note is yours");
    let registry = Registry::with_system_commands().expect("a command registry");
    scratch.clock.advance_days(2);
    let edited_at = scratch.vault.clock().now_text();
    let renamed = scratch
        .vault
        .execute(
            &registry,
            &Principal::owner("founding"),
            &Command::new(
                "entity.retitle",
                json!({"id": starter.as_str(), "title": "A member's title"}),
            ),
        )
        .expect("generic retitle executes");
    assert_eq!(renamed.status, CommandStatus::Executed);
    assert_eq!(
        first_item_at(&scratch.vault, &STARTERS),
        Some(edited_at),
        "the first-item time reflects the title edit, not the starter's founding date"
    );
}

#[test]
fn changed_tag_and_flag_end_teaching_provenance_and_undo_restores_it() {
    let scratch = Scratch::founded("first-item-starter-metadata").expect("a founded vault");
    let registry = Registry::with_system_commands().expect("a command registry");
    let member = Principal::owner("founding");
    let tag_starter = create_starter(&scratch, "This note is yours");
    scratch.clock.advance_days(1);
    let tagged_at = scratch.vault.clock().now_text();
    let tagged = scratch
        .vault
        .execute(
            &registry,
            &member,
            &Command::new("tag.add", json!({"id": tag_starter, "label": "Reading"})),
        )
        .expect("tagging the note executes");
    assert_eq!(tagged.status, CommandStatus::Executed);
    assert_eq!(first_item_at(&scratch.vault, &STARTERS), Some(tagged_at));
    let marker: i64 = scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT teaching_starter FROM note WHERE id = ?1",
                [&tag_starter],
                |row| row.get(0),
            )?)
        })
        .expect("read marker after tag");
    assert_eq!(marker, 0);

    let undone = scratch
        .vault
        .execute(
            &registry,
            &member,
            &Command::new("history.undo", json!({"id": tag_starter})),
        )
        .expect("undo the metadata save");
    assert_eq!(undone.status, CommandStatus::Executed);
    let marker: i64 = scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT teaching_starter FROM note WHERE id = ?1",
                [&tag_starter],
                |row| row.get(0),
            )?)
        })
        .expect("read marker after undo");
    assert_eq!(
        marker, 1,
        "Undo restores the marker with the earlier note state"
    );
    assert_eq!(first_item_at(&scratch.vault, &STARTERS), None);

    let flag_starter = create_starter(&scratch, "Link with [[");
    let flag = scratch
        .vault
        .execute(
            &registry,
            &member,
            &Command::new("flag.set", json!({"id": flag_starter, "flag": "starred"})),
        )
        .expect("star the note");
    assert_eq!(flag.status, CommandStatus::Executed);
    let marker: i64 = scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT teaching_starter FROM note WHERE id = ?1",
                [&flag_starter],
                |row| row.get(0),
            )?)
        })
        .expect("read marker after flag");
    assert_eq!(marker, 0, "a real flag change counts as a saved change");
}

#[test]
fn a_real_edit_to_a_starter_becomes_the_members_first_item_at_edit_time() {
    let scratch = Scratch::founded("first-item-edited-starter").expect("a founded vault");
    let starter = create_starter(&scratch, "This note is yours");
    let registry = Registry::with_system_commands().expect("a command registry");
    assert_eq!(first_item_at(&scratch.vault, &STARTERS), None);

    let forged = scratch
        .vault
        .execute(
            &registry,
            &Principal::owner("founding"),
            &Command::new(
                "note.create",
                json!({"title": "Ordinary", "teaching_starter": true}),
            ),
        )
        .expect("forged JSON command returns refusal");
    assert_eq!(forged.status, CommandStatus::Failed);

    scratch.clock.advance_days(4);
    let edited_at = scratch.vault.clock().now_text();
    let edit = scratch
        .vault
        .execute(
            &registry,
            &Principal::owner("founding"),
            &Command::new("note.edit", json!({"id": starter, "body": "Member's edit"})),
        )
        .expect("real edit executes");
    assert_eq!(edit.status, CommandStatus::Executed);
    assert_eq!(
        first_item_at(&scratch.vault, &STARTERS),
        Some(edited_at),
        "the member's first-item time is the saved edit, not the starter's birth"
    );
}

#[test]
fn a_second_person_counts_and_the_founding_one_does_not() {
    let scratch = Scratch::founded("first-item-person").expect("a founded vault");
    scratch.clock.advance_days(1);
    let at = scratch.vault.clock().now_text();
    let id = scratch.vault.ids().next();
    scratch
        .vault
        .commit(|tx| {
            tx.set_producer("test.add_person");
            add_person(tx, &id, "Dana Reyes", &at)
        })
        .expect("a second person");
    assert_eq!(first_item_at(&scratch.vault, &STARTERS), Some(at));
}

/// A kind only an import or a workout makes still counts: Home leaves day zero for it, so the first
/// item must exist for the pair prompt.
#[test]
fn a_workout_alone_is_a_first_item() {
    use centraid_vault::model::Kind;
    let scratch = Scratch::founded("first-item-activity").expect("a founded vault");
    scratch.clock.advance_days(1);
    let at = scratch.vault.clock().now_text();
    let id = scratch.vault.ids().next();
    scratch
        .vault
        .commit(|tx| {
            tx.set_producer("test.activity");
            tx.insert_entity(&id, Kind::Workout, "Morning run", &at)
        })
        .expect("a workout");
    assert_eq!(first_item_at(&scratch.vault, &STARTERS), Some(at));
}

/// The starter tasks older vaults were founded with are starters, as the notes are.
#[test]
fn the_retired_starter_tasks_are_no_first_item() {
    use centraid_vault::model::Kind;
    let scratch = Scratch::founded("first-item-old-tasks").expect("a founded vault");
    let titles = [
        "Tap the circle to finish me",
        "Open me to add a date, a tag or a subtask",
    ];
    let all: Vec<&str> = STARTERS.iter().chain(titles.iter()).copied().collect();
    let now = scratch.vault.clock().now_text();
    for title in titles {
        let id = scratch.vault.ids().next();
        scratch
            .vault
            .commit(|tx| {
                tx.set_producer("test.old_task");
                tx.insert_entity(&id, Kind::Task, title, &now)
            })
            .expect("an old starter task");
    }
    assert_eq!(first_item_at(&scratch.vault, &all), None);
}
