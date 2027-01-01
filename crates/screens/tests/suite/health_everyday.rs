//! What a member meets in Health day to day: a day that is not over yet, a period with too little in
//! it, and the forms and lists of what they add by hand.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::health as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{
    change_moment, change_option, change_text, change_text_seq, command, first, key_of, open,
    phone, reader, room_call, shown_at, status_of, tap, text,
};

const TODAY: &str = "2026-11-26";

fn day_before(back: i64) -> String {
    centraid_domain::civil::shift_day(TODAY, -back).expect("a day")
}

fn figure(handle: &Handle, metric: &str, back: i64, value: f64) {
    let day = day_before(back);
    command(
        handle,
        "measurement.add",
        json!({ "day": day, "metric": metric, "value": value }),
        &format!("{metric}-{day}"),
    );
}

fn day_total(handle: &Handle, metric: &str, day: &str) -> Option<f64> {
    let reader = reader(handle);
    let owner = reader
        .run(&centraid_domain::apps::entity::VAULT_INFO, &Args::new())
        .expect("the vault")
        .rows
        .remove(0)
        .self_id;
    reader
        .run(
            &reads::DAY_TOTALS,
            &Args::new().text("person", &owner).day("day", day),
        )
        .expect("the day")
        .rows
        .into_iter()
        .find(|row| row.metric == metric)
        .map(|row| row.value)
}

fn workout(handle: &Handle, title: &str, kind: &str, starts: &str) -> String {
    command(
        handle,
        "workout.add",
        json!({ "kind": kind, "title": title, "starts": starts, "moving_s": 1_800 }),
        title,
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn reading(handle: &Handle, metric: &str, at: &str, value: f64) {
    command(
        handle,
        "measurement.add",
        json!({ "metric": metric, "at": at, "value": value }),
        &format!("{metric}-{at}"),
    );
}

fn line<'a>(page: &'a str, part: &str) -> &'a str {
    page.lines()
        .find(|line| line.contains(part))
        .unwrap_or_else(|| panic!("no {part}:\n{page}"))
}

fn scrub(handle: &Handle, instance: u64, point: &str) -> wire::RoomShown {
    let event = wire::RoomCanvasEvent {
        selector_id: "chart/metric".to_owned(),
        kind: Some(wire::room_canvas_event::Kind::ChartScrub(
            wire::RoomChartScrubbed {
                point_id: point.to_owned(),
            },
        )),
    };
    first(room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Canvas(event)),
            }),
        }),
    ))
}

#[test]
fn a_day_that_is_not_over_is_left_out_of_averages_and_comparisons() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-finished-days");
    for back in 1..=10 {
        figure(&handle, "steps", back, 8_000.0);
    }
    figure(&handle, "steps", 0, 300.0);
    let summary = text(&open(&handle, "health", true));
    assert!(!summary.contains("Below your typical"), "{summary}");
    let page = text(&open(&handle, "health/metric/steps", false));
    assert!(page.contains("8,000 steps"), "{page}");
    assert!(page.contains("About your typical day"), "{page}");
    assert!(page.contains("48,300"), "{page}");
    assert!(page.contains("0 of 6"), "{page}");

    figure(&handle, "steps", 0, 12_000.0);
    let summary = text(&open(&handle, "health", true));
    assert!(summary.contains("Above your typical"), "{summary}");
}

#[test]
fn the_first_day_of_all_is_shown_as_it_stands() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-first-day");
    figure(&handle, "steps", 0, 300.0);
    for period in ["week", "month", "six_months", "year"] {
        let shown = open(&handle, "health/metric/steps", false);
        let page = text(&first(change_option(
            &handle,
            shown.instance,
            "range",
            period,
        )));
        assert!(page.contains("So far today"), "{period}: {page}");
        assert!(page.contains("300 steps"), "{period}: {page}");
    }
}

#[test]
fn a_chart_keeps_a_place_for_every_day_and_month_of_its_period() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-places");
    figure(&handle, "steps", 3, 8_000.0);
    let shown = open(&handle, "health/metric/steps", false);
    let places = |page: &str| page.matches("x_tick").count();
    assert_eq!(places(&text(&shown)), 7);
    for (period, ticks) in [("month", 2), ("six_months", 6), ("year", 12)] {
        let page = text(&first(change_option(
            &handle,
            shown.instance,
            "range",
            period,
        )));
        assert_eq!(places(&page), ticks, "{period}: {page}");
    }
}

