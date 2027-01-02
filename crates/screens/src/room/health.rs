use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, health as reads};
use centraid_domain::read::Args;
use centraid_vault::commands::measurement::MeasurementState;
use serde_json::{Map, Value, json};

use super::blocks::{self, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::item_menu::{self, ItemMenu};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use super::shell::UNITS_KEY;
use super::values;
use crate::strings::{
    Locale, fill, health as words, home as home_words, quantity as quantity_words,
    reminders as reminder_words, shared,
};

mod cycle;
mod food;
mod gym;
mod medicines;
mod water;

pub const HEALTH: &str = "health";
pub const WORKOUTS: &str = "health/workouts";
pub const NEW_WORKOUT: &str = "health/workouts/new";
pub const VITALS: &str = "health/vitals";
pub const TRENDS: &str = "health/trends";
pub const NEW_READING: &str = "health/reading/new";
pub const KINDS: &str = "health/kinds";
pub const NEW_KIND: &str = "health/kinds/new";
pub const EXPORT: &str = "health/export";
pub const TRASH: &str = "health/trash";
pub const CONNECT: &str = "health/connect";

const EN: Locale = Locale::En;
const MAX_TEXT: usize = 200;
const MAX_NOTES: usize = 4_000;

const SUMMARY_METRICS: [&str; 5] = [
    "steps",
    "sleep_min",
    "active_energy_kcal",
    "exercise_min",
    "resting_hr_bpm",
];

const VITAL_METRICS: [&str; 4] = ["weight_kg", "blood_pressure", "glucose_mmol", "body_temp_c"];

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .merge(cycle::registry())
        .merge(food::registry())
        .merge(gym::registry())
        .merge(medicines::registry())
        .merge(water::registry())
        .exact(TRENDS, || Box::new(TrendsRoom::default()))
        .with(Box::new(|key| {
            MetricRoom::of(key.strip_prefix("health/metric/")?)
                .map(|page| Box::new(page) as Box<dyn RoomScreen>)
        }))
        .exact(HEALTH, || Box::new(SummaryRoom))
        .exact(CONNECT, || Box::new(ConnectRoom))
        .exact(WORKOUTS, || Box::new(WorkoutsRoom::default()))
        .exact(NEW_WORKOUT, || Box::new(WorkoutForm::new_workout()))
        .exact(VITALS, || Box::new(VitalsRoom::default()))
        .with(Box::new(|key| {
            let code = key.strip_prefix(VITALS)?.strip_prefix('/')?;
            let opened_at = VITAL_METRICS.into_iter().find(|metric| *metric == code)?;
            Some(Box::new(VitalsRoom {
                opened_at: Some(opened_at),
                ..VitalsRoom::default()
            }))
        }))
        .exact(NEW_READING, || Box::new(ReadingForm::new_reading(None)))
        .exact(KINDS, || Box::new(WorkoutKindsRoom))
        .exact(NEW_KIND, || Box::new(WorkoutKindNew))
        .exact(EXPORT, || Box::new(ExportChoiceRoom))
        .with(Box::new(|key| {
            if let Some(rest) = key.strip_prefix("health/day/")
                && let Some(day) = rest.strip_suffix("/edit")
            {
                return Some(Box::new(DayFiguresForm::new(day.to_owned())));
            }
            if let Some(rest) = key.strip_prefix("health/workout/") {
                if let Some(page) =
                    super::versions::resolve("health/workout", rest, &words::workouts_title(EN))
                {
                    return Some(page);
                }
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(WorkoutForm::edit_workout(id.to_owned())));
                }
                return Some(Box::new(WorkoutDetailRoom {
                    id: rest.to_owned(),
                }));
            }
            if let Some(code) = key
                .strip_prefix(NEW_READING)
                .and_then(|rest| rest.strip_prefix('/'))
            {
                let metric = VITAL_METRICS.into_iter().find(|metric| *metric == code)?;
                return Some(Box::new(ReadingForm::new_reading(Some(metric))));
            }
            if let Some(rest) = key.strip_prefix("health/reading/")
                && let Some(id) = rest.strip_suffix("/edit")
            {
                return Some(Box::new(ReadingForm::edit_reading(id.to_owned())));
            }
            let (id, page) = key.strip_prefix("health/kind/")?.split_once('/')?;
            let id = id.to_owned();
            match page {
                "merge" => Some(Box::new(WorkoutKindMergePick { id })),
                "delete" => Some(Box::new(WorkoutKindDelete { id })),
                _ => None,
            }
        }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Units {
    Metric,
    Imperial,
}

pub(super) fn member_units(door: &dyn Door) -> Units {
    let raw = door
        .device_get(UNITS_KEY)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v.get("value").and_then(Value::as_str).map(str::to_owned));
    match raw.as_deref() {
        Some("imperial") => Units::Imperial,
        _ => Units::Metric,
    }
}

fn fmt_num(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

fn fmt_metric_value(
    units: Units,
    metric: &str,
    unit: &str,
    value: f64,
    value2: Option<f64>,
) -> String {
    let pref = quantity_pref(units);
    let quantity = match (metric, unit) {
        ("sleep_min", _) => Some(crate::kit::quantity::Quantity::duration_s(value * 60.0)),
        (_, "kg") => Some(crate::kit::quantity::Quantity::mass_kg(value)),
        (_, "degC") => Some(crate::kit::quantity::Quantity::celsius(value)),
        (_, "kcal") => Some(crate::kit::quantity::Quantity::energy_kcal(value)),
        (_, "bpm") => Some(crate::kit::quantity::Quantity::beats(value)),
        (_, "count") => Some(crate::kit::quantity::Quantity::steps(value)),
        (_, "min") => Some(crate::kit::quantity::Quantity::minutes(value)),
        (_, "m") => Some(crate::kit::quantity::Quantity::climb_m(value)),
        (_, "ml") => Some(crate::kit::quantity::Quantity::millilitres(value)),
        _ => None,
    };
    if let Some(quantity) = quantity {
        let (number, label) = quantity.figure(EN, pref);
        let label = if label.is_empty() && unit == "count" {
            quantity_words::unit_steps(EN)
        } else {
            label
        };
        let figure = value2.map_or(number.clone(), |second| {
            format!("{number}/{}", fmt_num(second))
        });
        return if label.is_empty() {
            figure
        } else {
            format!("{figure} {label}")
        };
    }
    let (v, v2, label_unit) = (value, value2, unit);
    let figure = v2.map_or_else(
        || fmt_num(v),
        |second| format!("{}/{}", fmt_num(v), fmt_num(second)),
    );
    format!("{figure} {label_unit}")
}

fn fmt_distance(units: Units, metres: f64) -> String {
    crate::kit::quantity::Quantity::distance_m(metres).words(EN, quantity_pref(units))
}

pub(super) fn distance_words(door: &dyn Door, metres: f64) -> String {
    fmt_distance(member_units(door), metres)
}

fn quantity_pref(units: Units) -> crate::kit::quantity::UnitsPref {
    match units {
        Units::Metric => crate::kit::quantity::UnitsPref::Metric,
        Units::Imperial => crate::kit::quantity::UnitsPref::Imperial,
    }
}

fn reading_value_label(metric: &str, units: Units) -> String {
    match (metric, units) {
        ("weight_kg", Units::Metric) => words::reading_weight_kg(EN),
        ("weight_kg", Units::Imperial) => words::reading_weight_lb(EN),
        ("blood_pressure", _) => words::reading_systolic(EN),
        ("glucose_mmol", _) => words::reading_glucose(EN),
        ("body_temp_c", Units::Metric) => words::reading_temp_c(EN),
        ("body_temp_c", Units::Imperial) => words::reading_temp_f(EN),
        _ => words::reading_value_label(EN),
    }
}

fn health_provider_blocked_unavailable(status: Option<&wire::FollowStatus>) -> bool {
    status.is_some_and(|status| {
        wire::FollowGrant::try_from(status.blocked) == Ok(wire::FollowGrant::Unavailable)
    })
}

fn health_provider_unavailable(door: &dyn Door) -> bool {
    health_provider_blocked_unavailable(super::follow::status(door, "health").as_ref())
}

pub(crate) fn metric_label(metric: &str) -> String {
    match metric {
        "steps" => words::metric_steps(EN),
        "sleep_min" => words::metric_sleep(EN),
        "active_energy_kcal" => words::metric_energy(EN),
        "exercise_min" => words::metric_exercise(EN),
        "resting_hr_bpm" => words::metric_resting_hr(EN),
        "lowest_hr_bpm" => words::metric_lowest_hr(EN),
        "highest_hr_bpm" => words::metric_highest_hr(EN),
        "weight_kg" => words::metric_weight(EN),
        "blood_pressure" => words::metric_bp(EN),
        "glucose_mmol" => words::metric_glucose(EN),
        "body_temp_c" => words::metric_temp(EN),
        "water_ml" => words::water_title(EN),
        other => other.to_owned(),
    }
}

/// Nothing has been read or logged and no health store is followed.
fn unconnected(b: &mut Build<'_>) -> bool {
    !super::follow::status(b.door, "health").is_some_and(|status| status.enrolled)
        && !first::holds(b, "workout")
        && !first::holds(b, "reading")
}

/// The first-open card, worded for the store this phone has, and the way to log by hand.
fn connect_card(
    b: &mut Build<'_>,
    apple: String,
    health_connect: String,
    by_hand: (&str, String),
) -> wire::RoomBlock {
    let sentence = if b.door.reminders_source() {
        apple
    } else {
        health_connect
    };
    let label = connect_label(b.door);
    first::first_open(
        b,
        first::FirstOpen {
            app: "health",
            icon: "Heart",
            hue: "app.health",
            sentence,
            action: (Handler::Open(CONNECT.to_owned()), label, "Download"),
            also: Some((Handler::Open(by_hand.0.to_owned()), by_hand.1)),
        },
    )
}

fn shift_day(day: &str, delta_days: i64) -> String {
    centraid_domain::civil::shift_day(day, delta_days).unwrap_or_else(|| day.to_owned())
}

fn draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    if vault.is_empty() {
        None
    } else {
        Some(format!("draft.{vault}.workout"))
    }
}

fn reading_draft_key(door: &dyn Door) -> Option<String> {
    let vault = door.vault_id();
    (!vault.is_empty()).then(|| format!("draft.{vault}.reading"))
}

pub(super) fn owner_id(b: &mut Build<'_>) -> Result<String, super::door::Refused> {
    let info = b.run(&entity_reads::VAULT_INFO, &Args::new())?;
    Ok(info
        .rows
        .into_iter()
        .next()
        .map(|row| row.self_id)
        .unwrap_or_default())
}

fn health_band(b: &mut Build<'_>, active_tab: &str) -> wire::RoomBand {
    let follow_rows = super::follow::items(b, "health");
    let turned_off = super::follow::status(b.door, "health").is_some_and(|status| {
        matches!(
            wire::FollowGrant::try_from(status.blocked),
            Ok(wire::FollowGrant::Refused | wire::FollowGrant::Restricted)
        )
    });
    let bare = unconnected(b);
    let sel = &mut b.sel;
    let tabs = vec![
        frame::tab(
            sel,
            "tab/summary",
            &words::tab_summary(EN),
            "Heart",
            active_tab == HEALTH,
        ),
        frame::tab(
            sel,
            "tab/trends",
            &words::tab_trends(EN),
            "BarChart2",
            active_tab == TRENDS,
        ),
        frame::tab(
            sel,
            "tab/workouts",
            &words::tab_workouts(EN),
            "Gym",
            active_tab == WORKOUTS,
        ),
    ];
    let more_items = vec![
        super::more::row(
            sel,
            "more/gym",
            &words::gym_title(EN),
            &words::more_gym_meta(EN),
            "Gym",
            Handler::Open(gym::GYM.to_owned()),
        ),
        super::more::row(
            sel,
            "more/water",
            &words::water_title(EN),
            &words::more_water_meta(EN),
            "Water",
            Handler::Open(water::WATER.to_owned()),
        ),
        super::more::row(
            sel,
            "more/food",
            &words::food_title(EN),
            &words::more_food_meta(EN),
            "Bowl",
            Handler::Open(food::FOOD.to_owned()),
        ),
        super::more::row(
            sel,
            "more/medicines",
            &words::medicines_title(EN),
            &words::more_medicines_meta(EN),
            "Pill",
            Handler::Open(medicines::MEDICINES.to_owned()),
        ),
        super::more::row(
            sel,
            "more/cycle",
            &words::cycle_title(EN),
            &words::more_cycle_meta(EN),
            "Moon",
            Handler::Open(cycle::CYCLE.to_owned()),
        ),
        super::more::row(
            sel,
            "more/vitals",
            &words::tab_vitals(EN),
            &words::more_vitals_meta(EN),
            "Heart",
            Handler::Open(VITALS.to_owned()),
        ),
        super::more::row(
            sel,
            "more/kinds",
            &words::more_workout_kinds(EN),
            &words::more_workout_kinds_meta(EN),
            "Run",
            Handler::Open(KINDS.to_owned()),
        ),
        super::more::row(
            sel,
            "more/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ),
        super::more::trash(sel, Handler::Open(TRASH.to_owned())),
    ];
    let mut more_items = more_items;
    if turned_off {
        more_items.insert(
            0,
            super::more::row(
                sel,
                "more/reads",
                &words::more_what_reads(EN),
                "",
                "Shield",
                Handler::Open(CONNECT.to_owned()),
            ),
        );
    }
    let more_menu = super::more::sheet(sel, &words::title(EN), follow_rows, more_items);
    let search = (!bare).then_some(Handler::SearchOpen);
    let mut band = frame::band(tabs, Some(Handler::Tag("nav:home".to_owned())), search, sel);
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

fn handle_band_nav(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    if let Some(outcome) = super::follow::handle(e, tag) {
        return Some(outcome);
    }
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/summary" => Some(Outcome::replace(HEALTH)),
        "tab:tab/workouts" => Some(Outcome::replace(WORKOUTS)),
        "tab:tab/trends" => Some(Outcome::replace(TRENDS)),
        "more:export" => Some(Outcome::push(EXPORT)),
        _ => None,
    }
}

/// What Health reads from the phone's store, and the one action that connects it.
struct ConnectRoom;

impl RoomScreen for ConnectRoom {
    fn key(&self) -> String {
        CONNECT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let store = store_name(b.door);
        b.watch(&[super::follow::WATCH]);
        if let Some(status) = super::follow::status(b.door, "health").filter(|s| s.enrolled) {
            return room(wire::RoomKind::PushedPage, CONNECT)
                .title(&words::connect_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![
                    blocks::prose(&read_caption(&status, b.door, &b.door.today())),
                    review_access(b),
                ])
                .build();
        }
        let with_store = |template: String| fill(&template, &[("store", &store)]);
        let points = [
            (words::metric_steps(EN), words::connect_steps(EN)),
            (words::metric_sleep(EN), words::connect_sleep(EN)),
            (words::connect_energy_title(EN), words::connect_energy(EN)),
            (words::metric_resting_hr(EN), words::connect_resting_hr(EN)),
            (words::vitals_title(EN), words::connect_vitals(EN)),
            (words::workouts_title(EN), words::connect_workouts(EN)),
        ];
        let rows: Vec<wire::RoomBlock> = points
            .into_iter()
            .enumerate()
            .map(|(at, (title, body))| {
                blocks::still_row(&mut b.sel, &format!("connect/point/{at}"), &title)
                    .meta(&body)
                    .into_block()
            })
            .collect();
        let unavailable = health_provider_unavailable(b.door);
        let connection_body = if unavailable {
            words::connect_unavailable(EN)
        } else {
            with_store(words::connect_body(EN))
        };
        b.watch(&[super::follow::WATCH]);
        let mut content = vec![
            blocks::hero(&words::connect_heading(EN))
                .mark(blocks::tinted_glyph_mark("HeartFilled", "app.health"))
                .carded()
                .line(&connection_body)
                .block(),
        ];
        if !unavailable {
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/connect",
                    &with_store(words::connect_from(EN)),
                )
                .style(wire::RoomSectionStyle::Eyebrow)
                .blocks(rows)
                .into_block(),
            );
        }
        if unavailable {
            content.push(
                blocks::row(
                    &mut b.sel,
                    "connect/manual",
                    &words::connect_manual(EN),
                    Handler::Open(VITALS.to_owned()),
                )
                .meta(&words::connect_manual_meta(EN))
                .chevron()
                .into_block(),
            );
        } else if let Some(access_off) = first::access_off(b, "health") {
            content.push(access_off);
        } else {
            let mut connect = blocks::action(
                &mut b.sel,
                "connect/primary",
                &with_store(words::connect_action(EN)),
                "",
                first::import("health"),
            );
            connect.primary = true;
            content.push(blocks::footnote(&with_store(words::connect_note(EN))));
            content.push(
                blocks::section(&mut b.sel, "section/connect-key", "")
                    .pinned()
                    .block(blocks::action_pills(vec![connect]))
                    .into_block(),
            );
        }
        room(wire::RoomKind::PushedPage, CONNECT)
            .title(&words::connect_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        super::follow::handle(e, tag).unwrap_or_default()
    }
}

struct ExportChoiceRoom;

impl RoomScreen for ExportChoiceRoom {
    fn key(&self) -> String {
        EXPORT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let choices = [
            ("measurements", words::export_measurements(EN)),
            ("readings", words::export_readings(EN)),
            ("workouts", words::export_workouts(EN)),
        ];
        let rows: Vec<wire::RoomBlock> = choices
            .into_iter()
            .map(|(kind, title)| {
                blocks::row(
                    &mut b.sel,
                    &format!("export/{kind}"),
                    &title,
                    Handler::Tag(format!("health-export:{kind}")),
                )
                .into_block()
            })
            .collect();
        room(wire::RoomKind::PushedPage, EXPORT)
            .title(&words::export_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![
                blocks::section(&mut b.sel, "export/kinds", &words::export_heading(EN))
                    .blocks(rows)
                    .into_block(),
            ])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(kind) = tag.strip_prefix("health-export:") else {
            return Outcome::default();
        };
        if !matches!(kind, "measurements" | "readings" | "workouts") {
            return Outcome::default();
        }
        super::export::ask(
            "health.export_csv",
            json!({"what": kind}),
            &shared::owner_reason_export(EN),
        )
    }
}

