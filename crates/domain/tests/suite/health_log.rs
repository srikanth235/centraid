use super::common::World;
use centraid_domain::apps::health::gym;
use centraid_domain::read::Args;
use centraid_vault::CommandStatus;
use serde_json::{Value, json};

fn refused(world: &World, name: &str, input: Value) {
    match world.vault.execute(
        &world.registry,
        &centraid_vault::Principal::owner("phone"),
        &centraid_vault::Command::new(name, input),
    ) {
        Ok(outcome) => {
            assert_eq!(outcome.status, CommandStatus::Failed, "{name}");
            assert!(
                outcome
                    .reason
                    .is_some_and(|reason| !reason.trim().is_empty())
            );
        }
        Err(centraid_vault::VaultError::Refused { sentence }) => assert!(!sentence.is_empty()),
        Err(error) => panic!("{name}: {error}"),
    }
}

fn press(kg: f64) -> Value {
    json!({"name":"Bench press","muscle":"Chest","rest_s":120,"sets":[
        {"kg":kg,"reps":8,"done":true},{"kg":kg,"reps":7,"done":true},{"done":false}
    ]})
}

#[test]
fn gym_saves_in_order_and_finds_the_previous_sets_in_one_read() {
    let world = World::new("gym-session");
    assert!((95..=110).contains(&gym::EXERCISES.len()));
    let old = world.vault.ids().next();
    let former = json!({"id":old,"starts":"2026-03-01T08:00:00Z","ends":"2026-03-01T09:00:00Z","exercises":[press(60.)]});
    world.ok("workout.add", former.clone());
    refused(&world, "workout.add", former);
    let id = world.vault.ids().next();
    let custom = json!({"name":"My row","muscle":"Back","rest_s":75,"sets":[{"done":false}]});
    let created = world.ok(
        "workout.add",
        json!({"id":id,"starts":"2026-03-08T08:00:00Z","exercises":[custom,press(62.5)]}),
    );
    let reader = world.reader();
    let run = || reader.run(&gym::RUNNING, &Args::new()).unwrap().rows;
    let session = || {
        reader
            .run(&gym::SESSION, &Args::new().text("id", &id))
            .unwrap()
            .rows
    };
    assert_eq!(run()[0].id, id);
    let rows = session();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "My row");
    assert_eq!(rows[0].rest_s, 75);
    assert!(rows[0].previous.is_empty());
    assert_eq!(rows[1].previous.len(), 2);
    assert_eq!(rows[1].previous[1].kg, Some(60.));
    assert_eq!(rows[1].sets[0].kg, Some(62.5));
    assert_eq!(created["rev"], rows[0].rev);
    let edit = json!({"id":id,"expected_rev":created["rev"],"exercises":[press(65.),custom]});
    let changed = world.ok("workout.edit", edit.clone());
    refused(&world, "workout.edit", edit);
    assert_eq!(session()[0].sets[0].kg, Some(65.));
    let end = json!({"id":id,"expected_rev":changed["rev"],"exercises":[press(65.),custom],"ends":"2026-03-08T09:00:00Z"});
    world.ok("workout.edit", end.clone());
    refused(&world, "workout.edit", end);
    assert!(run().is_empty());
    let used = || {
        reader
            .run(
                &gym::USED,
                &Args::new().text("query", "row").text("muscle", "Back"),
            )
            .unwrap()
            .rows
    };
    assert_eq!(used()[0].name, "My row");
    world.ok("history.undo", json!({"id":id}));
    assert_eq!(run()[0].id, id);
    assert!(used().is_empty());
    world.ok("entity.trash", json!({"id":old}));
    assert!(session()[0].previous.is_empty());
    world.ok("entity.restore", json!({"id":old}));
    assert_eq!(session()[0].previous.len(), 2);
    world.ok("entity.trash", json!({"id":id}));
    assert!(run().is_empty());
    world.ok("entity.purge", json!({"id":id}));
    let db = rusqlite::Connection::open(world.vault.path()).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM workout_exercise", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(
        db.execute("UPDATE workout_exercise SET sets='[{\"done\":true}]'", [])
            .is_err()
    );
}

