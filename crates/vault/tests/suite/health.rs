//! Health on the v0 tables (#1214): workouts, readings and daily totals, the health store followed
//! into both kinds, and what each read answers. The rules the database holds for these tables are
//! in `schema_rules.rs`; the earlier workout, measurement and CSV tests are rewritten here.

use crate::common;

use centraid_vault::commands::follow::differences;
use centraid_vault::commands::measurement::{self, Units};
use centraid_vault::commands::{reading, workout};
use centraid_vault::value::Value;
use centraid_vault::views::query::{
    self, Aggregate, Bind, Boundary, Filter, Predicate, Stamp, Window,
};
use common::world::World;
use rusqlite::OptionalExtension as _;
use serde_json::{Value as Json, json};

fn id_of(output: &Json, key: &str) -> String {
    output[key].as_str().expect("an id").to_owned()
}

fn person(w: &World, title: &str) -> String {
    id_of(&w.ok("person.add", json!({ "title": title })), "id")
}

fn owner(w: &World) -> String {
    w.one("SELECT self_id FROM vault", &[])
}

/// What these tests ask of a world beyond `common::world::World`.
trait Ask {
    fn count(&self, sql: &str) -> i64;
    fn count_where(&self, sql: &str, param: &str) -> i64;
    fn maybe<T: rusqlite::types::FromSql>(&self, sql: &str, params: &[&str]) -> Option<T>;
    fn raw_result(&self, sql: &str) -> Result<(), String>;
    fn try_run(&self, name: &str, input: Json) -> Result<centraid_vault::CommandOutcome, String>;
}

impl Ask for World {
    fn count(&self, sql: &str) -> i64 {
        self.one(sql, &[])
    }
    fn count_where(&self, sql: &str, param: &str) -> i64 {
        if param.is_empty() {
            self.one(sql, &[])
        } else {
            self.one(sql, &[param])
        }
    }
    fn maybe<T: rusqlite::types::FromSql>(&self, sql: &str, params: &[&str]) -> Option<T> {
        self.vault()
            .read(|c| {
                Ok(c.query_row(
                    sql,
                    rusqlite::params_from_iter(params.iter().map(|v| common::bind_param(v))),
                    common::first_column::<Option<T>>,
                )
                .optional()?
                .flatten())
            })
            .expect("a read")
    }
    fn raw_result(&self, sql: &str) -> Result<(), String> {
        self.vault()
            .commit(|tx| {
                tx.connection().execute_batch(sql)?;
                Ok(())
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    fn try_run(&self, name: &str, input: Json) -> Result<centraid_vault::CommandOutcome, String> {
        self.scratch.clock.advance_ms(1_000);
        self.vault()
            .execute(
                &self.registry,
                &centraid_vault::Principal::owner("phone"),
                &centraid_vault::Command::new(name, input),
            )
            .map_err(|error| error.to_string())
    }
}

fn plan(w: &World, sql: &str) -> String {
    w.vault()
        .explain_query_plan(
            sql,
            &[
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
            ],
        )
        .expect("a plan")
        .join(" | ")
}

fn assert_walks(plan: &str, index: &str) {
    assert!(plan.contains(index), "{index} not in {plan}");
    assert!(!plan.contains("TEMP B-TREE"), "sorts after reading: {plan}");
    assert!(
        !plan
            .split(" | ")
            .any(|step| step.starts_with("SCAN") && !step.contains("USING")),
        "a table scan: {plan}"
    );
}

// ---------------------------------------------------------------------------------------------
// 1. Workouts
// ---------------------------------------------------------------------------------------------

#[test]
fn a_member_names_a_new_kind_and_deletes_it_while_no_workout_uses_it() {
    let w = World::new("health_kind_add");
    let kind = id_of(
        &w.ok("workout_kind.add", json!({ "title": "  Aqua   fit " })),
        "id",
    );
    assert_eq!(
        w.strings("SELECT key FROM grouping WHERE id = ?1", &[&kind]),
        vec!["aqua fit".to_owned()]
    );
    assert!(
        w.refused("workout_kind.add", json!({ "title": "AQUA FIT" }))
            .contains("There’s already a workout kind with that name.")
    );
    assert!(
        w.refused("workout_kind.add", json!({ "title": "  " }))
            .contains("A workout kind needs a name.")
    );
    let id = id_of(
        &w.ok(
            "workout.add",
            json!({ "kind": "aqua fit", "starts": "2026-03-04" }),
        ),
        "id",
    );
    w.ok("entity.trash", json!({ "id": id }));
    w.refused("entity.purge", json!({ "id": kind }));
    w.ok("entity.purge", json!({ "id": id }));
    w.ok("entity.purge", json!({ "id": kind }));
}

#[test]
fn a_member_logs_a_workout_with_its_kind_place_notes_and_people_and_changes_it() {
    let w = World::new("health_workout");
    let ada = person(&w, "Ada");
    let bo = person(&w, "Bo");
    let park = w.mint();
    w.commit(|tx| {
        tx.insert_entity(
            &park,
            centraid_vault::model::Kind::Place,
            "The park",
            "2026-03-01T09:00:00.000Z",
        )?;
        tx.connection().execute(
            "INSERT INTO place (id) VALUES (?1)",
            [centraid_vault::id::parse_id_bytes(&park)?],
        )?;
        Ok(())
    });
    let id = id_of(
        &w.ok(
            "workout.add",
            json!({
                "kind": "run", "starts": "2026-03-04", "moving_s": 1_800, "distance_m": 5_000,
                "place_id": park, "notes": "felt good", "people": [ada]
            }),
        ),
        "workout_id",
    );
    // the raw rows: an entity of its own kind, a kind row, the kind of workout a concept, no source
    assert_eq!(
        w.one::<String>(
            "SELECT e.kind || '|' || e.title || '|' || (SELECT kind || ':' || key FROM grouping WHERE id=k.type_id) || '|' || k.type_kind || '|' || strftime('%Y-%m-%dT%H:%M:%fZ',k.starts/1000.0,'unixepoch')
                    || '|' || hex(k.place_id) || '|' || k.notes || '|' || k.moving_s || '|' || k.distance_m
               FROM entity e JOIN activity k ON k.id = e.id WHERE e.id = ?1",
            &[&id]
        ),
        format!("workout|Run|workout_kind:run|workout_kind|2026-03-04T00:00:00.000Z|{}|felt good|1800|5000.0", common::hex_id(&park))
    );
    assert_eq!(
        w.count(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('touch', 'workout', 'type_kind')"
        ),
        0
    );
    assert_eq!(
        w.strings(
            "SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'with'",
            &[&id]
        ),
        vec![ada.clone()]
    );
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM source WHERE entity_id = ?1", &id),
        0
    );
    // an edit changes figures, the title, the people and clears what is null
    w.ok(
        "workout.edit",
        json!({"id": id, "title": "Morning run", "distance_m": 5_500, "moving_s": null,
               "people": [bo], "notes": null, "kind": "pilates"}),
    );
    assert_eq!(
        w.one::<String>(
            "SELECT e.title || '|' || k.distance_m || '|' || ifnull(k.moving_s, 'none') || '|' || ifnull(k.notes, 'none')
                    || '|' || (SELECT kind || ':' || key FROM grouping WHERE id=k.type_id)
               FROM entity e JOIN activity k ON k.id = e.id WHERE e.id = ?1",
            &[&id]
        ),
        "Morning run|5500.0|none|none|workout_kind:pilates"
    );
    assert_eq!(
        w.strings(
            "SELECT to_id FROM edge WHERE from_id = ?1 AND rel = 'with'",
            &[&id]
        ),
        vec![bo.clone()]
    );
    // refusals in words
    assert!(
        w.refused(
            "workout.add",
            json!({"starts": "2026-03-04T08:00:00Z", "ends": "2026-03-04T07:00:00Z"})
        )
        .contains("A workout can’t end before it starts.")
    );
    assert!(
        w.refused("workout.add", json!({"starts": "last tuesday"}))
            .contains("is not a day or an instant")
    );
    assert!(
        w.refused(
            "workout.add",
            json!({"starts": "2026-03-04", "place_id": ada})
        )
        .contains("not a place")
    );
    assert!(
        w.refused(
            "workout.add",
            json!({"starts": "2026-03-04", "people": [park]})
        )
        .contains("not a person")
    );
    let long = "x".repeat(workout::NOTES_BUDGET_BYTES + 1);
    assert!(
        w.refused(
            "workout.add",
            json!({"starts": "2026-03-04", "notes": long})
        )
        .contains("Those notes are too long. Shorten them and try again.")
    );
    // the shared verbs: trash, restore, delete forever
    w.ok("entity.trash", json!({"id": id}));
    assert!(
        w.refused("workout.edit", json!({"id": id, "title": "x"}))
            .contains("Restore “Morning run” from Trash first.")
    );
    w.ok("entity.restore", json!({"id": id}));
    w.ok("entity.trash", json!({"id": id}));
    w.ok("entity.purge", json!({"id": id}));
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM activity WHERE id = ?1", &id),
        0
    );
}

#[test]
fn whole_measures_take_integer_valued_floats_on_log_and_edit() {
    let w = World::new("health_whole");
    for (moving, heart) in [(json!(1800), json!(142)), (json!(1800.0), json!(142.0))] {
        let id = id_of(
            &w.ok("workout.add", json!({"kind": "run", "starts": "2026-03-04", "moving_s": moving, "heart_bpm": heart})),
            "workout_id",
        );
        let read = |id: &str| -> (Option<i64>, Option<i64>) {
            (
                w.maybe("SELECT moving_s FROM activity WHERE id = ?1", &[id]),
                w.maybe("SELECT heart_bpm FROM activity WHERE id = ?1", &[id]),
            )
        };
        assert_eq!(read(&id), (Some(1800), Some(142)));
        w.ok(
            "workout.edit",
            json!({"id": id, "moving_s": 1900, "heart_bpm": 150}),
        );
        assert_eq!(read(&id), (Some(1900), Some(150)));
        w.ok("workout.edit", json!({"id": id, "heart_bpm": null}));
        assert_eq!(read(&id), (Some(1900), None));
    }
}

#[test]
fn matching_custom_activity_kinds_stay_in_their_own_namespaces() {
    let w = World::new("activity_kind_namespaces");
    let ada = person(&w, "Ada");
    let mut ids = Vec::new();
    for kind in ["workout", "touch"] {
        let result = w.ok(
            &format!("{kind}.add"),
            json!({
                "kind": "Dance class", "starts": "2026-03-04T08:00:00Z", "people": [&ada]
            }),
        );
        let id = id_of(&result, "id");
        let check = |label: &str| {
            let stored = w.one::<String>(
                "SELECT a.kind || '|' || k.kind || '|' || k.title FROM activity a JOIN entity k ON k.id=a.type_id WHERE a.id=?1",
                &[&id],
            );
            assert_eq!(stored, format!("{kind}|{kind}_kind|{label}"));
        };
        check("Dance class");
        w.ok(
            &format!("{kind}.edit"),
            json!({"id": id, "kind": "Morning practice"}),
        );
        check("Morning practice");
        ids.push(w.one::<String>("SELECT hex(type_id) FROM activity WHERE id=?1", &[&id]));
    }
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn what_happened_on_a_day_spans_workouts_and_touches_by_an_index_walk() {
    let w = World::new("health_day");
    let ada = person(&w, "Ada");
    w.ok(
        "workout.add",
        json!({"kind": "run", "starts": "2026-03-04T07:00:00Z", "distance_m": 5_300}),
    );
    w.ok(
        "workout.add",
        json!({"kind": "walk", "starts": "2026-03-05T07:00:00Z"}),
    );
    let gone = id_of(
        &w.ok(
            "workout.add",
            json!({"kind": "swim", "starts": "2026-03-04T09:00:00Z"}),
        ),
        "id",
    );
    w.ok("entity.trash", json!({"id": gone}));
    w.ok(
        "touch.add",
        json!({"people": [ada], "kind": "Call", "starts": "2026-03-04T08:00:00Z"}),
    );
    let (from, to) = ("2026-03-04T00:00:00.000Z", "2026-03-05T00:00:00.000Z");
    let day = w
        .vault()
        .read(|c| workout::what_happened(c, from, to, Units::Imperial))
        .expect("a day");
    assert_eq!(day.workouts.len(), 1);
    assert_eq!(day.workouts[0].kind, "Run");
    assert_eq!(day.workouts[0].distance.as_deref(), Some("3.3 mi"));
    assert_eq!(day.touches.len(), 1);
    assert_walks(&plan(&w, workout::ON_DAY_SQL), "activity_by_start");
    assert_walks(&plan(&w, workout::TOUCHES_ON_DAY_SQL), "activity_by_start");
}

// ---------------------------------------------------------------------------------------------
// 2, 3. Readings and their guards
// ---------------------------------------------------------------------------------------------

#[test]
fn a_reading_is_added_edited_trashed_restored_and_deleted_forever() {
    let w = World::new("health_reading");
    let id = id_of(
        &w.ok("measurement.add", json!({"metric": "weight_kg", "at": "2026-03-04T07:00:00Z", "value": 72.4, "context": "fasting"})),
        "id",
    );
    assert_eq!(
        w.one::<String>(
            "SELECT e.kind || '|' || e.title || '|' || hex(r.person_id) || '|' || r.metric || '|' || r.value
                    || '|' || ifnull(r.value2, 'none') || '|' || r.context
               FROM entity e JOIN reading r ON r.id = e.id WHERE e.id = ?1",
            &[&id]
        ),
        format!("reading||{}|weight_kg|72.4|none|fasting", common::hex_id(&owner(&w)))
    );
    // the second figure only where the metric has one; a total's metric is no reading
    let bp = id_of(
        &w.ok("measurement.add", json!({"metric": "blood_pressure", "at": "2026-03-04T07:01:00Z", "value": 120, "value2": 80})),
        "id",
    );
    assert!(
        w.refused(
            "measurement.add",
            json!({"metric": "blood_pressure", "at": "2026-03-04T07:01:00Z", "value": 120})
        )
        .contains("Enter both numbers.")
    );
    assert!(
        w.refused(
            "measurement.add",
            json!({"metric": "weight_kg", "at": "2026-03-04T07:01:00Z", "value": 70, "value2": 1})
        )
        .contains("one figure")
    );
    assert!(
        w.refused(
            "measurement.add",
            json!({"metric": "steps", "at": "2026-03-04T07:01:00Z", "value": 70})
        )
        .contains("daily total")
    );
    assert!(
        w.refused(
            "measurement.add",
            json!({"metric": "mood", "at": "2026-03-04T07:01:00Z", "value": 1})
        )
        .contains("not a figure")
    );
    assert!(
        w.refused(
            "measurement.add",
            json!({"metric": "weight_kg", "at": "yesterday", "value": 1})
        )
        .contains("date and time")
    );
    // a negative value is a reading too
    w.ok(
        "measurement.add",
        json!({"metric": "glucose_mmol", "at": "2026-03-04T07:02:00Z", "value": -1.5}),
    );
    // edit: the figure, the moment, the context
    w.ok(
        "measurement.edit",
        json!({"id": id, "value": 72.0, "context": null}),
    );
    w.ok("measurement.edit", json!({"id": bp, "value2": 85}));
    assert!(
        w.refused("measurement.edit", json!({"id": bp, "value2": null}))
            .contains("Enter both numbers.")
    );
    assert_eq!(
        w.count_where(
            "SELECT CAST(value AS INTEGER) FROM reading WHERE id = ?1",
            &id
        ),
        72
    );
    assert_eq!(
        w.maybe::<String>("SELECT context FROM reading WHERE id = ?1", &[&id]),
        None
    );
    // earlier versions: the edit kept the reading as it was
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &id),
        1
    );
    w.ok("history.restore_version", json!({"id": id, "seq": 1}));
    assert_eq!(
        w.maybe::<f64>("SELECT value FROM reading WHERE id = ?1", &[&id]),
        Some(72.4)
    );
    // trash, restore, delete forever
    w.ok("entity.trash", json!({"id": id}));
    assert!(
        w.refused("measurement.edit", json!({"id": id, "value": 1}))
            .contains("Restore this reading from Trash first.")
    );
    w.ok("entity.restore", json!({"id": id}));
    w.ok("entity.trash", json!({"id": id}));
    w.ok("entity.purge", json!({"id": id}));
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM reading WHERE id = ?1", &id),
        0
    );
}

