//! A day's totals from a health store (#1214, K9): `follow::write_day_totals` is the one writer of
//! `measurement.origin_id`. The column is a plain foreign key (amendment 7), so that the origin is
//! a health store is the writer's rule, read from `source_shape` (an origin whose system yields
//! readings), and the table's own keys refuse the rest.

use crate::common;

use centraid_vault::commands::follow::write_day_totals;
use centraid_vault::commands::measurement::{self, Units};
use common::follow::Follow;
use serde_json::json;

const DAY: &str = "2026-03-02";

fn origin(f: &Follow, system: &str, reference: &str) -> String {
    f.ok(
        "follow.advance_cursor",
        json!({ "system": system, "ref": reference, "device_id": "phone-1", "cursor": "c" }),
    );
    f.one(
        "SELECT id FROM origin WHERE system = ?1 AND ref = ?2",
        &[system, reference],
    )
}

fn write(f: &Follow, origin: &str, totals: &[(&str, f64)]) -> Result<usize, String> {
    let person: String = f.one("SELECT self_id FROM vault", &[]);
    f.vault()
        .commit(|tx| {
            write_day_totals(
                tx.connection(),
                origin,
                &person,
                totals.iter().map(|&(metric, value)| (DAY, metric, value)),
            )
        })
        .map(|done| done.value)
        .map_err(|error| error.to_string())
}

fn steps(f: &Follow) -> (f64, String) {
    (
        f.one("SELECT value FROM measurement WHERE metric = 'steps'", &[]),
        f.one(
            "SELECT origin_id FROM measurement WHERE metric = 'steps'",
            &[],
        ),
    )
}

#[test]
fn a_health_store_writes_a_days_totals_and_a_correction_overwrites_the_figure() {
    let f = Follow::new("totals_write");
    let health = origin(&f, "health", "Health");
    assert_eq!(
        write(&f, &health, &[("steps", 4000.0), ("sleep_min", 410.0)]),
        Ok(2)
    );
    assert_eq!(steps(&f), (4000.0, health.clone()));
    // The phone corrects the day: the figure is overwritten, not added beside.
    assert_eq!(write(&f, &health, &[("steps", 5200.0)]), Ok(1));
    assert_eq!(steps(&f), (5200.0, health.clone()));
    assert_eq!(f.count("SELECT COUNT(*) FROM measurement", &[]), 2);
    // Another health store's day for the same person and metric takes the figure and the name.
    let other = origin(&f, "health", "Watch");
    assert_eq!(write(&f, &other, &[("steps", 5300.0)]), Ok(1));
    assert_eq!(steps(&f), (5300.0, other));
}

#[test]
fn only_a_followed_health_store_writes_totals_and_the_table_refuses_the_rest() {
    let f = Follow::new("totals_refuse");
    let health = origin(&f, "health", "Health");
    // A store whose system yields no readings is not a health store: a sentence, nothing written.
    let roll = origin(&f, "camera_roll", "Camera roll");
    let sentence = write(&f, &roll, &[("steps", 1.0)]).expect_err("refused");
    assert!(sentence.contains("not a health store"), "{sentence}");
    let sentence = write(&f, "no-such-origin", &[("steps", 1.0)]).expect_err("refused");
    assert!(sentence.contains("no store"), "{sentence}");
    // A store the member stopped is not followed now.
    f.ok(
        "follow.stop",
        json!({ "system": "health", "ref": "Health" }),
    );
    let sentence = write(&f, &health, &[("steps", 1.0)]).expect_err("refused");
    assert!(sentence.contains("not followed"), "{sentence}");
    assert_eq!(f.count("SELECT COUNT(*) FROM measurement", &[]), 0);

    // What only the table can say is the table's: a reading's metric is not a daily total, a
    // figure is never negative, and one bad figure undoes the whole day.
    let watch = origin(&f, "health", "Watch");
    assert!(write(&f, &watch, &[("steps", 1.0), ("weight_kg", 70.0)]).is_err());
    assert!(write(&f, &watch, &[("steps", -1.0)]).is_err());
    assert_eq!(f.count("SELECT COUNT(*) FROM measurement", &[]), 0);

    // The foreign key itself is plain: it names an origin and nothing more (amendment 7), which is
    // why the writer above is the one rule that a health store wrote it.
    let person: String = f.one("SELECT self_id FROM vault", &[]);
    f.raw(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, origin_id, stated_value)
         VALUES ({}, '{DAY}', 'steps', 1, {}, 1)",
        common::sql_id(&person),
        common::sql_id(&roll)
    ));
}

fn figure(f: &Follow) -> (f64, Option<f64>, Option<String>) {
    let row = |column: &str| format!("SELECT {column} FROM measurement WHERE metric = 'steps'");
    (
        f.one(&row("value"), &[]),
        f.one(&row("stated_value"), &[]),
        f.one(&row("origin_id"), &[]),
    )
}