#[test]
fn invalid_exercises_and_imports_never_leave_half_a_workout() {
    let world = World::new("bad-gym");
    let mut record = json!({"id":world.vault.ids().next(),"starts":"2026-01-01T09:00:00Z","exercises":[press(75.),press(80.)]});
    refused(&world, "workout.add", record.clone());
    record["exercises"] = json!([press(-1.)]);
    refused(&world, "workout.add", record.clone());
    record["exercises"] = json!([press(45.)]);
    let entry = json!({"kind":"gym","input":record});
    world.ok("health.import", entry.clone());
    refused(&world, "health.import", entry);
    assert_eq!(
        world
            .reader()
            .run(&gym::RUNNING, &Args::new())
            .unwrap()
            .rows
            .len(),
        1
    );
}

#[test]
fn workout_shape_selects_and_guards_the_exercise_session() {
    let world = World::new("workout-shapes");
    let id = world.vault.ids().next();
    let starts = "2026-01-01T09:00:00Z";
    let ends = "2026-01-01T10:00:00Z";
    let pending = json!([{"name":"Press","muscle":"Chest","rest_s":60,"sets":[{"done":false}]}]);
    let closed = json!([press(35.)]);
    for bad in [
        json!({"starts": starts, "exercises":pending}),
        json!({"id":id,"starts":starts,"exercises":[]}),
        json!({"id":id,"starts":starts,"exercises":pending,"ends":ends}),
        json!({"id":id,"starts":"2026-01-01","exercises":closed}),
        json!({"id":id,"starts":starts,"exercises":closed,"distance_m":5}),
    ] {
        refused(&world, "workout.add", bad);
    }
    refused(
        &world,
        "health.import",
        json!({"kind":"gym","input":{"id":id,"starts":starts}}),
    );
    let open = world.ok(
        "workout.add",
        json!({"id":id,"starts":starts,"exercises":pending}),
    );
    let changed = world.ok(
        "workout.edit",
        json!({"id":id,"title":"Chest","expected_rev":open["rev"]}),
    );
    for bad in [
        json!({"id":id,"exercises":closed}),
        json!({"id":id,"ends":ends}),
        json!({"id":id,"expected_rev":changed["rev"],"exercises":pending,"ends":ends}),
        json!({"id":id,"expected_rev":changed["rev"],"exercises":closed,"starts":starts}),
    ] {
        refused(&world, "workout.edit", bad);
    }
    let finished = world.ok(
        "workout.edit",
        json!({"id":id,"expected_rev":changed["rev"],"exercises":closed,"ends":ends}),
    );
    refused(
        &world,
        "workout.edit",
        json!({"id":id,"expected_rev":finished["rev"],"exercises":pending}),
    );
    let run = world.ok(
        "workout.add",
        json!({"starts":starts,"kind":"Run","distance_m":400}),
    );
    refused(
        &world,
        "workout.edit",
        json!({"id":run["id"],"expected_rev":1,"exercises":closed}),
    );
}