#[test]
fn the_metric_requires_one_record_shape_and_an_instant_for_timed_samples() {
    let w = World::new("measurement_shapes");
    let day = "2026-03-04";
    let at = "2026-03-04T05:30:00+05:30";
    for input in [
        json!({"metric":"steps","value":70}),
        json!({"metric":"steps","value":70,"day":day,"at":at}),
        json!({"metric":"steps","value":70,"day":day,"offset_min":60}),
        json!({"metric":"steps","value":70,"day":day,"value2":6}),
        json!({"metric":"steps","value":70,"day":day,"context":"glass"}),
        json!({"metric":"steps","value":-1,"day":day}),
        json!({"metric":"weight_kg","value":70}),
        json!({"metric":"weight_kg","value":70,"at":day}),
        json!({"metric":"weight_kg","value":70,"day":day,"at":at}),
        json!({"metric":"weight_kg","value":70,"at":"2026-02-29T00:01:00Z"}),
    ] {
        assert!(!w.refused("measurement.add", input).is_empty());
    }
    assert_eq!(w.count("SELECT COUNT(*) FROM reading"), 0);
    assert_eq!(w.count("SELECT COUNT(*) FROM measurement"), 0);
    let sample = json!({"metric":"weight_kg","value":70,"at":at});
    let first = id_of(&w.ok("measurement.add", sample.clone()), "id");
    let second = id_of(&w.ok("measurement.add", sample), "id");
    assert_ne!(first, second);
    assert!(
        !w.refused("measurement.edit", json!({"id":first,"at":day}))
            .is_empty()
    );
    assert!(
        !w.refused("measurement.clear", json!({"metric":"weight_kg","day":day}))
            .is_empty()
    );
    assert_eq!(
        w.count("SELECT COUNT(*) FROM reading WHERE at = unixepoch('2026-03-04')*1000"),
        2
    );
}

fn measurement_query(metric: &str) -> Predicate {
    Predicate {
        kind: "measurement".into(),
        fields: vec![Filter {
            name: "metric".into(),
            value: metric.into(),
            zone: "Asia/Kolkata".into(),
        }],
        ..Default::default()
    }
}