#[derive(Default)]
struct SummaryRoom;

fn review_access(b: &mut Build<'_>) -> wire::RoomBlock {
    blocks::action_stack(vec![review_action(b)])
}

fn review_action(b: &mut Build<'_>) -> wire::RoomAction {
    blocks::action(
        &mut b.sel,
        "health/access",
        &words::review_access(EN),
        "",
        Handler::Open("follow/store/health".to_owned()),
    )
}

fn saved_totals_notice(b: &mut Build<'_>) -> Option<wire::RoomBlock> {
    b.watch(&[super::follow::WATCH]);
    let status = super::follow::status(b.door, "health").unwrap_or_default();
    if status.enrolled && !status.limited && !super::follow::uncertain(&status) {
        return None;
    }
    let can_review = status.enrolled
        && matches!(
            wire::FollowGrant::try_from(status.blocked),
            Ok(wire::FollowGrant::Unspecified | wire::FollowGrant::Refused)
        );
    Some(blocks::line(
        &words::saved_totals(EN),
        can_review.then(|| review_action(b)),
    ))
}

fn read_caption(status: &wire::FollowStatus, door: &dyn Door, day: &str) -> String {
    let template = if super::follow::uncertain(status) {
        words::partial_read(EN)
    } else {
        words::read_from(EN)
    };
    fill(
        &template,
        &[
            ("day", &crate::kit::civil::long(EN, day, &door.today())),
            ("store", &store_name(door)),
        ],
    )
}

fn store_name(door: &dyn Door) -> String {
    super::follow::store_name(door, "health")
}

pub(super) fn connect_label(door: &dyn Door) -> String {
    fill(&words::connect_action(EN), &[("store", &store_name(door))])
}

fn summary_failed(b: &mut Build<'_>, refused: &str) -> wire::Room {
    room(wire::RoomKind::AppPlace, HEALTH)
        .title(&words::title(EN))
        .band(health_band(b, HEALTH))
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
        .failed(&mut b.sel, refused, &shared::kit_retry(EN))
        .build()
}

/// Summary's and Trends' in-place search: the metrics whose names match, then the matching workouts.
fn metric_search(b: &mut Build<'_>, key: &str, title: &str, query: &str) -> wire::Room {
    let found = search_view::load(b.ui, b.door, &["workout", "metric"], query);
    let frame = room(wire::RoomKind::AppPlace, key)
        .title(title)
        .band(health_band(b, key))
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN));
    if let Err(sentence) = found {
        return frame
            .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
            .build();
    }
    let rows = search_view::rows(b, false);
    let content = if rows.is_empty() && !b.ui.search_pending && !b.ui.search_indexing {
        vec![blocks::no_match("app.health", query)]
    } else {
        rows
    };
    frame.ready(content).build()
}

impl RoomScreen for SummaryRoom {
    fn key(&self) -> String {
        HEALTH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let query = b.ui.search_term().trim().to_owned();
        if !query.is_empty() {
            return metric_search(b, HEALTH, &words::title(EN), &query);
        }
        let day = b.door.today();
        let units = member_units(b.door);
        let owner = match owner_id(b) {
            Ok(id) => id,
            Err(refused) => return summary_failed(b, &refused.0),
        };
        let totals = match b.run(
            &reads::DAY_TOTALS,
            &Args::new().text("person", &owner).day("day", &day),
        ) {
            Ok(ans) => ans.rows,
            Err(refused) => return summary_failed(b, &refused.0),
        };

        let mut series = BTreeMap::new();
        for metric in SUMMARY_METRICS {
            match metric_days(b, &owner, metric, &shift_day(&day, -60), &day) {
                Ok(rows) => {
                    let days = rows
                        .into_iter()
                        .map(|row| (row.day, row.value, row.unit))
                        .collect();
                    series.insert(metric, days);
                }
                Err(refused) => return summary_failed(b, &refused.0),
            }
        }
        let status = super::follow::status(b.door, "health").unwrap_or_default();
        let phone_health_enrolled = status.enrolled;
        let store = store_name(b.door);

        let mut blocks_out = Vec::from_iter(first::access_off(b, "health"));
        let first_open = totals.is_empty() && series.values().all(Vec::is_empty) && unconnected(b);
        if first_open {
            let card = connect_card(
                b,
                home_words::first_open_health(EN),
                home_words::first_open_health_connect(EN),
                (NEW_READING, words::reading_add_first(EN)),
            );
            blocks_out.push(card);
            blocks_out.extend(kept_section(b));
        } else {
            if status.enrolled && blocks_out.is_empty() && super::follow::uncertain(&status) {
                blocks_out.push(review_access(b));
            }
            let mut add = blocks::action(
                &mut b.sel,
                "summary/add-reading",
                &words::reading_add_first(EN),
                "",
                Handler::Open(NEW_READING.to_owned()),
            );
            add.link = true;
            blocks_out.push(blocks::action_stack(vec![add]));
            let mut says_fields = Vec::new();
            for row in &totals {
                if let Some(stated) = row.stated_value.filter(|s| *s != row.value) {
                    let value_text =
                        fmt_metric_value(units, &row.metric, &row.unit, row.value, None);
                    let stated_text = fmt_metric_value(units, &row.metric, &row.unit, stated, None);
                    let mine = if value_text == stated_text {
                        words::set_manually(EN)
                    } else {
                        value_text
                    };
                    says_fields.push(blocks::says_field(
                        &mut b.sel,
                        &format!("says/clear/{}", row.metric),
                        &metric_label(&row.metric),
                        &stated_text,
                        &mine,
                        Handler::Act(day_edit(
                            &day,
                            &row.metric,
                            None,
                            Some(&daily_state(row)),
                            Vec::new(),
                        )),
                    ));
                }
            }
            if !phone_health_enrolled {
                series.retain(|_, days| !days.is_empty());
            }
            let readings = latest_readings(b, &owner);
            let cards = summary_cards(
                &mut b.sel,
                units,
                &day,
                &series,
                &readings,
                status.enrolled && super::follow::uncertain(&status),
            );
            if cards.is_empty() {
                blocks_out.extend(latest_workout(b, units));
            } else {
                blocks_out.push(
                    blocks::section(&mut b.sel, "section/pinned", &words::pinned(EN))
                        .style(wire::RoomSectionStyle::Title)
                        .count_label(&words::pinned_note(EN))
                        .block(blocks::health_metrics(cards))
                        .into_block(),
                );
            }
            blocks_out.extend(kept_section(b));
            let highlights = highlight_sentences(&day, &series);
            if !highlights.is_empty() {
                blocks_out.push(
                    blocks::section(&mut b.sel, "section/highlights", &words::highlights(EN))
                        .style(wire::RoomSectionStyle::Title)
                        .blocks(
                            highlights
                                .iter()
                                .map(|(line, bold, trend)| {
                                    let mark = blocks::tinted_glyph_mark(trend, "health");
                                    blocks::marked_prose(line, bold, mark)
                                })
                                .collect::<Vec<_>>(),
                        )
                        .into_block(),
                );
            }
            if !says_fields.is_empty() {
                blocks_out.push(blocks::says(
                    wire::RoomSaysSource::Phone,
                    &fill(&words::store_says(EN), &[("store", &store)]),
                    says_fields,
                    &fill(&words::take_store_value(EN), &[("store", &store)]),
                ));
            }
        }

        let subtitle = if phone_health_enrolled {
            read_caption(&status, b.door, &day)
        } else if first_open {
            String::new()
        } else {
            crate::kit::civil::long(EN, &day, &b.door.today())
        };
        let frame = room(wire::RoomKind::AppPlace, HEALTH)
            .title(&words::title(EN))
            .subtitle(&subtitle)
            .band(health_band(b, HEALTH))
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN));
        frame.ready(blocks_out).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        handle_band_nav(e, tag).unwrap_or_default()
    }
}

/// The pages the member fills by hand, each once it holds something.
fn kept_section(b: &mut Build<'_>) -> Option<wire::RoomBlock> {
    let kept = [
        ("gym", gym::GYM, "Gym", gym::summary(b)),
        ("water", water::WATER, "Water", water::summary(b)),
        ("food", food::FOOD, "Bowl", food::summary(b)),
        (
            "medicines",
            medicines::MEDICINES,
            "Pill",
            medicines::summary(b),
        ),
        ("cycle", cycle::CYCLE, "Moon", cycle::summary(b)),
    ];
    let rows: Vec<_> = kept
        .into_iter()
        .filter_map(|(id, page, icon, held)| Some((id, page, icon, held?)))
        .map(|(id, page, icon, (title, meta))| {
            blocks::row(
                &mut b.sel,
                &format!("kept/{id}"),
                &title,
                Handler::Open(page.to_owned()),
            )
            .meta(&meta)
            .mark(blocks::tinted_glyph_mark(icon, "app.health"))
            .chevron()
            .into_block()
        })
        .collect();
    (!rows.is_empty()).then(|| {
        blocks::section(&mut b.sel, "section/kept", &words::kept_title(EN))
            .style(wire::RoomSectionStyle::Title)
            .blocks(rows)
            .into_block()
    })
}

/// One metric's whole days from `from` to `to` (inclusive), oldest first; at most 90 days.
fn metric_days(
    b: &mut Build<'_>,
    owner: &str,
    metric: &str,
    from: &str,
    to: &str,
) -> Result<Vec<reads::DayTotalRow>, super::door::Refused> {
    let answer = b.run(
        &reads::METRIC_TREND,
        &Args::new()
            .text("metric", metric)
            .text("person", owner)
            .day("from_day", from)
            .day("to_day", to),
    )?;
    Ok(answer.rows)
}

/// The newest reading of each vital the person has any of, with the phone's day of it.
fn latest_readings(b: &mut Build<'_>, owner: &str) -> Vec<(reads::ReadingRow, String)> {
    VITAL_METRICS
        .into_iter()
        .filter_map(|metric| {
            let row = b
                .run(
                    &reads::LATEST_READING,
                    &Args::new().text("person", owner).text("metric", metric),
                )
                .ok()?
                .rows
                .into_iter()
                .next()?;
            let day = b.door.local_day(&row.at);
            Some((row, day))
        })
        .collect()
}

/// Home's Health card when the day has no steps: the newest reading's figure and what it measures.
pub(super) fn newest_reading(b: &mut Build<'_>, owner: &str) -> Option<(String, String)> {
    let (row, _) = latest_readings(b, owner)
        .into_iter()
        .max_by(|(a, _), (b, _)| a.at.cmp(&b.at))?;
    let units = member_units(b.door);
    let figure = if row.value2.is_some() {
        reading_parts(units, &row).0
    } else {
        fmt_metric_value(units, &row.metric, &row.unit, row.value, None)
    };
    Some((figure, metric_label(&row.metric)))
}

fn reading_parts(units: Units, row: &reads::ReadingRow) -> (String, String) {
    let full = fmt_metric_value(units, &row.metric, &row.unit, row.value, row.value2);
    match full.rsplit_once(' ') {
        Some((number, label)) => (number.to_owned(), label.to_owned()),
        None => (full, String::new()),
    }
}

fn workout_meta(door: &dyn Door, units: Units, workout: &reads::WorkoutSummary) -> String {
    let local = workout_local(door, &workout.starts, workout.offset_min);
    let day = local.get(..10).unwrap_or(&local);
    let mut parts = vec![crate::kit::civil::short(EN, day, &door.today())];
    parts.extend(workout.distance_m.map(|metres| fmt_distance(units, metres)));
    parts.extend(workout.moving_s.map(crate::kit::quantity::stopwatch));
    parts.join(" · ")
}

/// What a workout's row says, without its menu and swipe.
pub(super) fn workout_look(
    door: &dyn Door,
    sel: &mut Sel,
    key: &str,
    units: Units,
    workout: &reads::WorkoutSummary,
    tap: Handler,
) -> blocks::Row {
    let title = workout_name(
        door,
        &workout.title,
        &workout.kind,
        &workout.starts,
        workout.offset_min,
    );
    let row = blocks::row(sel, key, &title, tap)
        .meta(&workout_meta(door, units, workout))
        .mark(kind_badge(&workout.kind));
    if workout.starred_at.is_some() {
        row.starred()
    } else {
        row
    }
}

fn latest_workout(b: &mut Build<'_>, units: Units) -> Option<wire::RoomBlock> {
    let open = gym::under_way(b);
    let workout = b
        .run(&reads::WORKOUTS, &Args::new())
        .ok()?
        .rows
        .into_iter()
        .find(|workout| Some(&workout.id) != open.as_ref())?;
    let row = workout_look(
        b.door,
        &mut b.sel,
        &format!("row/{}", workout.id),
        units,
        &workout,
        Handler::Open(format!("health/workout/{}", workout.id)),
    )
    .into_block();
    Some(
        blocks::section(&mut b.sel, "section/workouts", &words::workouts_title(EN))
            .style(wire::RoomSectionStyle::Title)
            .block(row)
            .into_block(),
    )
}

/// A metric's figure as a number and its unit ("9,108" and "steps", "7 h 12 min" and "").
fn figure_parts(units: Units, metric: &str, unit: &str, value: f64) -> (String, String) {
    if metric == "sleep_min" {
        return (
            fmt_metric_value(units, metric, unit, value, None),
            String::new(),
        );
    }
    let full = fmt_metric_value(units, metric, unit, value, None);
    match full.rsplit_once(' ') {
        Some((number, label)) if number.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
            (number.to_owned(), label.to_owned())
        }
        _ => (full, String::new()),
    }
}

/// "6,900–8,100", or "6 h 50 min – 7 h 40 min" when either side has a space.
fn range_words(units: Units, metric: &str, unit: &str, low: f64, high: f64) -> String {
    let (low, _) = figure_parts(units, metric, unit, low);
    let (high, _) = figure_parts(units, metric, unit, high);
    let hours_and_minutes = low.contains(" h ") && high.contains(" h ");
    let trim = |figure: &str| match figure.strip_suffix(" min") {
        Some(shorter) if hours_and_minutes => shorter.to_owned(),
        _ => figure.to_owned(),
    };
    let (low, high) = (trim(&low), trim(&high));
    if low.contains(' ') || high.contains(' ') {
        format!("{low} – {high}")
    } else {
        format!("{low}–{high}")
    }
}

fn metric_icon(metric: &str) -> &'static str {
    match metric {
        "steps" => "Footprints",
        "sleep_min" => "Moon",
        "active_energy_kcal" => "Flame",
        "exercise_min" => "Activity",
        "resting_hr_bpm" => "HeartFilled",
        "weight_kg" => "Scale",
        _ => "Gauge",
    }
}

/// A total that still grows until the day is over.
fn grows_through_the_day(metric: &str) -> bool {
    matches!(metric, "steps" | "active_energy_kcal" | "exercise_min")
}

/// The newest day whose figure no longer changes: last night's sleep, or yesterday.
fn last_finished(metric: &str, today: &str) -> String {
    if metric == "sleep_min" {
        today.to_owned()
    } else {
        shift_day(today, -1)
    }
}

/// What a figure of today is of.
fn when_words(metric: &str) -> String {
    if metric == "sleep_min" {
        words::when_last_night(EN)
    } else if grows_through_the_day(metric) {
        words::when_so_far(EN)
    } else {
        words::when_today(EN)
    }
}

/// Higher is better for every pinned metric but the resting heart rate.
fn higher_is_better(metric: &str) -> bool {
    metric != "resting_hr_bpm"
}

/// The week's bars: the last seven days up to `today`, in basis points of the tallest; -1 for a day
/// with nothing.
fn spark(rows: &[(String, f64, String)], today: &str) -> Vec<i32> {
    let days: Vec<Option<f64>> = (0..7)
        .rev()
        .map(|back| {
            let day = shift_day(today, -back);
            rows.iter().find(|(d, _, _)| *d == day).map(|(_, v, _)| *v)
        })
        .collect();
    let max = days.iter().flatten().copied().fold(0.0_f64, f64::max);
    days.into_iter()
        .map(|value| match value {
            Some(v) if max > 0.0 => ((v / max) * 10_000.0).round() as i32,
            Some(_) => 0,
            None => -1,
        })
        .collect()
}

