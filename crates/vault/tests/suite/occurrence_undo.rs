//! A one-day event edit carries the exact state it replaces, so Undo and redo are guarded against
//! another editor changing that occurrence while the series revision remains unchanged.

use crate::common;

use centraid_vault::model::Kind;
use centraid_vault::{CommandOutcome, CommandStatus};
use common::world::World;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

const KEY: &str = "2026-03-09T09:00:00";

fn absent() -> Value {
    json!({
        "exists": false,
        "series_timing": null,
        "cancelled": null,
        "starts": null,
        "ends": null,
        "timing": null,
        "zone": null,
        "title": null,
        "description": null,
        "url": null,
        "conference_url": null,
        "location": null,
        "lat": null,
        "lon": null,
        "place_id": null
    })
}

fn current(w: &World, id: &str) -> Value {
    w.vault()
        .read(|connection| {
            Ok(connection
                .query_row(
                    "SELECT (SELECT timing FROM event WHERE id = series_id) AS series_timing, cancelled, starts, ends, timing, zone, title,
                            description, url, conference_url, location, lat, lon, place_id
                       FROM occurrence WHERE series_id = ?1 AND original_start = ?2",
                    rusqlite::params![common::bind_param(id), common::bind_param(KEY)],
                    |row| {
                        Ok(json!({
                            "exists": true,
                            "series_timing": row.get::<_, String>(0)?,
                            "cancelled": row.get::<_, bool>(1)?,
                            "starts": row.get::<_, Option<String>>(2)?,
                            "ends": row.get::<_, Option<String>>(3)?,
                            "timing": row.get::<_, Option<String>>(4)?,
                            "zone": row.get::<_, Option<String>>(5)?,
                            "title": row.get::<_, Option<String>>(6)?,
                            "description": row.get::<_, Option<String>>(7)?,
                            "url": row.get::<_, Option<String>>(8)?,
                            "conference_url": row.get::<_, Option<String>>(9)?,
                            "location": row.get::<_, Option<String>>(10)?,
                            "lat": row.get::<_, Option<f64>>(11)?,
                            "lon": row.get::<_, Option<f64>>(12)?,
                            "place_id": common::column::<Option<String>>(row, 13)?
                        }))
                    },
                )
                .optional()?)
        })
        .expect("the occurrence row is readable")
        .unwrap_or_else(absent)
}

fn edit(
    w: &World,
    id: &str,
    expected_rev: i64,
    expected_current: Value,
    changes: Value,
) -> CommandOutcome {
    let mut input = json!({
        "id": id,
        "original_start": KEY,
        "action": "override",
        "expected_rev": expected_rev,
        "expected_current": expected_current
    });
    for (key, value) in changes.as_object().expect("change fields form an object") {
        input[key] = value.clone();
    }
    w.run("event.edit_occurrence", input)
}

fn carry_metadata(snapshot: &Value, changes: &mut Value) {
    for field in [
        "title",
        "description",
        "url",
        "conference_url",
        "location",
        "lat",
        "lon",
        "place_id",
        "timing",
        "zone",
    ] {
        if let Some(value) = snapshot.get(field).filter(|value| !value.is_null()) {
            changes[field] = value.clone();
        }
    }
}