#[test]
fn medicine_changes_only_the_future_and_supply_counts_only_taken_doses() {
    use centraid_domain::apps::health::medicine::{DAY, Status};
    use centraid_vault::time::zone::FireZone;
    let world = World::new("medicine-supply");
    let id = world.vault.ids().next();
    let plan = json!({"starts_on":"2026-01-01","dose":"1 tablet","note":"With food","rule":"FREQ=DAILY","times":["13:00","08:00"],"supply":11});
    let mut bad = plan.clone();
    bad["times"] = json!(["08:00", "08:00"]);
    refused(
        &world,
        "medicine.add",
        json!({"id":id,"title":"Vitamin D","plan":bad}),
    );
    let saved = world.ok(
        "medicine.add",
        json!({"id":id,"title":"Vitamin D","low_at":10,"plan":plan}),
    );
    let reader = world.reader();
    let read = |day: &str| {
        reader
            .run(&DAY, &Args::new().day("day", day).text("query", "vita"))
            .unwrap()
            .rows
            .remove(0)
    };
    let today = || read("2026-01-02");
    assert_eq!(today().rev, saved["rev"].as_i64().unwrap());
    assert_eq!(today().supply, Some(11));
    assert_eq!(today().low(), Some(false));
    let dose = |slot: &str, status: &str, rev: i64| json!({"id":id,"expected_rev":rev,"dose":{"day":"2026-01-02","slot":slot,"status":status,"at":"2026-01-02T08:05:00Z"}});
    refused(
        &world,
        "medicine.record",
        dose("09:00", "taken", today().rev),
    );
    let first = dose("08:00", "skipped", today().rev);
    world.ok("medicine.record", first.clone());
    assert_eq!(today().rev, 1);
    refused(&world, "medicine.record", first);
    assert_eq!(today().supply, Some(11));
    world.ok("medicine.record", dose("13:00", "taken", today().rev));
    assert_eq!(today().supply, Some(10));
    assert_eq!(today().low(), Some(true));
    let doses = today().doses(&FireZone::named("UTC").unwrap());
    assert_eq!(doses[0].recorded.as_ref().unwrap().status, Status::Skipped);
    assert_eq!(doses[1].recorded.as_ref().unwrap().status, Status::Taken);
    world.ok("history.undo", json!({"id":id}));
    assert_eq!(today().supply, Some(11));
    assert_eq!(today().recorded.len(), 1);
    let mut next = json!({"id":id,"expected_rev":today().rev,"zone":"UTC","plan":{"starts_on":"2026-01-02","dose":"2 tablets","times":["07:00"],"rule":"FREQ=WEEKLY;BYDAY=MO"}});
    refused(&world, "medicine.edit", next.clone());
    next["plan"]["starts_on"] = json!("2026-01-05");
    world.ok("medicine.edit", next.clone());
    refused(&world, "medicine.edit", next);
    assert_eq!(today().plan.dose, "1 tablet");
    assert_eq!(read("2026-01-05").plan.dose, "2 tablets");
    assert_eq!(read("2026-01-05").supply, Some(11));
    assert!(
        read("2026-01-06")
            .doses(&FireZone::named("UTC").unwrap())
            .is_empty()
    );
    assert!(read("2026-01-12").recorded.is_empty());
}

#[test]
fn medicine_times_travel_and_use_the_vault_gap_and_fold_rules() {
    use centraid_domain::apps::health::medicine::DAY;
    use centraid_vault::time::zone::FireZone;
    let world = World::new("travel-medicine");
    world.ok("medicine.add",json!({"id":world.vault.ids().next(),"title":"Daily","plan":{"starts_on":"2026-01-01","dose":"one","times":["01:30","02:30"],"rule":"FREQ=DAILY"}}));
    let reader = world.reader();
    let doses = |day: &str, zone: &str| {
        reader
            .run(&DAY, &Args::new().day("day", day).text("query", ""))
            .unwrap()
            .rows[0]
            .doses(&FireZone::named(zone).unwrap())
    };
    let gap = doses("2026-03-08", "America/New_York");
    assert_eq!(gap[1].due, "2026-03-08T07:30:00.000Z");
    let fold = doses("2026-11-01", "America/New_York");
    assert_eq!(fold.len(), 2);
    assert_eq!(fold[0].due, "2026-11-01T05:30:00.000Z");
    assert_eq!(
        doses("2026-11-01", "Asia/Kolkata")[0].due,
        "2026-10-31T20:00:00.000Z"
    );
}

fn cycle_save(world: &World, day: &str, flow: &str) -> String {
    world.made("cycle_day.add",json!({"id":world.vault.ids().next(),"day":day,"bleeding":flow,"feelings":["tired","calm"],"note":"Private marker"}))
}