fn measurement_page(w: &World, page: &query::Compiled) -> Vec<(Boundary, String)> {
    let args = page.binds.iter().map(|bind| match bind {
        Bind::Text(t) => rusqlite::types::Value::Text(t.clone()),
        Bind::Int(n) => rusqlite::types::Value::Integer(*n),
        Bind::Real(n) => rusqlite::types::Value::Real(*n),
        Bind::Blob(b) => rusqlite::types::Value::Blob(b.clone()),
    });
    w.vault()
        .read(|c| {
            let result = c
                .prepare(&page.sql)?
                .query_map(rusqlite::params_from_iter(args), |row| {
                    let key = row.get(0)?;
                    let stamp = Stamp::Text(row.get(1)?);
                    Ok((Boundary { key, stamp }, row.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(result)
        })
        .expect("measurement page")
}

#[test]
fn weight_ranking_keeps_ties_samples_and_local_days_in_both_directions() {
    let w = World::new("measurement_ranking");
    let add = |at: &str, value: f64| {
        id_of(
            &w.ok(
                "measurement.add",
                json!({"metric":"weight_kg","at":at,"value":value}),
            ),
            "id",
        )
    };
    add("2026-03-03T18:29:59Z", 5.0);
    let low = add("2026-03-03T18:30:00Z", 69.7);
    let a = add("2026-03-04T02:00:00Z", 72.4);
    let b = add("2026-03-04T02:00:00Z", 72.4);
    let high = add("2026-03-04T04:00:00Z", 73.2);
    let later = add("2026-03-04T18:29:59Z", 72.4);
    add("2026-03-04T18:30:00Z", 99.0);
    let gone = add("2026-03-04T12:00:00Z", 98.0);
    w.ok("entity.trash", json!({"id":gone}));
    let mut pred = measurement_query("weight_kg");
    pred.fields.push(Filter {
        name: "day".into(),
        value: "2026-03-04".into(),
        zone: "Asia/Kolkata".into(),
    });
    let m = query::matched(&pred).unwrap();
    let newest = if a > b { &a } else { &b };
    let oldest = if a < b { &a } else { &b };
    for (desc, first, last) in [(true, &high, &low), (false, &low, &high)] {
        let page = |after: Option<&Boundary>, back| {
            measurement_page(&w, &m.ranked_measurement(after, desc, back, 2).unwrap())
        };
        let one = page(None, false);
        let two = page(Some(&one[1].0), false);
        let three = page(Some(&two[1].0), false);
        let names: Vec<_> = one
            .iter()
            .chain(&two)
            .chain(&three)
            .map(|(b, _)| String::from_utf8(b.key.clone()).unwrap())
            .collect();
        assert_eq!(
            names,
            [first, &later, newest, oldest, last]
                .map(|id| format!("{}:weight_kg", common::hex_id(id)))
        );
        assert!(page(Some(&three[0].0), false).is_empty());
        assert_eq!(
            page(Some(&two[0].0), true),
            one.into_iter().rev().collect::<Vec<_>>()
        );
        assert_eq!(
            page(Some(&three[0].0), true),
            two.into_iter().rev().collect::<Vec<_>>()
        );
    }
    for (day, value) in [("2026-03-01", 1), ("2026-03-02", 2), ("2026-03-03", 2)] {
        w.ok(
            "measurement.add",
            json!({"metric":"steps","day":day,"value":value}),
        );
    }
    let m = query::matched(&measurement_query("steps")).unwrap();
    for (desc, days) in [(true, ["03", "02", "01"]), (false, ["01", "03", "02"])] {
        let first = measurement_page(&w, &m.ranked_measurement(None, desc, false, 1).unwrap());
        let rest = measurement_page(
            &w,
            &m.ranked_measurement(Some(&first[0].0), desc, false, 2)
                .unwrap(),
        );
        let names: Vec<_> = first
            .iter()
            .chain(&rest)
            .map(|(b, _)| String::from_utf8(b.key.clone()).unwrap())
            .collect();
        assert_eq!(names, days.map(|d| format!("2026-03-{d}:steps")));
    }
}

#[test]
fn chat_readback_and_reductions_follow_the_approved_metric_registry() {
    let w = World::new("measurement_registry");
    let window = Window {
        month: "2026-03".into(),
        next_month: "2026-04".into(),
        since_ms: 0,
    };
    let rows = w
        .vault()
        .read(|c| {
            Ok(
                c.prepare("SELECT code, cadence, unit FROM health_metric ORDER BY code")?
                    .query_map([], |row| row.try_into())?
                    .collect::<rusqlite::Result<Vec<(String, String, String)>>>()?,
            )
        })
        .unwrap();
    assert_eq!(rows.len(), 30);
    for (code, cadence, unit) in rows {
        let metric = centraid_vault::lookups::chat_metric(&code);
        let query = query::matched(&measurement_query(&code));
        if cadence == "reading" && code != "weight_kg" {
            assert!(metric.is_none() && query.is_err(), "{code}");
            assert!(
                query::card(
                    "measurement",
                    format!("{}:{code}", "a".repeat(32)).into_bytes(),
                    None
                )
                .is_err()
            );
            continue;
        }
        let (metric, m) = (metric.unwrap(), query.unwrap());
        assert_eq!(metric.unit, unit);
        assert_eq!(metric.timed, cadence == "reading");
        let mut input = json!({"metric":code,"value":72.4});
        if metric.timed {
            input["at"] = json!("2026-03-04T10:00:00Z");
        } else {
            input["day"] = json!("2026-03-04");
        }
        let saved = w.ok("measurement.add", input);
        assert_eq!(saved.get("id").is_some(), metric.timed);
        let page = measurement_page(&w, &m.ranked_measurement(None, false, false, 10).unwrap());
        assert_eq!(page.len(), 1);
        assert!(page[0].1.ends_with(" · 72.4"), "{code}: {page:?}");
        for op in [
            Aggregate::Avg("value".into()),
            Aggregate::Min("value".into()),
            Aggregate::Max("value".into()),
            Aggregate::Sum("value".into()),
        ] {
            let allowed = !matches!(op, Aggregate::Sum(_)) || (cadence == "total" && unit != "bpm");
            assert_eq!(m.aggregate(&op, &window).is_ok(), allowed, "{code} {op:?}");
        }
    }
    let all = query::matched(&Predicate {
        kind: "measurement".into(),
        ..Default::default()
    })
    .unwrap();
    assert!(all.ranked_measurement(None, false, false, 10).is_err());
    assert!(
        all.aggregate(&Aggregate::Avg("value".into()), &window)
            .is_err()
    );
}

#[test]
fn a_reading_has_no_title_cannot_be_linked_or_tagged_or_found() {
    let w = World::new("health_guards");
    let id = id_of(
        &w.ok(
            "measurement.add",
            json!({"metric": "weight_kg", "at": "2026-03-04T07:00:00Z", "value": 72.4}),
        ),
        "id",
    );
    let note = id_of(
        &w.ok(
            "note.add",
            json!({"title": "Weigh-ins", "body": "see [[72.4 kg]] and [[]]"}),
        ),
        "id",
    );
    // an empty title, and the database refuses a name
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        ""
    );
    assert!(
        w.raw_result(&format!(
            "UPDATE entity SET title = '72.4 kg' WHERE id = {}",
            common::sql_id(&id)
        ))
        .is_err()
    );
    // not a link end, not a mention target, no tag
    assert!(
        w.try_run("link.add", json!({"a": note, "b": id}))
            .map_or(true, |o| o.status
                != centraid_vault::CommandStatus::Executed)
    );
    assert_eq!(
        w.count_where(
            "SELECT COUNT(*) FROM mention_match x JOIN mention m USING (token_id) WHERE x.target_id = ?1 AND m.token_index IS NOT NULL",
            &id
        ),
        0
    );
    assert!(
        w.try_run("tag.add", json!({"id": id, "label": "health"}))
            .map_or(true, |o| o.status
                != centraid_vault::CommandStatus::Executed)
    );
    assert_eq!(
        w.count_where(
            "SELECT COUNT(*) FROM edge WHERE from_id = ?1 OR to_id = ?1",
            &id
        ),
        0
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT linkable FROM entity_kind WHERE code = 'reading'",
            &[]
        ),
        0
    );
    // never owed to the index, never in search or search_past
    let n: i64 = w.one("SELECT n FROM entity WHERE id = ?1", &[&id]);
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM search_owed WHERE n = ?1",
            &[&n.to_string()]
        ),
        0
    );
    w.ok("measurement.edit", json!({"id": id, "value": 73}));
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM search_owed WHERE n = ?1",
            &[&n.to_string()]
        ),
        0
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM search WHERE rowid = ?1",
            &[&n.to_string()]
        ),
        0
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM search_past WHERE rowid = ?1",
            &[&n.to_string()]
        ),
        0
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Daily totals
// ---------------------------------------------------------------------------------------------

#[test]
fn a_day_has_one_total_set_by_hand_corrected_or_taken_back() {
    let w = World::new("health_totals");
    w.ok(
        "measurement.add",
        json!({"day": "2026-03-04", "metric": "steps", "value": 8000}),
    );
    w.ok(
        "measurement.add",
        json!({"day": "2026-03-04", "metric":"steps", "value": 9000}),
    );
    assert_eq!(w.count_where("SELECT COUNT(*) FROM measurement", ""), 1);
    assert_eq!(
        w.count_where("SELECT CAST(value AS INTEGER) FROM measurement", ""),
        9000
    );
    assert_eq!(
        w.maybe::<String>("SELECT origin_id FROM measurement", &[]),
        None
    );
    // a reading's metric is no total; a day is a day; `mood` is nothing Health keeps
    assert!(
        w.refused(
            "measurement.add",
            json!({"day": "2026-03-04", "metric": "weight_kg", "value": 70})
        )
        .contains("reading")
    );
    assert!(
        w.refused(
            "measurement.add",
            json!({"day": "2026-02-30", "metric": "steps", "value": 1})
        )
        .contains("Enter a real date.")
    );
    assert!(
        w.refused(
            "measurement.add",
            json!({"day": "2026-03-04", "metric": "mood", "value": 1})
        )
        .contains("not a figure")
    );
    let cleared = w.ok(
        "measurement.clear",
        json!({"day": "2026-03-04", "metric": "steps"}),
    );
    assert_eq!(cleared["day"], "2026-03-04");
    assert_eq!(cleared["metric"], "steps");
    assert!(cleared.get("id").is_none());
    assert_eq!(w.count_where("SELECT COUNT(*) FROM measurement", ""), 0);
    assert_eq!(
        w.refused(
            "measurement.clear",
            json!({"day": "2026-03-04", "metric": "steps"})
        ),
        "Nothing is recorded for that day."
    );
}

fn record(w: &World, device: &str, cursor: Option<&str>, days: Json) -> Json {
    let mut origin = json!({"system": "health", "ref": "store:apple-health", "device_id": device});
    if let Some(cursor) = cursor {
        origin["cursor"] = json!(cursor);
    }
    w.ok(
        "measurement.record",
        json!({"origin": origin, "days": days}),
    )
}

#[test]
fn a_health_store_writes_totals_once_and_a_hand_figure_over_it_is_an_override() {
    let w = World::new("health_record");
    let days = json!([
        {"day": "2026-03-01", "metric": "steps", "value": 8000},
        {"day": "2026-03-01", "metric": "sleep_min", "value": 410},
        {"day": "2026-03-02", "metric": "steps", "value": 9100},
    ]);
    let first = record(&w, "phone-a", Some("anchor-1"), days.clone());
    assert_eq!(
        (first["written"].as_i64(), first["unchanged"].as_i64()),
        (Some(3), Some(0))
    );
    let origin: String = w.one("SELECT id FROM origin WHERE system = 'health'", &[]);
    assert_eq!(
        w.one::<String>("SELECT cursor FROM origin WHERE id = ?1", &[&origin]),
        "anchor-1"
    );
    assert_eq!(
        w.count_where(
            "SELECT COUNT(*) FROM measurement WHERE origin_id = ?1",
            &origin
        ),
        3
    );
    let second = record(&w, "phone-a", None, days);
    assert_eq!(
        (second["written"].as_i64(), second["unchanged"].as_i64()),
        (Some(0), Some(3))
    );
    // a correction overwrites the day's figure
    let changed = record(
        &w,
        "phone-a",
        None,
        json!([{"day": "2026-03-01", "metric": "steps", "value": 0}]),
    );
    assert_eq!(changed["written"], 1);
    assert_eq!(w.count_where("SELECT CAST(value AS INTEGER) FROM measurement WHERE day = '2026-03-01' AND metric = 'steps'", ""), 0);
    // a stream cannot get in: a day and metric stated twice, a reading's metric, a bad day, a nobody
    let again = json!({"origin": {"system": "health", "ref": "store:apple-health"}});
    let with = |days: Json| {
        let mut input = again.clone();
        input["days"] = days;
        input
    };
    assert!(w.refused("measurement.record", with(json!([{"day": "2026-03-01", "metric": "steps", "value": 1}, {"day": "2026-03-01", "metric": "steps", "value": 2}]))).contains("stated twice"));
    assert!(
        w.refused(
            "measurement.record",
            with(json!([{"day": "2026-03-01", "metric": "weight_kg", "value": 1}]))
        )
        .contains("`weight_kg` is a timed measurement")
    );
    assert!(
        w.refused(
            "measurement.record",
            with(json!([{"day": "2026-02-30", "metric": "steps", "value": 1}]))
        )
        .contains("Enter a real date.")
    );
    let mut nobody = with(json!([{"day": "2026-03-01", "metric": "steps", "value": 1}]));
    nobody["person_id"] = json!("nobody");
    assert!(
        w.refused("measurement.record", nobody)
            .contains("That person is no longer here.")
    );
    // while the store is followed a figure typed over it is an override the next read keeps
    let held = |day: &str| {
        w.count_where(
            &format!("SELECT CAST(value AS INTEGER) FROM measurement WHERE day = '{day}' AND metric = 'steps'"),
            "",
        )
    };
    w.ok(
        "measurement.add",
        json!({"day": "2026-03-02", "metric": "steps", "value": 9000}),
    );
    let reread = record(
        &w,
        "phone-a",
        None,
        json!([{"day": "2026-03-02", "metric": "steps", "value": 4321}]),
    );
    assert_eq!(reread["written"], 1);
    assert_eq!(held("2026-03-02"), 9000);
    assert_eq!(
        w.count_where(
            "SELECT CAST(stated_value AS INTEGER) FROM measurement WHERE day = '2026-03-02' AND metric = 'steps'",
            ""
        ),
        4321
    );
    w.ok(
        "measurement.clear",
        json!({"day": "2026-03-02", "metric": "steps"}),
    );
    assert_eq!(held("2026-03-02"), 4321);
    w.ok(
        "follow.stop",
        json!({"system": "health", "ref": "store:apple-health"}),
    );
    w.ok(
        "measurement.add",
        json!({"day": "2026-03-01", "metric": "steps", "value": 1234}),
    );
    assert_eq!(held("2026-03-01"), 1234);
}

// ---------------------------------------------------------------------------------------------
// 5. Following the health store
// ---------------------------------------------------------------------------------------------

fn run(external: &str, kind: &str, starts: &str, distance: f64) -> Json {
    json!({
        "external_id": external,
        "fields": {
            "kind": kind, "starts": starts, "ends": format!("{}07:45:00Z", &starts[..11]),
            "recorded_by": "Watch", "moving_s": 2_700, "distance_m": distance, "heart_bpm": 148,
        }
    })
}

