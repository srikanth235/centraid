use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::health as health_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered};
use super::room_support::{change_moment, change_option, change_text, room_call, tap};

fn weigh(handle: &centraid_core::Handle, at: &str, kilos: f64, key: &str) {
    command(
        handle,
        "measurement.add",
        json!({"metric": "weight_kg", "at": at, "value": kilos}),
        key,
    );
}

fn newest_weight(handle: &centraid_core::Handle) -> health_reads::ReadingRow {
    let owner = read(
        handle,
        &centraid_domain::apps::entity::VAULT_INFO,
        &Args::new(),
    )
    .remove(0)
    .self_id;
    read(
        handle,
        &health_reads::LATEST_READING,
        &Args::new()
            .text("person", &owner)
            .text("metric", "weight_kg"),
    )
    .remove(0)
}

fn open_in(handle: &centraid_core::Handle, key: &str, zone: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root: true,
            time_zone: zone.to_owned(),
            ..Default::default()
        }),
    )
    .shown
    .remove(0)
}

#[test]
fn the_latest_weight_is_visible_but_only_completed_local_days_change_the_trend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "weight-trend-complete-days");
    weigh(&handle, "2026-09-26T18:30:00Z", 72.0, "first-previous-day");
    weigh(&handle, "2026-10-26T18:30:00Z", 73.0, "first-current-day");
    weigh(&handle, "2026-11-25T18:30:00Z", 79.0, "today");
    let page = rendered(&open_in(&handle, "health/trends", "Asia/Kolkata"));
    assert!(page.contains("79.0"), "{page}");
    assert!(
        page.contains("+1.0 kg against the 30 days before"),
        "{page}"
    );
}

#[test]
fn a_reading_sits_on_the_phones_own_day_and_a_typed_one_keeps_its_offset() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "vitals-day");
    weigh(&handle, "2026-11-25T20:00:00Z", 72.4, "after-midnight");
    let page = rendered(&open_in(&handle, "health/vitals", "Asia/Kolkata"));
    assert!(
        page.contains("\"Today\"") && !page.contains("Yesterday"),
        "{page}"
    );

    let form = open(&handle, "health/reading/new").instance;
    change_text(&handle, form, "field/value", "71");
    tap(&handle, form, "form/save");
    let newest = newest_weight(&handle);
    assert_eq!((newest.value, newest.offset_min), (71.0, Some(330)));
}

#[test]
fn the_time_picked_for_a_reading_or_a_workout_is_the_one_saved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "picked-time");
    let form = open_in(&handle, "health/reading/new", "Asia/Kolkata").instance;
    change_moment(&handle, form, "field/at", "2026-11-26T03:00");
    change_text(&handle, form, "field/value", "71");
    tap(&handle, form, "form/save");
    let form = open_in(&handle, "health/workouts/new", "Asia/Kolkata").instance;
    change_moment(&handle, form, "field/starts", "2026-11-26T03:00");
    change_text(&handle, form, "field/duration", "30");
    tap(&handle, form, "form/save");
    let workout = read(&handle, &health_reads::WORKOUTS, &Args::new()).remove(0);
    assert_eq!(workout.starts, "2026-11-25T21:30:00.000Z");
    assert_eq!(newest_weight(&handle).at, "2026-11-25T21:30:00.000Z");
    let page = rendered(&open_in(&handle, "health/workouts", "Asia/Kolkata"));
    assert!(
        page.contains("Today") && !page.contains("Yesterday"),
        "{page}"
    );
}

#[test]
fn one_reading_or_one_workout_is_shown_on_home_and_summary_in_place_of_connect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "first-reading");
    let connects = |page: &str| {
        page.lines()
            .any(|line| line.contains("Connect") && !line.contains("#more/"))
    };
    let bare = rendered(&open(&handle, "health"));
    assert!(connects(&bare), "{bare}");

    command(
        &handle,
        "workout.add",
        json!({"kind": "run", "starts": "2026-11-26T07:00:00Z", "moving_s": 1800}),
        "run",
    );
    let workout = rendered(&open(&handle, "health"));
    assert!(workout.contains("Morning run"), "{workout}");
    assert!(!connects(&workout) && !workout.contains('—'), "{workout}");

    command(
        &handle,
        "measurement.add",
        json!({"metric": "blood_pressure", "at": "2026-09-01T07:00:00Z", "value": 118, "value2": 76}),
        "pressure",
    );
    weigh(&handle, "2026-11-26T07:00:00Z", 70.0, "weight");
    let summary = rendered(&open(&handle, "health"));
    assert!(
        summary.contains("118/76") && summary.contains("Weight") && !connects(&summary),
        "{summary}"
    );
    assert!(
        !summary.contains("Steps") && !summary.contains('—'),
        "{summary}"
    );
    let home = rendered(&open(&handle, "home"));
    let card = home
        .lines()
        .find(|line| line.contains("70.0 kg"))
        .unwrap_or_else(|| panic!("{home}"));
    assert!(card.contains("Weight"), "{card}");
    assert!(rendered(&open(&handle, "health/vitals/blood_pressure")).contains("118/76"));
}