#[test]
fn periods_come_from_live_consecutive_days_and_need_two_complete_intervals() {
    use centraid_domain::apps::health::cycle::{DAYS, PERIODS, day_number, estimate};
    let world = World::new("private-cycles");
    let reader = world.reader();
    let today = "2026-06-07";
    let periods = || {
        reader
            .run(&PERIODS, &Args::new().day("today", today))
            .unwrap()
            .rows
    };
    let source = cycle_save(&world, "2026-04-01", "light");
    let middle = cycle_save(&world, "2026-04-02", "heavy");
    cycle_save(&world, "2026-04-03", "medium");
    cycle_save(&world, "2026-04-10", "none");
    cycle_save(&world, "2026-04-29", "medium");
    let two = periods();
    assert_eq!(two.len(), 2);
    assert_eq!(two[1].first, "2026-04-01");
    assert_eq!(two[1].last, "2026-04-03");
    assert!(estimate(&two, today).is_none());
    cycle_save(&world, "2026-06-01", "light");
    cycle_save(&world, "2026-06-10", "light");
    let three = periods();
    assert_eq!(three.len(), 3);
    assert_eq!(day_number(&three, today), Some(7));
    let forecast = estimate(&three, today).unwrap();
    assert_eq!(forecast.whole_cycles, 2);
    assert_eq!(forecast.earliest, "2026-06-29");
    assert_eq!(forecast.latest, "2026-07-04");
    world.ok("entity.trash", json!({"id":middle}));
    assert_eq!(periods().len(), 4);
    let discarded = reader
        .run(&centraid_domain::apps::health::TRASH_NAMES, &Args::new())
        .unwrap()
        .rows;
    assert_eq!(discarded[0].title, "2026-04-02");
    world.ok("entity.restore", json!({"id":middle}));
    assert_eq!(periods(), three);
    let entries = || {
        reader
            .run(
                &DAYS,
                &Args::new()
                    .day("from_day", "2026-04-01")
                    .day("to_day", "2026-04-28")
                    .text("query", "private"),
            )
            .unwrap()
            .rows
    };
    assert_eq!(entries().len(), 4);
    let edit =
        json!({"id":source,"expected_rev":entries()[3].rev,"day":"2026-04-01","bleeding":"none"});
    world.ok("cycle_day.edit", edit.clone());
    refused(&world, "cycle_day.edit", edit);
    assert_eq!(entries().len(), 3);
    world.ok("history.undo", json!({"id":source}));
    assert_eq!(entries().len(), 4);
    refused(
        &world,
        "cycle_day.add",
        json!({"id":world.vault.ids().next(),"day":"2026-04-01","bleeding":"heavy"}),
    );
    refused(
        &world,
        "cycle_day.add",
        json!({"id":world.vault.ids().next(),"day":"2026-02-29","bleeding":"none"}),
    );
}

#[test]
fn cycle_estimate_uses_at_most_six_intervals_and_never_averages_a_running_interval() {
    use centraid_domain::apps::health::cycle::{Period, estimate};
    let today = "2026-08-18";
    let mut periods: Vec<_> = (0..=6)
        .map(|i| {
            let first = centraid_domain::civil::shift_day("2026-08-01", -28 * i).unwrap();
            Period {
                last: first.clone(),
                first,
            }
        })
        .collect();
    periods.push(Period {
        first: "2025-10-10".into(),
        last: "2025-10-14".into(),
    });
    let result = estimate(&periods, today).unwrap();
    assert_eq!(result.whole_cycles, 6);
    assert_eq!(result.usual_days, 28);
    assert_eq!(result.earliest, result.latest);
    assert_eq!(result.latest, "2026-08-29");
}

#[test]
fn cycle_data_is_confined_to_health_when_there_is_no_explicit_question() {
    use centraid_domain::{
        apps::{entity, health::cycle},
        chat_query,
        read::ReadError,
    };
    use centraid_vault::{index, model::Kind};
    let world = World::new("cycle-privacy");
    let id = cycle_save(&world, "2026-01-01", "heavy");
    cycle_save(&world, "2026-01-29", "light");
    cycle_save(&world, "2026-02-26", "medium");
    let reader = world.reader();
    assert!(
        reader
            .run(&entity::LIVE_COUNTS_BY_KIND, &Args::new())
            .unwrap()
            .rows
            .iter()
            .all(|row| row.kind != "cycle_day")
    );
    assert!(
        world
            .vault
            .read(|db| index::text_of(db, &id, Kind::CycleDay))
            .unwrap()
            .is_none()
    );
    assert!(chat_query::kind("cycle_day").is_err());
    for name in [
        "home.details",
        "widget.details",
        "search.details",
        "chat.details",
    ] {
        let mut declared = cycle::DAYS.decl;
        declared.name = name;
        assert!(
            matches!(reader.inspect(&declared), Err(ReadError::Refused { .. })),
            "{name}"
        );
    }
    let periods = reader
        .run(&cycle::PERIODS, &Args::new().day("today", "2026-03-01"))
        .unwrap()
        .rows;
    assert!(cycle::estimate(&periods, "2026-03-01").is_some());
}

