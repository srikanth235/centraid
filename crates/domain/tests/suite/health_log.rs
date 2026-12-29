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
    let changed = world.ok("workout.save", edit.clone());
    refused(&world, "workout.save", edit);
    assert_eq!(session()[0].sets[0].kg, Some(65.));
    let end = json!({"id":id,"expected_rev":changed["rev"],"exercises":[press(65.),custom],"ends":"2026-03-08T09:00:00Z"});
    world.ok("workout.save", end.clone());
    refused(&world, "workout.save", end);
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