#[test]
fn a_year_without_older_days_says_there_is_not_enough() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-thin-year");
    for back in 1..=20 {
        figure(&handle, "steps", back, 8_000.0);
    }
    let shown = open(&handle, "health/trends", true);
    assert!(text(&shown).contains("8,000"), "{}", text(&shown));
    let pick = |span: &str| text(&first(change_option(&handle, shown.instance, "span", span)));
    let quarter = pick("90");
    assert!(
        quarter.contains("Not enough data for 90 days yet."),
        "{quarter}"
    );
    let year = pick("year");
    assert!(year.contains("Not enough data for a year yet."), "{year}");
    assert!(
        !year.contains("against") && !year.contains("8,000"),
        "{year}"
    );

    figure(&handle, "sleep_min", 200, 420.0);
    figure(&handle, "sleep_min", 2, 420.0);
    let year = pick("year");
    assert!(line(&year, "Steps").contains("Not enough data"), "{year}");
    assert!(line(&year, "Sleep").contains("7 h"), "{year}");
}

#[test]
fn the_day_whose_figures_are_edited_is_named_and_can_be_changed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-day-edit");
    figure(&handle, "steps", 3, 11_000.0);
    figure(&handle, "steps", 1, 5_000.0);
    let page = open(&handle, "health/metric/steps", false);
    let form = first(tap(&handle, page.instance, "menu/edit"));
    assert_eq!(key_of(&form), "health/day/2026-11-26/edit");
    let drawn = text(&form);
    assert!(
        line(&drawn, "header").contains("Figures for today"),
        "{drawn}"
    );

    let page = open(&handle, "health/metric/steps", false);
    let picked = scrub(&handle, page.instance, "day:2026-11-23");
    let form = first(tap(&handle, picked.instance, "menu/edit"));
    let drawn = text(&form);
    assert!(line(&drawn, "field/steps").contains("11000"), "{drawn}");

    change_text(&handle, form.instance, "field/exercise_min", "40");
    let moved = text(&first(change_moment(
        &handle,
        form.instance,
        "field/day",
        "2026-11-25",
    )));
    assert!(line(&moved, "field/steps").contains("5000"), "{moved}");
    assert!(line(&moved, "field/exercise_min").contains("40"), "{moved}");
    assert!(
        line(&moved, "header").contains("Figures for yesterday"),
        "{moved}"
    );
    tap(&handle, form.instance, "form/save");
    assert_eq!(day_total(&handle, "exercise_min", "2026-11-25"), Some(40.0));
    assert_eq!(day_total(&handle, "exercise_min", "2026-11-23"), None);
    assert_eq!(day_total(&handle, "steps", "2026-11-25"), Some(5_000.0));
}

fn sync_day(handle: &Handle, steps: i64, exercise: i64, key: &str) {
    command(
        handle,
        "measurement.record",
        json!({
            "origin":{"system":"health","ref":"health:primary","device_id":"phone","cursor":key},
            "days":[
                {"day":TODAY,"metric":"steps","value":steps},
                {"day":TODAY,"metric":"exercise_min","value":exercise}
            ]
        }),
        key,
    );
}

fn edit_day(handle: &Handle, platform: &str) -> wire::RoomShown {
    let summary = first(room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "health".into(),
            tab: "health".into(),
            root: true,
            platform: platform.into(),
            ..Default::default()
        }),
    ));
    let page = first(tap(handle, summary.instance, "metric/steps"));
    first(tap(handle, page.instance, "menu/edit"))
}

fn save_day(handle: &Handle, form: &wire::RoomShown) -> wire::RoomShown {
    let page = shown_at(
        &tap(handle, form.instance, "form/save"),
        "health/metric/steps",
    );
    assert_eq!(status_of(&page).unwrap().action_selector_id, "status/undo");
    page
}