#[test]
fn food_totals_count_omissions_and_keep_reported_zero() {
    use centraid_domain::apps::health::food::{self, DAY, MEALS};
    let world = World::new("food-totals");
    let reader = world.reader();
    let day = Args::new().day("day", "2026-06-14");
    let meals = || reader.run(&MEALS, &day).unwrap().rows;
    assert!(food::total(&meals()).is_none());
    for item in [
        json!({"meal":"snacks","title":"Samosa"}),
        json!({"meal":"breakfast","title":"Tea","kcal":0}),
        json!({"meal":"dinner","title":"Dal","kcal":420,"protein_g":20}),
        json!({"meal":"lunch","title":"Rice","kcal":100.5,"fat_g":0}),
        json!({"meal":"lunch","title":"Curd","protein_g":5}),
    ] {
        let mut input = item;
        input["day"] = json!("2026-06-14");
        input["id"] = json!(world.vault.ids().next());
        world.ok("food_entry.add", input);
    }
    let summary = meals();
    assert_eq!(summary.len(), 4);
    assert_eq!(summary[0].totals.kcal.amount, Some(0.));
    assert_eq!(summary[3].totals.kcal.amount, None);
    let total = food::total(&summary).unwrap();
    assert_eq!(total.items, 5);
    assert_eq!(total.no_figures, 1);
    assert_eq!(total.kcal.amount, Some(520.5));
    assert_eq!(total.kcal.missing, 2);
    assert_eq!(total.protein_g.amount, Some(25.));
    assert_eq!(total.protein_g.missing, 3);
    assert_eq!(total.carbs_g.amount, None);
    assert_eq!(total.carbs_g.missing, 5);
    assert_eq!(total.fat_g.amount, Some(0.));
    assert_eq!(total.fat_g.missing, 4);
    let yesterday = reader
        .run(&DAY, &food::yesterday("2026-06-15").unwrap())
        .unwrap()
        .rows;
    assert_eq!(yesterday.len(), 5);
    assert_eq!(yesterday[0].entry.title, "Tea");
    assert_eq!(yesterday[4].entry.title, "Samosa");
}

#[test]
fn food_search_and_frequent_choices_follow_undo_and_trash() {
    use centraid_domain::apps::health::food::{HISTORY, often};
    let world = World::new("food-often");
    let reader = world.reader();
    let id = world.vault.ids().next();
    let initial = json!({"id":id,"meal":"snacks","day":"2026-06-15","title":" Curd ","amount":"one small bowl","kcal":90});
    for (field, bad) in [
        ("title", json!(" ")),
        ("kcal", json!(-1)),
        ("day", json!("2026-06-31")),
    ] {
        let mut item = initial.clone();
        item[field] = bad;
        refused(&world, "food_entry.add", item);
    }
    world.ok(
        "food_entry.add",
        json!({"id":world.vault.ids().next(),"title":"curd","day":"2026-06-14","meal":"lunch"}),
    );
    let current = world.ok("food_entry.add", initial.clone());
    refused(&world, "food_entry.add", initial);
    let recent = || often(&reader, "2026-06-15").unwrap();
    assert_eq!(recent()[0].times, 2);
    assert_eq!(recent()[0].last.amount.as_deref(), Some("one small bowl"));
    let search = || {
        reader
            .run(
                &HISTORY,
                &Args::new().day("day", "2026-06-15").text("query", "URD"),
            )
            .unwrap()
            .rows
    };
    assert_eq!(search().len(), 2);
    let edit = json!({"id":id,"expected_rev":current["rev"],"meal":"lunch","day":"2026-06-15","title":"Soup"});
    world.ok("food_entry.edit", edit.clone());
    refused(&world, "food_entry.edit", edit);
    assert_eq!(search().len(), 1);
    assert!(recent().is_empty());
    world.ok("history.undo", json!({"id":id}));
    assert_eq!(recent()[0].last.kcal, Some(90.));
    world.ok("entity.trash", json!({"id":id}));
    assert!(recent().is_empty());
    world.ok("entity.restore", json!({"id":id}));
    assert_eq!(recent().len(), 1);
}