#[test]
fn occurrence_edits_guard_forward_save_and_round_trip_exact_undo_and_redo() {
    let w = World::new("occurrence_undo");
    let id = w.ok(
        "event.propose",
        json!({
            "title": "Standup",
            "starts": "2026-03-02T09:00",
            "ends": "2026-03-02T09:30",
            "zone": "Europe/Paris",
            "rule": "FREQ=WEEKLY"
        }),
    )["id"]
        .as_str()
        .expect("the series has an ID")
        .to_owned();
    let place = w.made(Kind::Place, "Meeting room");
    let absent_before = absent();

    // Empty strings are own values; the absent/inherited timing, end, and relationship fields
    // remain NULL in storage and in the expected-current snapshot.
    let created = edit(
        &w,
        &id,
        0,
        absent_before.clone(),
        json!({
            "starts": "2026-03-09T10:00",
            "ends": "2026-03-09T10:30",
            "timing": "floating",
            "title": "",
            "description": "",
            "url": "",
            "location": "Room 4",
            "place_id": place
        }),
    );
    assert_eq!(
        created.status,
        CommandStatus::Executed,
        "{:?}",
        created.reason
    );
    let created = created.output;
    let first_state = current(&w, &id);
    assert_eq!(first_state["exists"], true);
    assert_eq!(first_state["title"], "");
    assert_eq!(first_state["description"], "");
    assert_eq!(first_state["url"], "");
    assert_eq!(first_state["timing"], "floating");
    assert_eq!(first_state["ends"], "2026-03-09T10:30");
    assert_eq!(created["replaced"]["action"], "restore");
    assert_eq!(created["replaced"]["expected_current"], first_state);
    assert_eq!(created["replaced"]["expected_rev"], created["rev"]);

    // A second editor that read the same absent day cannot overwrite the now-present one.
    let stale = edit(
        &w,
        &id,
        created["rev"].as_i64().expect("the new revision"),
        absent_before,
        json!({ "starts": "2026-03-09T12:00", "title": "stale" }),
    );
    assert_eq!(stale.status, CommandStatus::Failed);
    assert_eq!(
        stale.predicate.as_deref(),
        Some("occurrence_matches_expected_current")
    );
    assert!(stale.tables.is_empty());
    assert_eq!(current(&w, &id), first_state);

    // The creation inverse removes the row, and its receipt replays the exact prior values.
    let removed = w.run("event.edit_occurrence", created["replaced"].clone());
    assert_eq!(
        removed.status,
        CommandStatus::Executed,
        "{:?}",
        removed.reason
    );
    assert_eq!(current(&w, &id), absent());
    assert_eq!(removed.output["replaced"]["action"], "override");
    assert_eq!(removed.output["replaced"]["title"], "");
    assert_eq!(removed.output["replaced"]["description"], "");
    assert_eq!(removed.output["replaced"]["url"], "");
    assert_eq!(removed.output["replaced"]["expected_current"], absent());
    let restored = w.run("event.edit_occurrence", removed.output["replaced"].clone());
    assert_eq!(
        restored.status,
        CommandStatus::Executed,
        "{:?}",
        restored.reason
    );
    assert_eq!(current(&w, &id), first_state);

    // A time-only edit carries unchanged own metadata forward. Empty strings remain own values;
    // SQL NULL fields stay inherited.
    let mut time_only = json!({
        "starts": "2026-03-09T11:00",
        "ends": "2026-03-09T11:30"
    });
    carry_metadata(&first_state, &mut time_only);
    let replaced = edit(
        &w,
        &id,
        restored.output["rev"].as_i64().expect("current revision"),
        first_state.clone(),
        time_only,
    );
    assert_eq!(
        replaced.status,
        CommandStatus::Executed,
        "{:?}",
        replaced.reason
    );
    let replaced = replaced.output;
    let second_state = current(&w, &id);
    for field in ["title", "description", "url", "location", "place_id"] {
        assert_eq!(
            second_state[field], first_state[field],
            "{field} survives a time-only edit"
        );
    }
    assert_eq!(replaced["replaced"]["expected_current"], second_state);
    assert_eq!(replaced["replaced"]["title"], "");
    assert_eq!(replaced["replaced"]["description"], "");
    assert_eq!(replaced["replaced"]["url"], "");

    let undone = w.run("event.edit_occurrence", replaced["replaced"].clone());
    assert_eq!(
        undone.status,
        CommandStatus::Executed,
        "{:?}",
        undone.reason
    );
    assert_eq!(current(&w, &id), first_state);

    // Explicit null clears every override back to its inherited series value. Undo restores the
    // saved text/time state; the redo receipt then carries explicit nulls so it cannot fall back
    // to the forward values. Replaying it twice is refused by its exact state guard.
    let cleared = edit(
        &w,
        &id,
        undone.output["rev"].as_i64().expect("current revision"),
        first_state.clone(),
        json!({
            "starts": null,
            "ends": null,
            "timing": null,
            "zone": null,
            "title": null,
            "description": null,
            "url": null,
            "location": null,
            "place_id": null
        }),
    );
    assert_eq!(
        cleared.status,
        CommandStatus::Executed,
        "{:?}",
        cleared.reason
    );
    let cleared = cleared.output;
    let cleared_state = current(&w, &id);
    for field in [
        "starts",
        "ends",
        "timing",
        "zone",
        "title",
        "description",
        "url",
        "location",
        "place_id",
    ] {
        assert_eq!(cleared_state[field], Value::Null, "{field} is inherited");
    }
    let undo_clear = w.run("event.edit_occurrence", cleared["replaced"].clone());
    assert_eq!(
        undo_clear.status,
        CommandStatus::Executed,
        "{:?}",
        undo_clear.reason
    );
    assert_eq!(current(&w, &id), first_state);
    let redo_clear = undo_clear.output["replaced"].clone();
    for field in [
        "starts",
        "ends",
        "timing",
        "zone",
        "title",
        "description",
        "url",
        "location",
        "place_id",
    ] {
        assert_eq!(
            redo_clear[field],
            Value::Null,
            "{field} null survives in receipt"
        );
    }
    let redone = w.run("event.edit_occurrence", redo_clear.clone());
    assert_eq!(
        redone.status,
        CommandStatus::Executed,
        "{:?}",
        redone.reason
    );
    assert_eq!(current(&w, &id), cleared_state);
    let stale_redo = w.run("event.edit_occurrence", redo_clear.clone());
    assert_eq!(stale_redo.status, CommandStatus::Failed);
    assert_eq!(
        stale_redo.predicate.as_deref(),
        Some("stale_revision")
    );
    assert!(stale_redo.tables.is_empty());
    let mut current_rev_redo = redo_clear;
    current_rev_redo["expected_rev"] = redone.output["rev"].clone();
    let mismatch_redo = w.run("event.edit_occurrence", current_rev_redo);
    assert_eq!(mismatch_redo.status, CommandStatus::Failed);
    assert_eq!(
        mismatch_redo.predicate.as_deref(),
        Some("occurrence_matches_expected_current")
    );
    assert!(mismatch_redo.tables.is_empty());
    assert_eq!(current(&w, &id), cleared_state);
}