#[test]
fn one_undo_takes_back_only_the_figures_the_day_form_changed() {
    for platform in ["ios", "android"] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path(), "health-day-undo");
        let steps = || day_total(&handle, "steps", TODAY);
        let exercise = || day_total(&handle, "exercise_min", TODAY);
        sync_day(&handle, 1000, 20, "initial");
        let form = edit_day(&handle, platform);
        change_text(&handle, form.instance, "field/steps", "1200");
        sync_day(&handle, 1000, 30, "exercise-only");
        let page = save_day(&handle, &form);
        assert_eq!((steps(), exercise()), (Some(1200.), Some(30.)));
        tap(&handle, page.instance, "status/undo");
        assert_eq!((steps(), exercise()), (Some(1000.), Some(30.)));

        figure(&handle, "steps", 0, 900.);
        let form = edit_day(&handle, platform);
        change_text(&handle, form.instance, "field/steps", "");
        change_text_seq(&handle, form.instance, "field/exercise_min", 2, "40");
        change_text_seq(&handle, form.instance, "field/sleep_hours", 3, "7");
        change_text_seq(&handle, form.instance, "field/sleep_minutes", 4, "30");
        let page = save_day(&handle, &form);
        assert_eq!((steps(), exercise()), (Some(1000.), Some(40.)));
        assert_eq!(day_total(&handle, "sleep_min", TODAY), Some(450.));
        tap(&handle, page.instance, "status/undo");
        assert_eq!((steps(), exercise()), (Some(900.), Some(30.)));
        assert_eq!(day_total(&handle, "sleep_min", TODAY), None);
        let summary = open(&handle, "health", true);
        let take = first(tap(&handle, summary.instance, "says/clear/steps"));
        assert_eq!(steps(), Some(1000.));
        assert_eq!(status_of(&take).unwrap().action_selector_id, "status/undo");
        tap(&handle, take.instance, "status/undo");
        assert_eq!(steps(), Some(900.));
    }
}

#[test]
fn a_stale_daily_save_refuses_all_touched_figures_and_keeps_the_form() {
    for platform in ["ios", "android"] {
        for conflict in ["edit", "clear", "source", "second"] {
            let dir = tempfile::tempdir().unwrap();
            let handle = phone(dir.path(), "health-day-stale");
            sync_day(&handle, 1000, 20, "initial");
            if conflict == "clear" || conflict == "source" {
                figure(&handle, "steps", 0, 900.);
            }
            let form = edit_day(&handle, platform);
            let draft = if conflict == "clear" { "" } else { "1200" };
            change_text(&handle, form.instance, "field/steps", draft);
            change_text_seq(&handle, form.instance, "field/exercise_min", 2, "40");
            let (steps, minutes) = match conflict {
                "source" => {
                    sync_day(&handle, 1100, 20, "new-source");
                    (900., 20.)
                }
                "second" => {
                    figure(&handle, "exercise_min", 0, 32.);
                    (1000., 32.)
                }
                _ => {
                    command(
                        &handle,
                        "measurement.add",
                        json!({"day":TODAY,"metric":"steps","value":1350}),
                        "newer",
                    );
                    (1350., 20.)
                }
            };
            let shown = shown_at(&tap(&handle, form.instance, "form/save"), key_of(&form));
            assert_eq!(shown.instance, form.instance);
            assert!(
                status_of(&shown).is_some_and(|s| s.refused && s.action_selector_id.is_empty())
            );
            assert!(line(&text(&shown), "field/exercise_min").contains("40"));
            assert_eq!(day_total(&handle, "steps", TODAY), Some(steps));
            assert_eq!(day_total(&handle, "exercise_min", TODAY), Some(minutes));
        }
    }
}

#[test]
fn a_matching_sync_needs_no_undo_and_a_newer_update_blocks_an_entire_day_undo() {
    for platform in ["ios", "android"] {
        let dir = tempfile::tempdir().unwrap();
        let handle = phone(dir.path(), "health-day-agree");
        sync_day(&handle, 1000, 20, "initial");
        let form = edit_day(&handle, platform);
        change_text(&handle, form.instance, "field/steps", "1200");
        sync_day(&handle, 1200, 20, "agrees");
        let shown = shown_at(
            &tap(&handle, form.instance, "form/save"),
            "health/metric/steps",
        );
        assert!(!status_of(&shown).is_some_and(|s| s.action_selector_id == "status/undo"));
        sync_day(&handle, 1400, 20, "later");
        assert_eq!(day_total(&handle, "steps", TODAY), Some(1400.));
        let form = edit_day(&handle, platform);
        change_text(&handle, form.instance, "field/steps", "1450");
        change_text_seq(&handle, form.instance, "field/exercise_min", 2, "30");
        let page = save_day(&handle, &form);
        sync_day(&handle, 1400, 25, "after-save");
        let refused = first(tap(&handle, page.instance, "status/undo"));
        assert!(status_of(&refused).is_some_and(|s| s.refused));
        assert_eq!(day_total(&handle, "steps", TODAY), Some(1450.));
        assert_eq!(day_total(&handle, "exercise_min", TODAY), Some(30.));
    }
}