#[test]
fn vitals_show_one_period_at_a_time_and_say_when_it_holds_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "vitals-period");

    let none = rendered(&open(&handle, "health/vitals"));
    assert_eq!(none.matches("No weight readings yet.").count(), 1, "{none}");
    assert!(!none.contains("Nothing in this period"), "{none}");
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
    assert!(week.contains("Nothing in this period"), "{week}");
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
    let shown = open(&handle, &format!("health/workout/{id}"));
    let after = rendered(&shown);
    assert!(after.contains("says"), "{after}");
    assert!(after.contains("take/distance"), "{after}");
    tap(&handle, shown.instance, "take/distance");
    let run = read(&handle, &health_reads::WORKOUTS, &Args::new()).remove(0);
    assert_eq!(run.distance_m, Some(5000.0));
    assert!(!rendered(&open(&handle, &format!("health/workout/{id}"))).contains("take/distance"));
}

#[test]
fn a_daily_correction_can_be_released_and_undone_then_follows_after_a_match() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "total-ownership");
    let day = "2026-11-26";
    let owner = read(
        &handle,
        &centraid_domain::apps::entity::VAULT_INFO,
        &Args::new(),
    )
    .remove(0)
    .self_id;
    let total = || {
        read(
            &handle,
            &health_reads::DAY_TOTALS,
            &Args::new().text("person", &owner).day("day", day),
        )
        .remove(0)
    };
    let sync = |steps| {
        command(
            &handle,
            "measurement.record",
            json!({
                "origin": {"system":"health", "ref":"store:seed", "device_id":"phone", "cursor":format!("steps-{steps}")},
                "days": [{"day":day, "metric":"steps", "value":steps}]
            }),
            &format!("sync-{steps}"),
        );
    };
    let take = "says/clear/steps";
    sync(1000);
    assert!(!rendered(&open(&handle, "health")).contains(take));
    command(
        &handle,
        "measurement.add",
        json!({"metric":"steps","day":day,"value":1200}),
        "manual",
    );
    sync(1100);
    let shown = open(&handle, "health");
    assert!(!total().follows_source());
    assert!(rendered(&shown).contains(take));
    assert!(rendered(&shown).contains("1,100 steps"));
    assert!(rendered(&shown).contains("1,200 steps"));
    tap(&handle, shown.instance, take);
    assert!(total().follows_source());
    assert_eq!(total().value, 1100.0);
    tap(&handle, shown.instance, "status/undo");
    assert!(!total().follows_source());
    sync(1300);
    assert_eq!(total().value, 1200.0);
    let shown = open(&handle, "health");
    assert!(rendered(&shown).contains(take));
    sync(1200);
    assert_eq!(total().value, 1200.0);
    assert!(total().follows_source());
    assert!(!rendered(&open(&handle, "health")).contains(take));
    sync(1400);
    assert_eq!(total().value, 1400.0);
    assert!(total().follows_source());
    assert!(!rendered(&open(&handle, "health")).contains(take));
}

#[test]
fn matching_rounded_figures_still_offer_the_phone_until_the_actual_values_agree() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "total-rounding");
    let metric = "active_energy_kcal";
    let day = "2026-11-26";
    let sync = |energy| {
        command(
            &handle,
            "measurement.record",
            json!({
                "origin":{"system":"health","ref":"store:seed","device_id":"phone","cursor":format!("energy-{energy}")},
                "days":[{"day":day,"metric":metric,"value":energy}]
            }),
            &format!("sync-{energy}"),
        );
    };
    let take = "says/clear/active_energy_kcal";
    sync(210.1);
    command(
        &handle,
        "measurement.add",
        json!({"metric":metric,"day":day,"value":210.4}),
        "manual",
    );
    sync(210.2);
    let shown = rendered(&open(&handle, "health"));
    assert!(shown.contains("Set manually"), "{shown}");
    assert!(shown.contains(take));
    sync(210.4);
    let matched = rendered(&open(&handle, "health"));
    assert!(!matched.contains("Set manually"));
    assert!(!matched.contains(take));
    sync(215.0);
    assert!(!rendered(&open(&handle, "health")).contains(take));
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
        "workout.add",
        json!({ "kind": "run", "starts": "2020-01-01T07:00:00.000Z", "ends": "2020-01-01T07:30:00.000Z", "title": "Old loop" }),
        "ancient",
    );
    let trends = rendered(&open(&handle, "health/trends"));
    assert_eq!(
        trends.matches("Nothing to compare yet").count(),
        1,
        "{trends}"
    );
}