fn weight(external: &str, at: &str, kilos: f64) -> Json {
    json!({"external_id": external, "fields": {"metric": "weight_kg", "at": at, "value": kilos}})
}

fn pass(w: &World, command: &str, device: &str, records: &[Json], complete: bool) -> Json {
    let records: Vec<Json> = records
        .iter()
        .map(|record| {
            let mut record = record.clone();
            record["device_id"] = json!(device);
            record
        })
        .collect();
    w.ok(
        command,
        json!({
            "origin": {"ref": "store:apple-health", "label": "Apple Health", "device_id": device},
            "records": records, "complete": complete,
        }),
    )
}

fn source_of(w: &World, external: &str) -> String {
    w.one(
        "SELECT entity_id FROM source WHERE external_id = ?1",
        &[external],
    )
}

#[test]
fn overlapping_health_stores_cannot_recreate_a_workout_or_reading_the_member_trashed() {
    for (command, sample) in [
        (
            "follow.health",
            run("sample", "run", "2026-03-04T07:00:00Z", 4_000.0),
        ),
        (
            "follow.health_readings",
            weight("sample", "2026-03-04T07:40:00Z", 75.0),
        ),
    ] {
        let w = World::new("health-overlap");
        let sync =
            |device: &str| {
                let mut record = sample.clone();
                record["device_id"] = json!(device);
                record["external_id"] = json!(format!("{device}-sample"));
                w.ok(command, json!({
                "origin":{"ref":format!("store:{device}"),"label":"Health","device_id":device},
                "records":[record],"complete":true,
            }))
            };
        assert_eq!(sync("first")["added"], 1);
        let id = source_of(&w, "first-sample");
        assert_eq!(sync("second")["matched"], 1);
        assert_eq!(source_of(&w, "second-sample"), id);
        w.ok("entity.trash", json!({"id":id}));
        for device in ["first", "second"] {
            assert_eq!(sync(device)["unchanged"], 1);
            assert_eq!(source_of(&w, &format!("{device}-sample")), id);
        }
        assert_eq!(
            w.count_where(
                "SELECT count(*) FROM entity WHERE id = ?1 AND deleted_at IS NOT NULL",
                &id
            ),
            1
        );
        w.ok("entity.restore", json!({"id":id}));
        assert_eq!(sync("first")["unchanged"], 1);
        assert_eq!(
            w.count_where("SELECT count(*) FROM source WHERE entity_id = ?1", &id),
            2
        );
    }
}

#[test]
fn a_missing_health_record_cannot_forget_a_member_deletion() {
    let w = World::new("health-trash");
    let sample = weight("scale", "2026-03-04T07:40:00Z", 75.0);
    let sync = |phone: &str| {
        pass(
            &w,
            "follow.health_readings",
            phone,
            std::slice::from_ref(&sample),
            true,
        )
    };
    assert_eq!(sync("phone-a")["added"], 1);
    let id = source_of(&w, "scale");
    w.ok("entity.trash", json!({"id":id}));
    for complete in [false, true] {
        let mut input = json!({
            "origin":{"ref":"store:apple-health","label":"Apple Health","device_id":"phone-a"},
            "records":[],"complete":complete,
        });
        if !complete {
            input["gone"] = json!(["scale"]);
        }
        let absent = w.ok("follow.health_readings", input);
        assert_eq!(absent["forgotten"], 0);
        assert_eq!(sync("phone-a")["unchanged"], 1);
    }
    assert_eq!(sync("phone-b")["unchanged"], 1);
    w.ok("entity.restore", json!({"id":id}));
    assert_eq!(sync("phone-b")["matched"], 1);
    assert_eq!(source_of(&w, "scale"), id);
}

#[test]
fn a_health_pass_makes_workouts_and_readings_and_a_totals_batch_names_the_same_store() {
    let w = World::new("health_follow");
    let added = pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 5_234.5)],
        false,
    );
    assert_eq!(added["added"], 1);
    let id = source_of(&w, "w:1");
    assert_eq!(
        w.one::<String>(
            "SELECT (SELECT kind || ':' || key FROM grouping WHERE id=k.type_id) || ' ' || strftime('%Y-%m-%dT%H:%M:%fZ',k.starts/1000.0,'unixepoch') || ' ' || e.title || ' ' || k.recorded_by || ' ' || k.moving_s || ' ' || k.distance_m
               FROM activity k JOIN entity e ON e.id = k.id WHERE k.id = ?1",
            &[&id]
        ),
        "workout_kind:run 2026-03-04T07:00:00.000Z Run Watch 2700 5234.5"
    );
    let bp = json!({"external_id": "r:2", "fields": {"metric": "blood_pressure", "at": "2026-03-04T07:30:00Z", "value": 120, "value2": 80, "context": "sitting"}});
    let read = pass(
        &w,
        "follow.health_readings",
        "phone-a",
        &[weight("r:1", "2026-03-04T06:00:00Z", 72.4), bp],
        false,
    );
    assert_eq!(read["added"], 2);
    let reading_id = source_of(&w, "r:2");
    assert_eq!(
        w.one::<String>("SELECT e.kind || '|' || e.title || '|' || hex(r.person_id) || '|' || r.value2 || '|' || r.context FROM reading r JOIN entity e ON e.id = r.id WHERE r.id = ?1", &[&reading_id]),
        format!("reading||{}|80.0|sitting", common::hex_id(&owner(&w)))
    );
    // a record the vault cannot keep is counted, not written
    let bad = pass(
        &w,
        "follow.health_readings",
        "phone-a",
        &[
            weight("r:9", "2026-03-04T06:00:00Z", 1.0),
            json!({"external_id": "r:8", "fields": {"metric": "steps", "at": "2026-03-04T06:00:00Z", "value": 1}}),
            json!({"external_id": "r:10", "fields": {"metric": "spo2_pct", "at": "2026-03-04T06:00:00Z", "value": 101}}),
            json!({"external_id": "r:11", "fields": {"metric": "spo2_pct", "at": "2026-03-04T06:01:00Z", "value": 100}}),
        ],
        false,
    );
    assert_eq!(bad["refused"], 2);
    assert_eq!(bad["added"], 2);
    assert_eq!(
        w.one::<f64>("SELECT value FROM reading WHERE metric = 'spo2_pct'", &[]),
        100.0
    );
    // the totals come in as the same store's
    record(
        &w,
        "phone-a",
        None,
        json!([{"day": "2026-03-04", "metric": "steps", "value": 8000}]),
    );
    let store: String = w.one("SELECT id FROM origin WHERE system = 'health'", &[]);
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM origin WHERE system = 'health'", ""),
        1
    );
    assert_eq!(
        w.count_where(
            "SELECT COUNT(*) FROM measurement WHERE origin_id = ?1",
            &store
        ),
        1
    );
    // a later pass changes the row as the store: its revision says so, naming the origin
    pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 5_300.0)],
        false,
    );
    assert_eq!(
        w.one::<String>("SELECT actor || ':' || hex(origin_id) FROM revision WHERE entity_id = ?1 ORDER BY seq DESC LIMIT 1", &[&id]),
        format!("store:{}", common::hex_id(&store))
    );
}

#[test]
fn a_member_edit_of_a_followed_workout_and_reading_is_kept_and_the_phone_says_its_figure() {
    let w = World::new("health_follow_edit");
    pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 5_000.0)],
        false,
    );
    pass(
        &w,
        "follow.health_readings",
        "phone-a",
        &[weight("r:1", "2026-03-04T06:00:00Z", 72.4)],
        false,
    );
    let (workout_id, reading_id) = (source_of(&w, "w:1"), source_of(&w, "r:1"));
    // editing a followed row is not refused (L6)
    w.ok(
        "workout.edit",
        json!({"id": workout_id, "title": "Mine", "distance_m": 4_000}),
    );
    w.ok("measurement.edit", json!({"id": reading_id, "value": 73.0}));
    let says = w
        .vault()
        .read(|c| differences(c, &workout_id))
        .expect("differences");
    let fields: Vec<&str> = says.iter().map(|d| d.field.as_str()).collect();
    assert!(
        fields.contains(&"title") && fields.contains(&"distance_m"),
        "{fields:?}"
    );
    let distance = says
        .iter()
        .find(|d| d.field == "distance_m")
        .expect("distance");
    assert_eq!(
        (distance.stated.as_f64(), distance.held.as_f64()),
        (Some(5_000.0), Some(4_000.0))
    );
    let says = w
        .vault()
        .read(|c| differences(c, &reading_id))
        .expect("differences");
    assert_eq!(says.len(), 1);
    assert_eq!(says[0].stated.as_f64(), Some(72.4));
    // the phone states more: the member's figure stands, an untouched one follows the phone
    let mut longer = run("w:1", "run", "2026-03-04T07:00:00Z", 5_300.0);
    longer["fields"]["moving_s"] = json!(3_000);
    pass(&w, "follow.health", "phone-a", &[longer], false);
    assert_eq!(
        w.maybe::<f64>(
            "SELECT distance_m FROM activity WHERE id = ?1",
            &[&workout_id]
        ),
        Some(4_000.0)
    );
    assert_eq!(
        w.maybe::<i64>(
            "SELECT moving_s FROM activity WHERE id = ?1",
            &[&workout_id]
        ),
        Some(3_000)
    );
    pass(
        &w,
        "follow.health_readings",
        "phone-a",
        &[weight("r:1", "2026-03-04T06:00:00Z", 72.9)],
        false,
    );
    assert_eq!(
        w.maybe::<f64>("SELECT value FROM reading WHERE id = ?1", &[&reading_id]),
        Some(73.0)
    );
}

#[test]
fn a_workout_gone_from_the_phone_stays_and_is_found_again_by_kind_and_second() {
    let w = World::new("health_follow_gone");
    let (a, b) = (
        run("w:1", "run", "2026-03-04T07:00:00Z", 5_000.0),
        run("w:2", "swim", "2026-03-05T07:00:00Z", 1_000.0),
    );
    pass(&w, "follow.health", "phone-a", &[a.clone(), b], false);
    let swim = source_of(&w, "w:2");
    let read = pass(&w, "follow.health", "phone-a", &[a], true);
    assert_eq!(
        (read["forgotten"].as_i64(), read["trashed"].as_i64()),
        (Some(1), Some(0))
    );
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM source WHERE entity_id = ?1", &swim),
        0
    );
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM entity WHERE kind = 'workout'", ""),
        2
    );
    // a new phone, new ids, same second (sub-second drift ignored): matches the forgotten row
    let met = pass(
        &w,
        "follow.health",
        "phone-b",
        &[run("w:901", "swim", "2026-03-05T07:00:00.400Z", 1_000.0)],
        false,
    );
    assert_eq!(
        (met["matched"].as_i64(), met["added"].as_i64()),
        (Some(1), Some(0))
    );
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM entity WHERE kind = 'workout'", ""),
        2
    );
    // a different second in the same minute stays distinct instead of colliding
    let distinct = pass(
        &w,
        "follow.health",
        "phone-b",
        &[
            run("w:901", "swim", "2026-03-05T07:00:00.400Z", 1_000.0),
            run("w:902", "swim", "2026-03-05T07:00:10Z", 1_200.0),
        ],
        false,
    );
    assert_eq!(distinct["added"].as_i64(), Some(1));
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM entity WHERE kind = 'workout'", ""),
        3
    );
    // a reading gone from a complete read is kept too
    pass(
        &w,
        "follow.health_readings",
        "phone-b",
        &[weight("r:1", "2026-03-04T06:00:00Z", 72.4)],
        false,
    );
    pass(&w, "follow.health_readings", "phone-b", &[], true);
    assert_eq!(w.count_where("SELECT COUNT(*) FROM reading", ""), 1);
    assert_eq!(
        w.count_where(
            "SELECT COUNT(*) FROM source WHERE entity_id = ?1",
            &source_gone(&w)
        ),
        0
    );
}