#[test]
fn figures_for_a_day_still_ahead_are_asked_about() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-day-ahead");
    let form = open(&handle, "health/day/2026-11-26/edit", false);
    change_moment(&handle, form.instance, "field/day", "2026-11-28");
    change_text(&handle, form.instance, "field/steps", "500");
    let asked = text(&first(tap(&handle, form.instance, "form/save")));
    assert!(asked.contains("It hasn’t come yet."), "{asked}");
    assert_eq!(day_total(&handle, "steps", "2026-11-28"), None);
}

#[test]
fn sleep_is_entered_as_hours_and_minutes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-sleep-entry");
    figure(&handle, "sleep_min", 0, 450.0);
    let form = open(&handle, "health/day/2026-11-26/edit", false);
    let drawn = text(&form);
    assert!(
        line(&drawn, "field/sleep_hours").contains("\"7\""),
        "{drawn}"
    );
    assert!(
        line(&drawn, "field/sleep_minutes").contains("\"30\""),
        "{drawn}"
    );
    change_text(&handle, form.instance, "field/sleep_minutes", "45");
    tap(&handle, form.instance, "form/save");
    assert_eq!(day_total(&handle, "sleep_min", TODAY), Some(465.0));
}

#[test]
fn a_new_workout_starts_now_and_one_still_ahead_is_asked_about() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-workout-now");
    let now = centraid_vault::clock::format_iso_ms(super::room_support::NOW);
    let form = open(&handle, "health/workouts/new", false);
    let drawn = text(&form);
    let starts = line(&drawn, "field/starts");
    assert!(
        starts.contains(now.get(..16).expect("a minute")),
        "{starts}"
    );

    change_moment(&handle, form.instance, "field/starts", "2026-11-27T07:00");
    let asked = first(tap(&handle, form.instance, "form/save"));
    assert!(
        text(&asked).contains("It hasn’t come yet."),
        "{}",
        text(&asked)
    );
    let count = || {
        reader(&handle)
            .run(&reads::WORKOUTS, &Args::new())
            .expect("workouts")
            .rows
            .len()
    };
    assert_eq!(count(), 0);
    tap(&handle, asked.instance, "confirm/no");
    assert_eq!(count(), 1);
}

#[test]
fn workouts_are_grouped_by_month_and_filtered_by_kind_and_star() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-workout-filter");
    let dawn = workout(&handle, "Dawn loop", "run", "2026-11-24T07:00:00Z");
    workout(&handle, "Lane swim", "swim", "2026-11-20T07:00:00Z");
    workout(&handle, "October loop", "run", "2026-10-20T07:00:00Z");
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [dawn] }),
        "star",
    );
    let shown = open(&handle, "health/workouts", true);
    let page = text(&shown);
    assert!(
        page.contains("\"November 2026\"") && page.contains("\"October 2026\""),
        "{page}"
    );
    assert!(!page.contains("section/workouts \"Workouts\""), "{page}");
    assert!(
        line(&page, &format!("row #row/{dawn} ")).contains("star"),
        "{page}"
    );
    let select = page.find("#filter/select").expect("Select in the funnel");
    assert!(select < page.find("#filter/open").expect("Filter after Select"));
    assert!(
        !page.contains("#key/menu") && !page.contains("#menu/select"),
        "{page}"
    );
    assert!(page.contains("#key/add"), "{page}");

    let run = page
        .lines()
        .find(|line| line.contains("#filter/kind/") && line.contains("\"Run\""))
        .and_then(|line| line.split('#').nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("no Run filter:\n{page}"))
        .to_owned();
    let runs = text(&first(tap(&handle, shown.instance, &run)));
    assert!(
        runs.contains("October loop") && !runs.contains("Lane swim"),
        "{runs}"
    );
    assert!(runs.contains("show=\"Show 2\""), "{runs}");
    let starred = text(&first(tap(&handle, shown.instance, "filter/starred")));
    assert!(
        starred.contains("Dawn loop") && !starred.contains("October loop"),
        "{starred}"
    );
    command(
        &handle,
        "flag.clear",
        json!({ "flag": "starred", "ids": [dawn] }),
        "unstar",
    );
    let none = text(&open(&handle, "health/workouts", true));
    assert!(none.contains("Dawn loop"), "{none}");
}