/// Summary's pinned cards: Steps and Sleep wide with the week's bars and the day against the
/// member's own typical; Active energy, Exercise, Resting heart rate and Weight as small tiles.
fn summary_cards(
    sel: &mut super::selector::Sel,
    units: Units,
    today: &str,
    series: &BTreeMap<&str, Vec<(String, f64, String)>>,
    readings: &[(reads::ReadingRow, String)],
    uncertain: bool,
) -> Vec<wire::RoomHealthMetric> {
    let mut cards = Vec::new();
    for metric in SUMMARY_METRICS {
        let Some(rows) = series.get(metric).cloned() else {
            continue;
        };
        let wide = matches!(metric, "steps" | "sleep_min");
        let unit = rows.first().map(|(_, _, u)| u.clone()).unwrap_or_default();
        let value = rows.iter().find(|(d, _, _)| d == today).map(|(_, v, _)| *v);
        let typical = reads::typical_range(
            today,
            &rows
                .iter()
                .map(|(d, v, _)| (d.clone(), *v))
                .collect::<Vec<_>>(),
        );
        let when = if value.is_none() {
            if uncertain {
                words::summary_unavailable(EN)
            } else {
                words::summary_today_nothing(EN)
            }
        } else {
            when_words(metric)
        };
        let (figure, label) = value.map_or_else(
            || ("—".to_owned(), String::new()),
            |v| figure_parts(units, metric, &unit, v),
        );
        let mut good = false;
        let typical_line = match (typical, value) {
            (Some(range), Some(v)) if wide => {
                let range_text = range_words(units, metric, &unit, range.lower, range.upper);
                let template = if v > range.upper {
                    good = higher_is_better(metric);
                    words::typical_above(EN)
                } else if v < range.lower && grows_through_the_day(metric) {
                    words::typical_range(EN)
                } else if v < range.lower {
                    good = !higher_is_better(metric);
                    words::typical_below(EN)
                } else {
                    words::typical_within(EN)
                };
                fill(&template, &[("range", &range_text)])
            }
            (Some(range), _) if metric == "resting_hr_bpm" => fill(
                &words::typical_one(EN),
                &[(
                    "value",
                    &range_words(units, metric, &unit, range.lower, range.upper),
                )],
            ),
            (Some(range), _) => fill(
                &words::typical_one(EN),
                &[("value", &figure_parts(units, metric, &unit, range.median).0)],
            ),
            _ => String::new(),
        };
        let label_words = metric_label(metric);
        let when = if !wide && value.is_some() && !typical_line.is_empty() {
            String::new()
        } else {
            when
        };
        let value_parts = if metric == "sleep_min" && value.is_some() {
            blocks::figure_parts_of(&figure)
        } else {
            Vec::new()
        };
        cards.push(wire::RoomHealthMetric {
            selector_id: sel.on(
                format!("metric/{metric}"),
                Handler::Open(format!("health/metric/{metric}")),
            ),
            a11y_label: if value.is_none() {
                format!("{label_words}, {when}")
            } else {
                format!("{label_words}, {figure} {label}").trim().to_owned()
            },
            label: label_words,
            icon: metric_icon(metric).to_owned(),
            when,
            value: figure,
            unit: label,
            typical: typical_line,
            value_parts,
            good,
            spark_bp: if wide {
                spark(&rows, today)
            } else {
                Vec::new()
            },
            wide,
            note: String::new(),
            take: None,
            plain_label: false,
        });
    }
    for (row, day) in readings {
        let (figure, label) = reading_parts(units, row);
        let label_words = metric_label(&row.metric);
        cards.push(wire::RoomHealthMetric {
            selector_id: sel.on(
                format!("metric/{}", row.metric),
                Handler::Open(if row.metric == "weight_kg" {
                    VITALS.to_owned()
                } else {
                    format!("{VITALS}/{}", row.metric)
                }),
            ),
            a11y_label: format!("{label_words}, {figure} {label}"),
            label: label_words,
            icon: metric_icon(&row.metric).to_owned(),
            when: crate::kit::civil::short(EN, day, today),
            value: figure,
            unit: label,
            ..Default::default()
        });
    }
    cards
}

/// The average of the days in `[from, to]`, and how many there were.
fn mean_between(rows: &[(String, f64, String)], from: &str, to: &str) -> Option<(f64, usize)> {
    let values: Vec<f64> = rows
        .iter()
        .filter(|(d, _, _)| d.as_str() >= from && d.as_str() <= to)
        .map(|(_, v, _)| *v)
        .collect();
    (!values.is_empty()).then(|| {
        (
            values.iter().sum::<f64>() / values.len() as f64,
            values.len(),
        )
    })
}

/// The 30 days up to `last` against the 30 before, per metric, as a signed percentage.
fn month_change(rows: &[(String, f64, String)], last: &str) -> Option<f64> {
    let (now, _) = mean_between(rows, &shift_day(last, -29), last)?;
    let (before, _) = mean_between(rows, &shift_day(last, -59), &shift_day(last, -30))?;
    (before > 0.0).then(|| (now - before) / before * 100.0)
}

/// Main's Highlights: a move of 5% or more over the last 30 days, at most two, largest first.
fn highlight_sentences(
    today: &str,
    series: &BTreeMap<&str, Vec<(String, f64, String)>>,
) -> Vec<(String, String, &'static str)> {
    let mut moves: Vec<(&str, f64)> = SUMMARY_METRICS
        .iter()
        .filter_map(|metric| {
            let change = month_change(series.get(metric)?, &last_finished(metric, today))?;
            (change.abs() >= 5.0).then_some((*metric, change))
        })
        .collect();
    moves.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    moves
        .into_iter()
        .take(2)
        .map(|(metric, change)| {
            let more = change > 0.0;
            let template = match (metric, more) {
                ("steps", true) => words::highlight_steps_more(EN),
                ("steps", false) => words::highlight_steps_less(EN),
                ("sleep_min", true) => words::highlight_sleep_more(EN),
                ("sleep_min", false) => words::highlight_sleep_less(EN),
                ("active_energy_kcal", true) => words::highlight_energy_more(EN),
                ("active_energy_kcal", false) => words::highlight_energy_less(EN),
                ("exercise_min", true) => words::highlight_exercise_more(EN),
                ("exercise_min", false) => words::highlight_exercise_less(EN),
                (_, true) => words::highlight_hr_more(EN),
                (_, false) => words::highlight_hr_less(EN),
            };
            let pct = format!("{:.0}%", change.abs());
            let line = fill(&template, &[("pct", &pct)]);
            let bold = line
                .split_once(&pct)
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .map_or(pct.clone(), |word| format!("{pct} {word}"));
            (line, bold, if more { "TrendingUp" } else { "TrendingDown" })
        })
        .collect()
}

/// Trends' span: the last 30 days, 90 days or year against the same span before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrendSpan {
    Days30,
    Days90,
    Year,
}