fn source_gone(w: &World) -> String {
    w.one("SELECT id FROM entity WHERE kind = 'reading'", &[])
}

#[test]
fn a_watch_sync_adopts_the_workout_the_member_logged_and_keeps_their_figure() {
    let w = World::new("health_follow_adopt");
    let id = id_of(
        &w.ok(
            "workout.add",
            json!({"kind": "run", "starts": "2026-03-04T07:00:00Z", "distance_m": 4_000}),
        ),
        "id",
    );
    pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 5_000.0)],
        false,
    );
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM entity WHERE kind = 'workout'", ""),
        1
    );
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM source WHERE entity_id = ?1", &id),
        1
    );
    assert_eq!(
        w.maybe::<f64>("SELECT distance_m FROM activity WHERE id = ?1", &[&id]),
        Some(4_000.0)
    );
}

#[test]
fn the_health_store_followed_again_after_stop_adds_nothing_twice() {
    let w = World::new("health_follow_stop");
    pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 5_000.0)],
        false,
    );
    w.ok(
        "follow.stop",
        json!({"system": "health", "ref": "store:apple-health"}),
    );
    assert!(w.refused("measurement.record", json!({"origin": {"system": "health", "ref": "store:apple-health"}, "days": [{"day": "2026-03-04", "metric": "steps", "value": 1}]})).contains("That health app isn’t connected now."));
    let again = pass(
        &w,
        "follow.health",
        "phone-b",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 5_000.0)],
        false,
    );
    assert_eq!(again["added"], 0);
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM entity WHERE kind = 'workout'", ""),
        1
    );
}

// ---------------------------------------------------------------------------------------------
// 6. Reads
// ---------------------------------------------------------------------------------------------

#[test]
fn the_reads_are_bounded_index_walks_formatted_in_the_members_units() {
    let w = World::new("health_reads");
    let me = owner(&w);
    for (day, steps) in [
        ("2026-03-01", 1000),
        ("2026-03-02", 2000),
        ("2026-03-03", 3000),
    ] {
        w.ok(
            "measurement.add",
            json!({"day": day, "metric": "steps", "value": steps}),
        );
    }
    w.ok(
        "measurement.add",
        json!({"day": "2026-03-02", "metric": "sleep_min", "value": 400}),
    );
    let trend = w
        .vault()
        .read(|c| measurement::trend(c, &me, "steps", "2026-03-02", "2026-03-31", Units::Metric))
        .expect("a trend");
    assert_eq!(
        trend.iter().map(|p| p.day.as_str()).collect::<Vec<_>>(),
        ["2026-03-02", "2026-03-03"]
    );
    assert_eq!(trend[0].shown, "2000");
    let day = w
        .vault()
        .read(|c| measurement::totals_on(c, &me, "2026-03-02", Units::Metric))
        .expect("a day");
    assert_eq!(
        day.iter().map(|p| p.metric.as_str()).collect::<Vec<_>>(),
        ["sleep_min", "steps"]
    );
    for (at, kilos) in [
        ("2026-03-01T07:00:00Z", 72.4),
        ("2026-03-03T07:00:00Z", 71.0),
    ] {
        w.ok(
            "measurement.add",
            json!({"metric": "weight_kg", "at": at, "value": kilos}),
        );
    }
    let newest = id_of(
        &w.ok(
            "measurement.add",
            json!({"metric": "weight_kg", "at": "2026-03-05T07:00:00Z", "value": 70.0}),
        ),
        "id",
    );
    w.ok("measurement.add", json!({"metric": "blood_pressure", "at": "2026-03-05T07:00:00Z", "value": 120, "value2": 80}));
    w.ok("entity.trash", json!({"id": newest}));
    let latest = w
        .vault()
        .read(|c| reading::latest(c, &me, Units::Imperial))
        .expect("latest");
    assert_eq!(
        latest.keys().map(String::as_str).collect::<Vec<_>>(),
        ["blood_pressure", "weight_kg"]
    );
    assert_eq!(latest["weight_kg"].shown, "156.5 lb");
    assert_eq!(latest["blood_pressure"].shown, "120/80 mmHg");
    let over = w
        .vault()
        .read(|c| {
            reading::over_time(
                c,
                &me,
                "weight_kg",
                "2026-03-01T00:00:00.000Z",
                "2026-04-01T00:00:00.000Z",
                Units::Metric,
            )
        })
        .expect("over time");
    assert_eq!(
        over.iter().map(|r| r.shown.as_str()).collect::<Vec<_>>(),
        ["72.4 kg", "71 kg"]
    );
    // each is an index walk
    assert_walks(&plan(&w, measurement::TREND_SQL), "m USING PRIMARY KEY");
    assert_walks(&plan(&w, measurement::TOTALS_ON_SQL), "PRIMARY KEY");
    assert_walks(&plan(&w, reading::OVER_TIME_SQL), "reading_by_");
    assert_walks(&plan(&w, reading::LATEST_SQL), "reading_by_");
}

// ---------------------------------------------------------------------------------------------
// 7. Export, and earlier versions
// ---------------------------------------------------------------------------------------------

fn file(w: &World, input: Json) -> (Json, String) {
    let out = w.ok("health.export_csv", input);
    let text = String::from_utf8(
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            out["content"].as_str().expect("content"),
        )
        .expect("base64"),
    )
    .expect("utf8");
    (out, text)
}

#[test]
fn health_exports_totals_readings_and_workouts_as_csv_and_leaves_the_trash_out() {
    let w = World::new("health_csv");
    let ada = person(&w, "Ada");
    w.ok(
        "measurement.add",
        json!({"day": "2026-03-04", "metric": "steps", "value": 8000}),
    );
    let (out, text) = file(&w, json!({"what": "measurements"}));
    assert_eq!(out["name"], "Daily totals.csv");
    assert_eq!(
        text,
        "Date,Metric,Value,Unit\r\n2026-03-04,Steps,8000,count\r\n"
    );
    let (out, _) = file(&w, json!({"what": "measurements", "metric": "steps"}));
    assert_eq!(out["name"], "Steps by day.csv");
    let kept = id_of(&w.ok("measurement.add", json!({"metric": "blood_pressure", "at": "2026-03-04T07:00:00Z", "value": 120, "value2": 80, "context": "after a meal, seated"})), "id");
    let dropped = id_of(
        &w.ok(
            "measurement.add",
            json!({"metric": "weight_kg", "at": "2026-03-04T08:00:00Z", "value": 70}),
        ),
        "id",
    );
    w.ok("entity.trash", json!({"id": dropped}));
    let (out, text) = file(&w, json!({"what": "readings"}));
    assert_eq!(out["count"], 1);
    assert_eq!(
        text,
        "Time,Metric,Value,Second value,Unit,Context\r\n2026-03-04T07:00:00+00:00,Blood pressure,120,80,mmHg,\"after a meal, seated\"\r\n"
    );
    let _ = kept;
    assert!(
        w.refused(
            "health.export_csv",
            json!({"what": "readings", "metric": "steps"})
        )
        .contains("daily total")
    );
    assert!(
        w.refused(
            "health.export_csv",
            json!({"what": "measurements", "metric": "mood"})
        )
        .contains("not a figure")
    );
    let walk = id_of(&w.ok("workout.add", json!({"kind": "run", "title": "=Run, fast", "starts": "2026-03-04T07:00:00Z", "ends": "2026-03-04T07:45:00Z", "distance_m": 5300, "people": [ada], "notes": "good"})), "id");
    let gone = id_of(
        &w.ok(
            "workout.add",
            json!({"kind": "walk", "starts": "2026-03-05T07:00:00Z"}),
        ),
        "id",
    );
    w.ok("entity.trash", json!({"id": gone}));
    let (out, text) = file(&w, json!({"what": "workouts"}));
    assert_eq!(
        (out["count"].as_i64(), out["name"].as_str()),
        (Some(1), Some("Workouts.csv"))
    );
    assert!(text.contains("'=Run"), "{text}");
    assert!(
        text.contains("Ada") && text.contains("good") && text.contains("5300"),
        "{text}"
    );
    let (out, _) = file(&w, json!({"what": "workouts", "id": walk}));
    assert!(
        out["name"]
            .as_str()
            .expect("name")
            .ends_with("2026-03-04.csv")
    );
    let early = id_of(
        &w.ok(
            "workout.add",
            json!({"kind": "run", "starts": "2026-03-05T22:00:00Z", "offset_min": 330}),
        ),
        "id",
    );
    let (out, _) = file(&w, json!({"what": "workouts", "id": early}));
    assert!(
        out["name"]
            .as_str()
            .expect("name")
            .ends_with("2026-03-06.csv"),
        "{}",
        out["name"]
    );
    // nothing was written
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &walk),
        0
    );
}