#[test]
fn selecting_from_the_workout_funnel_keeps_the_filtered_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-workout-select");
    let run = workout(&handle, "Dawn loop", "run", "2026-11-24T07:00:00Z");
    workout(&handle, "Lane swim", "swim", "2026-11-20T07:00:00Z");
    command(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [run] }),
        "star",
    );
    let shown = open(&handle, "health/workouts", true);
    let filtered = first(tap(&handle, shown.instance, "filter/starred"));
    let selecting = first(tap(&handle, filtered.instance, "filter/select"));
    let page = text(&selecting);
    assert!(
        page.contains("Dawn loop") && !page.contains("Lane swim"),
        "{page}"
    );
    assert!(!page.contains("#filter/select"), "{page}");
    let picked = text(&first(tap(
        &handle,
        selecting.instance,
        &format!("row/{run}"),
    )));
    assert!(
        picked.contains("#selection/star") && picked.contains("#selection/trash"),
        "{picked}"
    );
}

#[test]
fn a_filter_that_leaves_nothing_says_so_and_keeps_its_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-workout-none");
    workout(&handle, "Dawn loop", "run", "2026-11-24T07:00:00Z");
    let shown = open(&handle, "health/workouts", true);
    let none = text(&first(tap(&handle, shown.instance, "filter/starred")));
    assert!(none.contains("No workouts match"), "{none}");
    assert!(none.contains("filter/clear"), "{none}");
    assert!(
        !none.contains("#filter/select") && !none.contains("#key/menu"),
        "{none}"
    );
    assert!(!none.contains("Log a workout"), "{none}");
}

#[test]
fn a_workout_kind_is_added_renamed_and_deleted_from_its_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-kinds");
    workout(&handle, "Dawn loop", "run", "2026-11-24T07:00:00Z");
    let shown = open(&handle, "health/kinds", false);
    let page = text(&shown);
    assert!(!page.contains("section/kinds \"Workout kinds\""), "{page}");
    let form = first(tap(&handle, shown.instance, "key/add"));
    change_text(&handle, form.instance, "field/name", "Pilates");
    let added = text(&shown_at(
        &tap(&handle, form.instance, "form/save"),
        "health/kinds",
    ));
    let pilates = line(&added, "\"Pilates\"");
    let id = pilates
        .split("kind/")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("its id")
        .to_owned();
    assert!(pilates.contains("menu_key"), "{added}");

    let merge = text(&open(&handle, &format!("health/kind/{id}/merge"), false));
    assert!(merge.contains("Pilates"), "{merge}");

    let page = open(&handle, "health/kinds", false);
    let sheet = first(tap(
        &handle,
        page.instance,
        &format!("kind/{id}/menu/delete"),
    ));
    assert!(
        text(&sheet).contains("Delete “Pilates”?"),
        "{}",
        text(&sheet)
    );
    let gone = shown_at(&tap(&handle, sheet.instance, "confirm/yes"), "health/kinds");
    assert!(
        !text(&gone).contains(&format!("#kind/{id} ")),
        "{}",
        text(&gone)
    );

    let run = reader(&handle)
        .run(&reads::WORKOUT_KINDS, &Args::new())
        .expect("kinds")
        .rows
        .into_iter()
        .find(|kind| kind.key == "run")
        .expect("run")
        .id;
    let page = text(&open(&handle, "health/kinds", false));
    assert!(!page.contains(&format!("kind/{run}/menu/delete")), "{page}");
}

#[test]
fn health_names_the_same_store_in_more_and_keeps_manual_entry_after_the_first_save() {
    for (platform, connect) in [
        ("ios", "Connect to Apple Health"),
        ("android", "Connect to Health Connect"),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), "health-summary-add");
        let mut summary = first(room_call(
            &handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: "health".to_owned(),
                tab: "health".to_owned(),
                root: true,
                platform: platform.to_owned(),
                ..Default::default()
            }),
        ));
        let drawn = text(&summary);
        for id in ["first/health/action", "more/follow-health"] {
            assert!(line(&drawn, id).contains(connect), "{platform}: {drawn}");
        }
        for (selector, value) in [("first/health/also", "70"), ("summary/add-reading", "71")] {
            let drawn = text(&summary);
            assert!(line(&drawn, selector).contains("Add a reading"), "{drawn}");
            let form = first(tap(&handle, summary.instance, selector));
            assert_eq!(key_of(&form), "health/reading/new");
            change_text(&handle, form.instance, "field/value", value);
            summary = shown_at(&tap(&handle, form.instance, "form/save"), "health");
            assert!(text(&summary).contains("summary/add-reading"));
        }
        let vitals = text(&open(&handle, "health/vitals", false));
        for value in ["70.0 kg", "71.0 kg"] {
            assert!(vitals.contains(value), "{vitals}");
        }
    }
}

