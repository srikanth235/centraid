use centraid_domain::apps::health as health_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered};
use super::room_support::change_option;

fn weigh(handle: &centraid_core::Handle, at: &str, kilos: f64, key: &str) {
    command(
        handle,
        "reading.add",
        json!({"metric": "weight_kg", "at": at, "value": kilos}),
        key,
    );
}

#[test]
fn vitals_show_one_period_at_a_time_and_say_when_it_holds_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "vitals-period");

    let none = rendered(&open(&handle, "health/vitals"));
    assert_eq!(none.matches("No readings yet").count(), 1, "{none}");
    assert!(!none.contains("Nothing in this period"), "{none}");
    assert!(!none.contains("readings yet."), "{none}");
    assert!(!none.contains("choice/period"), "{none}");

    weigh(&handle, "2026-11-10T07:00:00Z", 72.4, "recent");
    weigh(&handle, "2026-08-01T07:00:00Z", 70.0, "old");
    let shown = open(&handle, "health/vitals");
    let month = rendered(&shown);
    assert!(month.contains("choice/period"), "{month}");
    assert_eq!(month.matches("row #reading/").count(), 1, "{month}");
    assert!(!month.contains("Nothing in this period"), "{month}");

    let week = rendered(&last(change_option(
        &handle,
        shown.instance,
        "choice/period",
        "week",
    )));
    assert!(week.contains("Nothing in this period."), "{week}");
    assert!(week.contains("20 Nov"), "{week}");
    assert_eq!(week.matches("row #reading/").count(), 0, "{week}");
    assert!(!week.contains("chart #chart/vitals"), "{week}");

    let half = rendered(&last(change_option(
        &handle,
        shown.instance,
        "choice/period",
        "six_months",
    )));
    assert_eq!(half.matches("row #reading/").count(), 2, "{half}");
}

#[test]
fn a_workout_the_member_changed_says_what_the_phone_holds_and_offers_it_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "workout-says");
    command(
        &handle,
        "follow.health",
        json!({
            "origin": {"ref": "store:seed", "label": "Health"},
            "records": [{"external_id": "store:run", "fields": {
                "kind": "run",
                "starts": "2026-11-26T14:00:00.000Z",
                "ends": "2026-11-26T14:34:00.000Z",
                "moving_s": 2040,
                "distance_m": 5000.0,
            }}],
        }),
        "follow-run",
    );
    let id = read(&handle, &health_reads::WORKOUTS, &Args::new())
        .remove(0)
        .id;
    let before = rendered(&open(&handle, &format!("health/workout/{id}")));
    assert!(!before.contains("take/distance"), "{before}");

    command(
        &handle,
        "workout.edit",
        json!({"id": id, "distance_m": 4000}),
        "shorter",
    );
    let after = rendered(&open(&handle, &format!("health/workout/{id}")));
    assert!(after.contains("says"), "{after}");
    assert!(after.contains("take/distance"), "{after}");
}

#[test]
fn a_workout_that_is_gone_says_so_and_a_connected_phone_with_nothing_to_compare_says_so_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-gone");
    let gone = rendered(&open(
        &handle,
        "health/workout/019a2222-2222-7222-8222-333333333333",
    ));
    assert_eq!(
        gone.matches("This workout is no longer here.").count(),
        1,
        "{gone}"
    );

    command(
        &handle,
        "workout.log",
        json!({ "type": "run", "starts": "2020-01-01T07:00:00.000Z", "ends": "2020-01-01T07:30:00.000Z", "title": "Old loop" }),
        "ancient",
    );
    let trends = rendered(&open(&handle, "health/trends"));
    assert_eq!(
        trends.matches("Nothing to compare yet.").count(),
        1,
        "{trends}"
    );
}