#[test]
fn a_workout_keeps_its_earlier_versions_and_gives_one_back() {
    let w = World::new("health_versions");
    let id = id_of(&w.ok("workout.add", json!({"kind": "run", "starts": "2026-03-04T07:00:00Z", "distance_m": 5_000, "notes": "first"})), "id");
    w.ok(
        "workout.edit",
        json!({"id": id, "distance_m": 6_000, "notes": "second"}),
    );
    assert_eq!(
        w.count_where("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &id),
        1
    );
    w.ok("history.restore_version", json!({"id": id, "seq": 1}));
    assert_eq!(
        w.one::<String>(
            "SELECT distance_m || '|' || notes FROM activity WHERE id = ?1",
            &[&id]
        ),
        "5000.0|first"
    );
}

// ---------------------------------------------------------------------------------------------
// 8. No raw sensor stream
// ---------------------------------------------------------------------------------------------

#[test]
fn no_table_or_command_stores_a_raw_sensor_stream() {
    let w = World::new("health_no_stream");
    // The only tables that hold a metric are a day's total (one row per person, day and metric) and a
    // reading (one entity each, never a batch): a series has nowhere to go.
    assert_eq!(
        w.strings(
            "SELECT m.name FROM sqlite_master m, pragma_table_info(m.name) c
              WHERE m.type = 'table' AND c.name = 'metric' ORDER BY m.name",
            &[]
        ),
        ["measurement", "reading"]
    );
    assert_eq!(
        w.strings(
            "SELECT name FROM pragma_table_info('measurement') WHERE pk > 0 ORDER BY pk",
            &[]
        ),
        ["person_id", "day", "metric"]
    );
    // no command takes a series: the only batch is a store's daily totals, each named once
    let registry = centraid_vault::commands::Registry::with_system_commands().expect("registry");
    for name in registry.names().into_iter().filter(|name| {
        [
            "health.",
            "measurement.",
            "reading.",
            "workout.",
            "follow.health",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    }) {
        let schema = registry.get(name).expect("a command").schema().to_string();
        assert!(
            !schema.contains("samples") && !schema.contains("series"),
            "{name}"
        );
    }
    let samples: Vec<Json> = (0..1_000)
        .map(|_| json!({"day": "2026-03-04", "metric": "highest_hr_bpm", "value": 90}))
        .collect();
    record(&w, "phone-a", Some("anchor-1"), json!([]));
    assert!(
        w.refused(
            "measurement.record",
            json!({"origin": {"system": "health", "ref": "store:apple-health"}, "days": samples})
        )
        .contains("stated twice")
    );
    assert_eq!(w.count_where("SELECT COUNT(*) FROM measurement", ""), 0);
}

// ---------------------------------------------------------------------------------------------
// 9. The store's cursor, and taking what the phone says
// ---------------------------------------------------------------------------------------------

const STORE: &str = "store:apple-health";

fn cursor(w: &World, device: &str) -> Option<String> {
    w.vault()
        .read(|c| centraid_vault::commands::origin_cursor::read(c, "health", STORE, device))
        .expect("a read")
}

fn at_hour(id: &str, hour: u32) -> Json {
    json!({ "external_id": format!("local:{id}"), "device_id": "phone-a", "fields": {
        "kind": "run",
        "starts": format!("2026-03-02T{hour:02}:00:00.000Z"),
        "ends": format!("2026-03-02T{hour:02}:30:00.000Z") } })
}

fn pass_with(w: &World, device: &str, records: Json, extra: Json) -> Json {
    let mut input = json!({
        "origin": { "ref": STORE, "label": "Apple Health", "device_id": device },
        "records": records,
    });
    for (name, value) in extra.as_object().cloned().unwrap_or_default() {
        if name == "cursor" {
            input["origin"]["cursor"] = value;
        } else {
            input[name] = value;
        }
    }
    w.ok("follow.health", input)
}

#[test]
fn health_days_and_the_cursor_past_them_are_one_commit_and_a_refused_batch_moves_neither() {
    let w = World::new("health_cursor_days");
    let days = |value: f64| json!([{ "day": "2026-03-02", "metric": "steps", "value": value }]);
    record(&w, "phone-a", Some("a1"), days(900.0));
    assert_eq!(
        w.maybe::<f64>(
            "SELECT value FROM measurement WHERE day = '2026-03-02'",
            &[]
        ),
        Some(900.0)
    );
    assert_eq!(cursor(&w, "phone-a").as_deref(), Some("a1"));
    assert_eq!(cursor(&w, "phone-b"), None);
    let origin = |cursor: &str| json!({"system": "health", "ref": STORE, "device_id": "phone-a", "cursor": cursor});
    let refused = w.run("measurement.record", json!({"origin": origin("a2"), "days": [{"day": "2026-02-30", "metric": "steps", "value": 5.0}]}));
    assert_eq!(refused.status, centraid_vault::CommandStatus::Failed);
    assert_eq!(cursor(&w, "phone-a").as_deref(), Some("a1"));
    let nameless = w.run(
        "measurement.record",
        json!({"origin": {"system": "health", "ref": STORE, "cursor": "a3"}, "days": days(1.0)}),
    );
    assert_eq!(nameless.status, centraid_vault::CommandStatus::Failed);
    assert_eq!(cursor(&w, "phone-a").as_deref(), Some("a1"));
    assert_eq!(
        w.maybe::<f64>(
            "SELECT value FROM measurement WHERE day = '2026-03-02'",
            &[]
        ),
        Some(900.0)
    );
}

#[test]
fn a_pass_moves_the_cursor_with_its_records_and_another_install_takes_the_origin_over() {
    let w = World::new("health_cursor_pass");
    pass_with(
        &w,
        "phone-a",
        json!([at_hour("w1", 7)]),
        json!({"cursor": "a1"}),
    );
    assert_eq!(cursor(&w, "phone-a").as_deref(), Some("a1"));
    pass_with(&w, "phone-a", json!([at_hour("w1", 7)]), json!({}));
    assert_eq!(cursor(&w, "phone-a").as_deref(), Some("a1"));
    let nameless = w.run("follow.health", json!({"origin": {"ref": STORE, "label": "Apple Health", "cursor": "a2"}, "records": [at_hour("w2", 9)]}));
    assert_eq!(nameless.status, centraid_vault::CommandStatus::Failed);
    assert_eq!(
        w.count("SELECT COUNT(*) FROM activity WHERE kind = 'workout'"),
        1
    );
    pass_with(&w, "phone-b", json!([]), json!({}));
    assert_eq!(cursor(&w, "phone-a"), None);
    pass_with(&w, "phone-b", json!([]), json!({"cursor": "b1"}));
    assert_eq!(cursor(&w, "phone-b").as_deref(), Some("b1"));
}

#[test]
fn a_workout_a_delta_names_deleted_keeps_its_row_and_forgets_its_source() {
    let w = World::new("health_cursor_gone");
    pass_with(
        &w,
        "phone-a",
        json!([at_hour("w1", 7), at_hour("w2", 9)]),
        json!({"cursor": "a1"}),
    );
    let told = pass_with(
        &w,
        "phone-a",
        json!([]),
        json!({"gone": ["local:w1", "local:never-seen"], "cursor": "a2"}),
    );
    assert_eq!(told["forgotten"], 1);
    assert_eq!(
        w.count("SELECT COUNT(*) FROM entity WHERE kind = 'workout' AND deleted_at IS NULL"),
        2
    );
    assert_eq!(
        w.count("SELECT COUNT(*) FROM source WHERE system = 'health'"),
        1
    );
    assert_eq!(cursor(&w, "phone-a").as_deref(), Some("a2"));
    w.ok(
        "follow.advance_cursor",
        json!({"system": "health", "ref": STORE, "device_id": "phone-a", "cursor": "a3"}),
    );
    assert_eq!(cursor(&w, "phone-a").as_deref(), Some("a3"));
}

#[test]
fn health_followed_again_after_a_stop_starts_with_no_cursor_and_finds_its_rows() {
    let w = World::new("health_cursor_again");
    pass_with(
        &w,
        "phone-a",
        json!([at_hour("w1", 7)]),
        json!({"cursor": "a1"}),
    );
    let origin: String = w.one("SELECT id FROM origin WHERE system = 'health'", &[]);
    w.ok("follow.stop", json!({"system": "health", "ref": STORE}));
    assert_eq!(cursor(&w, "phone-a"), None);
    // a stray batch of totals does not write a cursor back to a stopped store
    let stray = w.run("measurement.record", json!({"origin": {"system": "health", "ref": STORE, "device_id": "phone-a", "cursor": "a9"}, "days": []}));
    assert_eq!(stray.status, centraid_vault::CommandStatus::Failed);
    let again = pass_with(&w, "phone-a", json!([at_hour("w1", 7)]), json!({}));
    assert_eq!(again["added"], 0);
    assert_eq!(
        w.one::<String>("SELECT id FROM origin WHERE system = 'health'", &[]),
        origin
    );
    assert_eq!(
        w.count("SELECT COUNT(*) FROM activity WHERE kind = 'workout'"),
        1
    );
}

#[test]
fn taking_what_the_phone_says_of_a_workout_figure_follows_it_again() {
    let w = World::new("health_take");
    pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 5_234.5)],
        false,
    );
    let id = source_of(&w, "w:1");
    w.raw_result(&format!(
        "UPDATE activity SET distance_m = 6000.0, heart_bpm = 150 WHERE id = {}",
        common::sql_id(&id)
    ))
    .expect("a hand edit");
    let says = || {
        w.vault()
            .read(|c| differences(c, &id))
            .expect("differences")
    };
    assert_eq!(says().len(), 2);
    w.ok(
        "follow.take_stated",
        json!({"entity": id, "field": "distance_m"}),
    );
    assert_eq!(
        w.maybe::<f64>("SELECT distance_m FROM activity WHERE id = ?1", &[&id]),
        Some(5_234.5)
    );
    assert_eq!(says().len(), 1, "only the heart rate still differs");
    w.ok(
        "follow.take_stated",
        json!({"entity": id, "field": "heart_bpm"}),
    );
    assert!(says().is_empty());
    pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 7_000.0)],
        false,
    );
    assert_eq!(
        w.maybe::<f64>("SELECT distance_m FROM activity WHERE id = ?1", &[&id]),
        Some(7_000.0)
    );
}

#[test]
fn another_install_following_a_stopped_store_takes_the_origin_over_and_a_stray_cursor_does_not_revive_it()
 {
    let w = World::new("health_again_other");
    pass_with(
        &w,
        "phone-a",
        json!([at_hour("w1", 7)]),
        json!({"cursor": "anchor-1"}),
    );
    w.ok("follow.stop", json!({"system": "health", "ref": STORE}));
    w.ok(
        "follow.advance_cursor",
        json!({"system": "health", "ref": STORE, "device_id": "phone-a", "cursor": "anchor-9"}),
    );
    assert_eq!(cursor(&w, "phone-a"), None);
    assert!(
        w.one::<bool>(
            "SELECT retired_at IS NOT NULL FROM origin WHERE system = 'health'",
            &[]
        ),
        "still retired"
    );
    // the other install's pass revives it as its own, with no cursor and on the rows already there
    let again = pass_with(&w, "phone-b", json!([at_hour("w1", 7)]), json!({}));
    assert_eq!(again["added"], 0);
    assert_eq!(
        w.one::<String>("SELECT device_id FROM origin WHERE system = 'health'", &[]),
        "phone-b"
    );
    assert_eq!(
        w.count("SELECT COUNT(*) FROM origin WHERE system = 'health'"),
        1
    );
}

#[test]
fn daily_correction_undo_requires_complete_state_and_cannot_rewrite_the_store() {
    let w = World::new("daily-correction-undo");
    let key = json!({"day":"2026-03-02","metric":"steps"});
    let sync = |value| {
        record(
            &w,
            "phone-a",
            Some(&format!("anchor-{value}")),
            json!([
                {"day":"2026-03-02","metric":"steps","value":value}
            ]),
        );
    };
    sync(500);
    let set = |n| {
        w.ok(
            "measurement.add",
            json!({"day":"2026-03-02","metric":"steps","value":n}),
        )
    };
    let equal = set(500);
    assert_eq!(equal["changed"], false);
    assert!(equal["measurement_undo"].is_null());
    let no_change = w.ok("measurement.clear", key.clone());
    assert_eq!(no_change["changed"], false);
    assert!(no_change["measurement_undo"].is_null());
    assert_eq!(set(550)["changed"], true);
    let undo = w.ok("measurement.clear", key.clone())["measurement_undo"].clone();
    let held = || {
        w.vault().read(|db| {
            Ok(db.query_row(
                "SELECT value, stated_value FROM measurement WHERE day='2026-03-02' AND metric='steps'",
                [],
                |row| Ok((row.get::<_, f64>(0)?, row.get::<_, f64>(1)?)),
            )?)
        }).unwrap()
    };
    for state in ["expected_current", "restore"] {
        for key in ["value", "stated_value", "origin_id"] {
            let mut missing = undo.clone();
            missing[state].as_object_mut().unwrap().remove(key);
            w.refused("history.restore_many", json!({"measurements":[missing]}));
            assert_eq!(held(), (500.0, 500.0));
        }
    }
    let mut erased = undo.clone();
    erased["restore"] = Json::Null;
    w.refused("history.restore_many", json!({"measurements":[erased]}));
    for (state, field, replacement) in [
        ("restore", "stated_value", json!(700)),
        ("restore", "origin_id", undo["person_id"].clone()),
        ("expected_current", "value", json!(700)),
        ("expected_current", "stated_value", json!(700)),
        ("expected_current", "origin_id", undo["person_id"].clone()),
    ] {
        let mut forged = undo.clone();
        forged[state][field] = replacement;
        w.refused("history.restore_many", json!({"measurements":[forged]}));
    }
    assert_eq!(held(), (500.0, 500.0));
    w.ok("history.restore_many", json!({"measurements":[undo]}));
    assert_eq!(held(), (550.0, 500.0));
    sync(700);
    assert_eq!(held(), (550.0, 700.0));
    let stale = w.ok("measurement.clear", key.clone())["measurement_undo"].clone();
    sync(800);
    assert!(
        w.refused("history.restore_many", json!({"measurements":[stale]}))
            .contains("changed since")
    );
    assert_eq!(held(), (800.0, 800.0));
    let corrected = set(900)["measurement_undo"].clone();
    sync(900);
    assert!(
        w.refused("history.restore_many", json!({"measurements":[corrected]}))
            .contains("changed since")
    );
    assert_eq!(held(), (900.0, 900.0));
    sync(920);
    assert_eq!(held(), (920.0, 920.0));
}