#[test]
fn vitals_is_a_page_with_back_and_shows_the_latest_value() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-vitals-page");
    reading(&handle, "weight_kg", "2026-11-20T07:00:00Z", 72.4);
    let shown = open(&handle, "health/vitals", false);
    assert_eq!(shown.room.as_ref().map(|room| room.kind), {
        Some(wire::RoomKind::PushedPage as i32)
    });
    let page = text(&shown);
    assert!(page.contains("back \"Health\""), "{page}");
    assert!(!page.contains("band/more"), "{page}");
    assert!(line(&page, "figure").contains("72.4 kg"), "{page}");
}

#[test]
fn a_new_reading_is_for_the_measurement_in_view_and_is_shown_after_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "health-reading-metric");
    let vitals = open(&handle, "health/vitals", false);
    let empty = text(&first(change_option(
        &handle,
        vitals.instance,
        "choice/vital",
        "blood_pressure",
    )));
    assert!(empty.contains("No blood pressure readings yet."), "{empty}");
    let form = first(tap(&handle, vitals.instance, "key/add"));
    let drawn = text(&form);
    assert!(drawn.contains("Systolic (mmHg)"), "{drawn}");
    assert!(line(&drawn, "field/value").contains("focus"), "{drawn}");

    let drawn = text(&first(change_option(
        &handle,
        form.instance,
        "choice/metric",
        "glucose_mmol",
    )));
    assert!(!line(&drawn, "form/save").contains("dirty"), "{drawn}");
    change_text(&handle, form.instance, "field/value", "5.6");
    let after = shown_at(&tap(&handle, form.instance, "form/save"), "health/vitals");
    let page = text(&after);
    assert!(page.contains("5.6 mmol/L"), "{page}");
    assert!(
        status_of(&after).is_some_and(|status| status.sentence.contains("glucose")),
        "{page}"
    );
}

#[test]
fn only_visible_store_totals_carry_the_freshness_notice() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "stored-figures");
    let page = |period: &str| {
        let shown = open(&handle, "health/metric/steps", true);
        text(&first(change_option(
            &handle,
            shown.instance,
            "range",
            period,
        )))
    };
    let notice = "Some saved totals may be out of date.";
    assert!(!page("week").contains(notice));
    command(
        &handle,
        "measurement.record",
        json!({
            "origin":{"system":"health","ref":"health:primary","device_id":"phone","cursor":"first"},
            "days":[{"day":day_before(90),"metric":"steps","value":300}]
        }),
        "old",
    );
    figure(&handle, "steps", 0, 200.0);
    for period in ["week", "month"] {
        assert!(!page(period).contains(notice));
    }
    for period in ["six_months", "year"] {
        let shown = page(period);
        assert!(
            shown.contains("500 steps") && shown.contains(notice),
            "{shown}"
        );
        assert!(!shown.contains("#health/access"));
    }
    for (value, displayed, follows) in [
        (100, 200, false),
        (300, 200, false),
        (200, 200, true),
        (600, 600, true),
    ] {
        command(
            &handle,
            "measurement.record",
            json!({
                "origin":{"system":"health","ref":"health:primary","device_id":"phone"},
                "days":[{"day":TODAY,"metric":"steps","value":value}]
            }),
            &format!("source-{value}"),
        );
        let shown = page("week");
        assert!(
            shown.contains(&format!("{displayed} steps")) && shown.contains(notice) == follows,
            "{shown}"
        );
    }
    command(
        &handle,
        "measurement.add",
        json!({"day":TODAY,"metric":"steps","value":450}),
        "correct-again",
    );
    let shown = page("week");
    assert!(
        shown.contains("450 steps") && !shown.contains(notice),
        "{shown}"
    );
    command(
        &handle,
        "measurement.clear",
        json!({"day":TODAY,"metric":"steps"}),
        "manual-clear",
    );
    let shown = page("week");
    assert!(
        shown.contains("600 steps") && shown.contains(notice),
        "{shown}"
    );
    assert!(!shown.contains("#health/access"));
}
