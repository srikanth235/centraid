//! A complete People form replaces its child rows only in one command and one Undo.

use crate::common;

use common::world::World;
use serde_json::json;

#[test]
fn person_here_note_creates_a_blank_body_with_explicit_title_and_about_edge() {
    let world = World::new("person-here-note");
    let person = world.ok("person.add", json!({ "title": "Ada" }))["id"]
        .as_str()
        .expect("person id")
        .to_owned();

    let created = world.ok(
        "person.add_note",
        json!({ "id": person, "title": "New note", "body": "" }),
    );
    let note = created["note_id"].as_str().expect("note id").to_owned();
    assert_eq!(
        world.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&note]),
        "New note"
    );
    assert_eq!(
        world.one::<String>("SELECT body FROM note WHERE id = ?1", &[&note]),
        ""
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM edge WHERE from_id = ?1 AND rel = 'about' AND to_id = ?2",
            &[&note, &person]
        ),
        1
    );
    assert!(
        world
            .refused("person.add_note", json!({ "id": person }))
            .contains("Write something first.")
    );
    for input in [
        json!({ "id": person, "text": "legacy" }),
        json!({ "id": person, "title": "Title", "body": "", "text": "ignored" }),
    ] {
        assert_eq!(
            world.refused("person.add_note", input),
            ": Additional properties are not allowed ('text' was unexpected)"
        );
    }
}

#[test]
fn person_save_keeps_removals_staged_and_undo_restores_person_contacts_and_dates() {
    let world = World::new("person-save-one-undo");
    let created = world.ok(
        "person.save",
        json!({
            "create": true,
            "title": "Rhea",
            "role": "Architect",
            "contacts": [{ "kind": "email", "value": "rhea@example.test", "label": "Work" }],
            "dates": [{ "kind": "birthday", "date": "1990-04-12" }]
        }),
    );
    let person = created["id"].as_str().expect("person id").to_owned();
    assert_eq!(created["created_ids"], json!([person]));
    assert_eq!(
        created["created_items"],
        json!([{ "id": person, "expected_rev": 0 }])
    );
    let point = created["contact_ids"][0]
        .as_str()
        .expect("contact point id")
        .to_owned();
    let date = created["date_ids"][0].as_str().expect("date id").to_owned();

    let edited = world.ok(
        "person.save",
        json!({
            "create": false,
            "id": person,
            "expected_rev": 0,
            "title": "Rhea Rao",
            "role": null,
            "contacts": [],
            "dates": []
        }),
    );
    assert_eq!(edited["changed"], json!(true));
    assert_eq!(edited["contact_ids"], json!([]));
    assert_eq!(edited["date_ids"], json!([]));
    let inverse = edited["updated_items"][0].clone();
    assert_eq!(inverse["seq"], inverse["expected_rev"]);
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM contact_point WHERE id = ?1",
            &[&point]
        ),
        0
    );
    assert_eq!(
        world.one::<i64>("SELECT COUNT(*) FROM person_date WHERE id = ?1", &[&date]),
        0
    );
    assert_eq!(
        world.one::<Option<String>>("SELECT role FROM person WHERE id = ?1", &[&person]),
        None
    );

    world.ok("history.restore_many", json!({ "items": [inverse] }));
    assert_eq!(
        world.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&person]),
        "Rhea"
    );
    assert_eq!(
        world.one::<Option<String>>("SELECT role FROM person WHERE id = ?1", &[&person]),
        Some("Architect".to_owned())
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM contact_point WHERE id = ?1",
            &[&point]
        ),
        1
    );
    assert_eq!(
        world.one::<i64>("SELECT COUNT(*) FROM person_date WHERE id = ?1", &[&date]),
        1
    );
}

#[test]
fn person_save_preflights_foreign_child_ids_before_any_write() {
    let world = World::new("person-save-foreign-child");
    let first = world.ok(
        "person.save",
        json!({ "create": true, "title": "First", "contacts": [], "dates": [] }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let second = world.ok(
        "person.save",
        json!({
            "create": true,
            "title": "Second",
            "contacts": [{ "kind": "email", "value": "second@example.test" }],
            "dates": []
        }),
    );
    let point = second["contact_ids"][0].as_str().unwrap().to_owned();
    let refused = world.refused(
        "person.save",
        json!({
            "create": false,
            "id": first,
            "expected_rev": 0,
            "title": "Changed",
            "contacts": [{ "point_id": point, "kind": "email", "value": "second@example.test" }],
            "dates": []
        }),
    );
    assert!(refused.contains("belong"));
    assert_eq!(
        world.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&first]),
        "First"
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM contact_point WHERE id = ?1",
            &[&point]
        ),
        1
    );
}