#[test]
fn guarded_measurement_undo_restores_only_the_value_it_wrote() {
    let w = World::new("guarded-measurement-undo");
    let person_id = person(&w, "Figure owner");
    let created = w.ok(
        "measurement.add",
        json!({ "person_id": &person_id, "day": "2026-03-01", "metric": "steps", "value": 10 }),
    );
    let created_receipt = created["measurement_undo"].clone();
    assert_eq!(created_receipt["expected_current"]["value"], 10.0);
    assert_eq!(created_receipt["restore"], Json::Null);
    w.ok(
        "history.restore_many",
        json!({ "measurements": [created_receipt] }),
    );
    assert_eq!(
        w.one::<i64>("SELECT COUNT(*) FROM measurement WHERE person_id = ?1 AND day = '2026-03-01' AND metric = 'steps'", &[&person_id]),
        0
    );

    let logged = w.ok(
        "measurement.add",
        json!({ "person_id": &person_id, "day": "2026-03-01", "metric": "steps", "value": 10 }),
    );
    let receipt = w.ok(
        "measurement.add",
        json!({ "person_id": &person_id, "day": "2026-03-01", "metric": "steps", "value": 12 }),
    )["measurement_undo"]
        .clone();
    assert_eq!(receipt["restore"]["value"], 10.0);
    w.ok("history.restore_many", json!({ "measurements": [receipt] }));
    assert_eq!(
        w.one::<f64>("SELECT value FROM measurement WHERE person_id = ?1 AND day = '2026-03-01' AND metric = 'steps'", &[&person_id]),
        10.0
    );
    let noop = w.ok(
        "measurement.add",
        json!({ "person_id": &person_id, "day": "2026-03-01", "metric": "steps", "value": 10 }),
    );
    assert_eq!(noop["changed"], false);
    assert_eq!(noop["measurement_undo"], Json::Null);

    let stale = w.ok(
        "measurement.add",
        json!({ "person_id": &person_id, "day": "2026-03-01", "metric": "steps", "value": 12 }),
    )["measurement_undo"]
        .clone();
    w.ok(
        "measurement.add",
        json!({ "person_id": &person_id, "day": "2026-03-01", "metric": "steps", "value": 15 }),
    );
    assert!(
        w.refused("history.restore_many", json!({ "measurements": [stale] }))
            .contains("changed since")
    );
    assert_eq!(
        w.one::<f64>("SELECT value FROM measurement WHERE person_id = ?1 AND day = '2026-03-01' AND metric = 'steps'", &[&person_id]),
        15.0
    );
    assert!(logged["measurement_undo"].is_object());
}

#[test]
fn daily_edits_compare_missing_and_stored_figures_before_writing_the_whole_day() {
    let w = World::new("guarded-day-edit");
    let day = "2026-03-02";
    let stored = |metric| {
        w.maybe::<f64>(
            "SELECT value FROM measurement WHERE day = '2026-03-02' AND metric = ?1",
            &[metric],
        )
    };
    let old = w.ok(
        "measurement.add",
        json!({"day":day,"metric":"steps","value":1000}),
    )["measurement_undo"]["expected_current"]
        .clone();
    let request = json!({
        "day":day, "metric":"steps", "value":1200,
        "day_edit":{"expected_current":old, "others":[
            {"metric":"exercise_min","value":40,"expected_current":null},
            {"metric":"active_energy_kcal","value":130.5,"expected_current":null},
            {"metric":"sleep_min","value":420,"expected_current":null},
            {"metric":"resting_hr_bpm","value":68,"expected_current":null}
        ]}
    });
    for invalid in [
        json!({"metric":"exercise_min","value":70,"expected_current":null}),
        json!({"metric":"weight_kg","value":70,"expected_current":null}),
        json!({"metric":"resting_hr_bpm","value":-1,"expected_current":null}),
        json!({"metric":"resting_hr_bpm","value":70}),
        json!({"metric":"resting_hr_bpm","value":70,"expected_current":null,"day":"2026-03-01"}),
    ] {
        let mut bad = request.clone();
        bad["day_edit"]["others"][3] = invalid;
        w.refused("measurement.add", bad);
        assert_eq!(stored("steps"), Some(1000.));
        assert_eq!(stored("exercise_min"), None);
    }
    w.refused(
        "measurement.add",
        json!({
            "metric":"weight_kg","at":"2026-03-02T10:00:00Z","value":70,
            "day_edit":{"expected_current":null}
        }),
    );
    assert_eq!(w.count("SELECT COUNT(*) FROM reading"), 0);
    let saved = w.ok("measurement.add", request.clone());
    let receipt = &saved["measurement_undo"];
    assert_eq!(receipt["others"].as_array().unwrap().len(), 4);
    assert_eq!(stored("steps"), Some(1200.));
    assert_eq!(stored("active_energy_kcal"), Some(130.5));
    let noop = w.ok("measurement.add", request.clone());
    assert_eq!(noop["changed"], false);
    assert!(noop["measurement_undo"].is_null());
    for (key, wrong) in [
        ("metric", json!("steps")),
        ("origin_id", receipt["person_id"].clone()),
        ("day", json!("2026-03-01")),
    ] {
        let mut bad = receipt.clone();
        bad["others"][3][key] = wrong;
        w.refused("history.restore_many", json!({"measurements":[bad]}));
    }
    w.refused(
        "history.restore_many",
        json!({"measurements":[receipt,receipt]}),
    );
    assert_eq!(stored("steps"), Some(1200.));
    assert_eq!(stored("exercise_min"), Some(40.));
    let restored = w.ok("history.restore_many", json!({"measurements":[receipt]}));
    assert_eq!(restored["measurements"].as_array().unwrap().len(), 5);
    assert_eq!(stored("steps"), Some(1000.));
    assert_eq!(w.count("SELECT COUNT(*) FROM measurement"), 1);
    w.ok(
        "measurement.add",
        json!({"day":day,"metric":"resting_hr_bpm","value":64}),
    );
    assert!(
        w.refused("measurement.add", request)
            .contains("figures changed")
    );
    assert_eq!(stored("steps"), Some(1000.));
    assert_eq!(stored("exercise_min"), None);
    assert_eq!(stored("resting_hr_bpm"), Some(64.));
}

#[test]
fn the_first_figure_can_already_agree_and_undo_only_takes_back_the_other_changes() {
    let w = World::new("guarded-day-catchup");
    let day = "2026-03-02";
    let write = |steps, minutes, key: &str| {
        w.ok("measurement.record",json!({
            "origin":{"system":"health","ref":"store:primary","device_id":"phone","cursor":key},
            "days":[{"day":day,"metric":"steps","value":steps},{"day":day,"metric":"exercise_min","value":minutes}]
        }));
    };
    write(1000, 20, "before");
    let old = |metric, value| {
        let state = w.ok(
            "measurement.add",
            json!({"day":day,"metric":metric,"value":value}),
        )["measurement_undo"]
            .clone();
        w.ok("history.restore_many", json!({"measurements":[state]}));
        state["restore"].clone()
    };
    let steps = old("steps", 1010);
    let exercise = old("exercise_min", 21);
    write(1200, 20, "match");
    let receipt = w.ok(
        "measurement.add",
        json!({
            "day":day, "metric":"steps", "value":1200,
            "day_edit":{"expected_current":steps, "others":[
                {"metric":"exercise_min","value":40,"expected_current":exercise}
            ]}
        }),
    )["measurement_undo"]
        .clone();
    assert_eq!(receipt["metric"], "exercise_min");
    assert!(receipt.get("others").is_none());
    write(1300, 20, "more");
    w.ok("history.restore_many", json!({"measurements":[receipt]}));
    assert_eq!(
        w.one::<f64>("SELECT value FROM measurement WHERE metric='steps'", &[]),
        1300.
    );
    assert_eq!(
        w.one::<f64>(
            "SELECT value FROM measurement WHERE metric='exercise_min'",
            &[]
        ),
        20.
    );
}

#[test]
fn two_readings_in_same_minute_stay_distinct_and_tombstone_hashes_both_kinds() {
    let w = World::new("health-second-match-and-tombstone");
    pass(
        &w,
        "follow.health_readings",
        "phone-a",
        &[
            weight("r:1", "2026-03-04T07:00:00Z", 71.0),
            weight("r:2", "2026-03-04T07:00:25Z", 71.2),
        ],
        false,
    );
    pass(
        &w,
        "follow.health",
        "phone-a",
        &[run("w:1", "run", "2026-03-04T07:00:00Z", 4_000.0)],
        false,
    );
    assert_eq!(w.count("SELECT COUNT(*) FROM reading"), 2);
    assert_eq!(
        w.count("SELECT COUNT(*) FROM activity WHERE kind = 'workout'"),
        1
    );

    let r1 = source_of(&w, "r:1");
    let w1 = source_of(&w, "w:1");
    w.ok("entity.trash", json!({ "ids": [&r1, &w1] }));
    w.ok("entity.purge", json!({ "id": &r1 }));
    w.ok("entity.purge", json!({ "id": &w1 }));
    // Both the reading tombstone (via entity_kind = 'reading') and workout tombstone (entity_kind = 'workout')
    // get distinct source_fingerprint rows.
    assert_eq!(
        w.count("SELECT COUNT(*) FROM source_fingerprint"),
        2,
        "expected fingerprints for both reading and workout sources"
    );
}

#[test]
fn offset_min_and_sleep_on_persist_and_csv_uses_stored_offset() {
    let w = World::new("health-offset-and-sleep-on");
    let ada = person(&w, "Ada");
    let r = id_of(
        &w.ok(
            "measurement.add",
            json!({
                "metric": "weight_kg",
                "at": "2026-03-04T07:00:00Z",
                "offset_min": 330,
                "sleep_on": "2026-03-04",
                "value": 70.5
            }),
        ),
        "id",
    );
    w.ok(
        "workout.add",
        json!({
            "kind": "run",
            "starts": "2026-03-04T08:00:00Z",
            "offset_min": -300
        }),
    );
    w.ok(
        "touch.add",
        json!({
            "people": [ada],
            "kind": "Call",
            "starts": "2026-03-04T09:00:00Z",
            "offset_min": 60
        }),
    );
    assert_eq!(
        w.one::<i64>("SELECT offset_min FROM reading WHERE id = ?1", &[&r]),
        330
    );
    assert_eq!(
        w.one::<String>("SELECT sleep_on FROM reading WHERE id = ?1", &[&r]),
        "2026-03-04"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT offset_min FROM activity WHERE kind = 'workout'",
            &[]
        ),
        -300
    );
    assert_eq!(
        w.one::<i64>("SELECT offset_min FROM activity WHERE kind = 'touch'", &[]),
        60
    );

    let (_, readings_csv) = file(&w, json!({ "what": "readings" }));
    assert!(
        readings_csv.contains("2026-03-04T12:30:00+05:30"),
        "{readings_csv}"
    );
    let (_, workouts_csv) = file(&w, json!({ "what": "workouts" }));
    assert!(
        workouts_csv.contains("2026-03-04T03:00:00-05:00"),
        "{workouts_csv}"
    );
}