#[test]
fn water_respects_each_local_day_and_keeps_missing_days_empty() {
    use centraid_domain::apps::health::water::{DAY, SIZES, WEEK};
    let world = World::new("water-week");
    let reader = world.reader();
    let args = Args::new().day("day", "2026-06-15");
    let week = || reader.run(&WEEK, &args).unwrap().rows;
    let today = || reader.run(&DAY, &args).unwrap().rows;
    let sizes = || reader.run(&SIZES, &Args::new()).unwrap().rows.remove(0);
    assert!(week().is_empty());
    assert_eq!(sizes().glass_ml, 250);
    assert_eq!(sizes().bottle_ml, 500);
    let glass =
        |at: &str| json!({"id":world.vault.ids().next(),"at":at,"offset_min":330,"size":"glass"});
    let old = glass("2026-06-08T18:29:59Z");
    world.ok("water.add", old);
    assert!(week().is_empty());
    let mut first = glass("2026-06-08T18:30:00Z");
    first["ml"] = json!(300);
    world.ok("water.add", first.clone());
    refused(&world, "water.add", first);
    assert_eq!(week()[0].day, "2026-06-09");
    assert_eq!(sizes().glass_ml, 300);
    let saved = world.ok("water.add", glass("2026-06-14T23:45:00Z"));
    assert_eq!(saved["ml"], 300);
    let mut bottle = glass("2026-06-15T09:30:00Z");
    bottle["size"] = json!("bottle");
    bottle["ml"] = json!(650);
    world.ok("water.add", bottle);
    assert_eq!(sizes().bottle_ml, 650);
    let mut other = glass("2026-06-15T10:00:00Z");
    other["size"] = json!("other");
    refused(&world, "water.add", other.clone());
    other["ml"] = json!(0);
    refused(&world, "water.add", other.clone());
    other["ml"] = json!(125);
    let answer = world.ok("water.add", other);
    assert_eq!(week().len(), 2);
    assert_eq!(week()[1].ml, 1075);
    assert_eq!(week()[1].drinks, 3);
    assert_eq!(today()[0].id, answer["id"]);
    let rev = today()[0].rev;
    refused(
        &world,
        "water.remove",
        json!({"id":answer["id"],"expected_rev":rev+1}),
    );
    let remove = json!({"id":answer["id"],"expected_rev":rev});
    let removed = world.ok("water.remove", remove.clone());
    refused(&world, "water.remove", remove);
    assert_eq!(week()[1].ml, 950);
    world.ok(
        "water.restore",
        json!({"id":answer["id"],"expected_rev":removed["rev"]}),
    );
    assert_eq!(week()[1].ml, 1075);
    let weight = world.made(
        "measurement.add",
        json!({"metric":"weight_kg","at":"2026-06-15T09:00:00Z","value":70}),
    );
    refused(
        &world,
        "water.remove",
        json!({"id":weight,"expected_rev":1}),
    );
    refused(
        &world,
        "measurement.add",
        json!({"metric":"water_ml","at":"2026-06-15T09:00:00Z","value":25}),
    );
    assert_eq!(today().len(), 3);
}

