use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, health as reads};
use centraid_domain::read::Args;
use serde_json::{Map, Value, json};

use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use super::shell::UNITS_KEY;
use crate::strings::{
    Locale, fill, health as words, home as home_words, quantity as quantity_words,
    reminders as reminder_words, shared,
};

pub const HEALTH: &str = "health";
pub const WORKOUTS: &str = "health/workouts";
pub const NEW_WORKOUT: &str = "health/workouts/new";
pub const VITALS: &str = "health/vitals";
pub const TRENDS: &str = "health/trends";
pub const NEW_READING: &str = "health/reading/new";
pub const KINDS: &str = "health/kinds";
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
        .exact(TRENDS, || Box::new(TrendsRoom::default()))
        .with(Box::new(|key| {
            key.strip_prefix("health/metric/")
                .filter(|code| SUMMARY_METRICS.contains(code))
                .map(|code| Box::new(MetricRoom::new(code)) as Box<dyn RoomScreen>)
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
        .exact(NEW_READING, || Box::new(ReadingForm::new_reading()))
        .exact(KINDS, || Box::new(WorkoutKindsRoom))
        .exact(EXPORT, || Box::new(ExportChoiceRoom))
        .exact(TRASH, || Box::new(HealthTrash::default()))
        .exact("health/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
            if let Some(rest) = key.strip_prefix("health/trash/purge/")
                && let Some((id, kind)) = rest.rsplit_once('/')
                && matches!(kind, "workout" | "reading")
            {
                return Some(Box::new(PurgeConfirm {
                    id: id.to_owned(),
                    kind: kind.to_owned(),
                }));
            }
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
            if let Some(rest) = key.strip_prefix("health/reading/")
                && let Some(id) = rest.strip_suffix("/edit")
            {
                return Some(Box::new(ReadingForm::edit_reading(id.to_owned())));
            }
            if let Some(rest) = key.strip_prefix("health/kind/") {
                if let Some(id) = rest.strip_suffix("/rename") {
                    return Some(Box::new(WorkoutKindRenameForm::new(id.to_owned())));
                }
                if let Some((from, into)) = rest.split_once("/merge/") {
                    return Some(Box::new(WorkoutKindMergeConfirm {
                        from: from.to_owned(),
                        into: into.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/merge") {
                    return Some(Box::new(WorkoutKindMergePick { id: id.to_owned() }));
                }
            }
            None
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
        other => other.to_owned(),
    }
}

/// Nothing has been read or logged and no health store is followed.
fn unconnected(b: &mut Build<'_>) -> bool {
    !super::follow::status(b.door, "health").is_some_and(|status| status.enrolled)
        && !first::holds(b, "workout")
        && !first::holds(b, "reading")
}

/// The first-open card, worded for the store this phone has.
fn connect_card(b: &mut Build<'_>, apple: String, health_connect: String) -> wire::RoomBlock {
    let (sentence, label) = if b.door.reminders_source() {
        (apple, home_words::tile_empty_health(EN))
    } else {
        (health_connect, home_words::tile_empty_health_connect(EN))
    };
    first::first_open(
        b,
        first::FirstOpen {
            app: "health",
            icon: "Activity",
            hue: "app.health",
            sentence,
            action: Some((Handler::Open(CONNECT.to_owned()), label)),
            tail: first::Tail::None,
            refused: None,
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
    let search = (matches!(active_tab, HEALTH | WORKOUTS) && !bare).then_some(Handler::SearchOpen);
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
                    blocks::prose(&read_caption(&status, &b.door.today(), &store)),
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
            (words::metric_weight(EN), words::connect_weight(EN)),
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
        } else if let Some(access_off) = first::store_access_off(b, "health") {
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
            content.push(blocks::quiet(&with_store(words::connect_note(EN))));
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

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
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
    blocks::action_stack(vec![blocks::action(
        &mut b.sel,
        "health/access",
        &words::review_access(EN),
        "",
        Handler::Open("follow/store/health".to_owned()),
    )])
}

fn read_caption(status: &wire::FollowStatus, day: &str, store: &str) -> String {
    let template = if super::follow::uncertain(status) {
        words::partial_read(EN)
    } else {
        words::read_from(EN)
    };
    fill(
        &template,
        &[
            ("day", &crate::kit::civil::long_day(EN, day)),
            ("store", store),
        ],
    )
}

fn store_name(door: &dyn Door) -> String {
    if door.reminders_source() {
        words::store_apple(EN)
    } else {
        words::store_connect(EN)
    }
}

fn summary_failed(b: &mut Build<'_>, refused: &str) -> wire::Room {
    room(wire::RoomKind::AppPlace, HEALTH)
        .title(&words::tab_summary(EN))
        .band(health_band(b, HEALTH))
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
        .failed(&mut b.sel, refused, &shared::kit_retry(EN))
        .build()
}

/// Summary's in-place search: the metrics whose names match, then the matching workouts.
fn summary_search(b: &mut Build<'_>, query: &str) -> wire::Room {
    if let Err(sentence) = search_view::load(b.ui, b.door, &["workout", "metric"], query) {
        return summary_failed(b, &sentence);
    }
    let rows = search_view::rows(b, false);
    let content = if rows.is_empty() && !b.ui.search_pending && !b.ui.search_indexing {
        vec![blocks::empty(
            glyph("Search", "app.health"),
            &words::empty_search_title(EN),
            &fill(&words::empty_search_body(EN), &[("term", query)]),
            None,
        )]
    } else {
        rows
    };
    room(wire::RoomKind::AppPlace, HEALTH)
        .title(&words::tab_summary(EN))
        .band(health_band(b, HEALTH))
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
        .ready(content)
        .build()
}

impl RoomScreen for SummaryRoom {
    fn key(&self) -> String {
        HEALTH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let query = b.ui.search_term().trim().to_owned();
        if !query.is_empty() {
            return summary_search(b, &query);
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
            match metric_days(b, &owner, metric, &shift_day(&day, -59), &day) {
                Ok(rows) => {
                    series.insert(metric, rows);
                }
                Err(refused) => return summary_failed(b, &refused.0),
            }
        }
        let status = super::follow::status(b.door, "health").unwrap_or_default();
        let phone_health_enrolled = status.enrolled;
        let store = store_name(b.door);

        let mut blocks_out = Vec::new();
        let first_open = totals.is_empty() && series.values().all(Vec::is_empty) && unconnected(b);
        if first_open {
            let card = connect_card(
                b,
                home_words::first_open_health(EN),
                home_words::first_open_health_connect(EN),
            );
            blocks_out.push(card);
        } else {
            if status.enrolled && super::follow::uncertain(&status) {
                blocks_out.push(review_access(b));
            }
            let mut says_fields = Vec::new();
            for row in &totals {
                if row.origin_id.is_some()
                    && let Some(stated) = row.stated
                    && (row.value - stated).abs() > f64::EPSILON
                {
                    let value_text =
                        fmt_metric_value(units, &row.metric, &row.unit, row.value, None);
                    let stated_text = fmt_metric_value(units, &row.metric, &row.unit, stated, None);
                    says_fields.push(blocks::says_field(
                        &mut b.sel,
                        &format!("says/clear/{}", row.metric),
                        &metric_label(&row.metric),
                        &stated_text,
                        &value_text,
                        Handler::Act(Act::new(
                            "measurement.clear",
                            json!({ "day": day, "metric": row.metric }),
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
            read_caption(&status, &day, &store)
        } else if first_open {
            String::new()
        } else {
            crate::kit::civil::long_day(EN, &day)
        };
        let title = if first_open {
            home_words::app_health(EN)
        } else {
            words::tab_summary(EN)
        };
        let frame = room(wire::RoomKind::AppPlace, HEALTH)
            .title(&title)
            .subtitle(&subtitle)
            .band(health_band(b, HEALTH))
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN));
        frame.ready(blocks_out).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        handle_band_nav(e, tag).unwrap_or_default()
    }
}

/// One metric's whole days from `from` to `to` (inclusive), oldest first; at most 90 days.
fn metric_days(
    b: &mut Build<'_>,
    owner: &str,
    metric: &str,
    from: &str,
    to: &str,
) -> Result<Vec<(String, f64, String)>, super::door::Refused> {
    let answer = b.run(
        &reads::METRIC_TREND,
        &Args::new()
            .text("metric", metric)
            .text("person", owner)
            .day("from_day", from)
            .day("to_day", to),
    )?;
    Ok(answer
        .rows
        .into_iter()
        .map(|row| (row.day, row.value, row.unit))
        .collect())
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
    let mut parts = vec![crate::kit::civil::day_month(
        EN,
        local.get(..10).unwrap_or(&local),
    )];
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
        &workout.type_title,
        &workout.starts,
        workout.offset_min,
    );
    blocks::row(sel, key, &title, tap)
        .meta(&workout_meta(door, units, workout))
        .mark(kind_badge(&workout.type_title))
}

fn latest_workout(b: &mut Build<'_>, units: Units) -> Option<wire::RoomBlock> {
    let workout = b
        .run(&reads::WORKOUTS, &Args::new())
        .ok()?
        .rows
        .into_iter()
        .next()?;
    let row = workout_look(
        b.door,
        &mut b.sel,
        &format!("row/{}", workout.id),
        units,
        &workout,
        Handler::Open(format!("health/workout/{}", workout.id)),
    )
    .chevron()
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
        } else if metric == "sleep_min" {
            words::when_last_night(EN)
        } else if matches!(metric, "steps" | "active_energy_kcal" | "exercise_min") {
            words::when_so_far(EN)
        } else {
            words::when_today(EN)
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
            when: crate::kit::civil::relative_day(EN, day, today),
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

/// The last 30 days against the 30 before, per metric, as a signed percentage.
fn month_change(rows: &[(String, f64, String)], today: &str) -> Option<f64> {
    let (now, _) = mean_between(rows, &shift_day(today, -29), today)?;
    let (before, _) = mean_between(rows, &shift_day(today, -59), &shift_day(today, -30))?;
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
            let change = month_change(series.get(metric)?, today)?;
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
) -> Result<Option<f64>, super::door::Refused> {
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
        .map(|span| span.total / span.days as f64))
}

fn signed(units: Units, metric: &str, unit: &str, diff: f64) -> String {
    let (number, unit_label) = figure_parts(units, metric, unit, diff.abs());
    let sign = if diff >= 0.0 { "+" } else { "\u{2212}" };
    format!("{sign}{number} {unit_label}").trim().to_owned()
}

/// Trends' Weight card: the newest reading, and the span's mean against the span before.
fn weight_trend(
    b: &mut Build<'_>,
    owner: &str,
    units: Units,
    span: TrendSpan,
    today: &str,
) -> Option<wire::RoomHealthMetric> {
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
    let start = midnight(1 - days * 2)?;
    let middle = midnight(1 - days)?;
    let end = midnight(1)?;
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
    let delta = mean(middle, end)
        .zip(mean(start, middle))
        .map(|(now, before)| signed(units, "weight_kg", &latest.unit, now - before));
    Some(wire::RoomHealthMetric {
        selector_id: b
            .sel
            .on("trend/weight_kg", Handler::Open(VITALS.to_owned())),
        a11y_label: format!("{label_words}, {figure} {label}"),
        label: label_words,
        icon: metric_icon("weight_kg").to_owned(),
        value: figure,
        unit: label,
        typical: delta.map(|delta| span.delta(&delta)).unwrap_or_default(),
        wide: true,
        ..Default::default()
    })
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
        let title = if unconnected(b) {
            home_words::app_health(EN)
        } else {
            words::tab_trends(EN)
        };
        let frame = room(wire::RoomKind::AppPlace, TRENDS).title(&title);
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
        for metric in SUMMARY_METRICS {
            let unit = match metric_days(b, &owner, metric, &shift_day(&today, -6), &today) {
                Ok(rows) => rows.first().map(|(_, _, u)| u.clone()),
                Err(_) => continue,
            };
            let Ok(Some(now)) =
                span_mean(b, &owner, metric, &shift_day(&today, -(days - 1)), &today)
            else {
                continue;
            };
            let unit = unit.unwrap_or_else(|| default_unit(metric).to_owned());
            let before = span_mean(
                b,
                &owner,
                metric,
                &shift_day(&today, -(2 * days - 1)),
                &shift_day(&today, -days),
            )
            .ok()
            .flatten();
            let (figure, label) = figure_parts(units, metric, &unit, now);
            let delta = match (metric, before) {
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
            let label_words = metric_label(metric);
            let buckets: Vec<f64> = (0..10)
                .rev()
                .filter_map(|index| {
                    let to = shift_day(&today, -(index * bucket));
                    let from = shift_day(&today, -(index * bucket + bucket - 1));
                    span_mean(b, &owner, metric, &from, &to).ok().flatten()
                })
                .collect();
            let max = buckets.iter().copied().fold(0.0_f64, f64::max);
            cards.push(wire::RoomHealthMetric {
                value_parts: Vec::new(),
                selector_id: b.sel.on(
                    format!("trend/{metric}"),
                    Handler::Open(format!("health/metric/{metric}")),
                ),
                a11y_label: format!("{label_words}, {figure} {label}, {delta}"),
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
                note: String::new(),
                take: None,
                plain_label: false,
            });
        }
        if let Some(weight) = weight_trend(b, &owner, units, span, &today) {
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
            vec![connect_card(
                b,
                home_words::first_open_health_trends(EN),
                home_words::first_open_health_trends_connect(EN),
            )]
        } else if cards.is_empty() {
            vec![
                choice,
                blocks::empty(
                    glyph("BarChart2", "app.health"),
                    &words::trends_empty(EN),
                    "",
                    None,
                ),
            ]
        } else {
            vec![
                choice,
                blocks::prose(&span.compare()),
                blocks::health_metrics(cards),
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

    fn caption(self, today: &str) -> String {
        let first = self.first_day(today);
        if self.months().is_some() {
            format!(
                "{} – {} {}",
                month_short_of(&first),
                month_short_of(today),
                today.get(..4).unwrap_or_default()
            )
        } else {
            days_caption(&first, today)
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

/// "27 Oct – 2 Nov 2026".
fn days_caption(first: &str, last: &str) -> String {
    format!(
        "{} – {} {}",
        crate::kit::civil::short_date(EN, first),
        crate::kit::civil::short_date(EN, last),
        last.get(..4).unwrap_or_default()
    )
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
    tick: String,
    when: String,
}

/// One metric's page: bars against the member's typical (days for a week or a month, each month's
/// daily average for six months or a year), its daily average, best day or month, total and days
/// above typical, then what the figure is.
struct MetricRoom {
    metric: String,
    period: Period,
    readout_point_id: String,
}

impl MetricRoom {
    fn new(metric: &str) -> Self {
        Self {
            metric: metric.to_owned(),
            period: Period::Week,
            readout_point_id: String::new(),
        }
    }
}

impl RoomScreen for MetricRoom {
    fn key(&self) -> String {
        format!("health/metric/{}", self.metric)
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
        let edit_menu = blocks::menu(
            "header/menu",
            vec![blocks::menu_section(
                "",
                vec![blocks::menu_item(
                    &mut b.sel,
                    "menu/edit",
                    &words::summary_edit_action(EN),
                    Handler::Open(format!("health/day/{edit_day}/edit")),
                )],
            )],
            &mut b.sel,
        );
        let frame = room(wire::RoomKind::PushedPage, &self.key())
            .title(&label_words)
            .back(&mut b.sel, &words::tab_summary(EN))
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
        let unit = rows.first().map(|(_, _, u)| u.clone()).unwrap_or_default();
        let typical = reads::typical_range(
            &today,
            &rows
                .iter()
                .map(|(d, v, _)| (d.clone(), *v))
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
                .map(|(period, id)| blocks::option(id, &period.label(), *period == self.period))
                .collect(),
            "range",
        ));

        let mut bars = Vec::new();
        let mut total = 0.0;
        let mut days = 0_i64;
        let caption;
        if let Some(months) = self.period.months() {
            let first = month_first(&today, months - 1).unwrap_or_else(|| today.clone());
            for back in (0..months).rev() {
                let Some(from) = month_first(&today, back) else {
                    continue;
                };
                let to = month_first(&today, back - 1)
                    .map(|next| shift_day(&next, -1))
                    .filter(|last| last.as_str() < today.as_str())
                    .unwrap_or_else(|| today.clone());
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
                let Some(span) = span.filter(|span| span.days > 0) else {
                    continue;
                };
                total += span.total;
                days += span.days;
                let short = month_short_of(&from);
                bars.push(Bar {
                    id: format!("month:{}", from.get(..7).unwrap_or_default()),
                    x: (months - 1 - back) as f64,
                    value: span.total / span.days as f64,
                    unit: unit.clone(),
                    tick: short.chars().next().map(String::from).unwrap_or_default(),
                    x_label: short,
                    when: crate::kit::civil::month_of(EN, &from),
                });
            }
            caption = format!(
                "{} – {} {}",
                month_short_of(&first),
                month_short_of(&today),
                today.get(..4).unwrap_or_default()
            );
        } else {
            let span = if self.period == Period::Month { 30 } else { 7 };
            let first = shift_day(&today, -(span - 1));
            for (day, value, row_unit) in
                rows.iter().filter(|(d, _, _)| d.as_str() >= first.as_str())
            {
                total += value;
                days += 1;
                let x_label = crate::kit::civil::weekday_short(EN, day);
                bars.push(Bar {
                    id: format!("day:{day}"),
                    x: crate::kit::civil::epoch_day_of(day)
                        .zip(crate::kit::civil::epoch_day_of(&first))
                        .map_or(0.0, |(d, f)| (d - f) as f64),
                    value: *value,
                    unit: row_unit.clone(),
                    tick: if self.period == Period::Week {
                        x_label.chars().next().map(String::from).unwrap_or_default()
                    } else {
                        String::new()
                    },
                    x_label,
                    when: crate::kit::civil::short_day(EN, day),
                });
            }
            caption = days_caption(&first, &today);
        }

        let mut content = vec![range_choice];
        if bars.is_empty() {
            content.push(blocks::empty(
                glyph(metric_icon(&metric), "app.health"),
                &words::period_empty_title(EN),
                &caption,
                None,
            ));
            return frame.ready(content).build();
        }
        let average = total / days as f64;
        let (figure, figure_unit) = figure_parts(units, &metric, &unit, average);
        let versus = typical.map(|range| {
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
            label: if metric == "sleep_min" {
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
            x_ticks: bars
                .iter()
                .filter(|bar| !bar.tick.is_empty())
                .map(|bar| wire::RoomChartTick {
                    at: bar.x,
                    label: bar.tick.clone(),
                })
                .collect(),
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

        let by_month = self.period.months().is_some();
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
        if matches!(
            metric.as_str(),
            "steps" | "active_energy_kcal" | "exercise_min"
        ) {
            facts.push(blocks::fact(
                &words::fact_total(EN),
                &fmt_metric_value(units, &metric, &unit, total, None),
                wire::RoomFactKind::Text,
            ));
        }
        if let (Some(range), false) = (typical, by_month) {
            let above = bars.iter().filter(|bar| bar.value > range.upper).count();
            facts.push(blocks::fact(
                &words::fact_days_above(EN),
                &fill(
                    &words::days_above_value(EN),
                    &[("n", &above.to_string()), ("m", &bars.len().to_string())],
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
                .block(blocks::prose(&fill(
                    &about,
                    &[("store", &store_name(b.door))],
                )))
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
        "sleep_min" => words::day_field_sleep(EN),
        "active_energy_kcal" => words::day_field_energy(EN),
        "exercise_min" => words::day_field_exercise(EN),
        "resting_hr_bpm" => words::day_field_resting_hr(EN),
        other => metric_label(other),
    }
}

struct DayFiguresForm {
    day: String,
    loaded: bool,
    initial: Map<String, Value>,
    touched: BTreeSet<String>,
}

impl DayFiguresForm {
    fn new(day: String) -> Self {
        Self {
            day,
            loaded: false,
            initial: Map::new(),
            touched: BTreeSet::new(),
        }
    }
}

impl RoomScreen for DayFiguresForm {
    fn key(&self) -> String {
        format!("health/day/{}/edit", self.day)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Ok(owner) = owner_id(b)
                && let Ok(ans) = b.run(
                    &reads::DAY_TOTALS,
                    &Args::new().text("person", &owner).day("day", &self.day),
                )
            {
                for row in ans.rows {
                    let s = fmt_num(row.value);
                    b.ui.fields.get_or(&row.metric, &s);
                    self.initial.insert(row.metric, Value::String(s));
                }
            }
            self.loaded = true;
        }
        let mut fields_out = Vec::new();
        for code in SUMMARY_METRICS {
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
            .title(&words::day_figures_title(EN))
            .subtitle(&crate::kit::civil::long_day(EN, &self.day))
            .ready(vec![form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if matches!(input, Input::Text(_)) {
            self.touched.insert(tag.to_owned());
            return Outcome::default();
        }
        if tag != "day:save" {
            return Outcome::default();
        }
        // S5/N3: submit ONLY metrics whose field changed so untouched figures never become overrides.
        let mut submitted = 0usize;
        for code in SUMMARY_METRICS {
            let current =
                e.ui.fields
                    .value(code)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
            let initial = self
                .initial
                .get(code)
                .and_then(Value::as_str)
                .unwrap_or_default();
            if current == initial {
                continue;
            }
            if current.is_empty() {
                if let Err(refused) = e.door.act(&Act::new(
                    "measurement.clear",
                    json!({ "day": self.day, "metric": code }),
                )) {
                    return Outcome::refuse(&refused.0);
                }
                submitted += 1;
                continue;
            }
            let Ok(value) = current.parse::<f64>() else {
                return Outcome::refuse(&words::invalid_number(EN));
            };
            if value < 0.0 || !value.is_finite() {
                return Outcome::refuse(&words::invalid_number(EN));
            }
            if let Err(refused) = e.door.act(&Act::new(
                "measurement.log",
                json!({ "day": self.day, "metric": code, "value": value }),
            )) {
                return Outcome::refuse(&refused.0);
            }
            submitted += 1;
        }
        if submitted == 0 {
            return Outcome::say(&words::day_figures_nothing(EN));
        }
        Outcome::pop()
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
    if ids.is_empty() {
        return Vec::new();
    }
    let mut trash = blocks::menu_item(
        sel,
        "selection/trash",
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": ids }))),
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
            Handler::Act(Act::new(
                if unstar {
                    "flag.clear/starred"
                } else {
                    "flag.set/starred"
                },
                json!({ "flag": "starred", "ids": ids }),
            )),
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
                content.push(blocks::empty(
                    glyph("Search", "app.health"),
                    &words::empty_search_title(EN),
                    &fill(&words::empty_search_body(EN), &[("term", &query)]),
                    None,
                ));
            }
            let ids: Vec<String> =
                b.ui.search_hits()
                    .iter()
                    .map(|target| target.id.clone())
                    .collect();
            b.ui.list(ids);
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
        let page = match b.reload(&reads::WORKOUTS, &Args::new(), self.page_size()) {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, WORKOUTS)
                    .title(&words::workouts_title(EN))
                    .band(health_band(b, WORKOUTS))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        b.ui.list(page.rows.iter().map(|workout| workout.id.clone()));
        let selecting = b.ui.selecting();
        let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
        let unstar = !picked.is_empty()
            && page
                .rows
                .iter()
                .filter(|workout| picked.contains(&workout.id))
                .all(|workout| workout.starred_at.is_some());
        let mut blocks_out = if page.rows.is_empty() {
            if unconnected(b) {
                vec![connect_card(
                    b,
                    home_words::first_open_health_workouts(EN),
                    home_words::first_open_health_workouts_connect(EN),
                )]
            } else {
                vec![blocks::empty(
                    glyph("Activity", "app.health"),
                    &words::workouts_empty_title(EN),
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
            let rows: Vec<wire::RoomBlock> = page
                .rows
                .iter()
                .map(|w| {
                    let id = &w.id;
                    let starred = w.starred_at.is_some();
                    let star_act = if starred {
                        Act::new(
                            "flag.clear/starred",
                            json!({ "flag": "starred", "ids": [id] }),
                        )
                    } else {
                        Act::new(
                            "flag.set/starred",
                            json!({ "flag": "starred", "ids": [id] }),
                        )
                    };
                    let mut trash_item = blocks::menu_item(
                        &mut b.sel,
                        &format!("row/{id}/menu/trash"),
                        &shared::trash_move(EN),
                        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
                    );
                    trash_item.destructive = true;
                    let mut menu_items = vec![
                        blocks::menu_item(
                            &mut b.sel,
                            &format!("row/{id}/menu/open"),
                            &shared::kit_open(EN),
                            Handler::Open(format!("health/workout/{id}")),
                        ),
                        blocks::menu_item(
                            &mut b.sel,
                            &format!("row/{id}/menu/edit"),
                            &words::workout_menu_edit(EN),
                            Handler::Open(format!("health/workout/{id}/edit")),
                        ),
                        blocks::menu_item(
                            &mut b.sel,
                            &format!("row/{id}/menu/star"),
                            &if starred {
                                words::workout_menu_unstar(EN)
                            } else {
                                words::workout_menu_star(EN)
                            },
                            Handler::Act(star_act),
                        ),
                    ];
                    if super::organize::can_organize("workout") {
                        menu_items.push(blocks::menu_item(
                            &mut b.sel,
                            &format!("row/{id}/menu/organize"),
                            &shared::organize(EN),
                            Handler::Open(super::organize::route(std::slice::from_ref(id))),
                        ));
                        menu_items.extend(super::organize::move_item(
                            &mut b.sel,
                            &format!("row/{id}/menu/move"),
                            "workout",
                            std::slice::from_ref(id),
                        ));
                    }
                    if !selecting {
                        menu_items.push(blocks::menu_item(
                            &mut b.sel,
                            &format!("row/{id}/menu/select"),
                            &shared::menu_select(EN),
                            Handler::SelectWith(id.clone()),
                        ));
                        menu_items.push(trash_item);
                    }
                    let menu = blocks::menu(
                        &format!("row/{id}/menu"),
                        vec![blocks::menu_section("", menu_items)],
                        &mut b.sel,
                    );
                    let tap = if selecting {
                        Handler::Pick(id.clone())
                    } else {
                        Handler::Open(format!("health/workout/{id}"))
                    };
                    let mut row =
                        workout_look(b.door, &mut b.sel, &format!("row/{id}"), units, w, tap);
                    if !selecting {
                        row = row.chevron();
                    }
                    if selecting {
                        row = row.picking(b.ui.is_picked(id));
                    } else {
                        row = row.menu(menu).swipe(
                            &mut b.sel,
                            &format!("row/{id}/swipe"),
                            &shared::trash_move(EN),
                            Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
                        );
                    }
                    row.into_block()
                })
                .collect();
            let mut section =
                blocks::section(&mut b.sel, "section/workouts", &words::workouts_title(EN))
                    .blocks(rows);
            if page.next.is_some() {
                section = section.next_page(&mut b.sel, "section/workouts/next");
            }
            vec![section.into_block()]
        };

        let selection = workout_selection_actions(&mut b.sel, &picked, Some(unstar));
        let selected_count = shared::selected_count(EN, picked.len() as u64);
        let status = super::follow::status(b.door, "health").unwrap_or_default();
        if status.enrolled && super::follow::uncertain(&status) {
            blocks_out.insert(0, review_access(b));
        }
        let subtitle = if status.enrolled {
            read_caption(&status, &b.door.today(), &store_name(b.door))
        } else {
            String::new()
        };
        let bare = unconnected(b);
        let title = if bare {
            home_words::app_health(EN)
        } else {
            words::workouts_title(EN)
        };
        let frame = room(wire::RoomKind::AppPlace, WORKOUTS)
            .title(&title)
            .subtitle(&subtitle);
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
        let frame = if bare || selecting || page.rows.is_empty() {
            frame
        } else {
            let menu = blocks::menu("filter/menu", Vec::new(), &mut b.sel);
            frame.filter_select(&mut b.sel, menu, Vec::new(), b.ui)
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
    let lower = kind.to_lowercase();
    let hue = if ["walk", "hike", "swim"]
        .iter()
        .any(|word| lower.contains(word))
    {
        "blue"
    } else {
        "health"
    };
    blocks::initials_mark(&kind.to_uppercase(), hue, false)
}

fn kind_mark(kind: &str) -> &'static str {
    let lower = kind.to_lowercase();
    if lower.contains("run") || lower.contains("jog") {
        "Gym"
    } else if lower.contains("walk") || lower.contains("hike") {
        "Footprints"
    } else {
        "Activity"
    }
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
    let kind = reader
        .run(
            &centraid_domain::apps::entity::META_BY_ID,
            &Args::new().text("id", &found.type_id),
        )
        .ok()?
        .rows
        .into_iter()
        .next()?
        .title;
    Some(workout_name(
        door,
        &found.title,
        &kind,
        &found.starts,
        found.offset_min,
    ))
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
                "",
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
        let detail = match b.run(&reads::WORKOUT_BY_ID, &Args::new().text("id", &self.id)) {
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
        let type_title = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &detail.type_id),
            )
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.title)
            .unwrap_or_else(|| detail.type_id.clone());
        let title = workout_name(
            b.door,
            &detail.title,
            &type_title,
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
            format!("{}, {from}", crate::kit::civil::day_month(EN, &start_day))
        } else {
            fill(
                &words::workout_span(EN),
                &[
                    ("day", &crate::kit::civil::day_month(EN, &start_day)),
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

        let mut kind_chip = blocks::chip(&type_title, wire::RoomTone::Accent);
        kind_chip.icon = kind_mark(&type_title).to_owned();
        let mut blocks_out = vec![
            blocks::hero(&title)
                .leading()
                .chip(kind_chip)
                .line(&when)
                .block(),
        ];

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
                    Handler::Act(Act::new(
                        "follow.take_stated",
                        json!({ "id": self.id, "fields": ["distance_m"] }),
                    )),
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
        if let Some(device) = detail.recorded_by.as_deref().filter(|s| !s.is_empty()) {
            blocks_out.push(blocks::prose(&fill(
                &words::workout_recorded_line(EN),
                &[("device", device), ("store", &store)],
            )));
        }
        if let Some(notes) = detail.notes.as_deref().filter(|s| !s.is_empty()) {
            blocks_out.push(blocks::prose(notes));
        }

        let attachment_rows = b
            .run(
                &entity_reads::ATTACHMENTS,
                &Args::new().text("id", &self.id),
            )
            .map(|answer| answer.rows)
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

        if let Ok(rev) = b.run(
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &self.id),
        ) && let Some(head) = rev.rows.first()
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

        let starred = detail.starred_at.is_some();
        let star_act = if starred {
            Act::new(
                "flag.clear/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        } else {
            Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": [self.id] }),
            )
        };
        let mut trash = blocks::iconed_item(
            blocks::menu_item(
                &mut b.sel,
                "menu/trash",
                &shared::trash_move(EN),
                Handler::Act(Act::new("entity.trash", json!({ "ids": [self.id] })).then_back()),
            ),
            "Trash",
        );
        trash.destructive = true;
        let menu = blocks::menu(
            "header/menu",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::iconed_item(
                        blocks::menu_item(
                            &mut b.sel,
                            "menu/share",
                            &words::workout_share(EN),
                            Handler::Tag("share".to_owned()),
                        ),
                        "Share",
                    ),
                    blocks::iconed_item(
                        blocks::menu_item(
                            &mut b.sel,
                            "menu/star",
                            &if starred {
                                words::workout_menu_unstar(EN)
                            } else {
                                words::workout_menu_star(EN)
                            },
                            Handler::Act(star_act),
                        ),
                        "Star",
                    ),
                    super::link_picker::menu_item(&mut b.sel, "menu", &self.id),
                    trash,
                ],
            )],
            &mut b.sel,
        );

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
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        match tag {
            "share" => self.share(e),
            _ => Outcome::default(),
        }
    }
}

impl WorkoutDetailRoom {
    fn share(&self, e: &mut Event<'_>) -> Outcome {
        let Ok(reader) = e.door.reader() else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        let Some(detail) = reader
            .run(&reads::WORKOUT_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
        else {
            return Outcome::refuse(&words::workout_gone(EN));
        };
        let kind = reader
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &detail.type_id),
            )
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .map(|meta| meta.title)
            .unwrap_or_default();
        let title = workout_name(
            e.door,
            &detail.title,
            &kind,
            &detail.starts,
            detail.offset_min,
        );
        let day = e
            .door
            .wall_time(&detail.starts)
            .unwrap_or_else(|| detail.starts.clone());
        let day = day.get(..10).unwrap_or(&day);
        let mut lines = vec![format!(
            "{} {}",
            crate::kit::civil::day_month(EN, day),
            day.get(..4).unwrap_or_default()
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
}

struct WorkoutForm {
    id: Option<String>,
    loaded: bool,
    drafted: bool,
    dirty: bool,
    expected_rev: Option<i64>,
    selected_type: String,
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
            selected_type: "run".to_owned(),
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
            selected_type: "run".to_owned(),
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
                "type": self.selected_type,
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
                let kind_title = kinds.iter().find(|k| k.id == w.type_id).map(|k| {
                    self.selected_type.clone_from(&k.key);
                    k.title.clone()
                });
                let name = workout_name(
                    b.door,
                    &w.title,
                    kind_title.as_deref().unwrap_or(&w.title),
                    &w.starts,
                    w.offset_min,
                );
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
                if let Some(t) = fields.get("type").and_then(Value::as_str) {
                    self.selected_type = t.to_owned();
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
                let default_start = format!("{}T07:00", b.door.today());
                b.ui.fields.get_or("starts", &default_start);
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
            .map(|k| blocks::option(&k.key, &k.title, k.key == self.selected_type))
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
                let display = crate::kit::civil::editor_instant(&starts, None, b.door.time_zone())
                    .map_or_else(|| starts.clone(), |at| super::said::moment(EN, b.door, &at));
                form::moment(
                    &mut b.sel,
                    b.door.hour_cycle(),
                    "starts",
                    &words::workout_starts_label(EN),
                    wire::RoomMoment {
                        kind: wire::RoomMomentKind::DayTime as i32,
                        value: starts,
                        display,
                        ..wire::RoomMoment::default()
                    },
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
        let form_block = form::form(form_fields, Vec::new(), Save::Explicit(save));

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
                self.selected_type = key.clone();
                self.dirty = true;
                self.save_draft(e);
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
        if tag == "workout:cancel" {
            self.clear_draft(e.door);
            return Outcome::pop();
        }
        if tag != "workout:save" {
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
        let mut obj = Map::new();
        obj.insert("type".to_owned(), Value::String(self.selected_type.clone()));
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
        let dur_str =
            e.ui.fields
                .value("duration")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if changed("duration", &dur_str) {
            if !dur_str.is_empty() {
                let Ok(mins) = dur_str.parse::<i64>() else {
                    return Outcome::refuse(&words::invalid_number(EN));
                };
                if mins > 0 {
                    let Some(seconds) = mins.checked_mul(60) else {
                        return Outcome::refuse(&words::invalid_number(EN));
                    };
                    obj.insert("moving_s".to_owned(), json!(seconds));
                } else if self.id.is_some() {
                    obj.insert("moving_s".to_owned(), Value::Null);
                }
            } else if self.id.is_some() {
                obj.insert("moving_s".to_owned(), Value::Null);
            }
        }
        let dist_str =
            e.ui.fields
                .value("distance")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if changed("distance", &dist_str) {
            if !dist_str.is_empty() {
                let Ok(v) = dist_str.parse::<f64>() else {
                    return Outcome::refuse(&words::invalid_number(EN));
                };
                if !v.is_finite() {
                    return Outcome::refuse(&words::invalid_number(EN));
                }
                let metres = match units {
                    Units::Metric => v * 1_000.0,
                    Units::Imperial => v * 1_609.344,
                };
                if !metres.is_finite() {
                    return Outcome::refuse(&words::invalid_number(EN));
                }
                obj.insert("distance_m".to_owned(), json!(metres));
            } else if self.id.is_some() {
                obj.insert("distance_m".to_owned(), Value::Null);
            }
        }
        let energy_str =
            e.ui.fields
                .value("energy")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if changed("energy", &energy_str) {
            if !energy_str.is_empty() {
                let Ok(v) = energy_str.parse::<f64>() else {
                    return Outcome::refuse(&words::invalid_number(EN));
                };
                if !v.is_finite() {
                    return Outcome::refuse(&words::invalid_number(EN));
                }
                obj.insert("energy_kcal".to_owned(), json!(v));
            } else if self.id.is_some() {
                obj.insert("energy_kcal".to_owned(), Value::Null);
            }
        }
        let hr_str =
            e.ui.fields
                .value("heart")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if changed("heart", &hr_str) {
            if !hr_str.is_empty() {
                let Ok(v) = hr_str.parse::<i64>() else {
                    return Outcome::refuse(&words::invalid_number(EN));
                };
                obj.insert("heart_bpm".to_owned(), json!(v));
            } else if self.id.is_some() {
                obj.insert("heart_bpm".to_owned(), Value::Null);
            }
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
            Act::new("workout.log", Value::Object(obj))
        };
        match e.door.act(&act) {
            Ok(done) => {
                self.clear_draft(e.door);
                Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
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
                return room(wire::RoomKind::AppPlace, &self.key())
                    .title(&words::vitals_title(EN))
                    .band(health_band(b, VITALS))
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
                return room(wire::RoomKind::AppPlace, &self.key())
                    .title(&words::vitals_title(EN))
                    .band(health_band(b, VITALS))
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
        if page.rows.is_empty() {
            blocks_out.push(blocks::empty(
                glyph("Activity", "app.health"),
                &words::vitals_empty_title(EN),
                &words::vitals_empty_body(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "empty/reading",
                    &words::reading_add(EN),
                    "Plus",
                    Handler::Open(NEW_READING.to_owned()),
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
                glyph("Activity", "app.health"),
                &words::period_empty_title(EN),
                &period.caption(&today),
                None,
            ));
        }
        if !shown.is_empty() {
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
                    let day = crate::kit::civil::short_date(EN, &b.door.local_day(&r.at));
                    wire::RoomChartPoint {
                        id: format!("reading:{}", r.id),
                        x,
                        y: r.value,
                        y_low: r.value2.unwrap_or(0.0),
                        y_high: if r.value2.is_some() { r.value } else { 0.0 },
                        a11y_label: format!("{day}: {formatted}"),
                        x_label: day,
                        y_label: formatted,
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
                    mark: wire::RoomChartMark::Point as i32,
                    stack: String::new(),
                    points: points.clone(),
                }],
                x_ticks: if points.len() > 1 {
                    [points.first(), points.last()]
                        .into_iter()
                        .flatten()
                        .map(|p| wire::RoomChartTick {
                            at: p.x,
                            label: p.x_label.clone(),
                        })
                        .collect()
                } else {
                    Vec::new()
                },
                y_ticks: Vec::new(),
                rules: Vec::new(),
                readout_point_id: if points.iter().any(|p| p.id == self.readout_point_id) {
                    self.readout_point_id.clone()
                } else {
                    points.last().map(|p| p.id.clone()).unwrap_or_default()
                },
                empty_sentence: fill(&words::vitals_chart_empty(EN), &[("metric", &mlabel)]),
                bare: false,
                compact: false,
            }));
            let rows: Vec<wire::RoomBlock> = shown
                .iter()
                .map(|r| {
                    let formatted = fmt_metric_value(units, &r.metric, &r.unit, r.value, r.value2);
                    let day = crate::kit::civil::short_date(EN, &b.door.local_day(&r.at));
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

        room(wire::RoomKind::AppPlace, &self.key())
            .title(&words::vitals_title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::reading_add(EN),
                Handler::Open(NEW_READING.to_owned()),
            )
            .band(health_band(b, VITALS))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_band_nav(e, tag) {
            return outcome;
        }
        match tag {
            "vital:pick" => {
                if let Input::Option(code) = input {
                    self.selected_metric = Some(code.clone());
                    self.loaded = 0;
                    self.readout_point_id.clear();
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
    id: Option<String>,
    metric: String,
    loaded: bool,
    dirty: bool,
    expected_rev: Option<i64>,
    original_value: Option<String>,
    original_at: Option<String>,
    drafted: bool,
}

impl ReadingForm {
    fn new_reading() -> Self {
        Self {
            id: None,
            metric: "weight_kg".to_owned(),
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
            None => NEW_READING.to_owned(),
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
                {
                    if let Some(metric) = fields.get("metric").and_then(Value::as_str)
                        && VITAL_METRICS.contains(&metric)
                    {
                        self.metric = metric.to_owned();
                    }
                    for name in ["value", "value2", "at", "context"] {
                        if let Some(value) = fields.get(name).and_then(Value::as_str) {
                            b.ui.fields.get_or(name, value);
                        }
                    }
                    self.drafted = true;
                    restored = true;
                }
                if !restored {
                    let now_iso = centraid_vault::clock::format_iso_ms(b.door.now_ms());
                    let now =
                        crate::kit::civil::editor_wall(&now_iso, "zoned", None, b.door.time_zone())
                            .unwrap_or(now_iso);
                    b.ui.fields.get_or("at", &now);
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
            let display = crate::kit::civil::editor_instant(&at, None, b.door.time_zone())
                .map_or_else(
                    || at.clone(),
                    |instant| super::said::moment(EN, b.door, &instant),
                );
            form::moment(
                &mut b.sel,
                b.door.hour_cycle(),
                "at",
                &words::reading_at_label(EN),
                wire::RoomMoment {
                    kind: wire::RoomMomentKind::DayTime as i32,
                    value: at,
                    display,
                    ..wire::RoomMoment::default()
                },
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
        blocks_out.push(form::form(form_fields, Vec::new(), Save::Explicit(save)));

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
                self.dirty = true;
                self.save_draft(e);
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
        if tag != "reading:save" {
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
        let mut stored_val = None;
        if value_changed {
            let Ok(parsed_val) = raw_val.parse::<f64>() else {
                return Outcome::refuse(&words::invalid_number(EN));
            };
            if !parsed_val.is_finite() {
                return Outcome::refuse(&words::invalid_number(EN));
            }
            let converted = match (units, self.metric.as_str()) {
                (Units::Imperial, "weight_kg") => parsed_val / 2.204_622_621_8,
                (Units::Imperial, "body_temp_c") => (parsed_val - 32.0) * 5.0 / 9.0,
                _ => parsed_val,
            };
            if !converted.is_finite() {
                return Outcome::refuse(&words::invalid_number(EN));
            }
            stored_val = Some(converted);
        }
        let at =
            e.ui.fields
                .value("at")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let typed = self.original_at.as_ref() != Some(&at);
        let at = crate::kit::civil::editor_instant(&at, None, e.door.time_zone()).unwrap_or(at);
        let mut obj = Map::new();
        if typed && let Some(offset) = e.door.offset_min(&at) {
            obj.insert("offset_min".to_owned(), json!(offset));
        }
        obj.insert("at".to_owned(), Value::String(at));
        if let Some(value) = stored_val {
            obj.insert("value".to_owned(), json!(value));
        }
        if self.metric == "blood_pressure" {
            let raw_v2 =
                e.ui.fields
                    .value("value2")
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
            let Ok(v2) = raw_v2.parse::<f64>() else {
                return Outcome::refuse(&words::reading_bp_needs_both(EN));
            };
            if !v2.is_finite() {
                return Outcome::refuse(&words::invalid_number(EN));
            }
            obj.insert("value2".to_owned(), json!(v2));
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
            Act::new("reading.edit", Value::Object(obj))
        } else {
            obj.insert("metric".to_owned(), Value::String(self.metric.clone()));
            Act::new("reading.add", Value::Object(obj))
        };
        match e.door.act(&act) {
            Ok(_) => {
                self.clear_draft(e.door);
                Outcome::pop()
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
        let kinds = match b.run(&reads::WORKOUT_KINDS, &Args::new()) {
            Ok(ans) => ans.rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, KINDS)
                    .title(&words::kinds_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let blocks_out = if kinds.is_empty() {
            vec![blocks::empty(
                glyph("Activity", "app.health"),
                &words::kinds_empty_title(EN),
                &words::kinds_empty_body(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = kinds
                .iter()
                .map(|k| {
                    let count = b
                        .run(
                            &reads::WORKOUT_COUNT_BY_TYPE,
                            &Args::new().text("type_id", &k.id),
                        )
                        .ok()
                        .and_then(|a| a.rows.into_iter().next())
                        .unwrap_or(0);
                    let meta = words::kind_workouts(EN, u64::try_from(count).unwrap_or(0));
                    let menu = blocks::menu(
                        &format!("kind/{}/menu", k.id),
                        vec![blocks::menu_section(
                            "",
                            vec![
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("kind/{}/rename", k.id),
                                    &words::kind_rename(EN),
                                    Handler::Open(format!("health/kind/{}/rename", k.id)),
                                ),
                                blocks::menu_item(
                                    &mut b.sel,
                                    &format!("kind/{}/merge", k.id),
                                    &words::kind_merge(EN),
                                    Handler::Open(format!("health/kind/{}/merge", k.id)),
                                ),
                            ],
                        )],
                        &mut b.sel,
                    );
                    blocks::row(
                        &mut b.sel,
                        &format!("kind/{}", k.id),
                        &k.title,
                        Handler::Open(format!("health/kind/{}/rename", k.id)),
                    )
                    .meta(&meta)
                    .menu(menu)
                    .into_block()
                })
                .collect();
            vec![
                blocks::section(&mut b.sel, "section/kinds", &words::kinds_title(EN))
                    .blocks(rows)
                    .into_block(),
            ]
        };

        room(wire::RoomKind::PushedPage, KINDS)
            .title(&words::kinds_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }
}

struct WorkoutKindRenameForm {
    id: String,
    loaded: bool,
    original: String,
}

impl WorkoutKindRenameForm {
    fn new(id: String) -> Self {
        Self {
            id,
            loaded: false,
            original: String::new(),
        }
    }
}

impl RoomScreen for WorkoutKindRenameForm {
    fn key(&self) -> String {
        format!("health/kind/{}/rename", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            if let Ok(ans) = b.run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                && let Some(meta) = ans.rows.into_iter().next()
            {
                b.ui.fields.get_or("name", &meta.title);
                self.original = meta.title;
            }
            self.loaded = true;
        }
        let field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::kind_name_label(EN),
            wire::RoomTextKind::Line,
            "",
            40,
        )
        .build();
        let dirty = b.ui.fields.value("name").unwrap_or("") != self.original;
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("kind:rename".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty,
                drafted: false,
            },
        );
        let form_block = form::form(vec![field], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::kind_rename_title(EN))
            .ready(vec![form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "kind:rename" {
            return Outcome::default();
        }
        let name =
            e.ui.fields
                .value("name")
                .unwrap_or_default()
                .trim()
                .to_owned();
        if name.is_empty() {
            return Outcome::refuse(&shared::write_refused(EN));
        }
        match e.door.act(&Act::new(
            "entity.retitle",
            json!({ "id": self.id, "title": name }),
        )) {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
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
                    Handler::Open(format!("health/kind/{}/merge/{}", self.id, k.id)),
                )
                .into_block()
            })
            .collect();
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::kind_merge_pick_title(EN))
            .back(&mut b.sel, &words::kinds_title(EN))
            .ready(vec![
                blocks::section(
                    &mut b.sel,
                    "section/targets",
                    &words::kind_merge_pick_title(EN),
                )
                .blocks(rows)
                .into_block(),
            ])
            .build()
    }
}

struct WorkoutKindMergeConfirm {
    from: String,
    into: String,
}

impl RoomScreen for WorkoutKindMergeConfirm {
    fn key(&self) -> String {
        format!("health/kind/{}/merge/{}", self.from, self.into)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_title = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &self.from),
            )
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.title)
            .unwrap_or_else(|| self.from.clone());
        let into_title = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &self.into),
            )
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|m| m.title)
            .unwrap_or_else(|| self.into.clone());
        let body = fill(
            &words::kind_merge_body(EN),
            &[("from", &from_title), ("into", &into_title)],
        );
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &words::kind_merge_title(EN),
                body: &body,
                warning: "",
                confirm_label: &words::kind_merge_confirm(EN),
                confirm: Handler::Tag("kind:merge".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::kind_merge_title(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "kind:merge" {
            return Outcome::default();
        }
        match e.door.act(&Act::new(
            "concept.merge",
            json!({ "from": self.from, "into": self.into }),
        )) {
            Ok(_) => Outcome::replace(KINDS),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[derive(Default)]
struct HealthTrash {
    loaded: usize,
}

impl HealthTrash {
    fn page_size(&self) -> usize {
        if self.loaded == 0 { 50 } else { self.loaded }
    }
}

impl RoomScreen for HealthTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = match b.reload(&reads::TRASH, &Args::new(), self.page_size()) {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let blocks_out = if page.rows.is_empty() {
            vec![blocks::empty(
                glyph("Trash", ""),
                &shared::trash_empty_headline(EN),
                &shared::trash_empty_state_body(EN),
                None,
            )]
        } else {
            let units = member_units(b.door);
            let rows: Vec<wire::RoomTrashRow> = page
                .rows
                .iter()
                .map(|item| {
                    let reading = (item.kind == "reading")
                        .then(|| {
                            b.run(&reads::TRASHED_READING, &Args::new().text("id", &item.id))
                                .ok()?
                                .rows
                                .into_iter()
                                .next()
                        })
                        .flatten();
                    let named = match &reading {
                        Some(reading) => Some(format!(
                            "{} · {}",
                            metric_label(&reading.metric),
                            fmt_metric_value(
                                units,
                                &reading.metric,
                                &reading.unit,
                                reading.value,
                                reading.value2
                            )
                        )),
                        None => (item.kind == "workout")
                            .then(|| name_of(b.door, &item.id))
                            .flatten(),
                    };
                    let title = named.unwrap_or_else(|| {
                        if item.kind == "reading" {
                            shared::trash_bare_reading(EN)
                        } else if item.title.is_empty() {
                            shared::trash_untitled(EN)
                        } else {
                            item.title.clone()
                        }
                    });
                    let meta = super::said::trash_line(EN, b.door, &item.purge_at);
                    let mut drawn = blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", item.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [item.id] }))),
                        Handler::Open(format!("health/trash/purge/{}/{}", item.id, item.kind)),
                    );
                    if let Some(reading) = &reading {
                        let symbol = metric_icon(&reading.metric);
                        drawn.mark = Some(blocks::glyph_mark(symbol, "health"));
                    }
                    drawn
                })
                .collect();
            let empty_action = Some(blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("health/trash/empty".to_owned()),
            ));
            let mut trash = blocks::trash(blocks::glyph("Gym", "health"), rows, empty_action);
            if page.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/next", "trash");
            }
            vec![blocks::trash_block(trash)]
        };
        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

struct PurgeConfirm {
    id: String,
    kind: String,
}

impl RoomScreen for PurgeConfirm {
    fn key(&self) -> String {
        format!("health/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let noun = match self.kind.as_str() {
            "reading" => shared::trash_noun_reading(EN),
            "workout" => shared::trash_noun_workout(EN),
            _ => shared::trash_noun_item(EN),
        };
        let title = fill(&shared::trash_purge_title(EN), &[("noun", &noun)]);
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &words::trash_purge_body(EN),
                warning: "",
                confirm_label: &shared::trash_purge(EN),
                confirm: Handler::Tag("purge:confirm".to_owned()),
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
        if tag != "purge:confirm" {
            return Outcome::default();
        }
        match e
            .door
            .act(&Act::new("entity.purge", json!({ "id": self.id })))
        {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct EmptyTrashConfirm;

impl RoomScreen for EmptyTrashConfirm {
    fn key(&self) -> String {
        "health/trash/empty".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::trash_empty_title(EN),
                body: &shared::trash_empty_body(EN),
                warning: "",
                confirm_label: &shared::trash_empty_action(EN),
                confirm: Handler::Tag("empty:confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_empty_title(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "empty:confirm" {
            return Outcome::default();
        }
        match e.door.act(&Act::new(
            "entity.empty_trash",
            json!({ "kind": "workout", "with_kind": "reading" }),
        )) {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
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