#[test]
fn undo_of_a_cancelled_occurrence_restores_its_own_metadata() {
    let w = World::new("occurrence_cancelled_metadata_undo");
    let event = w.ok(
        "event.propose",
        json!({
            "title": "Standup",
            "starts": "2026-03-02T09:00",
            "ends": "2026-03-02T09:30",
            "zone": "Europe/Paris",
            "rule": "FREQ=WEEKLY"
        }),
    );
    let id = event["id"].as_str().expect("the series has an ID");
    let place = w.made(Kind::Place, "Meeting room");
    w.commit(|tx| {
        tx.connection().execute(
            "INSERT INTO occurrence (series_id, original_start, cancelled,
                                     starts, ends, timing, zone, title, description, url,
                                     location, place_id)
             VALUES (?1, ?2, 1, '2026-03-09T10:00:00.000Z',
                     '2026-03-09T10:30:00.000Z', 'zoned', 'Europe/Paris',
                     'Day title', '', 'https://example.test/day', '  Room 4  ', ?3)",
            rusqlite::params![
                common::bind_param(id),
                common::bind_param(KEY),
                common::bind_param(&place)
            ],
        )?;
        Ok(())
    });
    let revision = w.one::<i64>(
        "SELECT coalesce(max(seq), 0) FROM revision WHERE entity_id = ?1",
        &[id],
    );
    let before = current(&w, id);
    assert_eq!(before["cancelled"], true);
    assert_eq!(before["title"], "Day title");
    assert_eq!(before["description"], "");
    assert_eq!(before["place_id"], place);
    assert_eq!(before["location"], "  Room 4  ");

    let changed = w.run(
        "event.edit_occurrence",
        json!({
            "id": id,
            "original_start": KEY,
            "action": "override",
            "expected_rev": revision,
            "expected_current": before,
            "starts": "2026-03-09T11:00:00.000Z",
            "ends": "2026-03-09T11:30:00.000Z",
            "timing": "zoned",
            "zone": "Europe/Paris",
            "title": "Day title",
            "description": "",
            "url": "https://example.test/day",
            "location": "Room 4",
            "place_id": place
        }),
    );
    assert_eq!(
        changed.status,
        CommandStatus::Executed,
        "{:?}",
        changed.reason
    );
    let after = current(&w, id);
    assert_eq!(after["cancelled"], false);
    let undo = changed.output["replaced"].clone();
    assert_eq!(undo["action"], "skip");
    assert_eq!(undo["expected_current"], after);
    for field in [
        "starts",
        "ends",
        "timing",
        "zone",
        "title",
        "description",
        "url",
        "location",
        "place_id",
    ] {
        assert_eq!(undo[field], before[field], "Undo carries cancelled {field}");
    }

    let undone = w.run("event.edit_occurrence", undo);
    assert_eq!(
        undone.status,
        CommandStatus::Executed,
        "{:?}",
        undone.reason
    );
    assert_eq!(current(&w, id), before);
    assert_eq!(undone.output["replaced"]["action"], "override");
    assert_eq!(undone.output["replaced"]["expected_current"], before);

    let redone = w.run("event.edit_occurrence", undone.output["replaced"].clone());
    assert_eq!(
        redone.status,
        CommandStatus::Executed,
        "{:?}",
        redone.reason
    );
    assert_eq!(current(&w, id), after);

    // The same exact replay path is needed for a non-cancelled row too: ordinary member input
    // normalizes a changed location, but Undo must put back the exact stored bytes.
    w.commit(|tx| {
        tx.connection().execute(
            "UPDATE occurrence SET location = '  Side room  '
             WHERE series_id = ?1 AND original_start = ?2",
            rusqlite::params![common::bind_param(id), common::bind_param(KEY)],
        )?;
        Ok(())
    });
    let raw_location_rev = w.one::<i64>(
        "SELECT coalesce(max(seq), 0) FROM revision WHERE entity_id = ?1",
        &[id],
    );
    let before_location_edit = current(&w, id);
    assert_eq!(before_location_edit["location"], "  Side room  ");
    let location_edit = w.run(
        "event.edit_occurrence",
        json!({
            "id": id,
            "original_start": KEY,
            "action": "override",
            "expected_rev": raw_location_rev,
            "expected_current": before_location_edit,
            "starts": after["starts"],
            "ends": after["ends"],
            "timing": after["timing"],
            "zone": after["zone"],
            "title": after["title"],
            "description": after["description"],
            "url": after["url"],
            "location": before_location_edit["location"],
            "place_id": after["place_id"]
        }),
    );
    assert_eq!(location_edit.status, CommandStatus::Executed);
    assert_eq!(current(&w, id)["location"], "Side room");
    assert_eq!(location_edit.output["replaced"]["preserve_exact"], true);
    let restored = w.run(
        "event.edit_occurrence",
        location_edit.output["replaced"].clone(),
    );
    assert_eq!(
        restored.status,
        CommandStatus::Executed,
        "{:?}",
        restored.reason
    );
    assert_eq!(current(&w, id), before_location_edit);

    let unguarded_replay = w.run(
        "event.edit_occurrence",
        json!({
            "id": id,
            "original_start": KEY,
            "action": "override",
            "preserve_exact": true,
            "expected_rev": restored.output["rev"],
            "starts": before_location_edit["starts"]
        }),
    );
    assert_eq!(unguarded_replay.status, CommandStatus::Failed);
    assert_eq!(
        unguarded_replay.predicate.as_deref(),
        Some("occurrence_matches_expected_current")
    );
    assert!(unguarded_replay.tables.is_empty());
    assert_eq!(current(&w, id), before_location_edit);

    let unversioned_replay = w.run(
        "event.edit_occurrence",
        json!({
            "id": id,
            "original_start": KEY,
            "action": "override",
            "preserve_exact": true,
            "expected_current": before_location_edit,
            "starts": before_location_edit["starts"]
        }),
    );
    assert_eq!(unversioned_replay.status, CommandStatus::Failed);
    assert_eq!(
        unversioned_replay.predicate.as_deref(),
        Some("occurrence_matches_expected_current")
    );
    assert!(unversioned_replay.tables.is_empty());
    assert_eq!(current(&w, id), before_location_edit);
}