impl TrendSpan {
    const ALL: [(Self, &'static str); 3] = [
        (Self::Days30, "30"),
        (Self::Days90, "90"),
        (Self::Year, "year"),
    ];

    fn days(self) -> i64 {
        match self {
            Self::Days30 => 30,
            Self::Days90 => 90,
            Self::Year => 365,
        }
    }

    /// The days of the next shorter span: with nothing older than them, this span would only repeat
    /// that one.
    fn shorter(self) -> Option<i64> {
        match self {
            Self::Days30 => None,
            Self::Days90 => Some(30),
            Self::Year => Some(90),
        }
    }

    fn thin(self) -> String {
        match self {
            Self::Days30 | Self::Days90 => words::trends_thin_90(EN),
            Self::Year => words::trends_thin_year(EN),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Days30 => words::range_30_days(EN),
            Self::Days90 => words::range_90_days(EN),
            Self::Year => words::range_year(EN),
        }
    }

    fn compare(self) -> String {
        match self {
            Self::Days30 => words::trends_compare(EN),
            Self::Days90 => words::trends_compare_90(EN),
            Self::Year => words::trends_compare_year(EN),
        }
    }

    fn delta(self, delta: &str) -> String {
        let template = match self {
            Self::Days30 => words::trends_delta(EN),
            Self::Days90 => words::trends_delta_90(EN),
            Self::Year => words::trends_delta_year(EN),
        };
        fill(&template, &[("delta", delta)])
    }
}

/// The mean of one metric's days in `[from, to]`, read as a sum and a count.
fn span_mean(
    b: &mut Build<'_>,
    owner: &str,
    metric: &str,
    from: &str,
    to: &str,
) -> Result<Option<(f64, i64)>, super::door::Refused> {
    let span = b
        .run(
            &reads::METRIC_SPAN,
            &Args::new()
                .text("metric", metric)
                .text("person", owner)
                .day("from_day", from)
                .day("to_day", to),
        )?
        .rows
        .into_iter()
        .next();
    Ok(span
        .filter(|span| span.days > 0)
        .map(|span| (span.total / span.days as f64, span.days)))
}

fn signed(units: Units, metric: &str, unit: &str, diff: f64) -> String {
    let (number, unit_label) = figure_parts(units, metric, unit, diff.abs());
    let sign = if diff >= 0.0 { "+" } else { "\u{2212}" };
    format!("{sign}{number} {unit_label}").trim().to_owned()
}

/// Trends' Weight card: the newest reading, and the span's mean against the span before. `false`
/// beside it when the span holds nothing older than the next shorter one.
fn weight_trend(
    b: &mut Build<'_>,
    owner: &str,
    units: Units,
    span: TrendSpan,
    today: &str,
) -> Option<(wire::RoomHealthMetric, bool)> {
    let latest = b
        .run(
            &reads::LATEST_READING,
            &Args::new()
                .text("person", owner)
                .text("metric", "weight_kg"),
        )
        .ok()?
        .rows
        .into_iter()
        .next()?;
    let days = span.days();
    let midnight = |offset| {
        centraid_vault::time::recurrence::parse_instant_ms(
            &b.door.day_start(&shift_day(today, offset)),
        )
    };
    let start = midnight(-days * 2)?;
    let middle = midnight(-days)?;
    let end = midnight(0)?;
    let shorter = match span.shorter() {
        Some(days) => Some(midnight(-days)?),
        None => None,
    };
    let mut mean = |low, high| {
        b.run(
            &reads::READING_MEAN,
            &Args::new()
                .text("person", owner)
                .text("metric", "weight_kg")
                .int("low", low)
                .int("high", high),
        )
        .ok()?
        .rows
        .into_iter()
        .next()
        .flatten()
    };
    let (figure, label) = figure_parts(units, "weight_kg", &latest.unit, latest.value);
    let label_words = metric_label("weight_kg");
    let enough = shorter.is_none_or(|shorter| mean(middle, shorter).is_some());
    let delta = mean(middle, end)
        .zip(mean(start, middle))
        .map(|(now, before)| signed(units, "weight_kg", &latest.unit, now - before));
    let card = wire::RoomHealthMetric {
        selector_id: b
            .sel
            .on("trend/weight_kg", Handler::Open(VITALS.to_owned())),
        a11y_label: format!("{label_words}, {figure} {label}"),
        label: label_words,
        icon: metric_icon("weight_kg").to_owned(),
        value: figure,
        unit: label,
        typical: if enough {
            delta.map(|delta| span.delta(&delta)).unwrap_or_default()
        } else {
            span.thin()
        },
        wide: true,
        ..Default::default()
    };
    Some((card, enough))
}

/// Trends: each metric's last 30 days, 90 days or year against the span before it.
#[derive(Default)]
struct TrendsRoom {
    span: Option<TrendSpan>,
}

impl RoomScreen for TrendsRoom {
    fn key(&self) -> String {
        TRENDS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let span = self.span.unwrap_or(TrendSpan::Days30);
        let title = words::tab_trends(EN);
        let query = b.ui.search_term().trim().to_owned();
        if !query.is_empty() {
            return metric_search(b, TRENDS, &title, &query);
        }
        let frame = room(wire::RoomKind::AppPlace, TRENDS).title(&title).search(
            &mut b.sel,
            b.ui,
            &words::search_placeholder(EN),
        );
        let today = b.door.today();
        let units = member_units(b.door);
        let owner = match owner_id(b) {
            Ok(id) => id,
            Err(refused) => {
                return frame
                    .band(health_band(b, TRENDS))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let days = span.days();
        let bucket = days / 10;
        let mut cards = Vec::new();
        let mut enough = false;
        let mut compared = false;
        for metric in SUMMARY_METRICS {
            let unit = match metric_days(b, &owner, metric, &shift_day(&today, -6), &today) {
                Ok(rows) => rows.first().map(|row| row.unit.clone()),
                Err(_) => continue,
            };
            let last = last_finished(metric, &today);
            let first = shift_day(&last, -(days - 1));
            let Ok(Some((now, recorded))) = span_mean(b, &owner, metric, &first, &last) else {
                continue;
            };
            let label_words = metric_label(metric);
            if let Some(shorter) = span.shorter()
                && let Ok(None) = span_mean(b, &owner, metric, &first, &shift_day(&last, -shorter))
            {
                cards.push(wire::RoomHealthMetric {
                    selector_id: b.sel.on(
                        format!("trend/{metric}"),
                        Handler::Open(format!("health/metric/{metric}")),
                    ),
                    a11y_label: format!("{label_words}, {}", span.thin()),
                    label: label_words,
                    icon: metric_icon(metric).to_owned(),
                    value: "—".to_owned(),
                    typical: span.thin(),
                    wide: true,
                    ..Default::default()
                });
                continue;
            }
            enough = true;
            let unit = unit.unwrap_or_else(|| default_unit(metric).to_owned());
            let before = span_mean(
                b,
                &owner,
                metric,
                &shift_day(&last, -(2 * days - 1)),
                &shift_day(&last, -days),
            )
            .ok()
            .flatten();
            let (figure, label) = figure_parts(units, metric, &unit, now);
            let coverage = fill(
                &words::trends_recorded(EN),
                &[
                    (
                        "current",
                        &words::recorded_days(EN, recorded.unsigned_abs()),
                    ),
                    (
                        "previous",
                        &words::recorded_days(
                            EN,
                            before.map_or(0, |(_, count)| count.unsigned_abs()),
                        ),
                    ),
                ],
            );
            let delta = match (metric, before.map(|(average, _)| average)) {
                ("steps" | "active_energy_kcal", Some(before)) if before > 0.0 => {
                    let pct = (now - before) / before * 100.0;
                    format!(
                        "{}{:.0}%",
                        if pct >= 0.0 { "+" } else { "\u{2212}" },
                        pct.abs()
                    )
                }
                (_, Some(before)) => signed(units, metric, &unit, now - before),
                _ => String::new(),
            };
            compared |= !delta.is_empty();
            let buckets: Vec<f64> = (0..10)
                .rev()
                .filter_map(|index| {
                    let to = shift_day(&last, -(index * bucket));
                    let from = shift_day(&last, -(index * bucket + bucket - 1));
                    span_mean(b, &owner, metric, &from, &to)
                        .ok()
                        .flatten()
                        .map(|(mean, _)| mean)
                })
                .collect();
            let max = buckets.iter().copied().fold(0.0_f64, f64::max);
            cards.push(wire::RoomHealthMetric {
                value_parts: if metric == "sleep_min" {
                    blocks::figure_parts_of(&figure)
                } else {
                    Vec::new()
                },
                selector_id: b.sel.on(
                    format!("trend/{metric}"),
                    Handler::Open(format!("health/metric/{metric}")),
                ),
                a11y_label: format!("{label_words}, {figure} {label}, {delta}, {coverage}"),
                label: label_words,
                icon: metric_icon(metric).to_owned(),
                when: String::new(),
                value: figure,
                unit: label,
                typical: if delta.is_empty() {
                    String::new()
                } else {
                    span.delta(&delta)
                },
                good: false,
                spark_bp: buckets
                    .iter()
                    .map(|v| {
                        if max > 0.0 {
                            ((v / max) * 10_000.0).round() as i32
                        } else {
                            0
                        }
                    })
                    .collect(),
                wide: true,
                note: coverage,
                take: None,
                plain_label: false,
            });
        }
        if let Some((weight, long)) = weight_trend(b, &owner, units, span, &today) {
            enough |= long;
            compared |= long && !weight.typical.is_empty();
            cards.push(weight);
        }
        let choice = blocks::choice_block(blocks::choice(
            &mut b.sel,
            "span",
            "",
            wire::RoomChoiceStyle::Segmented,
            false,
            TrendSpan::ALL
                .iter()
                .map(|(each, id)| blocks::option(id, &each.label(), *each == span))
                .collect(),
            "span",
        ));
        let content = if cards.is_empty() && unconnected(b) {
            first::access_off(b, "health")
                .into_iter()
                .chain([connect_card(
                    b,
                    home_words::first_open_health_trends(EN),
                    home_words::first_open_health_trends_connect(EN),
                    (NEW_READING, words::reading_add_first(EN)),
                )])
                .collect()
        } else if cards.is_empty() {
            vec![
                choice,
                blocks::empty(
                    glyph("BarChart2", "app.health"),
                    &words::trends_empty(EN),
                    None,
                ),
            ]
        } else if enough {
            std::iter::once(choice)
                .chain(compared.then(|| blocks::prose(&span.compare())))
                .chain([blocks::health_metrics(cards)])
                .collect()
        } else {
            vec![
                choice,
                blocks::empty(glyph("BarChart2", "app.health"), &span.thin(), None),
            ]
        };
        frame.band(health_band(b, TRENDS)).ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let ("span", Input::Option(value)) = (tag, input) {
            self.span = TrendSpan::ALL
                .iter()
                .find(|(_, id)| id == value)
                .map(|(span, _)| *span);
            return Outcome::default();
        }
        handle_band_nav(e, tag).unwrap_or_default()
    }
}

fn default_unit(metric: &str) -> &'static str {
    match metric {
        "steps" => "count",
        "active_energy_kcal" => "kcal",
        "resting_hr_bpm" => "bpm",
        _ => "min",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Period {
    Week,
    #[default]
    Month,
    SixMonths,
    Year,
}

impl Period {
    fn first_day(self, today: &str) -> String {
        match self {
            Self::Week => shift_day(today, -6),
            Self::Month => shift_day(today, -29),
            Self::SixMonths | Self::Year => month_first(today, self.months().unwrap_or(1) - 1)
                .unwrap_or_else(|| today.to_owned()),
        }
    }

    const ALL: [(Self, &'static str); 4] = [
        (Self::Week, "week"),
        (Self::Month, "month"),
        (Self::SixMonths, "six_months"),
        (Self::Year, "year"),
    ];

    fn label(self) -> String {
        match self {
            Self::Week => words::range_week(EN),
            Self::Month => words::range_month(EN),
            Self::SixMonths => words::range_six_months(EN),
            Self::Year => words::range_year(EN),
        }
    }

    fn months(self) -> Option<i64> {
        match self {
            Self::SixMonths => Some(6),
            Self::Year => Some(12),
            Self::Week | Self::Month => None,
        }
    }
}

/// `YYYY-MM-01` of the month `back` months before `day`'s.
fn month_first(day: &str, back: i64) -> Option<String> {
    let year: i64 = day.get(..4)?.parse().ok()?;
    let month: i64 = day.get(5..7)?.parse().ok()?;
    let index = year * 12 + (month - 1) - back;
    Some(format!(
        "{:04}-{:02}-01",
        index.div_euclid(12),
        index.rem_euclid(12) + 1
    ))
}

fn month_short_of(day: &str) -> String {
    day.get(5..7)
        .and_then(|digits| digits.parse().ok())
        .map(|month| crate::kit::civil::month_short(EN, month))
        .unwrap_or_default()
}

fn about_words(metric: &str) -> Option<String> {
    match metric {
        "steps" => Some(words::about_steps(EN)),
        "sleep_min" => Some(words::about_sleep(EN)),
        "active_energy_kcal" => Some(words::about_energy(EN)),
        "exercise_min" => Some(words::about_exercise(EN)),
        "resting_hr_bpm" => Some(words::about_resting_hr(EN)),
        _ => None,
    }
}

/// One bar of a metric's chart: a day, or a month's daily average.
struct Bar {
    id: String,
    x: f64,
    value: f64,
    unit: String,
    x_label: String,
    when: String,
}

/// One metric's page: bars against the member's typical (days for a week or a month, each month's
/// daily average for six months or a year), its daily average, best day or month, total and days
/// above typical, then what the figure is. A day that is not over counts in the total alone.
/// The page of one figure over the days a chat answered for.
pub(super) fn metric_between(metric: &str, from: &str, to: &str) -> String {
    format!("health/metric/{metric}/{from}/{to}")
}

struct MetricRoom {
    metric: String,
    /// The days the page was opened on, until a period is chosen.
    window: Option<(String, String)>,
    period: Period,
    readout_point_id: String,
}

impl MetricRoom {
    fn of(rest: &str) -> Option<Self> {
        let mut parts = rest.split('/');
        let metric = parts.next().filter(|code| SUMMARY_METRICS.contains(code))?;
        let window = match (parts.next(), parts.next(), parts.next()) {
            (None, ..) => None,
            (Some(from), Some(to), None)
                if from <= to
                    && [from, to]
                        .iter()
                        .all(|day| crate::kit::civil::epoch_day_of(day).is_some()) =>
            {
                Some((from.to_owned(), to.to_owned()))
            }
            _ => return None,
        };
        Some(Self {
            metric: metric.to_owned(),
            window,
            period: Period::Week,
            readout_point_id: String::new(),
        })
    }

    fn months(&self) -> Option<i64> {
        let Some((from, to)) = &self.window else {
            return self.period.months();
        };
        let days = crate::kit::civil::epoch_day_of(to)? - crate::kit::civil::epoch_day_of(from)?;
        let month = |day: &str| -> Option<i64> {
            Some(day.get(..4)?.parse::<i64>().ok()? * 12 + day.get(5..7)?.parse::<i64>().ok()?)
        };
        (days > 31).then_some(month(to)? - month(from)? + 1)
    }
}

impl RoomScreen for MetricRoom {
    fn key(&self) -> String {
        match &self.window {
            Some((from, to)) => metric_between(&self.metric, from, to),
            None => format!("health/metric/{}", self.metric),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let metric = self.metric.clone();
        let label_words = metric_label(&metric);
        let today = b.door.today();
        let edit_day = self
            .readout_point_id
            .strip_prefix("day:")
            .unwrap_or(&today)
            .to_owned();
        let edit_menu = ItemMenu::new(&mut b.sel, "menu", &edit_day)
            .own(
                "edit",
                &words::summary_edit_action(EN),
                "Pencil",
                Handler::Open(format!("health/day/{edit_day}/edit")),
            )
            .build();
        let frame = room(wire::RoomKind::PushedPage, &self.key())
            .title(&label_words)
            .back(&mut b.sel, &words::title(EN))
            .menu_key(
                &mut b.sel,
                "key/menu",
                &words::workout_details(EN),
                edit_menu,
            );
        let units = member_units(b.door);
        let owner = match owner_id(b) {
            Ok(id) => id,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let rows = match metric_days(b, &owner, &metric, &shift_day(&today, -59), &today) {
            Ok(rows) => rows,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let unit = rows.first().map(|row| row.unit.clone()).unwrap_or_default();
        let typical = reads::typical_range(
            &today,
            &rows
                .iter()
                .map(|row| (row.day.clone(), row.value))
                .collect::<Vec<_>>(),
        );
        let range_choice = blocks::choice_block(blocks::choice(
            &mut b.sel,
            "range",
            "",
            wire::RoomChoiceStyle::Segmented,
            false,
            Period::ALL
                .iter()
                .map(|(period, id)| {
                    let chosen = self.window.is_none() && *period == self.period;
                    blocks::option(id, &period.label(), chosen)
                })
                .collect(),
            "range",
        ));

        let end = self
            .window
            .as_ref()
            .map_or_else(|| today.clone(), |(_, to)| to.clone().min(today.clone()));
        let last = last_finished(&metric, &today).min(end.clone());
        let unfinished = last_finished(&metric, &today) < today && end == today;
        let current = rows.iter().find(|row| row.day == today && unfinished);
        let so_far = current.map(|row| row.value);
        let mut includes_store = current.is_some_and(|row| row.follows_source());
        let mut bars = Vec::new();
        let mut total = 0.0;
        let mut days = 0_i64;
        let caption;
        let ticks: Vec<wire::RoomChartTick>;
        let tick = |at: i64, label: &str| wire::RoomChartTick {
            at: at as f64,
            label: label.chars().next().map(String::from).unwrap_or_default(),
        };
        let window_from = self.window.as_ref().map(|(from, _)| from.clone());
        if let Some(months) = self.months() {
            let first = month_first(&end, months - 1)
                .max(window_from)
                .unwrap_or_else(|| end.clone());
            for back in (0..months).rev() {
                let Some(from) = month_first(&end, back).map(|from| from.max(first.clone())) else {
                    continue;
                };
                let to = month_first(&end, back - 1)
                    .map(|next| shift_day(&next, -1))
                    .filter(|end| end.as_str() < last.as_str())
                    .unwrap_or_else(|| last.clone());
                let span = match b.run(
                    &reads::METRIC_SPAN,
                    &Args::new()
                        .text("metric", &metric)
                        .text("person", &owner)
                        .day("from_day", &from)
                        .day("to_day", &to),
                ) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(refused) => {
                        return frame
                            .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let value = if let Some(span) = span.filter(|span| span.days > 0) {
                    includes_store |= span.includes_store;
                    total += span.total;
                    days += span.days;
                    span.total / span.days as f64
                } else if let Some(value) = so_far.filter(|_| back == 0) {
                    value
                } else {
                    continue;
                };
                bars.push(Bar {
                    id: format!("month:{}", from.get(..7).unwrap_or_default()),
                    x: (months - 1 - back) as f64,
                    value,
                    unit: unit.clone(),
                    x_label: month_short_of(&from),
                    when: crate::kit::civil::month_of(EN, &from),
                });
            }
            ticks = (0..months)
                .map(|at| {
                    let month = month_first(&end, months - 1 - at).unwrap_or_default();
                    tick(at, &month_short_of(&month))
                })
                .collect();
            caption = crate::kit::civil::months(EN, &first, &end);
        } else {
            let first = window_from.unwrap_or_else(|| {
                let days = if self.period == Period::Month { 30 } else { 7 };
                shift_day(&end, 1 - days)
            });
            let span = crate::kit::civil::epoch_day_of(&end)
                .zip(crate::kit::civil::epoch_day_of(&first))
                .map_or(1, |(end, first)| end - first + 1);
            let older = if self.window.is_some() {
                match metric_days(b, &owner, &metric, &first, &end) {
                    Ok(rows) => Some(rows),
                    Err(refused) => {
                        return frame
                            .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                            .build();
                    }
                }
            } else {
                None
            };
            ticks = if span > 7 {
                vec![tick(0, ""), tick(span - 1, "")]
            } else {
                (0..span)
                    .map(|at| {
                        let day = shift_day(&first, at);
                        tick(at, &crate::kit::civil::weekday_short(EN, &day))
                    })
                    .collect()
            };
            let shown = older.as_deref().unwrap_or(&rows);
            for row in shown.iter().filter(|row| row.day >= first) {
                includes_store |= row.follows_source();
                let day = &row.day;
                if *day <= last {
                    total += row.value;
                    days += 1;
                }
                bars.push(Bar {
                    id: format!("day:{day}"),
                    x: crate::kit::civil::epoch_day_of(day)
                        .zip(crate::kit::civil::epoch_day_of(&first))
                        .map_or(0.0, |(d, f)| (d - f) as f64),
                    value: row.value,
                    unit: row.unit.clone(),
                    x_label: crate::kit::civil::weekday_short(EN, day),
                    when: crate::kit::civil::short(EN, day, &today),
                });
            }
            caption = crate::kit::civil::days(EN, &first, &end, &today);
        }

        let mut content = vec![range_choice];
        if bars.is_empty() {
            content.push(blocks::empty(
                glyph(metric_icon(&metric), "app.health"),
                &words::period_empty(EN),
                None,
            ));
            return frame.ready(content).build();
        }
        if includes_store {
            content.extend(saved_totals_notice(b));
        }
        let average = (days > 0).then(|| total / days as f64);
        let shown_value = average.or(so_far).unwrap_or_default();
        let (figure, figure_unit) = figure_parts(units, &metric, &unit, shown_value);
        let versus = typical.zip(average).map(|(range, average)| {
            let diff = average - range.median;
            if diff.abs() <= (range.upper - range.lower).abs() * 0.1 {
                (words::versus_about(EN), false)
            } else {
                let (number, unit_label) = figure_parts(units, &metric, &unit, diff.abs());
                let text = format!("{number} {unit_label}").trim().to_owned();
                let above = diff > 0.0;
                let template = if above {
                    words::versus_above(EN)
                } else {
                    words::versus_below(EN)
                };
                (
                    fill(&template, &[("diff", &text)]),
                    above == higher_is_better(&metric),
                )
            }
        });
        let mut figure_block = wire::RoomFigure {
            label: if average.is_none() {
                when_words(&metric)
            } else if metric == "sleep_min" {
                words::nightly_average(EN)
            } else {
                words::daily_average(EN)
            },
            value: format!("{figure} {figure_unit}").trim().to_owned(),
            value_parts: if figure_unit.is_empty() {
                blocks::figure_parts_of(&figure)
            } else {
                vec![
                    blocks::figure_part(&figure, false),
                    blocks::figure_part(&figure_unit, true),
                ]
            },
            caption: caption.clone(),
            bare: true,
            ..Default::default()
        };
        if let Some((line, good)) = &versus {
            figure_block.note.clone_from(line);
            if *good {
                figure_block.note_tone = wire::RoomTone::Net as i32;
            }
        }
        content.push(blocks::figure_block(figure_block));

        let lower_better = !higher_is_better(&metric);
        let best = bars.iter().max_by(|a, b| {
            if lower_better {
                b.value.total_cmp(&a.value)
            } else {
                a.value.total_cmp(&b.value)
            }
        });
        let shown = |bar: &Bar| {
            let value = fmt_metric_value(units, &metric, &bar.unit, bar.value, None);
            if bar.id.starts_with("month:") {
                fill(&words::per_day_value(EN), &[("value", &value)])
            } else {
                value
            }
        };
        let readout = if bars.iter().any(|bar| bar.id == self.readout_point_id) {
            self.readout_point_id.clone()
        } else {
            best.map(|bar| bar.id.clone()).unwrap_or_default()
        };
        let points: Vec<wire::RoomChartPoint> = bars
            .iter()
            .map(|bar| {
                let formatted = shown(bar);
                wire::RoomChartPoint {
                    id: bar.id.clone(),
                    x: bar.x,
                    y: bar.value,
                    y_low: typical.map_or(0.0, |range| range.lower),
                    y_high: typical.map_or(0.0, |range| range.upper),
                    x_label: bar.x_label.clone(),
                    y_label: formatted.clone(),
                    a11y_label: format!("{} · {formatted}", bar.when),
                    running: false,
                }
            })
            .collect();
        let chart_sel = blocks::canvas(&mut b.sel, "chart/metric", "chart:metric");
        content.push(blocks::chart(wire::RoomChart {
            selector_id: chart_sel,
            summary: caption.clone(),
            series: vec![wire::RoomChartSeries {
                id: metric.clone(),
                label: label_words.clone(),
                hue_key: "app.health".to_owned(),
                mark: wire::RoomChartMark::Bar as i32,
                stack: String::new(),
                points,
            }],
            x_ticks: ticks,
            y_ticks: Vec::new(),
            rules: typical
                .map(|range| {
                    vec![wire::RoomChartRule {
                        at: range.median,
                        label: words::chart_typical(EN),
                        tone: wire::RoomTone::Accent as i32,
                    }]
                })
                .unwrap_or_default(),
            readout_point_id: readout,
            empty_sentence: words::period_empty(EN),
            bare: true,
            compact: false,
        }));

        let by_month = self.months().is_some();
        let mut facts = Vec::new();
        if let Some(bar) = best {
            let label = match (lower_better, by_month) {
                (false, false) => words::fact_best_day(EN),
                (true, false) => words::fact_lowest_day(EN),
                (false, true) => words::fact_best_month(EN),
                (true, true) => words::fact_lowest_month(EN),
            };
            facts.push(blocks::fact(
                &label,
                &format!("{} · {}", bar.when, shown(bar)),
                wire::RoomFactKind::Text,
            ));
        }
        if grows_through_the_day(&metric) {
            let total = total + so_far.unwrap_or_default();
            facts.push(blocks::fact(
                &words::fact_total(EN),
                &fmt_metric_value(units, &metric, &unit, total, None),
                wire::RoomFactKind::Text,
            ));
        }
        if let (Some(range), false, true) = (typical, by_month, days > 0) {
            let unfinished = format!("day:{today}");
            let above = bars
                .iter()
                .filter(|bar| bar.value > range.upper)
                .filter(|bar| last == today || bar.id != unfinished)
                .count();
            facts.push(blocks::fact(
                &words::fact_days_above(EN),
                &fill(
                    &words::days_above_value(EN),
                    &[("n", &above.to_string()), ("m", &days.to_string())],
                ),
                wire::RoomFactKind::Text,
            ));
        }
        content.push(blocks::inline_facts(facts));
        if let Some(about) = about_words(&metric) {
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/about",
                    &fill(
                        &words::about_heading(EN),
                        &[("metric", &label_words.to_lowercase())],
                    ),
                )
                .block(blocks::prose(&about))
                .into_block(),
            );
        }
        frame.ready(content).build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("range", Input::Option(value)) => {
                if let Some((period, _)) = Period::ALL.iter().find(|(_, id)| id == value) {
                    self.period = *period;
                    self.window = None;
                }
                self.readout_point_id.clear();
            }
            ("chart:metric", Input::Canvas(wire::room_canvas_event::Kind::ChartScrub(scrub))) => {
                self.readout_point_id.clone_from(&scrub.point_id);
            }
            _ => {}
        }
        Outcome::default()
    }
}

fn day_field_label(metric: &str) -> String {
    match metric {
        SLEEP_HOURS => words::day_field_sleep_hours(EN),
        SLEEP_MINUTES => words::day_field_sleep_minutes(EN),
        "active_energy_kcal" => words::day_field_energy(EN),
        "exercise_min" => words::day_field_exercise(EN),
        "resting_hr_bpm" => words::day_field_resting_hr(EN),
        other => metric_label(other),
    }
}

fn day_unit(metric: &str) -> &'static str {
    match metric {
        "steps" => "count",
        "active_energy_kcal" => "kcal",
        "resting_hr_bpm" => "bpm",
        _ => "min",
    }
}

/// The figure typed in field `name`, read as `metric` in its stored unit. `None` when it is empty;
/// `Err` when the field now says what is wrong with it.
fn figure(fields: &mut super::field::Fields, name: &str, metric: &str) -> Result<Option<f64>, ()> {
    let typed = fields.value(name).unwrap_or_default().trim();
    if typed.is_empty() {
        return Ok(None);
    }
    let sentence = match crate::kit::typed::number(typed) {
        Some(value) => match values::impossible(metric, value) {
            Some(sentence) => sentence,
            None => return Ok(Some(value)),
        },
        None => shared::value_not_a_number(EN),
    };
    fields.refuse(name, &sentence);
    Err(())
}

const SLEEP_HOURS: &str = "sleep_hours";
const SLEEP_MINUTES: &str = "sleep_minutes";
const DAY_FIELDS: [&str; 6] = [
    "steps",
    SLEEP_HOURS,
    SLEEP_MINUTES,
    "active_energy_kcal",
    "exercise_min",
    "resting_hr_bpm",
];

#[derive(Default)]
struct DayFields {
    shown: BTreeMap<&'static str, String>,
    stored: BTreeMap<String, MeasurementState>,
}

fn daily_state(row: &reads::DayTotalRow) -> MeasurementState {
    MeasurementState {
        value: row.value,
        stated_value: row.stated_value,
        origin_id: row.origin_id.clone(),
    }
}

fn day_edit(
    day: &str,
    metric: &str,
    value: Option<f64>,
    expected: Option<&MeasurementState>,
    others: Vec<Value>,
) -> Act {
    let mut input = json!({
        "day": day, "metric": metric,
        "day_edit": {"expected_current": expected, "others": others}
    });
    if let Some(value) = value {
        input["value"] = json!(value);
        Act::new("measurement.add", input)
    } else {
        Act::new("measurement.clear", input)
    }
}

fn day_fields(door: &dyn Door, day: &str) -> DayFields {
    let totals = || {
        let reader = door.reader().ok()?;
        let owner = reader
            .run(&entity_reads::VAULT_INFO, &Args::new())
            .ok()?
            .rows
            .into_iter()
            .next()?
            .self_id;
        let args = Args::new().text("person", &owner).day("day", day);
        Some(reader.run(&reads::DAY_TOTALS, &args).ok()?.rows)
    };
    let mut held = DayFields::default();
    for row in totals().unwrap_or_default() {
        if row.metric == "sleep_min" {
            let minutes = crate::kit::quantity::round(row.value);
            held.shown.insert(SLEEP_HOURS, (minutes / 60).to_string());
            held.shown.insert(SLEEP_MINUTES, (minutes % 60).to_string());
        } else if let Some(name) = DAY_FIELDS.into_iter().find(|name| *name == row.metric) {
            held.shown.insert(name, fmt_num(row.value));
        } else {
            continue;
        }
        held.stored.insert(row.metric.clone(), daily_state(&row));
    }
    held
}

/// The sleep typed as hours and minutes, in minutes; `None` when both are empty.
fn typed_sleep(fields: &mut super::field::Fields) -> Result<Option<f64>, ()> {
    let (hours, minutes) = (
        figure(fields, SLEEP_HOURS, SLEEP_HOURS)?,
        figure(fields, SLEEP_MINUTES, SLEEP_MINUTES)?,
    );
    if hours.is_none() && minutes.is_none() {
        return Ok(None);
    }
    let total = hours.unwrap_or_default() * 60.0 + minutes.unwrap_or_default();
    if let Some(sentence) = values::impossible("sleep_min", total) {
        fields.refuse(SLEEP_HOURS, &sentence);
        return Err(());
    }
    Ok(Some(total))
}

struct DayFiguresForm {
    opened: String,
    day: String,
    loaded: bool,
    initial: DayFields,
    touched: BTreeSet<String>,
}

impl DayFiguresForm {
    fn new(day: String) -> Self {
        Self {
            opened: day.clone(),
            day,
            loaded: false,
            initial: DayFields::default(),
            touched: BTreeSet::new(),
        }
    }

    fn changed(&self, fields: &super::field::Fields, name: &str) -> bool {
        fields.value(name).unwrap_or_default().trim()
            != self.initial.shown.get(name).map_or("", String::as_str)
    }
}

impl RoomScreen for DayFiguresForm {
    fn key(&self) -> String {
        format!("health/day/{}/edit", self.opened)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            self.initial = day_fields(b.door, &self.day);
            for (name, value) in &self.initial.shown {
                b.ui.fields.get_or(name, value);
            }
            self.loaded = true;
        }
        let mut fields_out = vec![
            form::moment(
                &mut b.sel,
                b.door,
                "day",
                &words::day_field_day(EN),
                form::When::Day(&self.day),
            )
            .build(),
        ];
        for code in DAY_FIELDS {
            let f = form::text(
                &mut b.sel,
                &mut b.ui.fields,
                code,
                &day_field_label(code),
                wire::RoomTextKind::Number,
                "",
                32,
            );
            fields_out.push(f.build());
        }
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("day:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: !self.touched.is_empty(),
                drafted: false,
            },
        );
        let form_block = form::form(fields_out, Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Editor, &self.key())
            .title(&fill(
                &words::day_figures_title(EN),
                &[(
                    "day",
                    &crate::kit::civil::short_in_line(EN, &self.day, &b.door.today()),
                )],
            ))
            .ready(vec![form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Input::Moment(value) = input {
            let day = value.get(..10).unwrap_or(value);
            if day == self.day {
                return Outcome::default();
            }
            day.clone_into(&mut self.day);
            self.initial = day_fields(e.door, &self.day);
            for name in DAY_FIELDS {
                if !self.touched.contains(name) {
                    let held = self.initial.shown.get(name).cloned().unwrap_or_default();
                    e.ui.fields.reset(name, held);
                }
            }
            return Outcome::default();
        }
        if matches!(input, Input::Text(_)) {
            self.touched.insert(tag.to_owned());
            return Outcome::default();
        }
        if !matches!(tag, "day:save" | "day:anyway") {
            return Outcome::default();
        }
        let units = member_units(e.door);
        let mut edits = Vec::new();
        let mut odd = Vec::new();
        let mut refused = false;
        for code in SUMMARY_METRICS {
            let names: &[&str] = if code == "sleep_min" {
                &[SLEEP_HOURS, SLEEP_MINUTES]
            } else {
                &[code]
            };
            if !names.iter().any(|name| self.changed(&e.ui.fields, name)) {
                continue;
            }
            let typed = if code == "sleep_min" {
                typed_sleep(&mut e.ui.fields)
            } else {
                figure(&mut e.ui.fields, code, code)
            };
            let Ok(value) = typed else {
                refused = true;
                continue;
            };
            let expected = self.initial.stored.get(code);
            if value == expected.map(|row| row.value) {
                continue;
            }
            if let Some(value) = value
                && values::odd(code, value, None)
            {
                odd.push(values::Odd {
                    name: metric_label(code),
                    value: fmt_metric_value(units, code, day_unit(code), value, None),
                    why: values::Why::Unusual,
                });
            }
            edits.push((code, value, expected));
        }
        if refused {
            return Outcome::default();
        }
        let today = e.door.today();
        if self.day > today && !edits.is_empty() {
            odd.push(values::Odd {
                name: words::day_field_day(EN),
                value: crate::kit::civil::short(EN, &self.day, &today),
                why: values::Why::Ahead,
            });
        }
        if tag == "day:save"
            && let Some(asked) = values::ask(&odd, "day:anyway")
        {
            return asked;
        }
        let mut edits = edits.into_iter();
        let Some((metric, value, expected)) = edits.next() else {
            return Outcome::say(&words::day_figures_nothing(EN));
        };
        let others = edits
            .map(|(metric, value, expected)| {
                json!({"metric":metric,"value":value,"expected_current":expected})
            })
            .collect();
        match e
            .door
            .act(&day_edit(&self.day, metric, value, expected, others))
        {
            Ok(done) if done.undo => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::done(&shared::autosave_saved(EN), true)
            },
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[derive(Default)]
struct WorkoutsRoom {
    loaded: usize,
}

fn workout_selection_actions(
    sel: &mut super::selector::Sel,
    ids: &[String],
    unstar: Option<bool>,
) -> Vec<wire::RoomMenuItem> {
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        super::selecting::act(ids, Act::new("entity.trash", json!({ "ids": ids }))),
    );
    trash.destructive = true;
    let mut actions = Vec::new();
    if let Some(unstar) = unstar {
        actions.push(blocks::menu_item(
            sel,
            "selection/star",
            &if unstar {
                words::workout_menu_unstar(EN)
            } else {
                words::workout_menu_star(EN)
            },
            super::selecting::act(
                ids,
                Act::new(
                    if unstar {
                        "flag.clear/starred"
                    } else {
                        "flag.set/starred"
                    },
                    json!({ "flag": "starred", "ids": ids }),
                ),
            ),
        ));
    }
    actions.push(trash);
    actions
}

fn workout_search_unstar(b: &mut Build<'_>, ids: &[String]) -> Option<bool> {
    if ids.is_empty() {
        return None;
    }
    let mut all_starred = true;
    for id in ids {
        let workout = b
            .run(&reads::WORKOUT_BY_ID, &Args::new().text("id", id))
            .ok()?
            .rows
            .into_iter()
            .next()?;
        all_starred &= workout.starred_at.is_some();
    }
    Some(all_starred)
}

const FILTER_STARRED: &str = "filter/starred";
const FILTER_KIND: &str = "filter/kind/";

fn workout_filters(
    b: &mut Build<'_>,
    kinds: &[reads::WorkoutKindRow],
) -> Vec<wire::RoomMenuSection> {
    let mut toggle = |id: &str, label: &str| {
        let mut item = blocks::menu_item(&mut b.sel, id, label, Handler::Filter(id.to_owned()));
        item.checked = b.ui.is_filtered(id);
        item
    };
    let starred = toggle(FILTER_STARRED, &words::filter_starred(EN));
    let kinds = kinds
        .iter()
        .map(|kind| toggle(&format!("{FILTER_KIND}{}", kind.id), &kind.title))
        .collect();
    vec![
        blocks::menu_section(&words::filter_section_show(EN), vec![starred]),
        blocks::menu_section(&words::filter_section_kind(EN), kinds),
    ]
}

/// The filters picked in the sheet, as [`reads::WORKOUTS_FILTERED`] takes them.
fn workout_filter_args(ui: &super::ui::Ui, kinds: &[reads::WorkoutKindRow]) -> Args {
    let picked: String = kinds
        .iter()
        .filter(|kind| ui.is_filtered(&format!("{FILTER_KIND}{}", kind.id)))
        .map(|kind| format!("\n{}\n", kind.key))
        .collect();
    Args::new()
        .text("kinds", picked)
        .int("starred_only", i64::from(ui.is_filtered(FILTER_STARRED)))
}

impl WorkoutsRoom {
    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

impl RoomScreen for WorkoutsRoom {
    fn key(&self) -> String {
        WORKOUTS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let query = b.ui.search_term().trim().to_owned();
        if !query.is_empty() {
            if let Err(sentence) = search_view::load(b.ui, b.door, &["workout"], &query) {
                return room(wire::RoomKind::AppPlace, WORKOUTS)
                    .title(&words::workouts_title(EN))
                    .band(health_band(b, WORKOUTS))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
            let selecting = b.ui.selecting();
            let mut content = search_view::rows(b, selecting);
            if content.is_empty() {
                content.push(blocks::no_match("app.health", &query));
            }
            let ids: Vec<String> =
                b.ui.search_hits()
                    .iter()
                    .map(|target| target.id.clone())
                    .collect();
            b.list(ids);
            let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
            let unstar = workout_search_unstar(b, &picked);
            let actions = workout_selection_actions(&mut b.sel, &picked, unstar);
            let selected_count = shared::selected_count(EN, picked.len() as u64);
            return room(wire::RoomKind::AppPlace, WORKOUTS)
                .title(&words::workouts_title(EN))
                .key(
                    &mut b.sel,
                    "key/add",
                    wire::RoomKeyRole::Add,
                    "Plus",
                    &words::workout_new(EN),
                    Handler::Open(NEW_WORKOUT.to_owned()),
                )
                .band(health_band(b, WORKOUTS))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .selection(&mut b.sel, b.ui, &selected_count, actions)
                .ready(content)
                .build();
        }
        let units = member_units(b.door);
        let read = b
            .run(&reads::WORKOUT_KINDS, &Args::new())
            .and_then(|kinds| {
                let args = workout_filter_args(b.ui, &kinds.rows);
                let page =
                    b.selectable(&reads::WORKOUTS_FILTERED, &args, self.page_size(), |row| {
                        (&row.id, row.starred_at.is_some())
                    })?;
                Ok((page, kinds.rows))
            });
        let (page, kinds) = match read {
            Ok(both) => both,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, WORKOUTS)
                    .title(&words::workouts_title(EN))
                    .band(health_band(b, WORKOUTS))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        b.list(page.rows.iter().map(|workout| workout.id.clone()));
        let open = gym::under_way(b);
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && b.off_page_starred()
            && page
                .rows
                .iter()
                .filter(|workout| picked.contains(&workout.id))
                .all(|workout| workout.starred_at.is_some());
        let filtering = b.ui.filtering();
        let mut blocks_out = if page.rows.is_empty() {
            if filtering {
                vec![blocks::empty(
                    glyph("Activity", "app.health"),
                    &words::workouts_empty_filtered(EN),
                    None,
                )]
            } else if unconnected(b) {
                first::access_off(b, "health")
                    .into_iter()
                    .chain([connect_card(
                        b,
                        home_words::first_open_health_workouts(EN),
                        home_words::first_open_health_workouts_connect(EN),
                        (NEW_WORKOUT, words::workout_new(EN)),
                    )])
                    .collect()
            } else {
                vec![blocks::empty(
                    glyph("Activity", "app.health"),
                    &words::workouts_empty_body(EN),
                    Some(blocks::action(
                        &mut b.sel,
                        "empty/log",
                        &words::workout_new(EN),
                        "Plus",
                        Handler::Open(NEW_WORKOUT.to_owned()),
                    )),
                )]
            }
        } else {
            let mut months: Vec<(String, Vec<wire::RoomBlock>)> = Vec::new();
            for w in &page.rows {
                let day = b.door.local_day(&w.starts);
                let month = day.get(..7).unwrap_or(&day).to_owned();
                if months.last().is_none_or(|(held, _)| *held != month) {
                    months.push((month, Vec::new()));
                }
                let id = &w.id;
                let menu = workout_menu(
                    &mut b.sel,
                    &format!("row/{id}/menu"),
                    id,
                    w.starred_at.is_some(),
                )
                .select(id)
                .trash(item_menu::to_trash(id, false))
                .build();
                let tap = if selecting {
                    Handler::Pick(id.clone())
                } else if open.as_ref() == Some(id) {
                    Handler::Open(gym::GYM.to_owned())
                } else {
                    Handler::Open(format!("health/workout/{id}"))
                };
                let mut row = workout_look(b.door, &mut b.sel, &format!("row/{id}"), units, w, tap);
                if !selecting {
                    row = row.menu(menu).swipe(
                        &mut b.sel,
                        &format!("row/{id}/swipe"),
                        &shared::trash_move(EN),
                        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
                    );
                }
                if let Some((_, rows)) = months.last_mut() {
                    rows.push(row.into_block());
                }
            }
            let last = months.len().saturating_sub(1);
            months
                .into_iter()
                .enumerate()
                .map(|(index, (month, rows))| {
                    let id = format!("section/{month}");
                    let section = blocks::section(
                        &mut b.sel,
                        &id,
                        &crate::kit::civil::month_year(EN, &month),
                    )
                    .blocks(rows);
                    if index == last && page.next.is_some() {
                        section.next_page(&mut b.sel, &format!("{id}/next"))
                    } else {
                        section
                    }
                    .into_block()
                })
                .collect()
        };

        let selection = workout_selection_actions(&mut b.sel, &picked, Some(unstar));
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let status = super::follow::status(b.door, "health").unwrap_or_default();
        if status.enrolled && super::follow::uncertain(&status) {
            blocks_out.insert(0, review_access(b));
        }
        let subtitle = if status.enrolled {
            read_caption(&status, b.door, &b.door.today())
        } else {
            String::new()
        };
        let bare = unconnected(b) && !filtering;
        let frame = room(wire::RoomKind::AppPlace, WORKOUTS)
            .title(&words::workouts_title(EN))
            .subtitle(&subtitle);
        let frame = if bare || selecting || (page.rows.is_empty() && !filtering) {
            frame
        } else {
            let funnel = blocks::menu("filter/menu", Vec::new(), &mut b.sel);
            let filters = workout_filters(b, &kinds);
            if page.rows.is_empty() {
                frame.filter(&mut b.sel, funnel, filters, b.ui)
            } else {
                frame.filter_select(&mut b.sel, funnel, filters, b.ui)
            }
            .filter_count(page.rows.len(), page.next.is_some())
        };
        let frame = if bare {
            frame
        } else {
            frame.key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::workout_new(EN),
                Handler::Open(NEW_WORKOUT.to_owned()),
            )
        };
        frame
            .band(health_band(b, WORKOUTS))
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
            .selection(&mut b.sel, b.ui, &selected_count, selection)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(outcome) = handle_band_nav(e, tag) {
            return outcome;
        }
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

fn kind_badge(kind: &str) -> wire::RoomMark {
    blocks::tinted_glyph_mark(kind_mark(kind), "app.health")
}

fn kind_mark(kind: &str) -> &'static str {
    const MARKS: [(&str, &[&str]); 4] = [
        ("Run", &["run", "jog"]),
        ("Footprints", &["walk", "hik"]),
        ("Water", &["swim", "pool"]),
        ("Gym", &["gym", "strength", "weight", "lift"]),
    ];
    let lower = kind.to_lowercase();
    MARKS
        .iter()
        .find(|(_, words)| words.iter().any(|word| lower.contains(word)))
        .map_or("Activity", |(icon, _)| icon)
}

/// A workout's name: the member's title, or the kind named by the time of day where it was done
/// ("Morning run").
/// The vault titles an unnamed workout with its kind, as a phone store's workouts carry no name.
fn workout_local(door: &dyn Door, starts: &str, offset_min: Option<i64>) -> String {
    offset_min
        .zip(centraid_vault::time::recurrence::parse_instant_ms(starts))
        .map(|(offset, ms)| centraid_vault::clock::format_iso_ms(ms + offset * 60_000))
        .or_else(|| door.wall_time(starts))
        .unwrap_or_else(|| starts.to_owned())
}

fn workout_name(
    door: &dyn Door,
    title: &str,
    kind: &str,
    starts: &str,
    offset_min: Option<i64>,
) -> String {
    if !title.is_empty() && !title.eq_ignore_ascii_case(kind) {
        return title.to_owned();
    }
    let local = workout_local(door, starts, offset_min);
    let hour: u32 = local.get(11..13).and_then(|h| h.parse().ok()).unwrap_or(12);
    centraid_ontology::strings::search::workout_name(kind, hour)
}

pub(super) fn name_of(door: &dyn Door, id: &str) -> Option<String> {
    let reader = door.reader().ok()?;
    let found = reader
        .run(&reads::WORKOUT_NAMING, &Args::new().text("id", id))
        .ok()?
        .rows
        .into_iter()
        .next()?;
    Some(workout_name(
        door,
        &found.title,
        &found.kind,
        &found.starts,
        found.offset_min,
    ))
}

/// What each trashed reading and workout is called, and its icon.
fn trashed_words(door: &dyn Door, row: &reads::TrashedHealth) -> (String, &'static str) {
    if let (Some(metric), Some(value)) = (&row.metric, row.value) {
        let value = fmt_metric_value(
            member_units(door),
            metric,
            row.unit.as_deref().unwrap_or_default(),
            value,
            row.value2,
        );
        return (
            format!("{} · {value}", metric_label(metric)),
            metric_icon(metric),
        );
    }
    let title = match (&row.kind, &row.starts) {
        (Some(kind), Some(starts)) => workout_name(door, &row.title, kind, starts, row.offset_min),
        _ if row.entity_kind == "cycle_day" => {
            crate::kit::civil::short(EN, &row.title, &door.today())
        }
        _ => row.title.clone(),
    };
    let icon = match row.entity_kind.as_str() {
        "food_entry" => "Bowl",
        "medicine" => "Pill",
        "cycle_day" => "Moon",
        _ => "Gym",
    };
    (title, icon)
}

pub(super) fn trash_names(
    b: &mut Build<'_>,
    loaded: usize,
) -> Result<BTreeMap<String, (String, &'static str)>, super::door::Refused> {
    let page = b.pages(
        &reads::TRASH_NAMES,
        &Args::new(),
        loaded,
        super::screen::LastPage::Trim,
    )?;
    Ok(page
        .rows
        .into_iter()
        .map(|row| {
            let words = trashed_words(b.door, &row);
            (row.id, words)
        })
        .collect())
}

pub(super) fn trashed_name(
    b: &mut Build<'_>,
    id: &str,
) -> Result<Option<(String, &'static str)>, super::door::Refused> {
    let found = b.run(&reads::TRASHED_NAME, &Args::new().text("id", id))?;
    Ok(found.rows.first().map(|row| trashed_words(b.door, row)))
}

fn workout_card(
    label: &str,
    (value, unit): (String, String),
    wide: bool,
) -> wire::RoomHealthMetric {
    wire::RoomHealthMetric {
        a11y_label: format!("{label}, {value} {unit}").trim().to_owned(),
        label: label.to_owned(),
        value,
        unit,
        wide,
        plain_label: true,
        ..Default::default()
    }
}

struct WorkoutDetailRoom {
    id: String,
}

impl WorkoutDetailRoom {
    fn gone(&self, b: &mut Build<'_>) -> wire::Room {
        room(wire::RoomKind::PushedPage, &self.key())
            .back(&mut b.sel, &words::workouts_title(EN))
            .ready(vec![blocks::empty(
                glyph("Gym", "app.health"),
                &words::workout_gone(EN),
                None,
            )])
            .build()
    }
}

impl RoomScreen for WorkoutDetailRoom {
    fn key(&self) -> String {
        format!("health/workout/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let units = member_units(b.door);
        let pref = quantity_pref(units);
        let id = Args::new().text("id", &self.id);
        let revision = b
            .run(&entity_reads::REVISION_HEAD, &id)
            .ok()
            .and_then(|rows| rows.rows.into_iter().next());
        let detail = match b.run(&reads::WORKOUT_BY_ID, &id) {
            Ok(ans) => match ans.rows.into_iter().next() {
                Some(row) => row,
                None => return self.gone(b),
            },
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .back(&mut b.sel, &words::workouts_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let kind = detail.kind.clone();
        let title = workout_name(
            b.door,
            &detail.title,
            &kind,
            &detail.starts,
            detail.offset_min,
        );
        let store = store_name(b.door);

        let local_start = b
            .door
            .wall_time(&detail.starts)
            .unwrap_or_else(|| detail.starts.clone());
        let start_day = local_start.get(..10).unwrap_or(&local_start).to_owned();
        let from = b.door.clock_at(&local_start);
        let to = detail
            .ends
            .as_deref()
            .map(|ends| {
                b.door
                    .clock_at(&b.door.wall_time(ends).unwrap_or_else(|| ends.to_owned()))
            })
            .unwrap_or_default();
        let when = if to.is_empty() {
            format!(
                "{}, {from}",
                crate::kit::civil::short(EN, &start_day, &b.door.today())
            )
        } else {
            fill(
                &words::workout_span(EN),
                &[
                    (
                        "day",
                        &crate::kit::civil::short(EN, &start_day, &b.door.today()),
                    ),
                    ("from", &from),
                    ("to", &to),
                ],
            )
        };

        let mut cards = Vec::new();
        if let Some(dist) = detail.distance_m {
            cards.push(workout_card(
                &words::workout_distance_label(EN),
                crate::kit::quantity::Quantity::distance_m(dist).figure(EN, pref),
                true,
            ));
        }
        if let Some(secs) = detail.moving_s {
            cards.push(workout_card(
                &words::workout_time_label(EN),
                (crate::kit::quantity::stopwatch(secs), String::new()),
                false,
            ));
        }
        if let Some(pace) = detail
            .moving_s
            .zip(detail.distance_m)
            .and_then(|(secs, dist)| crate::kit::quantity::Quantity::pace(secs, dist))
        {
            cards.push(workout_card(
                &words::workout_pace_label(EN),
                pace.figure(EN, pref),
                false,
            ));
        }
        if let Some(kcal) = detail.energy_kcal {
            cards.push(workout_card(
                &words::metric_energy(EN),
                crate::kit::quantity::Quantity::energy_kcal(kcal).figure(EN, pref),
                false,
            ));
        }
        if let Some(bpm) = detail.heart_bpm {
            cards.push(workout_card(
                &words::workout_avg_heart_label(EN),
                (bpm.to_string(), quantity_words::unit_bpm(EN)),
                false,
            ));
        }
        if let Some(climb) = detail.climb_m {
            cards.push(workout_card(
                &words::workout_elevation_label(EN),
                crate::kit::quantity::Quantity::climb_m(climb).figure(EN, pref),
                false,
            ));
        }

        let mut kind_chip = blocks::chip(&kind, wire::RoomTone::Accent);
        kind_chip.icon = kind_mark(&kind).to_owned();
        let mut blocks_out = vec![
            blocks::hero(&title)
                .leading()
                .chip(kind_chip)
                .line(&when)
                .block(),
        ];
        if let Ok(block) = super::organize::tag_block(b, std::slice::from_ref(&self.id), false) {
            blocks_out.push(block);
        }

        if let Ok(diffs) = b.run(
            &entity_reads::PHONE_DIFFERENCES,
            &Args::new().text("id", &self.id),
        ) && let Some(src) = diffs.rows.first()
            && let Ok(stated_json) = serde_json::from_str::<Value>(&src.stated)
            && let Some(stated_dist) = stated_json.get("distance_m").and_then(Value::as_f64)
            && detail
                .distance_m
                .is_some_and(|mine| (mine - stated_dist).abs() > 0.5)
        {
            let stated = fmt_distance(units, stated_dist);
            if let Some(card) = cards.first_mut() {
                card.note = format!(
                    "{} {stated}",
                    fill(&words::store_says(EN), &[("store", &store)])
                );
                card.take = Some(blocks::action(
                    &mut b.sel,
                    "take/distance",
                    &fill(&words::take_store_value(EN), &[("store", &store)]),
                    "",
                    super::follow::take_stated(&self.id, src, "distance_m", None),
                ));
                card.a11y_label = format!("{}, {}", card.a11y_label, card.note);
            }
        }
        if !cards.is_empty() {
            for (index, card) in cards.iter_mut().enumerate() {
                card.selector_id = b.sel.on(
                    format!("figure/{index}"),
                    Handler::Open(format!("health/workout/{}/edit", self.id)),
                );
            }
            blocks_out.push(blocks::health_metrics(cards));
        }
        if detail.ends.is_none() && gym::under_way(b).as_ref() == Some(&self.id) {
            blocks_out.push(
                blocks::row(
                    &mut b.sel,
                    "gym/open",
                    &words::gym_go_on(EN),
                    Handler::Open(gym::GYM.to_owned()),
                )
                .mark(blocks::tinted_glyph_mark("Gym", "app.health"))
                .chevron()
                .into_block(),
            );
        }
        blocks_out.extend(gym::done_section(b, &self.id));
        if let Some(device) = detail.recorded_by.as_deref().filter(|s| !s.is_empty()) {
            blocks_out.push(blocks::prose(&fill(
                &words::workout_recorded_line(EN),
                &[("device", device), ("store", &store)],
            )));
        }
        let notes = detail.notes.as_deref().unwrap_or_default();
        if let Some(head) = &revision {
            let note = super::inline::Edit::new("workout.edit", &self.id, head.seq)
                .hint(&shared::field_notes_hint(EN))
                .paragraph(
                    b,
                    "notes",
                    notes,
                    &words::workout_notes_label(EN),
                    MAX_NOTES,
                );
            blocks_out.push(blocks::inline_facts(vec![note]));
        } else if !notes.is_empty() {
            blocks_out.push(blocks::prose(notes));
        }

        let attachment_rows = b
            .all(
                &entity_reads::ATTACHMENTS,
                &Args::new().text("id", &self.id),
            )
            .unwrap_or_default()
            .iter()
            .map(|a| {
                super::attachments::item(
                    &mut b.sel,
                    a,
                    Handler::Open(super::home::route_for_entity(&a.kind, &a.id)),
                    "health",
                )
            })
            .collect();
        let attach_menu = super::attachments::add_menu(b);
        blocks_out.push(blocks::attachments(attachment_rows, Some(attach_menu)));

        if let Ok(connected) = super::link_picker::connected(b, &self.id) {
            blocks_out.extend(connected.linked);
            blocks_out.extend(connected.around);
        }

        if let Some(head) = &revision
            && head.count > 0
        {
            blocks_out.push(blocks::earlier_versions(
                &mut b.sel,
                u32::try_from(head.count).unwrap_or(u32::MAX),
                Handler::Open(format!("health/workout/{}/versions", self.id)),
            ));
        }

        if let Some(label) = detail.arrived_label.as_deref() {
            let line = fill(&shared::origin_line(EN), &[("label", label)]);
            blocks_out.push(blocks::origin(&mut b.sel, &line, None));
        }

        let recorded = super::location::recorded(b, &self.id);
        let menu = workout_menu(&mut b.sel, "menu", &self.id, detail.starred_at.is_some())
            .location(recorded)
            .trash(item_menu::to_trash(&self.id, true))
            .build();

        room(wire::RoomKind::PushedPage, &self.key())
            .back(&mut b.sel, &words::workouts_title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu)
            .key(
                &mut b.sel,
                "key/edit",
                wire::RoomKeyRole::Word,
                "",
                &words::workout_menu_edit(EN),
                Handler::Open(format!("health/workout/{}/edit", self.id)),
            )
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&self.id), tag) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        Outcome::default()
    }
}

fn workout_menu<'a>(
    sel: &'a mut super::selector::Sel,
    at: &str,
    id: &str,
    starred: bool,
) -> ItemMenu<'a> {
    ItemMenu::new(sel, at, id)
        .share()
        .star(starred)
        .tag()
        .link()
        .history(&format!("health/workout/{id}"))
}

pub(super) fn share(e: &mut Event<'_>, id: &str) -> Outcome {
    let Ok(reader) = e.door.reader() else {
        return Outcome::refuse(&shared::read_failed(EN));
    };
    let Some(detail) = reader
        .run(&reads::WORKOUT_BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
    else {
        return Outcome::refuse(&words::workout_gone(EN));
    };
    let title = workout_name(
        e.door,
        &detail.title,
        &detail.kind,
        &detail.starts,
        detail.offset_min,
    );
    let mut lines = vec![crate::kit::civil::short(
        EN,
        &e.door.local_day(&detail.starts),
        "",
    )];
    if let Some(metres) = detail.distance_m {
        lines.push(format!(
            "{}: {}",
            words::workout_distance_label(EN),
            distance_words(e.door, metres)
        ));
    }
    if let Some(secs) = detail.moving_s {
        lines.push(format!(
            "{}: {}",
            words::workout_time_label(EN),
            crate::kit::quantity::stopwatch(secs)
        ));
    }
    super::export::share(
        &title,
        "workout",
        Some(&lines.join("\n")),
        &words::workout_shared(EN),
    )
}

/// Now, as a form's day and time hold it.
fn now_typed(door: &dyn Door) -> String {
    let now = centraid_vault::clock::format_iso_ms(door.now_ms());
    crate::kit::civil::editor_wall(&now, "zoned", None, door.time_zone()).unwrap_or(now)
}

/// The question about a typed moment that is still to come.
fn ahead(door: &dyn Door, name: String, typed: &str, instant: &str) -> Option<values::Odd> {
    let at = centraid_vault::time::recurrence::parse_instant_ms(instant)?;
    (at > door.now_ms()).then(|| values::Odd {
        name,
        value: super::said::wall(EN, door, typed),
        why: values::Why::Ahead,
    })
}

fn workout_figure_label(name: &str) -> String {
    match name {
        "duration" => words::workout_figure_duration(EN),
        "distance" => words::workout_distance_label(EN),
        "energy" => words::metric_energy(EN),
        _ => words::workout_figure_heart(EN),
    }
}

struct WorkoutForm {
    id: Option<String>,
    loaded: bool,
    drafted: bool,
    dirty: bool,
    default_start: Option<String>,
    expected_rev: Option<i64>,
    selected_kind: String,
    original_fields: BTreeMap<String, String>,
}

impl WorkoutForm {
    fn new_workout() -> Self {
        Self {
            id: None,
            loaded: false,
            drafted: false,
            dirty: false,
            expected_rev: None,
            default_start: None,
            selected_kind: "run".to_owned(),
            original_fields: BTreeMap::new(),
        }
    }

    fn edit_workout(id: String) -> Self {
        Self {
            id: Some(id),
            loaded: false,
            drafted: false,
            dirty: false,
            expected_rev: None,
            default_start: None,
            selected_kind: "run".to_owned(),
            original_fields: BTreeMap::new(),
        }
    }

    fn save_draft(&self, e: &Event<'_>) {
        if self.id.is_some() {
            return;
        }
        let Some(key) = draft_key(e.door) else {
            return;
        };
        let payload = json!({
            "v": 1,
            "kind": "workout",
            "fields": {
                "kind": self.selected_kind,
                "title": e.ui.fields.value("title").unwrap_or_default(),
                "starts": e.ui.fields.value("starts").unwrap_or_default(),
                "duration": e.ui.fields.value("duration").unwrap_or_default(),
                "distance": e.ui.fields.value("distance").unwrap_or_default(),
                "energy": e.ui.fields.value("energy").unwrap_or_default(),
                "heart": e.ui.fields.value("heart").unwrap_or_default(),
                "notes": e.ui.fields.value("notes").unwrap_or_default(),
            },
            "saved_at": e.door.now_ms(),
        });
        let _ = e.door.device_put(&key, &payload.to_string());
    }

    fn clear_draft(&self, door: &dyn Door) {
        if self.id.is_none()
            && let Some(key) = draft_key(door)
        {
            let _ = door.device_delete(&key);
        }
    }
}

impl RoomScreen for WorkoutForm {
    fn key(&self) -> String {
        match &self.id {
            Some(id) => format!("health/workout/{id}/edit"),
            None => NEW_WORKOUT.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let units = member_units(b.door);
        let kinds = match b.run(&reads::WORKOUT_KINDS, &Args::new()) {
            Ok(answer) => answer.rows,
            Err(err) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::workout_edit(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        if !self.loaded {
            if let Some(id) = &self.id {
                let head = match b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(err) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::workout_edit(EN))
                            .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let Some(head) = head else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::workout_edit(EN))
                        .failed(&mut b.sel, &words::workout_gone(EN), &shared::kit_retry(EN))
                        .build();
                };
                self.expected_rev = Some(head.seq);
                let workout = match b.run(&reads::WORKOUT_BY_ID, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(err) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::workout_edit(EN))
                            .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let Some(w) = workout else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::workout_edit(EN))
                        .failed(&mut b.sel, &words::workout_gone(EN), &shared::kit_retry(EN))
                        .build();
                };
                if let Some(k) = kinds.iter().find(|k| k.id == w.type_id) {
                    self.selected_kind.clone_from(&k.key);
                }
                let name = workout_name(b.door, &w.title, &w.kind, &w.starts, w.offset_min);
                b.ui.fields.get_or("title", &name);
                let starts =
                    crate::kit::civil::editor_wall(&w.starts, "zoned", None, b.door.time_zone())
                        .unwrap_or_else(|| w.starts.clone());
                b.ui.fields.get_or("starts", &starts);
                let dur = w.moving_s.map(|s| (s / 60).to_string()).unwrap_or_default();
                b.ui.fields.get_or("duration", &dur);
                let dist = w
                    .distance_m
                    .map(|m| match units {
                        Units::Metric => fmt_num(m / 1_000.0),
                        Units::Imperial => fmt_num(m / 1_609.344),
                    })
                    .unwrap_or_default();
                b.ui.fields.get_or("distance", &dist);
                let kcal = w.energy_kcal.map(fmt_num).unwrap_or_default();
                b.ui.fields.get_or("energy", &kcal);
                let hr = w.heart_bpm.map(|v| v.to_string()).unwrap_or_default();
                b.ui.fields.get_or("heart", &hr);
                b.ui.fields
                    .get_or("notes", w.notes.as_deref().unwrap_or_default());
            } else if let Some(key) = draft_key(b.door)
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && let Some(fields) = parsed.get("fields").and_then(Value::as_object)
            {
                if let Some(t) = fields.get("kind").and_then(Value::as_str) {
                    self.selected_kind = t.to_owned();
                }
                for name in [
                    "title", "starts", "duration", "distance", "energy", "heart", "notes",
                ] {
                    if let Some(v) = fields.get(name).and_then(Value::as_str) {
                        b.ui.fields.get_or(name, v);
                    }
                }
                self.drafted = true;
            } else {
                let start = now_typed(b.door);
                b.ui.fields.get_or("starts", &start);
                self.default_start = Some(start);
            }
            if self.id.is_some() {
                for name in [
                    "title", "starts", "duration", "distance", "energy", "heart", "notes",
                ] {
                    self.original_fields.insert(
                        name.to_owned(),
                        b.ui.fields.value(name).unwrap_or_default().to_owned(),
                    );
                }
            }
            self.loaded = true;
        }

        let type_options: Vec<wire::RoomOption> = kinds
            .iter()
            .map(|k| blocks::option(&k.key, &k.title, k.key == self.selected_kind))
            .collect();
        let type_choice = blocks::choice_block(blocks::choice(
            &mut b.sel,
            "choice/type",
            &words::workout_type_label(EN),
            wire::RoomChoiceStyle::Menu,
            false,
            type_options,
            "workout:type",
        ));

        let distance_unit = match units {
            Units::Metric => quantity_words::unit_km(EN),
            Units::Imperial => quantity_words::unit_mi(EN),
        };
        let dist_label = format!("{} ({distance_unit})", words::workout_distance_label(EN));

        b.ui.fields.takes_mentions("notes");
        let notes_sheet = super::mention::field_sheet(b, "notes");
        let form_fields = vec![
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "title",
                &words::workout_title_label(EN),
                wire::RoomTextKind::Line,
                "",
                MAX_TEXT,
            )
            .build(),
            {
                let starts = b.ui.fields.value("starts").unwrap_or_default().to_owned();
                form::moment(
                    &mut b.sel,
                    b.door,
                    "starts",
                    &words::workout_starts_label(EN),
                    form::When::DayTime(&starts),
                )
                .build()
            },
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "duration",
                &words::workout_duration_label(EN),
                wire::RoomTextKind::Number,
                "",
                16,
            )
            .build(),
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "distance",
                &dist_label,
                wire::RoomTextKind::Number,
                "",
                16,
            )
            .build(),
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "energy",
                &words::workout_energy_label(EN),
                wire::RoomTextKind::Number,
                "",
                16,
            )
            .build(),
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "heart",
                &words::workout_heart_label(EN),
                wire::RoomTextKind::Number,
                "",
                16,
            )
            .build(),
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "notes",
                &words::workout_notes_label(EN),
                wire::RoomTextKind::Paragraph,
                "",
                MAX_NOTES,
            )
            .mentions(notes_sheet)
            .build(),
        ];

        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("workout:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("workout:cancel".to_owned()),
                save_enabled: true,
                dirty: self.dirty,
                drafted: self.drafted,
            },
        );
        let form_block = form::ready_to_type(
            form::form(form_fields, Vec::new(), Save::Explicit(save)),
            self.id.is_none(),
        );