#[test]
fn water_drinks_and_corrected_store_totals_never_merge() {
    use centraid_domain::apps::{
        entity,
        health::{MEASUREMENT_STATE, METRIC_SPAN, METRIC_TREND, water::WEEK},
    };
    let world = World::new("water-store");
    let reader = world.reader();
    let owner = reader
        .run(&entity::VAULT_INFO, &Args::new())
        .unwrap()
        .rows
        .remove(0)
        .self_id;
    let day = "2026-06-15";
    let metric = "water_total_ml";
    let range = Args::new()
        .text("person", &owner)
        .text("metric", metric)
        .day("from_day", day)
        .day("to_day", day);
    let check_range = |expected, follows| {
        let span = reader.run(&METRIC_SPAN, &range).unwrap().rows.remove(0);
        assert_eq!(
            (span.total, span.days, span.includes_store),
            (expected, 1, follows)
        );
        let point = reader.run(&METRIC_TREND, &range).unwrap().rows.remove(0);
        assert_eq!((point.value, point.follows_source()), (expected, follows));
    };
    let args = Args::new()
        .text("person", owner)
        .day("day", day)
        .text("metric", metric);
    let total = || {
        reader
            .run(&MEASUREMENT_STATE, &args)
            .unwrap()
            .rows
            .remove(0)
    };
    let drinks = || {
        reader
            .run(&WEEK, &Args::new().day("day", day))
            .unwrap()
            .rows
    };
    let phone = |value: i64| {
        world.ok(
            "measurement.record",
            json!({
                "origin":{"system":"health","ref":"store:apple-health","device_id":"phone-a","cursor":value.to_string()},
                "days":[{"day":day,"metric":metric,"value":value}]
            }),
        );
    };
    phone(1400);
    let rejected=world.ok("follow.health_readings",json!({
        "origin":{"ref":"store:apple-health","label":"Health","device_id":"phone-a"},
        "records":[{"external_id":"a-store-drink","device_id":"phone-a",
            "fields":{"metric":"water_ml","value":200,"context":"glass","at":"2026-06-15T10:00:00Z","offset_min":0}}],
        "complete":false
    }));
    assert_eq!(rejected["refused"], 1);
    assert!(drinks().is_empty());
    world.ok("water.add",json!({"id":world.vault.ids().next(),"size":"glass","at":"2026-06-15T12:00:00Z","offset_min":0}));
    assert_eq!(total().value, 1400.);
    assert_eq!(total().stated_value, Some(1400.));
    check_range(1400., true);
    world.ok(
        "measurement.add",
        json!({"metric":metric,"day":day,"value":1500}),
    );
    phone(1600);
    assert_eq!(total().stated_value, Some(1600.));
    assert_eq!(total().value, 1500.);
    check_range(1500., false);
    phone(1500);
    check_range(1500., true);
    phone(1800);
    check_range(1800., true);
    assert_eq!(total().stated_value, Some(1800.));
    assert_eq!(total().value, 1800.);
    assert_eq!(drinks()[0].ml, 250);
    world.ok(
        "measurement.add",
        json!({"metric":metric,"day":day,"value":1750}),
    );
    world.ok("measurement.clear", json!({"metric":metric,"day":day}));
    assert_eq!(total().value, 1800.);
    check_range(1800., true);
    assert_eq!(drinks()[0].ml, 250);
    let second = world.ok("water.add", json!({
        "id":world.vault.ids().next(), "size":"glass", "at":"2026-06-16T02:00:00Z", "offset_min":-240
    }));
    assert_eq!(drinks()[0].day, day);
    assert_eq!((drinks()[0].ml, drinks()[0].drinks), (500, 2));
    let removed = world.ok(
        "water.remove",
        json!({"id":second["id"], "expected_rev":second["rev"]}),
    );
    assert_eq!(drinks()[0].ml, 250);
    world.ok(
        "water.restore",
        json!({"id":second["id"], "expected_rev":removed["rev"]}),
    );
    phone(2000);
    assert_eq!((total().value, total().stated_value), (2000., Some(2000.)));
    assert_eq!((drinks()[0].ml, drinks()[0].drinks), (500, 2));
}