#[test]
fn a_figure_the_member_overrode_survives_the_next_read_and_clear_gives_the_store_back() {
    let f = Follow::new("totals_override");
    let health = origin(&f, "health", "Health");
    assert_eq!(write(&f, &health, &[("steps", 4000.0)]), Ok(1));
    f.ok(
        "measurement.add",
        json!({ "day": DAY, "metric": "steps", "value": 4500 }),
    );
    assert_eq!(
        figure(&f),
        (4500.0, Some(4000.0), Some(health.clone())),
        "typing over a followed day is allowed and the statement stays beside it"
    );
    let says = |f: &Follow| {
        let me: String = f.one("SELECT self_id FROM vault", &[]);
        f.vault()
            .read(|c| measurement::totals_on(c, &me, DAY, Units::Metric))
            .expect("a day")
            .remove(0)
            .stated
    };
    assert_eq!(says(&f).as_deref(), Some("4000"), "Phone says");
    assert_eq!(write(&f, &health, &[("steps", 4100.0)]), Ok(1));
    assert_eq!(
        figure(&f),
        (4500.0, Some(4100.0), Some(health.clone())),
        "the store states again, the override stays"
    );
    f.ok(
        "measurement.clear",
        json!({ "day": DAY, "metric": "steps" }),
    );
    assert_eq!(
        figure(&f),
        (4100.0, Some(4100.0), Some(health.clone())),
        "clear gives the store's figure back without a re-read"
    );
    assert_eq!(write(&f, &health, &[("steps", 4200.0)]), Ok(1));
    assert_eq!(
        figure(&f).0,
        4200.0,
        "no override: the store's figure follows"
    );
    assert_eq!(says(&f), None, "nothing differs, nothing to say");
}

#[test]
fn a_correction_survives_a_disconnect_and_follows_the_second_store_after_a_match() {
    let f = Follow::new("totals_reconnect");
    let phone = origin(&f, "health", "Phone");
    assert_eq!(
        write(&f, &phone, &[("steps", 1200.0), ("sleep_min", 400.0)]),
        Ok(2)
    );
    f.ok(
        "measurement.add",
        json!({ "day": DAY, "metric": "steps", "value": 1250 }),
    );
    f.ok("follow.stop", json!({ "system": "health", "ref": "Phone" }));
    assert!(write(&f, &phone, &[("steps", 0.0), ("sleep_min", 0.0)]).is_err());
    assert_eq!(figure(&f), (1250.0, Some(1200.0), Some(phone)));
    let sleep = || {
        f.one::<f64>(
            "SELECT value FROM measurement WHERE metric = 'sleep_min'",
            &[],
        )
    };
    assert_eq!(sleep(), 400.0);

    let watch = origin(&f, "health", "Watch");
    for (steps, minutes, displayed) in [
        (1290.0, 402.0, 1250.0),
        (1250.0, 410.0, 1250.0),
        (1300.0, 425.0, 1300.0),
        (1300.0, 425.0, 1300.0),
    ] {
        write(&f, &watch, &[("steps", steps), ("sleep_min", minutes)]).expect("watch pass");
        assert_eq!(figure(&f), (displayed, Some(steps), Some(watch.clone())));
        assert_eq!(sleep(), minutes);
    }
    assert_eq!(f.count("SELECT COUNT(*) FROM measurement", &[]), 2);
    f.ok(
        "measurement.clear",
        json!({ "day": DAY, "metric": "steps" }),
    );
    assert_eq!(figure(&f), (1300.0, Some(1300.0), Some(watch)));
}

#[test]
fn editing_back_to_the_source_resumes_sync_and_equal_edits_are_noops() {
    let f = Follow::new("totals-agree");
    let phone = origin(&f, "health", "Phone");
    let set = |value| {
        f.ok(
            "measurement.add",
            json!({"day":DAY,"metric":"steps","value":value}),
        )
    };
    set(0);
    write(&f, &phone, &[("steps", 25.0)]).unwrap();
    assert_eq!(figure(&f), (0.0, Some(25.0), Some(phone.clone())));
    assert_eq!(set(25)["changed"], true);
    let same = set(25);
    assert_eq!(same["changed"], false);
    assert!(same["measurement_undo"].is_null());
    write(&f, &phone, &[("steps", 50.0)]).unwrap();
    assert_eq!(figure(&f), (50.0, Some(50.0), Some(phone.clone())));
    let same = set(50);
    assert_eq!(same["changed"], false);
    assert!(same["measurement_undo"].is_null());
    assert_eq!(set(0)["changed"], true);
    for (incoming, displayed) in [(55.0, 0.0), (0.0, 0.0), (1.0, 1.0)] {
        write(&f, &phone, &[("steps", incoming)]).unwrap();
        assert_eq!(figure(&f), (displayed, Some(incoming), Some(phone.clone())));
    }
}

#[test]
fn a_hand_figure_typed_before_the_store_states_the_day_becomes_an_override() {
    let f = Follow::new("totals_hand_first");
    f.ok(
        "measurement.add",
        json!({ "day": DAY, "metric": "steps", "value": 3000 }),
    );
    assert_eq!(figure(&f), (3000.0, None, None));
    let health = origin(&f, "health", "Health");
    assert_eq!(write(&f, &health, &[("steps", 4000.0)]), Ok(1));
    assert_eq!(figure(&f), (3000.0, Some(4000.0), Some(health)));
    f.ok(
        "measurement.clear",
        json!({ "day": DAY, "metric": "steps" }),
    );
    assert_eq!(figure(&f).0, 4000.0);

    f.ok(
        "measurement.add",
        json!({ "day": "2026-03-03", "metric": "steps", "value": 10 }),
    );
    f.ok(
        "measurement.clear",
        json!({ "day": "2026-03-03", "metric": "steps" }),
    );
    assert_eq!(
        f.count(
            "SELECT COUNT(*) FROM measurement WHERE day = '2026-03-03'",
            &[]
        ),
        0,
        "a hand-only figure is deleted"
    );
}