        let title = if self.id.is_some() {
            words::workout_edit(EN)
        } else {
            words::workout_new(EN)
        };
        room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .ready(vec![type_choice, form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(picked) = super::mention::pick(&mut e.ui.fields, "notes", tag) {
            if picked {
                self.dirty = true;
                self.save_draft(e);
            }
            return Outcome::default();
        }
        if tag == "workout:type" {
            if let Input::Option(key) = input {
                self.selected_kind = key.clone();
                self.dirty = true;
                self.save_draft(e);
            }
            return Outcome::default();
        }
        if let Input::Moment(value) = input {
            if tag == "starts" {
                self.default_start = None;
            }
            e.ui.fields.reset(tag, value.clone());
        }
        if matches!(input, Input::Text(_) | Input::Moment(_)) {
            self.dirty = true;
            self.save_draft(e);
            return Outcome::default();
        }
        if tag == "workout:cancel" {
            self.clear_draft(e.door);
            return Outcome::pop();
        }
        if !matches!(tag, "workout:save" | "workout:anyway") {
            return Outcome::default();
        }
        let units = member_units(e.door);
        let changed = |name: &str, value: &str| {
            self.id.is_none()
                || self
                    .original_fields
                    .get(name)
                    .is_some_and(|old| old != value)
        };
        let starts =
            e.ui.fields
                .value("starts")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if starts.is_empty() {
            return Outcome::refuse(&words::workout_starts_required(EN));
        }
        let starts_typed = starts;
        let starts = crate::kit::civil::editor_instant(&starts_typed, None, e.door.time_zone())
            .unwrap_or_else(|| starts_typed.clone());
        let mut odd = Vec::new();
        if changed("starts", &starts_typed) {
            odd.extend(ahead(
                e.door,
                words::workout_starts_label(EN),
                &starts_typed,
                &starts,
            ));
        }
        let mut obj = Map::new();
        obj.insert("kind".to_owned(), Value::String(self.selected_kind.clone()));
        if changed("starts", &starts_typed)
            && let Some(offset) = e.door.offset_min(&starts)
        {
            obj.insert("offset_min".to_owned(), json!(offset));
        }
        obj.insert("starts".to_owned(), Value::String(starts));

        let title =
            e.ui.fields
                .value("title")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if !title.is_empty() && changed("title", &title) {
            obj.insert("title".to_owned(), Value::String(title));
        }
        let mut refused = false;
        for (name, metric, key) in [
            ("duration", "moving_min", "moving_s"),
            ("distance", "distance_m", "distance_m"),
            ("energy", "energy_kcal", "energy_kcal"),
            ("heart", "heart_bpm", "heart_bpm"),
        ] {
            let typed = e.ui.fields.value(name).unwrap_or_default().trim();
            if !changed(name, typed) {
                continue;
            }
            let Ok(value) = figure(&mut e.ui.fields, name, metric) else {
                refused = true;
                continue;
            };
            let Some(value) = value.filter(|value| metric != "moving_min" || *value > 0.0) else {
                if self.id.is_some() {
                    obj.insert(key.to_owned(), Value::Null);
                }
                continue;
            };
            let (stored, saved, said) = match (metric, units) {
                ("moving_min", _) => {
                    let seconds = crate::kit::quantity::round(value * 60.0);
                    let said = fmt_metric_value(units, "sleep_min", "min", value, None);
                    (value, json!(seconds), said)
                }
                ("distance_m", _) => {
                    let metres = match units {
                        Units::Metric => value * 1_000.0,
                        Units::Imperial => value * 1_609.344,
                    };
                    (metres, json!(metres), fmt_distance(units, metres))
                }
                ("heart_bpm", _) => (
                    value,
                    json!(crate::kit::quantity::round(value)),
                    fmt_metric_value(units, metric, "bpm", value, None),
                ),
                _ => (
                    value,
                    json!(value),
                    fmt_metric_value(units, metric, "kcal", value, None),
                ),
            };
            if values::odd(metric, stored, None) {
                odd.push(values::Odd {
                    name: workout_figure_label(name),
                    value: said,
                    why: values::Why::Unusual,
                });
            }
            obj.insert(key.to_owned(), saved);
        }
        if refused {
            return Outcome::default();
        }
        if tag == "workout:save"
            && let Some(asked) = values::ask(&odd, "workout:anyway")
        {
            return asked;
        }
        let notes =
            e.ui.fields
                .value("notes")
                .unwrap_or_default()
                .trim()
                .to_owned();
        obj.insert("mentions".to_owned(), e.ui.fields.pins("notes"));
        if changed("notes", &notes) {
            if notes.is_empty() && self.id.is_some() {
                obj.insert("notes".to_owned(), Value::Null);
            } else if !notes.is_empty() {
                obj.insert("notes".to_owned(), Value::String(notes));
            }
        }

        let act = if let Some(id) = &self.id {
            obj.insert("id".to_owned(), Value::String(id.clone()));
            let Some(rev) = self.expected_rev else {
                return Outcome::refuse(&words::workout_gone(EN));
            };
            obj.insert("expected_rev".to_owned(), json!(rev));
            Act::new("workout.edit", Value::Object(obj))
        } else {
            Act::new("workout.add", Value::Object(obj))
        };
        match e.door.act(&act) {
            Ok(done) => {
                self.clear_draft(e.door);
                let mut out = Outcome::done(&done.sentence, done.undo);
                out.nav = super::screen::Nav::Pop;
                if self.default_start.as_deref() == Some(starts_typed.as_str())
                    && starts_typed.starts_with(&e.door.today())
                {
                    super::location::capture(e.door, &done, out)
                } else {
                    out
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[derive(Default)]
struct VitalsRoom {
    opened_at: Option<&'static str>,
    selected_metric: Option<String>,
    /// The period the member picked; until then, the shortest from a month up that holds a reading.
    period: Option<Period>,
    loaded: usize,
    readout_point_id: String,
}

impl VitalsRoom {
    fn metric(&self) -> &str {
        self.selected_metric
            .as_deref()
            .or(self.opened_at)
            .unwrap_or("weight_kg")
    }

    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }

    fn show(&mut self, metric: &str) {
        self.selected_metric = Some(metric.to_owned());
        self.loaded = 0;
        self.readout_point_id.clear();
    }
}

/// The lowest and the highest value in view, as the chart's scale.
fn scale(units: Units, shown: &[&reads::ReadingRow]) -> Vec<wire::RoomChartTick> {
    let ends = shown.iter().flat_map(|row| {
        [row.value, row.value2.unwrap_or(row.value)].map(|value| (value, &row.metric, &row.unit))
    });
    let low = ends.clone().min_by(|a, b| a.0.total_cmp(&b.0));
    let high = ends.max_by(|a, b| a.0.total_cmp(&b.0));
    let mut ticks: Vec<wire::RoomChartTick> = [low, high]
        .into_iter()
        .flatten()
        .map(|(value, metric, unit)| wire::RoomChartTick {
            at: value,
            label: fmt_metric_value(units, metric, unit, value, None)
                .split(' ')
                .next()
                .unwrap_or_default()
                .to_owned(),
        })
        .collect();
    ticks.dedup_by(|a, b| a.label == b.label);
    ticks
}

impl RoomScreen for VitalsRoom {
    fn key(&self) -> String {
        self.opened_at
            .map_or_else(|| VITALS.to_owned(), |code| format!("{VITALS}/{code}"))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let units = member_units(b.door);
        let owner = match owner_id(b) {
            Ok(id) => id,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::vitals_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let metric = self.metric().to_owned();
        let page = match b.reload(
            &reads::READINGS_BY_METRIC,
            &Args::new().text("person", &owner).text("metric", &metric),
            self.page_size(),
        ) {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::vitals_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut blocks_out = Vec::new();
        let metric_options: Vec<wire::RoomOption> = VITAL_METRICS
            .iter()
            .map(|code| blocks::option(code, &metric_label(code), *code == metric))
            .collect();
        blocks_out.push(blocks::choice_block(blocks::choice(
            &mut b.sel,
            "choice/vital",
            &words::reading_metric_label(EN),
            wire::RoomChoiceStyle::Menu,
            false,
            metric_options,
            "vital:pick",
        )));

        let today = b.door.today();
        let newest = page.rows.first().map(|row| b.door.local_day(&row.at));
        let period = self.period.unwrap_or_else(|| {
            [Period::Month, Period::SixMonths, Period::Year]
                .into_iter()
                .find(|period| newest.as_deref() >= Some(period.first_day(&today).as_str()))
                .unwrap_or_default()
        });
        let first = period.first_day(&today);
        let shown: Vec<&reads::ReadingRow> = page
            .rows
            .iter()
            .filter(|r| b.door.local_day(&r.at) >= first)
            .collect();
        let mlabel = metric_label(&metric);
        let no_readings = fill(
            &words::vitals_chart_empty(EN),
            &[("metric", &mlabel.to_lowercase())],
        );
        if let Some(newest) = page.rows.first() {
            let (figure, unit) = reading_parts(units, newest);
            blocks_out.push(blocks::figure_block(wire::RoomFigure {
                label: words::vitals_latest(EN),
                value: format!("{figure} {unit}").trim().to_owned(),
                value_parts: vec![
                    blocks::figure_part(&figure, false),
                    blocks::figure_part(&unit, true),
                ],
                caption: super::said::day(EN, b.door, &newest.at),
                bare: true,
                ..Default::default()
            }));
        }
        if page.rows.is_empty() {
            blocks_out.push(blocks::empty(
                glyph("Heart", "app.health"),
                &no_readings,
                Some(blocks::action(
                    &mut b.sel,
                    "empty/reading",
                    &words::reading_add(EN),
                    "Plus",
                    Handler::Open(new_reading_of(&metric)),
                )),
            ));
        } else {
            blocks_out.push(blocks::choice_block(blocks::choice(
                &mut b.sel,
                "choice/period",
                "",
                wire::RoomChoiceStyle::Segmented,
                false,
                Period::ALL
                    .iter()
                    .map(|(each, id)| blocks::option(id, &each.label(), *each == period))
                    .collect(),
                "vital:range",
            )));
        }
        if shown.is_empty() && !page.rows.is_empty() {
            blocks_out.push(blocks::empty(
                glyph("Heart", "app.health"),
                &words::period_empty(EN),
                None,
            ));
        }
        if shown.len() > 1 {
            let one_day = shown
                .first()
                .zip(shown.last())
                .is_some_and(|(first, last)| {
                    b.door.local_day(&first.at) == b.door.local_day(&last.at)
                });
            let points: Vec<wire::RoomChartPoint> = shown
                .iter()
                .rev()
                .enumerate()
                .map(|(idx, r)| {
                    let formatted = fmt_metric_value(units, &r.metric, &r.unit, r.value, r.value2);
                    let x = centraid_vault::time::recurrence::parse_instant_ms(&r.at)
                        .zip(shown.last().and_then(|row| {
                            centraid_vault::time::recurrence::parse_instant_ms(&row.at)
                        }))
                        .map_or(idx as f64, |(instant, first)| {
                            (instant - first) as f64 / 86_400_000.0
                        });
                    let day = if one_day {
                        let local = b.door.wall_time(&r.at).unwrap_or_else(|| r.at.clone());
                        b.door.clock_at(&local)
                    } else {
                        super::said::day(EN, b.door, &r.at)
                    };
                    wire::RoomChartPoint {
                        id: format!("reading:{}", r.id),
                        x,
                        y: r.value,
                        y_low: r.value2.unwrap_or(0.0),
                        y_high: if r.value2.is_some() { r.value } else { 0.0 },
                        a11y_label: format!("{day}: {formatted}"),
                        x_label: day,
                        y_label: formatted,
                        running: false,
                    }
                })
                .collect();
            let chart_sel = blocks::canvas(&mut b.sel, "chart/vitals", "chart:vitals");
            blocks_out.push(blocks::chart(wire::RoomChart {
                selector_id: chart_sel,
                summary: fill(&words::vitals_chart_summary(EN), &[("metric", &mlabel)]),
                series: vec![wire::RoomChartSeries {
                    id: metric.clone(),
                    label: mlabel.clone(),
                    hue_key: "app.health".to_owned(),
                    mark: if metric == "blood_pressure" {
                        wire::RoomChartMark::Point
                    } else {
                        wire::RoomChartMark::Line
                    } as i32,
                    stack: String::new(),
                    points: points.clone(),
                }],
                x_ticks: [points.first(), points.last()]
                    .into_iter()
                    .flatten()
                    .map(|p| wire::RoomChartTick {
                        at: p.x,
                        label: p.x_label.clone(),
                    })
                    .collect(),
                y_ticks: scale(units, &shown),
                rules: Vec::new(),
                readout_point_id: if points.iter().any(|p| p.id == self.readout_point_id) {
                    self.readout_point_id.clone()
                } else {
                    points.last().map(|p| p.id.clone()).unwrap_or_default()
                },
                empty_sentence: no_readings,
                bare: true,
                compact: false,
            }));
        }
        if !shown.is_empty() {
            let rows: Vec<wire::RoomBlock> = shown
                .iter()
                .map(|r| {
                    let formatted = fmt_metric_value(units, &r.metric, &r.unit, r.value, r.value2);
                    let day = super::said::moment(EN, b.door, &r.at);
                    let meta = match r.context.as_deref() {
                        Some(ctx) => format!("{day} · {ctx}"),
                        None => day,
                    };
                    blocks::row(
                        &mut b.sel,
                        &format!("reading/{}", r.id),
                        &formatted,
                        Handler::Open(format!("health/reading/{}/edit", r.id)),
                    )
                    .meta(&meta)
                    .swipe(
                        &mut b.sel,
                        &format!("reading/{}/swipe", r.id),
                        &shared::trash_move(EN),
                        Handler::Act(Act::new("entity.trash", json!({ "ids": [r.id] }))),
                    )
                    .into_block()
                })
                .collect();
            let mut section = blocks::section(&mut b.sel, "section/readings", &mlabel).blocks(rows);
            if page.next.is_some() && shown.len() == page.rows.len() {
                section = section.next_page(&mut b.sel, "section/readings/next");
            }
            blocks_out.push(section.into_block());
        }

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::vitals_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::reading_add(EN),
                Handler::Open(new_reading_of(&metric)),
            )
            .ready(blocks_out)
            .build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.show(answer);
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "vital:pick" => {
                if let Input::Option(code) = input {
                    self.show(code);
                }
            }
            "vital:range" => {
                if let Input::Option(value) = input
                    && let Some((period, _)) = Period::ALL.iter().find(|(_, id)| id == value)
                {
                    self.period = Some(*period);
                    self.readout_point_id.clear();
                }
            }
            "chart:vitals" => {
                if let Input::Canvas(wire::room_canvas_event::Kind::ChartScrub(scrub)) = input {
                    self.readout_point_id.clone_from(&scrub.point_id);
                }
            }
            tag if tag.starts_with("next:") => {
                self.loaded = self.page_size().saturating_add(50);
            }
            _ => {}
        }
        Outcome::default()
    }
}

struct ReadingForm {
    /// The measurement the page it was opened from shows.
    asked: Option<&'static str>,
    id: Option<String>,
    metric: String,
    loaded: bool,
    dirty: bool,
    expected_rev: Option<i64>,
    original_value: Option<String>,
    original_at: Option<String>,
    drafted: bool,
}

/// The route of a new reading of `metric`.
fn new_reading_of(metric: &str) -> String {
    format!("{NEW_READING}/{metric}")
}

fn reading_unit(metric: &str) -> &'static str {
    match metric {
        "weight_kg" => "kg",
        "body_temp_c" => "degC",
        "glucose_mmol" => "mmol/L",
        _ => "mmHg",
    }
}

/// The newest reading of `metric`, when it is not `editing` itself.
fn last_reading(door: &dyn Door, metric: &str, editing: Option<&str>) -> Option<reads::ReadingRow> {
    let reader = door.reader().ok()?;
    let owner = reader
        .run(&entity_reads::VAULT_INFO, &Args::new())
        .ok()?
        .rows
        .into_iter()
        .next()?
        .self_id;
    let args = Args::new().text("person", &owner).text("metric", metric);
    let last = reader
        .run(&reads::LATEST_READING, &args)
        .ok()?
        .rows
        .into_iter()
        .next()?;
    (editing != Some(last.id.as_str())).then_some(last)
}

impl ReadingForm {
    /// The typed value in the metric's stored unit, or `None` when its field now says what is wrong.
    fn reading_value(&self, fields: &mut super::field::Fields, units: Units) -> Option<f64> {
        let typed = fields.value("value").unwrap_or_default().trim();
        let sentence = match crate::kit::typed::number(typed) {
            Some(value) => {
                let stored = match (units, self.metric.as_str()) {
                    (Units::Imperial, "weight_kg") => value / 2.204_622_621_8,
                    (Units::Imperial, "body_temp_c") => (value - 32.0) * 5.0 / 9.0,
                    _ => value,
                };
                match values::impossible(&self.metric, stored) {
                    Some(sentence) => sentence,
                    None => return Some(stored),
                }
            }
            None => shared::value_not_a_number(EN),
        };
        fields.refuse("value", &sentence);
        None
    }

    fn new_reading(asked: Option<&'static str>) -> Self {
        Self {
            asked,
            id: None,
            metric: asked.unwrap_or("weight_kg").to_owned(),
            loaded: false,
            dirty: false,
            expected_rev: None,
            original_value: None,
            original_at: None,
            drafted: false,
        }
    }

    fn edit_reading(id: String) -> Self {
        Self {
            asked: None,
            id: Some(id),
            metric: "weight_kg".to_owned(),
            loaded: false,
            dirty: false,
            expected_rev: None,
            original_value: None,
            original_at: None,
            drafted: false,
        }
    }

    fn save_draft(&self, e: &Event<'_>) {
        if self.id.is_some() {
            return;
        }
        let Some(key) = reading_draft_key(e.door) else {
            return;
        };
        let payload = json!({
            "v": 1,
            "kind": "reading",
            "fields": {
                "metric": self.metric,
                "value": e.ui.fields.value("value").unwrap_or_default(),
                "value2": e.ui.fields.value("value2").unwrap_or_default(),
                "at": e.ui.fields.value("at").unwrap_or_default(),
                "context": e.ui.fields.value("context").unwrap_or_default(),
            },
            "saved_at": e.door.now_ms(),
        });
        let _ = e.door.device_put(&key, &payload.to_string());
    }

    fn clear_draft(&self, door: &dyn Door) {
        if self.id.is_none()
            && let Some(key) = reading_draft_key(door)
        {
            let _ = door.device_delete(&key);
        }
    }
}

impl RoomScreen for ReadingForm {
    fn key(&self) -> String {
        match &self.id {
            Some(id) => format!("health/reading/{id}/edit"),
            None => self
                .asked
                .map_or_else(|| NEW_READING.to_owned(), new_reading_of),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let units = member_units(b.door);
        if !self.loaded {
            if let Some(id) = &self.id {
                let head = match b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(err) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::reading_edit(EN))
                            .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let Some(head) = head else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::reading_edit(EN))
                        .failed(
                            &mut b.sel,
                            &reminder_words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                };
                self.expected_rev = Some(head.seq);
                let reading = match b.run(&reads::READING_BY_ID, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(err) => {
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::reading_edit(EN))
                            .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let Some(r) = reading else {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::reading_edit(EN))
                        .failed(
                            &mut b.sel,
                            &reminder_words::error_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                };
                self.metric = r.metric.clone();
                let display_val = match (units, r.unit.as_str()) {
                    (Units::Imperial, "kg") => r.value * 2.204_622_621_8,
                    (Units::Imperial, "degC") => r.value * 9.0 / 5.0 + 32.0,
                    _ => r.value,
                };
                let display_value = fmt_num(display_val);
                self.original_value = Some(display_value.clone());
                b.ui.fields.get_or("value", &display_value);
                if let Some(v2) = r.value2 {
                    b.ui.fields.get_or("value2", &fmt_num(v2));
                }
                let at = crate::kit::civil::editor_wall(&r.at, "zoned", None, b.door.time_zone())
                    .unwrap_or_else(|| r.at.clone());
                b.ui.fields.get_or("at", &at);
                self.original_at = Some(at);
                b.ui.fields
                    .get_or("context", r.context.as_deref().unwrap_or_default());
            } else {
                let mut restored = false;
                if let Some(key) = reading_draft_key(b.door)
                    && let Some(raw) = b.door.device_get(&key)
                    && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                    && parsed.get("v").and_then(Value::as_u64) == Some(1)
                    && parsed.get("kind").and_then(Value::as_str) == Some("reading")
                    && let Some(fields) = parsed.get("fields").and_then(Value::as_object)
                    && let Some(metric) = fields.get("metric").and_then(Value::as_str)
                    && VITAL_METRICS.contains(&metric)
                    && self.asked.is_none_or(|asked| asked == metric)
                {
                    metric.clone_into(&mut self.metric);
                    for name in ["value", "value2", "at", "context"] {
                        if let Some(value) = fields.get(name).and_then(Value::as_str) {
                            b.ui.fields.get_or(name, value);
                        }
                    }
                    self.drafted = true;
                    restored = true;
                }
                if !restored {
                    b.ui.fields.get_or("at", &now_typed(b.door));
                }
            }
            self.loaded = true;
        }

        let mut blocks_out = Vec::new();
        if self.id.is_none() {
            let options: Vec<wire::RoomOption> = VITAL_METRICS
                .iter()
                .map(|code| blocks::option(code, &metric_label(code), *code == self.metric))
                .collect();
            blocks_out.push(blocks::choice_block(blocks::choice(
                &mut b.sel,
                "choice/metric",
                &words::reading_metric_label(EN),
                wire::RoomChoiceStyle::Menu,
                false,
                options,
                "reading:metric",
            )));
        }

        let mut form_fields = vec![
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "value",
                &reading_value_label(&self.metric, units),
                wire::RoomTextKind::Number,
                "",
                32,
            )
            .build(),
        ];
        if self.metric == "blood_pressure" {
            form_fields.push(
                form::text(
                    &mut b.sel,
                    &mut b.ui.fields,
                    "value2",
                    &words::reading_diastolic(EN),
                    wire::RoomTextKind::Number,
                    "",
                    32,
                )
                .build(),
            );
        }
        form_fields.push({
            let at = b.ui.fields.value("at").unwrap_or_default().to_owned();
            form::moment(
                &mut b.sel,
                b.door,
                "at",
                &words::reading_at_label(EN),
                form::When::DayTime(&at),
            )
            .build()
        });
        let context_sheet = super::mention::take(b, "context");
        form_fields.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "context",
                &words::reading_context_label(EN),
                wire::RoomTextKind::Line,
                "",
                120,
            )
            .mentions(context_sheet)
            .build(),
        );

        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("reading:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("reading:cancel".to_owned()),
                save_enabled: true,
                dirty: self.dirty,
                drafted: self.drafted,
            },
        );
        blocks_out.push(form::ready_to_type(
            form::form(form_fields, Vec::new(), Save::Explicit(save)),
            self.id.is_none(),
        ));

        let title = if self.id.is_some() {
            words::reading_edit(EN)
        } else {
            words::reading_add(EN)
        };
        room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if super::mention::pick(&mut e.ui.fields, "context", tag).is_some() {
            self.dirty = true;
            return Outcome::default();
        }
        if tag == "reading:cancel" {
            self.clear_draft(e.door);
            return Outcome::pop();
        }
        if tag == "reading:metric" {
            if let Input::Option(code) = input {
                self.metric = code.clone();
                if self.dirty {
                    self.save_draft(e);
                }
            }
            return Outcome::default();
        }
        if let Input::Moment(value) = input {
            e.ui.fields.reset(tag, value.clone());
        }
        if matches!(input, Input::Text(_) | Input::Moment(_)) {
            self.dirty = true;
            self.save_draft(e);
            return Outcome::default();
        }
        if !matches!(tag, "reading:save" | "reading:anyway") {
            return Outcome::default();
        }
        let units = member_units(e.door);
        let raw_val =
            e.ui.fields
                .value("value")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let value_changed =
            self.id.is_none() || self.original_value.as_deref() != Some(raw_val.as_str());
        let Some(value) = self.reading_value(&mut e.ui.fields, units) else {
            return Outcome::default();
        };
        let mut value2 = None;
        if self.metric == "blood_pressure" {
            match figure(&mut e.ui.fields, "value2", &self.metric) {
                Ok(Some(second)) if second < value => value2 = Some(second),
                Ok(Some(_)) => {
                    e.ui.fields.refuse("value2", &words::reading_bp_order(EN));
                    return Outcome::default();
                }
                Ok(None) => {
                    e.ui.fields
                        .refuse("value2", &words::reading_bp_needs_both(EN));
                    return Outcome::default();
                }
                Err(()) => return Outcome::default(),
            }
        }
        let at_typed =
            e.ui.fields
                .value("at")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let typed = self.original_at.as_ref() != Some(&at_typed);
        let at = crate::kit::civil::editor_instant(&at_typed, None, e.door.time_zone())
            .unwrap_or_else(|| at_typed.clone());
        let mut odd = Vec::new();
        if typed {
            odd.extend(ahead(e.door, words::reading_at_label(EN), &at_typed, &at));
        }
        if value_changed {
            let last = last_reading(e.door, &self.metric, self.id.as_deref());
            let unusual = values::odd(&self.metric, value, last.as_ref().map(|row| row.value))
                || value2.is_some_and(|second| values::odd("diastolic", second, None));
            let said = |unit: &str, value, value2| {
                fmt_metric_value(units, &self.metric, unit, value, value2)
            };
            odd.extend(unusual.then(|| values::Odd {
                name: metric_label(&self.metric),
                value: said(reading_unit(&self.metric), value, value2),
                why: last.map_or(values::Why::Unusual, |row| {
                    values::Why::Last(said(&row.unit, row.value, row.value2))
                }),
            }));
        }
        if tag == "reading:save"
            && let Some(asked) = values::ask(&odd, "reading:anyway")
        {
            return asked;
        }
        let stored_val = value_changed.then_some(value);
        let mut obj = Map::new();
        if typed && let Some(offset) = e.door.offset_min(&at) {
            obj.insert("offset_min".to_owned(), json!(offset));
        }
        obj.insert("at".to_owned(), Value::String(at));
        if let Some(value) = stored_val {
            obj.insert("value".to_owned(), json!(value));
        }
        if let Some(second) = value2 {
            obj.insert("value2".to_owned(), json!(second));
        }
        let ctx =
            e.ui.fields
                .value("context")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if !ctx.is_empty() {
            obj.insert("context".to_owned(), Value::String(ctx));
        } else if self.id.is_some() {
            obj.insert("context".to_owned(), Value::Null);
        }
        obj.insert("mentions".to_owned(), e.ui.fields.pins("context"));
        let act = if let Some(id) = &self.id {
            obj.insert("id".to_owned(), Value::String(id.clone()));
            let Some(rev) = self.expected_rev else {
                return Outcome::refuse(&reminder_words::error_not_found(EN));
            };
            obj.insert("expected_rev".to_owned(), json!(rev));
            Act::new("measurement.edit", Value::Object(obj))
        } else {
            obj.insert("metric".to_owned(), Value::String(self.metric.clone()));
            Act::new("measurement.add", Value::Object(obj))
        };
        match e.door.act(&act) {
            Ok(done) => {
                self.clear_draft(e.door);
                let sentence = if self.id.is_some() {
                    done.sentence
                } else {
                    fill(
                        &words::reading_added(EN),
                        &[("metric", &metric_label(&self.metric))],
                    )
                };
                Outcome {
                    nav: super::screen::Nav::Answer(self.metric.clone()),
                    ..Outcome::done(&sentence, done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct WorkoutKindsRoom;

impl RoomScreen for WorkoutKindsRoom {
    fn key(&self) -> String {
        KINDS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::PushedPage, KINDS)
            .title(&words::kinds_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::kind_new(EN),
                Handler::Open(NEW_KIND.to_owned()),
            );
        let kinds = match b.run(&reads::WORKOUT_KIND_USE, &Args::new()) {
            Ok(ans) => ans.rows,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if kinds.is_empty() {
            let empty = blocks::empty(
                glyph("Heart", "app.health"),
                &words::kinds_empty_body(EN),
                None,
            );
            return frame.ready(vec![empty]).build();
        }
        let rows: Vec<wire::RoomBlock> = kinds
            .iter()
            .map(|kind| {
                let menu = ItemMenu::new(&mut b.sel, &format!("kind/{}/menu", kind.id), &kind.id)
                    .own(
                        "rename",
                        &words::kind_rename(EN),
                        "Pencil",
                        Handler::Open(super::naming::rename_route(&kind.id)),
                    )
                    .own(
                        "merge",
                        &words::kind_merge(EN),
                        "GitBranch",
                        Handler::Open(format!("health/kind/{}/merge", kind.id)),
                    );
                let menu = if kind.used == 0 {
                    menu.delete(Handler::Open(format!("health/kind/{}/delete", kind.id)))
                } else {
                    menu
                };
                let menu = menu.build();
                blocks::still_row(&mut b.sel, &format!("kind/{}", kind.id), &kind.title)
                    .mark(kind_badge(&kind.title))
                    .meta(&words::kind_workouts(
                        EN,
                        u64::try_from(kind.workouts).unwrap_or(0),
                    ))
                    .menu_key(menu)
                    .into_block()
            })
            .collect();
        let section = blocks::section(&mut b.sel, "section/kinds", "")
            .blocks(rows)
            .into_block();
        frame.ready(vec![section]).build()
    }
}

struct WorkoutKindNew;

impl RoomScreen for WorkoutKindNew {
    fn key(&self) -> String {
        NEW_KIND.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let form = super::naming::name_form(b, "workout_kind", None, "", Handler::Back);
        room(wire::RoomKind::Sheet, NEW_KIND)
            .title(&words::kind_new(EN))
            .ready(vec![form])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("use:") {
            return Outcome::pop();
        }
        if tag != "save" {
            return Outcome::default();
        }
        let Some(name) = super::naming::typed_name(e) else {
            return Outcome::default();
        };
        let add = Act::new("workout_kind.add", json!({ "title": name }));
        match e.door.act(&add) {
            Ok(_) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::say(&fill(&words::kind_added(EN), &[("name", &name)]))
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

/// Deleting a kind that names no workout.
struct WorkoutKindDelete {
    id: String,
}

impl RoomScreen for WorkoutKindDelete {
    fn key(&self) -> String {
        format!("health/kind/{}/delete", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let name = kind_title(b, &self.id);
        let title = fill(&words::kind_delete_title(EN), &[("name", &name)]);
        let confirm = blocks::confirm(
            &mut b.sel,
            blocks::Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &words::kind_delete_body(EN),
                warning: &shared::trash_cannot_undo(EN),
                confirm_label: &shared::kit_delete(EN),
                confirm: Handler::Tag("kind:delete".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "kind:delete" {
            return Outcome::default();
        }
        let name = super::naming::title_of(e, &self.id);
        match e
            .door
            .act(&Act::new("entity.purge", json!({ "id": self.id })))
        {
            Ok(_) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::say(&fill(&words::kind_deleted(EN), &[("name", &name)]))
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

fn kind_title(b: &mut Build<'_>, id: &str) -> String {
    b.run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|kind| kind.title)
        .unwrap_or_default()
}

struct WorkoutKindMergePick {
    id: String,
}

impl RoomScreen for WorkoutKindMergePick {
    fn key(&self) -> String {
        format!("health/kind/{}/merge", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let kinds = b
            .run(&reads::WORKOUT_KINDS, &Args::new())
            .map(|a| a.rows)
            .unwrap_or_default();
        let rows: Vec<wire::RoomBlock> = kinds
            .iter()
            .filter(|k| k.id != self.id)
            .map(|k| {
                blocks::row(
                    &mut b.sel,
                    &format!("target/{}", k.id),
                    &k.title,
                    Handler::Open(super::naming::merge_route("workout_kind", &self.id, &k.id)),
                )
                .into_block()
            })
            .collect();
        let name = kind_title(b, &self.id);
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&fill(&words::kind_merge_pick_title(EN), &[("name", &name)]))
            .back(&mut b.sel, &words::kinds_title(EN))
            .ready(vec![
                blocks::section(&mut b.sel, "section/targets", "")
                    .blocks(rows)
                    .into_block(),
            ])
            .build()
    }
}

#[cfg(test)]
mod reading_form_tests {
    use super::{EN, Units, reading_value_label, words};

    #[test]
    fn provider_unavailability_is_a_distinct_follow_state() {
        let unavailable = centraid_api_proto::core_v1::FollowStatus {
            blocked: centraid_api_proto::core_v1::FollowGrant::Unavailable as i32,
            ..Default::default()
        };
        let refused = centraid_api_proto::core_v1::FollowStatus {
            blocked: centraid_api_proto::core_v1::FollowGrant::Refused as i32,
            ..Default::default()
        };
        assert!(super::health_provider_blocked_unavailable(Some(
            &unavailable
        )));
        assert!(!super::health_provider_blocked_unavailable(Some(&refused)));
        assert!(!super::health_provider_blocked_unavailable(None));
    }

    #[test]
    fn reading_fields_name_the_active_measurement_unit() {
        assert_eq!(words::reading_metric_label(EN), "Measurement");
        assert_eq!(words::reading_diastolic(EN), "Diastolic (mmHg)");
        assert_eq!(
            reading_value_label("weight_kg", Units::Metric),
            "Weight (kg)"
        );
        assert_eq!(
            reading_value_label("weight_kg", Units::Imperial),
            "Weight (lb)"
        );
        assert_eq!(
            reading_value_label("blood_pressure", Units::Metric),
            "Systolic (mmHg)"
        );
        assert_eq!(
            reading_value_label("glucose_mmol", Units::Metric),
            "Blood glucose (mmol/L)"
        );
        assert_eq!(
            reading_value_label("glucose_mmol", Units::Imperial),
            "Blood glucose (mmol/L)"
        );
        assert_eq!(
            reading_value_label("body_temp_c", Units::Metric),
            "Body temperature (°C)"
        );
        assert_eq!(
            reading_value_label("body_temp_c", Units::Imperial),
            "Body temperature (°F)"
        );
    }
}
