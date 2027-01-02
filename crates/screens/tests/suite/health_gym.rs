use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::health::gym::{self as reads, Exercise};
use centraid_domain::read::Args;
use centraid_vault::clock::{FixedClock, Ids as _, SeededIds};
use serde_json::{Value, json};

use super::health_cycle::launched;
use super::room_support::{
    NOW, change_option, change_text_seq, command, first, key_of, open, phone, phone_at, reader,
    restarted, shown_at, status_of, tap, text,
};

const GYM: &str = "health/gym";
const EXERCISES: &str = "health/gym/exercises";

fn exercise(name: &str, muscle: &str, rest_s: i64, sets: Value) -> Value {
    json!({ "name": name, "muscle": muscle, "rest_s": rest_s, "sets": sets })
}

fn set(kg: f64, reps: i64, done: bool) -> Value {
    json!({ "kg": kg, "reps": reps, "done": done })
}

fn last_monday(handle: &Handle) {
    let id = SeededIds::new("last monday").next();
    let input = json!({
        "id": id, "title": "Push day", "starts": "2026-11-23T07:00:00Z",
        "ends": "2026-11-23T08:00:00Z",
        "exercises": [
            exercise("Bench press", "Chest", 120, json!([set(60.0, 8, true), set(60.0, 7, true)])),
            exercise("Zercher squat", "Legs", 90, json!([set(80.0, 5, true)])),
        ],
    });
    command(handle, "workout.add", input, &id);
}

fn under_way(handle: &Handle) -> String {
    let id = SeededIds::new("today").next();
    let input = json!({
        "id": id, "title": "Push day", "starts": "2026-11-26T10:00:00Z",
        "exercises": [
            exercise("Bench press", "Chest", 120, json!([set(60.0, 8, false), set(60.0, 8, false)])),
            exercise("Shoulder press", "Shoulders", 0, json!([{ "done": false }])),
        ],
    });
    command(handle, "workout.add", input, &id);
    id
}

fn held(handle: &Handle, id: &str) -> Vec<Exercise> {
    let args = Args::new().text("id", id);
    reader(handle)
        .run(&reads::SESSION, &args)
        .expect("the workout")
        .rows
}

fn running(handle: &Handle) -> Vec<reads::Running> {
    let open = reader(handle).run(&reads::RUNNING, &Args::new());
    open.expect("what is running").rows
}

fn timer(shown: &wire::RoomShown) -> Option<&wire::RoomTimer> {
    shown.room.as_ref()?.timer.as_ref()
}

#[test]
fn a_workout_starts_from_the_exercises_picked_and_one_of_the_members_own() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "gym-start");
    last_monday(&handle);
    let health = open(&handle, "health", true);
    assert!(text(&health).contains("#more/gym"), "{}", text(&health));
    assert!(!text(&health).contains("#kept/gym"));

    let page = shown_at(&tap(&handle, health.instance, "more/gym"), GYM);
    let sheet = shown_at(&tap(&handle, page.instance, "start"), EXERCISES);
    let drawn = text(&sheet);
    for line in [
        "\"Used lately\"",
        "meta=\"Last: 60 kg × 7, Mon 23 Nov\"",
        "\"Zercher squat\" meta=\"Last: 80 kg × 5, Mon 23 Nov\"",
        "\"Back squat\" meta=\"Legs\"",
        "\"Make your own\"",
        "Your own exercises join it",
    ] {
        assert!(
            drawn.to_lowercase().contains(&line.to_lowercase()),
            "{line}\n{drawn}"
        );
    }
    change_option(&handle, sheet.instance, "muscle", "Legs");
    let found = first(change_text_seq(
        &handle,
        sheet.instance,
        "field/search",
        1,
        "squat",
    ));
    let drawn = text(&found);
    assert!(drawn.contains("Zercher squat") && !drawn.contains("Bench press"));
    tap(&handle, sheet.instance, "pick/Legs/Back squat");
    change_option(&handle, sheet.instance, "muscle", "all");
    change_text_seq(&handle, sheet.instance, "field/search", 2, "");
    tap(&handle, sheet.instance, "pick/Chest/Bench press");
    tap(&handle, sheet.instance, "own_open");
    let named = change_text_seq(&handle, sheet.instance, "field/own", 1, "Sled push");
    assert!(text(&first(named)).contains("\"Add 3\""));

    let page = shown_at(&tap(&handle, sheet.instance, "form/save"), GYM);
    let id = running(&handle).remove(0).id;
    let kept = held(&handle, &id);
    let names: Vec<_> = kept.iter().map(|each| each.name.as_str()).collect();
    assert_eq!(names, ["Back squat", "Bench press", "Sled push"]);
    assert_eq!(kept[2].muscle, "Full body");
    let press = &kept[1];
    assert_eq!(press.rest_s, 120);
    let sets: Vec<_> = press
        .sets
        .iter()
        .map(|set| (set.kg, set.reps, set.done))
        .collect();
    assert_eq!(
        sets,
        [(Some(60.0), Some(8), false), (Some(60.0), Some(7), false)]
    );
    assert!(
        status_of(&page)
            .expect("a line")
            .sentence
            .ends_with("started")
    );

    tap(&handle, page.instance, "status/undo");
    assert!(running(&handle).is_empty());
}