#[test]
fn apple_health_export_xml_streams_records_workouts_and_wake_day_sleep_idempotently() {
    let w = World::new("apple-health-xml");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE HealthData [
<!ELEMENT HealthData (Record|Workout)*>
]>
<HealthData locale="en_US">
  <Record type="HKQuantityTypeIdentifierBodyMass" sourceName="Scale" unit="lb" startDate="2026-03-01 07:30:15 -0500" endDate="2026-03-01 07:30:15 -0500" value="160.0"/>
  <Record type="HKQuantityTypeIdentifierBloodPressureSystolic" sourceName="Cuff" unit="mmHg" startDate="2026-03-01 08:00:00 -0500" endDate="2026-03-01 08:00:00 -0500" value="118"/>
  <Record type="HKQuantityTypeIdentifierBloodPressureDiastolic" sourceName="Cuff" unit="mmHg" startDate="2026-03-01 08:00:00 -0500" endDate="2026-03-01 08:00:00 -0500" value="76"/>
  <Record type="HKQuantityTypeIdentifierBloodGlucose" sourceName="Meter" unit="mg/dL" startDate="2026-03-01 09:00:00 -0500" endDate="2026-03-01 09:00:00 -0500" value="90.091"/>
  <Record type="HKCategoryTypeIdentifierSleepAnalysis" sourceName="Watch" startDate="2026-03-01 23:30:00 +0530" endDate="2026-03-02 07:00:00 +0530" value="HKCategoryValueSleepAnalysisAsleepCore"/>
  <Record type="HKQuantityTypeIdentifierStepCount" sourceName="Phone" unit="count" startDate="2026-03-02 10:00:00 +0530" endDate="2026-03-02 10:30:00 +0530" value="3200"/>
  <Record type="HKQuantityTypeIdentifierStepCount" sourceName="Phone" unit="count" startDate="2026-03-02 14:00:00 +0530" endDate="2026-03-02 14:30:00 +0530" value="1800"/>
  <Workout workoutActivityType="HKWorkoutActivityTypeRunning" duration="30" durationUnit="min" totalDistance="5" totalDistanceUnit="km" totalEnergyBurned="320" totalEnergyBurnedUnit="kcal" sourceName="Apple Watch" startDate="2026-03-02 06:30:00 +0530" endDate="2026-03-02 07:00:00 +0530"/>
</HealthData>"#;

    let first = w.ok(
        "health.import_apple_xml",
        json!({ "xml": xml, "label": "iphone-export.xml" }),
    );
    assert_eq!(first["readings_added"], 3);
    assert_eq!(first["workouts_added"], 1);
    assert_eq!(first["measurements_written"], 3);
    assert_eq!(first["skipped_existing"], 0);

    let owner_id = owner(&w);
    // Body mass lb -> kg (~72.57 kg) & offset_min (-300)
    let weight: f64 = w.one(
        "SELECT value FROM reading WHERE person_id = ?1 AND metric = 'weight_kg'",
        &[&owner_id],
    );
    assert!((weight - 72.574_779_2).abs() < 1e-4, "{weight}");
    assert_eq!(
        w.one::<i64>(
            "SELECT offset_min FROM reading WHERE person_id = ?1 AND metric = 'weight_kg'",
            &[&owner_id]
        ),
        -300
    );
    assert_eq!(
        w.one::<String>(
            "SELECT arrived_via || '|' || arrived_label FROM entity WHERE kind = 'reading' LIMIT 1",
            &[]
        ),
        "apple_health|iphone-export.xml"
    );
    // Overnight sleep ends 2026-03-02 07:00 +0530 -> wake day 2026-03-02 (450 min)
    assert_eq!(
        w.one::<f64>(
            "SELECT value FROM measurement WHERE person_id = ?1 AND day = '2026-03-02' AND metric = 'sleep_min'",
            &[&owner_id]
        ),
        450.0
    );
    assert_eq!(
        w.one::<f64>(
            "SELECT value FROM measurement WHERE person_id = ?1 AND day = '2026-03-02' AND metric = 'sleep_core_min'",
            &[&owner_id]
        ),
        450.0
    );
    // Steps accumulated per day = 5000
    assert_eq!(
        w.one::<f64>(
            "SELECT value FROM measurement WHERE person_id = ?1 AND day = '2026-03-02' AND metric = 'steps'",
            &[&owner_id]
        ),
        5000.0
    );
    // Workout imported with offset_min = 330, 5000m, 1800s
    assert_eq!(
        w.one::<i64>(
            "SELECT offset_min FROM activity WHERE kind = 'workout'",
            &[]
        ),
        330
    );
    assert_eq!(
        w.one::<f64>(
            "SELECT distance_m FROM activity WHERE kind = 'workout'",
            &[]
        ),
        5000.0
    );

    // Stream via file path as second idempotent pass: adds 0 rows.
    let tmp =
        std::path::PathBuf::from(format!("/tmp/apple-health-test-{}.xml", std::process::id()));
    std::fs::write(&tmp, xml).expect("write xml temp file");
    let second = w.ok(
        "health.import_apple_xml",
        json!({ "path": tmp.to_string_lossy() }),
    );
    let _ = std::fs::remove_file(&tmp);
    assert_eq!(second["readings_added"], 0);
    assert_eq!(second["workouts_added"], 0);
    assert_eq!(second["measurements_written"], 0);
    assert_eq!(second["skipped_existing"], 4);
}

#[test]
fn apple_health_imports_stage_1a_scalar_metrics_and_sleep_stages() {
    let w = World::new("apple-health-stage1a");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<HealthData locale="en_US">
  <Record type="HKCategoryTypeIdentifierSleepAnalysis" startDate="2026-04-01 23:00:00 +0000" endDate="2026-04-02 01:00:00 +0000" value="HKCategoryValueSleepAnalysisInBed"/>
  <Record type="HKCategoryTypeIdentifierSleepAnalysis" startDate="2026-04-02 00:00:00 +0000" endDate="2026-04-02 01:30:00 +0000" value="HKCategoryValueSleepAnalysisAsleepDeep"/>
  <Record type="HKCategoryTypeIdentifierSleepAnalysis" startDate="2026-04-02 01:30:00 +0000" endDate="2026-04-02 02:30:00 +0000" value="HKCategoryValueSleepAnalysisAsleepREM"/>
  <Record type="HKCategoryTypeIdentifierSleepAnalysis" startDate="2026-04-02 02:30:00 +0000" endDate="2026-04-02 02:45:00 +0000" value="HKCategoryValueSleepAnalysisAwake"/>
  <Record type="HKCategoryTypeIdentifierAppleStandHour" startDate="2026-04-02 09:00:00 +0000" endDate="2026-04-02 10:00:00 +0000" value="HKCategoryValueAppleStandHourStood"/>
  <Record type="HKCategoryTypeIdentifierAppleStandHour" startDate="2026-04-02 10:00:00 +0000" endDate="2026-04-02 11:00:00 +0000" value="HKCategoryValueAppleStandHourIdle"/>
  <Record type="HKQuantityTypeIdentifierFlightsClimbed" unit="count" startDate="2026-04-02 11:00:00 +0000" endDate="2026-04-02 11:10:00 +0000" value="7"/>
  <Record type="HKQuantityTypeIdentifierDistanceWalkingRunning" unit="km" startDate="2026-04-02 12:00:00 +0000" endDate="2026-04-02 12:30:00 +0000" value="2.5"/>
  <Record type="HKQuantityTypeIdentifierBasalEnergyBurned" unit="kcal" startDate="2026-04-02 12:00:00 +0000" endDate="2026-04-02 13:00:00 +0000" value="1500"/>
  <Record type="HKQuantityTypeIdentifierHeartRateVariabilitySDNN" unit="ms" startDate="2026-04-02 06:00:00 +0000" endDate="2026-04-02 06:01:00 +0000" value="54.2"/>
  <Record type="HKQuantityTypeIdentifierOxygenSaturation" unit="%" startDate="2026-04-02 06:02:00 +0000" endDate="2026-04-02 06:02:00 +0000" value="0.98"/>
  <Record type="HKQuantityTypeIdentifierRespiratoryRate" unit="count/min" startDate="2026-04-02 06:03:00 +0000" endDate="2026-04-02 06:03:00 +0000" value="15.5"/>
  <Record type="HKQuantityTypeIdentifierVO2Max" unit="mL/kg·min" startDate="2026-04-02 06:04:00 +0000" endDate="2026-04-02 06:04:00 +0000" value="44.8"/>
  <Record type="HKQuantityTypeIdentifierHeight" unit="m" startDate="2026-04-02 06:05:00 +0000" endDate="2026-04-02 06:05:00 +0000" value="1.78"/>
  <Record type="HKQuantityTypeIdentifierBodyMassIndex" unit="count" startDate="2026-04-02 06:06:00 +0000" endDate="2026-04-02 06:06:00 +0000" value="22.4"/>
  <Record type="HKQuantityTypeIdentifierBodyFatPercentage" unit="%" startDate="2026-04-02 06:07:00 +0000" endDate="2026-04-02 06:07:00 +0000" value="0.185"/>
  <Record type="HKQuantityTypeIdentifierLeanBodyMass" unit="kg" startDate="2026-04-02 06:08:00 +0000" endDate="2026-04-02 06:08:00 +0000" value="58.1"/>
</HealthData>"#;

    let res = w.ok("health.import_apple_xml", json!({ "xml": xml }));
    assert_eq!(res["readings_added"], 8);
    assert_eq!(res["measurements_written"], 9);

    let owner_id = owner(&w);
    for (metric, expected) in [
        ("sleep_min", 150.0),
        ("sleep_deep_min", 90.0),
        ("sleep_rem_min", 60.0),
        ("sleep_awake_min", 15.0),
        ("sleep_in_bed_min", 120.0),
        ("stand_hours", 1.0),
        ("flights_climbed", 7.0),
        ("distance_walk_run_m", 2500.0),
        ("basal_energy_kcal", 1500.0),
    ] {
        let got: f64 = w.one(
            "SELECT value FROM measurement WHERE person_id = ?1 AND day = '2026-04-02' AND metric = ?2",
            &[&owner_id, metric],
        );
        assert!((got - expected).abs() < 1e-4, "{metric}: {got}");
    }
    for (metric, expected) in [
        ("hrv_sdnn_ms", 54.2),
        ("spo2_pct", 98.0),
        ("respiratory_rate_bpm", 15.5),
        ("vo2_max", 44.8),
        ("height_cm", 178.0),
        ("bmi", 22.4),
        ("body_fat_pct", 18.5),
        ("lean_body_mass_kg", 58.1),
    ] {
        let got: f64 = w.one(
            "SELECT value FROM reading WHERE person_id = ?1 AND metric = ?2",
            &[&owner_id, metric],
        );
        assert!((got - expected).abs() < 1e-4, "{metric}: {got}");
    }
}