#[test]
fn three_years_of_health_history_use_the_registered_indexes() {
    use centraid_domain::apps::health::{cycle, food, medicine, water};
    use centraid_domain::civil::shift_day;
    use centraid_vault::id::parse_id_bytes;
    use rusqlite::params;
    let world = World::new("health-year-three");
    let mut writer = rusqlite::Connection::open(world.vault.path()).unwrap();
    writer.pragma_update(None, "foreign_keys", "ON").unwrap();
    let tx = writer.transaction().unwrap();
    let make = |kind: &str, title: &str| {
        let id = world.vault.ids().next();
        let key = parse_id_bytes(&id).unwrap();
        tx.prepare_cached(
            "INSERT INTO entity(id,kind,title,created_at,updated_at) VALUES (?1,?2,?3,0,0)",
        )
        .unwrap()
        .execute(params![key, kind, title])
        .unwrap();
        key
    };
    let medicine = make("medicine", "Daily");
    tx.execute(
        "INSERT INTO medicine(id,low_at) VALUES (?1,500)",
        [medicine],
    )
    .unwrap();
    tx.execute(
        "INSERT INTO medicine_plan(medicine_id,starts_on,dose,rule,times,supply)
        VALUES (?1,'2024-01-01','One','FREQ=DAILY','[\"10:00\"]',1500)",
        [medicine],
    )
    .unwrap();
    let workout_type: Vec<u8> = tx
        .query_row(
            "SELECT id FROM grouping WHERE kind='workout_kind' ORDER BY id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let at = centraid_vault::clock::parse_iso_ms("2024-01-01T10:00:00.000Z").unwrap();
    for index in 0..1096 {
        let day = shift_day("2024-01-01", index).unwrap();
        let stamp = at + 86_400_000 * index;
        tx.prepare_cached("INSERT INTO medicine_dose(medicine_id,day,slot,status,at) VALUES (?1,?2,'10:00','taken',?3)").unwrap()
            .execute(params![medicine,day,stamp]).unwrap();
        if index % 28 < 4 {
            tx.prepare_cached(
                "INSERT INTO cycle_day(id,day,bleeding,feelings) VALUES (?1,?2,'light','[]')",
            )
            .unwrap()
            .execute(params![make("cycle_day", ""), day])
            .unwrap();
        }
        for meal in ["breakfast", "lunch", "dinner", "snacks"] {
            tx.prepare_cached("INSERT INTO food_entry(id,day,meal,kcal) VALUES (?1,?2,?3,100)")
                .unwrap()
                .execute(params![make("food_entry", "Rice"), day, meal])
                .unwrap();
        }
        for offset in 0..3 {
            tx.prepare_cached(
                "INSERT INTO reading(id,person_id,metric,at,offset_min,value,context)
                VALUES (?1,(SELECT self_id FROM vault WHERE id=1),'water_ml',?2,0,275,'glass')",
            )
            .unwrap()
            .execute(params![make("reading", ""), stamp + offset])
            .unwrap();
        }
        if index % 3 == 0 {
            let id = make("workout", "Strength");
            tx.prepare_cached(
                "INSERT INTO activity(id,kind,is_exercise,type_id,starts,ends)
                VALUES (?1,'workout',1,?2,?3,?4)",
            )
            .unwrap()
            .execute(params![
                id,
                workout_type,
                stamp,
                (index < 1095).then_some(stamp + 5_000)
            ])
            .unwrap();
            for position in 0..8 {
                tx.prepare_cached(
                    "INSERT INTO workout_exercise(workout_id,position,name,muscle,rest_s,sets)
                    VALUES (?1,?2,?3,'Back',30,'[{\"done\":true,\"reps\":5}]')",
                )
                .unwrap()
                .execute(params![id, position, format!("Row {position}")])
                .unwrap();
            }
        }
    }
    tx.commit().unwrap();
    writer.execute_batch("ANALYZE").unwrap();
    drop(writer);
    let reader = world.reader();
    for read in [
        gym::SESSION.decl,
        gym::RUNNING.decl,
        gym::USED.decl,
        medicine::DAY.decl,
        cycle::DAYS.decl,
        cycle::PERIODS.decl,
        food::DAY.decl,
        food::MEALS.decl,
        food::HISTORY.decl,
        water::DAY.decl,
        water::WEEK.decl,
        water::SIZES.decl,
    ] {
        let result = reader.inspect(&read).expect("Health read");
        assert!(
            result.findings.is_empty(),
            "{} {:?}",
            read.name,
            result.findings
        );
    }
    let today = "2026-12-31";
    let day = Args::new().day("day", today);
    let week = reader.run(&water::WEEK, &day).unwrap().rows;
    assert_eq!(week.len(), 7);
    assert!(week.iter().all(|row| row.ml == 825));
    let meals = reader.run(&food::MEALS, &day).unwrap().rows;
    assert_eq!(food::total(&meals).unwrap().kcal.amount, Some(400.));
    let rows = reader
        .run(&food::HISTORY, &day.clone().text("query", "ric"))
        .unwrap();
    assert_eq!(rows.rows.len(), 200);
    assert!(rows.next.is_some());
    let doses = reader
        .run(&medicine::DAY, &day.text("query", ""))
        .unwrap()
        .rows;
    assert_eq!(doses[0].supply, Some(404));
    assert_eq!(doses[0].low(), Some(true));
    let periods = reader
        .run(&cycle::PERIODS, &Args::new().day("today", today))
        .unwrap()
        .rows;
    assert_eq!(cycle::estimate(&periods, today).unwrap().usual_days, 28);
    let active = reader.run(&gym::RUNNING, &Args::new()).unwrap().rows;
    assert_eq!(active.len(), 1);
    let exercises = reader
        .run(&gym::SESSION, &Args::new().text("id", &active[0].id))
        .unwrap()
        .rows;
    assert_eq!(exercises.len(), 8);
    assert!(exercises.iter().all(|row| row.previous.len() == 1));
}