#[test]
fn a_ticked_set_is_kept_beside_last_times_and_starts_one_rest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(FixedClock::at(NOW + 24 * 60_000 + 10_000));
    let handle = phone_at(dir.path(), "gym-tick", Arc::clone(&clock));
    last_monday(&handle);
    let id = under_way(&handle);
    let page = open(&handle, GYM, true);
    let drawn = text(&page);
    for line in [
        "header title=\"Push day\" subtitle=\"24 min\"",
        "\"Bench press\" meta=\"Rest 2:00 between sets\"",
        "\"Shoulder press\" meta=\"No rest between sets\"",
        "sets \"Set | Last time | kg | Reps | Done\"",
        "last=\"60 × 7\" said=\"Last time, 60 kilograms, 7 repetitions\"",
        "Set 2, weight in kilograms",
        "Set 1 done",
    ] {
        assert!(drawn.contains(line), "{line}\n{drawn}");
    }
    assert!(timer(&page).is_none());

    change_text_seq(&handle, page.instance, "field/kg/0/0", 1, "62.5");
    let ticked = first(tap(&handle, page.instance, "tick/0/0"));
    assert!(status_of(&ticked).is_none(), "the tick is its own answer");
    let rest = timer(&ticked).expect("a rest");
    assert_eq!((rest.label.as_str(), rest.total_seconds), ("Rest", 120));
    assert_eq!(rest.left_a11y, "Rest, {time} left");
    let said: Vec<_> = rest
        .keys
        .iter()
        .map(|key| key.a11y_label.as_str())
        .collect();
    assert_eq!(
        said,
        ["15 seconds less", "15 seconds more", "Skip the rest"]
    );
    let first_set = held(&handle, &id)[0].sets[0].clone();
    assert_eq!((first_set.kg, first_set.done), (Some(62.5), true));

    let longer = first(tap(&handle, page.instance, "rest/more"));
    let longer = timer(&longer).expect("still resting");
    assert_eq!(longer.ends_at_ms - rest.ends_at_ms, 15_000);
    assert!(timer(&first(tap(&handle, page.instance, "rest/skip"))).is_none());
    assert!(launched(&handle).all.is_empty());

    let refused = first(tap(&handle, page.instance, "tick/1/0"));
    let line = status_of(&refused).expect("why not");
    assert_eq!(line.sentence, "Enter the repetitions first.");
    assert!(!held(&handle, &id)[1].sets[0].done);
    change_text_seq(&handle, page.instance, "field/reps/1/0", 1, "12");
    let unweighted = first(tap(&handle, page.instance, "tick/1/0"));
    assert!(timer(&unweighted).is_none(), "this one has no rest");
    let set = held(&handle, &id)[1].sets[0].clone();
    assert_eq!((set.kg, set.reps, set.done), (None, Some(12), true));
}

#[test]
fn one_alert_rings_when_the_rest_ends_and_never_after_the_workout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "gym-rest");
    let id = under_way(&handle);
    let page = open(&handle, GYM, true);
    tap(&handle, page.instance, "tick/0/0");
    for (details, title, body) in [
        ("on", "Rest is over", "Bench press"),
        ("off", "A reminder from Health", ""),
    ] {
        let value = json!({ "v": 1, "value": details }).to_string();
        (*handle)
            .device_core_write("settings.details", Some(&value))
            .expect("the setting");
        let set = launched(&handle).all;
        let [alert] = set.as_slice() else {
            panic!("one alert: {set:?}");
        };
        assert_eq!((alert.title.as_str(), alert.body.as_str()), (title, body));
    }
    command(&handle, "entity.trash", json!({ "ids": [id] }), "trash");
    assert!(launched(&handle).all.is_empty());
}