#[test]
fn person_save_applies_valid_contact_swaps_and_single_date_replacement_atomically() {
    let world = World::new("person-save-valid-replacements");
    let created = world.ok(
        "person.save",
        json!({
            "create": true,
            "title": "Replacement cases",
            "contacts": [
                { "kind": "email", "value": "first@example.test" },
                { "kind": "email", "value": "second@example.test" }
            ],
            "dates": [
                { "kind": "birthday", "date": "1990-04-12" },
                { "kind": "other", "date": "2000-05-06", "label": "Birthday" }
            ]
        }),
    );
    let person = created["id"].as_str().unwrap().to_owned();
    let first = created["contact_ids"][0].as_str().unwrap().to_owned();
    let second = created["contact_ids"][1].as_str().unwrap().to_owned();
    let old_birthday = created["date_ids"][0].as_str().unwrap().to_owned();
    let retained_date = created["date_ids"][1].as_str().unwrap().to_owned();
    world.commit(|tx| {
        tx.connection().execute(
            "UPDATE contact_point SET preferred = 1 WHERE id = ?1",
            [common::bind_param(&first)],
        )?;
        Ok(())
    });
    world.ok(
        "reminder.add",
        json!({ "entity_id": person, "date_id": retained_date, "offset_min": 30 }),
    );
    let expected_rev = world.one::<i64>(
        "SELECT COALESCE(MAX(seq), 0) FROM revision WHERE entity_id = ?1",
        &[&person],
    );

    let saved = world.ok(
        "person.save",
        json!({
            "create": false,
            "id": person,
            "expected_rev": expected_rev,
            "title": "Replacement cases",
            "contacts": [
                { "point_id": first, "kind": "email", "value": "second@example.test" },
                { "point_id": second, "kind": "email", "value": "first@example.test" }
            ],
            "dates": [
                { "date_id": retained_date, "kind": "birthday", "date": "2000-05-06" }
            ]
        }),
    );

    assert_eq!(saved["contact_ids"], json!([first, second]));
    assert_eq!(saved["date_ids"], json!([retained_date]));
    assert_eq!(
        world.one::<String>(
            "SELECT normalized FROM contact_point WHERE id = ?1",
            &[&first]
        ),
        "second@example.test"
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT preferred FROM contact_point WHERE id = ?1",
            &[&first]
        ),
        1
    );
    assert_eq!(
        world.one::<String>(
            "SELECT kind FROM person_date WHERE id = ?1",
            &[&retained_date]
        ),
        "birthday"
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM person_date WHERE id = ?1",
            &[&old_birthday]
        ),
        0
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM reminder WHERE date_id = ?1",
            &[&retained_date]
        ),
        1
    );
}

#[test]
fn command_receipt_has_only_real_settled_state_changes() {
    let world = World::new("person-save-settled-receipt");
    let created = world.run(
        "person.save",
        json!({ "create": true, "title": "Receipt", "contacts": [], "dates": [] }),
    );
    assert_eq!(created.settled_entities.len(), 1);
    assert_eq!(created.settled_entities[0].id, created.output["id"]);
    assert!(created.settled_entities[0].created);
    assert_eq!(created.settled_entities[0].revision_head, 0);

    let id = created.output["id"].as_str().unwrap();
    let edited = world.run(
        "person.save",
        json!({ "create": false, "id": id, "expected_rev": 0, "title": "Receipt updated", "contacts": [], "dates": [] }),
    );
    assert_eq!(edited.settled_entities.len(), 1);
    assert_eq!(edited.settled_entities[0].id, id);
    assert!(!edited.settled_entities[0].created);
    assert_eq!(edited.settled_entities[0].revision_head, 1);

    let unchanged = world.run(
        "person.save",
        json!({ "create": false, "id": id, "expected_rev": 1, "title": "Receipt updated", "contacts": [], "dates": [] }),
    );
    assert!(unchanged.settled_entities.is_empty());
}

#[test]
fn person_save_refuses_a_stale_complete_state_before_replacing_children() {
    let world = World::new("person-save-stale-complete-state");
    let created = world.ok(
        "person.save",
        json!({
            "create": true,
            "title": "Before",
            "contacts": [{ "kind": "email", "value": "before@example.test" }],
            "dates": [{ "kind": "birthday", "date": "1990-04-12" }]
        }),
    );
    let id = created["id"].as_str().unwrap().to_owned();
    let point = created["contact_ids"][0].as_str().unwrap().to_owned();
    let date = created["date_ids"][0].as_str().unwrap().to_owned();
    world.ok(
        "person.edit",
        json!({ "id": id, "expected_rev": 0, "title": "Newer" }),
    );

    let refusal = world.refused(
        "person.save",
        json!({
            "create": false,
            "id": id,
            "expected_rev": 0,
            "title": "Stale full state",
            "contacts": [],
            "dates": []
        }),
    );
    assert!(refusal.contains("changed somewhere else"));
    assert_eq!(
        world.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        "Newer"
    );
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM contact_point WHERE id = ?1",
            &[&point]
        ),
        1
    );
    assert_eq!(
        world.one::<i64>("SELECT COUNT(*) FROM person_date WHERE id = ?1", &[&date]),
        1
    );
}

#[test]
fn person_cadence_is_bounded_before_due_date_arithmetic() {
    let world = World::new("person-cadence-bound");
    let refusal = world.refused(
        "person.add",
        json!({ "title": "Long cadence", "cadence_days": 36501 }),
    );
    assert!(
        !refusal.is_empty(),
        "the schema/precondition must refuse the over-limit cadence"
    );

    let person = world.ok(
        "person.add",
        json!({ "title": "Maximum cadence", "cadence_days": 36500 }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        world.one::<i64>("SELECT cadence_days FROM person WHERE id = ?1", &[&person]),
        36500
    );
}