#[test]
fn it_is_left_and_taken_up_again_with_what_was_typed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "gym-left");
    last_monday(&handle);
    let id = under_way(&handle);
    let page = open(&handle, GYM, true);
    tap(&handle, page.instance, "tick/0/0");
    change_text_seq(&handle, page.instance, "field/kg/0/1", 1, "65");
    drop(handle);

    let handle = restarted(dir.path(), "gym-left-again");
    let health = open(&handle, "health", true);
    let drawn = text(&health);
    assert!(drawn.contains("#kept/gym \"Push day\""), "{drawn}");
    let page = shown_at(&tap(&handle, health.instance, "kept/gym"), GYM);
    let drawn = text(&page);
    assert!(drawn.contains("in kilograms\" \"65\""), "{drawn}");
    assert!(timer(&page).is_some(), "the rest goes on from when it ends");
    let workouts = open(&handle, "health/workouts", true);
    let opened = first(tap(&handle, workouts.instance, &format!("row/{id}")));
    assert_eq!(key_of(&opened), GYM);
}

#[test]
fn finishing_writes_one_workout_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "gym-finish");
    let id = under_way(&handle);
    let health = open(&handle, "health", true);
    let page = shown_at(&tap(&handle, health.instance, "more/gym"), GYM);
    let early = first(tap(&handle, page.instance, "key/finish"));
    assert!(status_of(&early).is_some(), "nothing is done yet");
    assert_eq!(running(&handle).len(), 1);

    tap(&handle, page.instance, "tick/0/0");
    let after = first(tap(&handle, page.instance, "key/finish"));
    assert_eq!(key_of(&after), "health");
    assert_eq!(
        status_of(&after).expect("a line").sentence,
        "Push day saved"
    );
    assert!(running(&handle).is_empty());
    assert!(launched(&handle).all.is_empty());

    tap(&handle, health.instance, "status/undo");
    assert_eq!(running(&handle).len(), 1);
    assert!(held(&handle, &id)[0].sets[0].done);
    let page = shown_at(&tap(&handle, health.instance, "more/gym"), GYM);
    tap(&handle, page.instance, "key/finish");
    let done = open(&handle, &format!("health/workout/{id}"), false);
    let drawn = text(&done);
    assert!(
        drawn.contains("\"Bench press\" meta=\"60 kg × 8\""),
        "only the sets that were done\n{drawn}"
    );
    assert!(!drawn.contains("Shoulder press"), "{drawn}");
}

#[test]
fn an_exercise_is_moved_rested_and_removed_from_its_own_menu() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "gym-menu");
    let id = under_way(&handle);
    let page = open(&handle, GYM, true);
    change_text_seq(&handle, page.instance, "field/kg/1/0", 1, "32.5");
    tap(&handle, page.instance, "up/1");
    tap(&handle, page.instance, "rest_s/90/0");
    let shown = first(tap(&handle, page.instance, "more/0"));
    let first_one = held(&handle, &id).remove(0);
    assert_eq!(
        (first_one.name.as_str(), first_one.rest_s),
        ("Shoulder press", 90)
    );
    let sets: Vec<_> = first_one.sets.iter().map(|set| set.kg).collect();
    assert_eq!(sets, [Some(32.5), Some(32.5)]);
    assert!(
        text(&shown).contains("in kilograms\" \"32.5\""),
        "{}",
        text(&shown)
    );

    let gone = first(tap(&handle, page.instance, "remove/0"));
    assert_eq!(
        status_of(&gone).expect("a line").sentence,
        "Shoulder press removed"
    );
    assert_eq!(held(&handle, &id).len(), 1);
    let back = first(tap(&handle, page.instance, "status/undo"));
    assert!(text(&back).contains("Shoulder press"));
    assert_eq!(held(&handle, &id).len(), 2);
}

#[test]
fn pounds_are_shown_and_typed_while_kilograms_are_kept() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "gym-pounds");
    let id = under_way(&handle);
    let value = json!({ "v": 1, "value": "imperial" }).to_string();
    (*handle)
        .device_core_write("settings.units", Some(&value))
        .expect("the setting");
    let page = open(&handle, GYM, true);
    let drawn = text(&page);
    assert!(drawn.contains("Set 1, weight in pounds"), "{drawn}");
    assert!(drawn.contains("in pounds\" \"132.28\""), "{drawn}");
    change_text_seq(&handle, page.instance, "field/kg/0/0", 1, "135");
    let ticked = first(tap(&handle, page.instance, "tick/0/0"));
    assert!(text(&ticked).contains("in pounds\" \"135\""));
    let sets = held(&handle, &id).remove(0).sets;
    assert!((sets[0].kg.expect("a weight") - 61.234_969_95).abs() < 1e-6);
    assert_eq!(sets[1].kg, Some(60.0), "an untouched weight keeps its own");
}
