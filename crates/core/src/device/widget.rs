//! THE WIDGET SNAPSHOT (app-plane §10, D6): what the Today widget draws, written to the device
//! store as `widget.today` (`{"v":1,…}`) on every commit that can change it. The widget extension
//! reads the file and draws it; it opens nothing, and a tap goes to `centraid://open/<kind>/<id>`.
//! A trash or a purge of an item changes the next snapshot at once.
//!
//! Today is the member's own day in their zone: events that start, or run through it, including
//! read-time recurrence projection, and tasks due or scheduled on it.

use std::collections::BTreeSet;

use centraid_vault::rusqlite::Connection;
use centraid_vault::time::zone::FireZone;
use serde_json::{Value, json};

use centraid_domain::apps::{calendar, reminders};
use centraid_domain::read::{Args, door::run_on};

use super::open_url;
use crate::error::{CoreError, Result};

pub const KEY: &str = "widget.today";
pub const HEALTH_KEY: &str = "widget.health";
pub const MOST: usize = 3;
/// Today carries more than it draws: Up next picks what is still ahead when it draws.
pub const MOST_TODAY: usize = 6;

#[must_use]
pub fn watches_health(table: &str) -> bool {
    matches!(
        table,
        "measurement" | "workout" | "reading" | "entity" | "vault"
    )
}

/// The finished words the snapshot carries.
pub trait Words {
    fn title(&self) -> String;
    /// "Nothing today".
    fn empty(&self) -> String;
    /// A neutral sentence shown instead of yesterday's snapshot after local midnight.
    fn stale_sentence(&self) -> String;
    /// "3 events · 2 tasks".
    fn counts(&self, events: u64, tasks: u64) -> String;
    fn reminders(&self, count: u64) -> String;
    /// "2 overdue".
    fn overdue(&self, count: u64) -> String;
    /// "1 starred".
    fn starred(&self, count: u64) -> String;
    /// Health is connected, but no steps have been recorded on the current day.
    fn health_nothing_yet(&self) -> String;
    /// Up next, once today's last item has started: "Nothing else today".
    fn nothing_else(&self) -> String;
    /// The label over tomorrow's lines.
    fn tomorrow(&self) -> String;
    /// A line's time as the member reads it: the wall clock `HH:MM` (`9:00 AM` when `twelve`, the
    /// phone's 12-hour setting), or "All day" for `None`.
    fn time(&self, hhmm: Option<&str>, twelve: bool) -> String;
}

pub(crate) fn day_parts(zone: &FireZone, now_ms: i64) -> (String, i64, i64) {
    let wall = zone.zoned_parts(now_ms);
    let day = format!("{:04}-{:02}-{:02}", wall.year, wall.month, wall.day);
    let start = centraid_vault::time::zone::WallTime {
        hour: 0,
        minute: 0,
        second: 0,
        millisecond: 0,
        ..wall
    };
    let from = centraid_vault::time::recurrence::parse_instant_ms(
        &zone.resolve_wall_time_forward(start).instant,
    )
    .unwrap_or(now_ms);
    let next_day = centraid_domain::civil::shift_day(&day, 1).unwrap_or_else(|| day.clone());
    let to = centraid_domain::civil::day_start(zone, &next_day)
        .and_then(|instant| centraid_vault::time::recurrence::parse_instant_ms(&instant))
        .unwrap_or_else(|| from.saturating_add(86_400_000));
    (day, from, to)
}

/// Today's snapshot, as the JSON the widget reads.
///
/// # Errors
/// The vault's refusal to read.
pub fn today(
    connection: &Connection,
    now_ms: i64,
    zone_name: &str,
    owner_vault_id: &str,
    words: &dyn Words,
    twelve: bool,
    hidden_calendars: &BTreeSet<String>,
) -> Result<Value> {
    let zone = FireZone::named(zone_name)
        .or_else(|_| FireZone::named("UTC"))
        .map_err(|error| CoreError::Invariant {
            context: format!("no zone for the widget: {error:?}"),
        })?;
    let (day, from, to) = day_parts(&zone, now_ms);
    let held = day_items(connection, &zone, &day, from, to, hidden_calendars)?;
    let (_, tomorrow_from, tomorrow_to) = day_parts(&zone, to);
    let tomorrow_day = centraid_domain::civil::shift_day(&day, 1).unwrap_or_else(|| day.clone());
    let tomorrow = day_items(
        connection,
        &zone,
        &tomorrow_day,
        tomorrow_from,
        tomorrow_to,
        hidden_calendars,
    )?;
    let (event_count, task_count) = (held.events.len() as u64, held.tasks.len() as u64);
    let lines = merged(held, &zone, &day);
    let mut tomorrow = merged(tomorrow, &zone, &tomorrow_day);
    tomorrow.truncate(MOST_TODAY);
    let summary = if lines.is_empty() {
        words.empty()
    } else {
        words.counts(event_count, task_count)
    };
    let counts = reminders::day_args(&zone, &day)
        .and_then(|args| run_on(connection, &reminders::SMART_COUNTS, &args).ok())
        .and_then(|answer| answer.rows.into_iter().next())
        .unwrap_or_default();
    let line = |Line {
                    kind,
                    item,
                    at_ms,
                    wall,
                }: &Line| {
        json!({
            "text": item.title,
            "url": open_url::link_owned(kind, &item.id, owner_vault_id),
            "kind": kind,
            "time": words.time(wall.as_deref(), twelve),
            "all_day": wall.is_none(),
            "at_ms": at_ms,
            "place": (*kind == "event").then(|| place_of(connection, &item.id)).flatten(),
        })
    };
    Ok(json!({
        "v": 1,
        "owner_vault_id": owner_vault_id,
        "title": words.title(),
        "day": day,
        "refresh_after_ms": to,
        "stale_sentence": words.stale_sentence(),
        "summary": summary,
        "nothing_else": words.nothing_else(),
        "tomorrow_label": words.tomorrow(),
        "lines": lines.iter().take(MOST_TODAY).map(line).collect::<Vec<_>>(),
        "reminders": lines.iter().filter(|row| row.kind == "task").take(4).map(line).collect::<Vec<_>>(),
        "reminder_count": task_count,
        "reminder_overdue": u64::try_from(counts.overdue).ok().filter(|n| *n > 0).map(|n| words.overdue(n)),
        "reminder_starred": u64::try_from(counts.starred).ok().filter(|n| *n > 0).map(|n| words.starred(n)),
        "reminder_summary": words.reminders(task_count),
        "quick_add_url": open_url::link_owned("task", "new", owner_vault_id),
        "tomorrow": tomorrow.iter().map(line).collect::<Vec<_>>(),
    }))
}

fn place_of(connection: &Connection, id: &str) -> Option<String> {
    run_on(connection, &calendar::BY_ID, &Args::new().text("id", id))
        .ok()?
        .rows
        .into_iter()
        .next()?
        .location
}

struct Line {
    kind: &'static str,
    item: centraid_domain::glance::Item,
    at_ms: i64,
    /// The local `HH:MM` it starts at; `None` reads as all day.
    wall: Option<String>,
}

/// A day's timed events and tasks in the order they start, then its all-day ones, as the
/// Up next board lists them.
fn merged(held: centraid_domain::glance::Today, zone: &FireZone, day: &str) -> Vec<Line> {
    let mut lines = held
        .events
        .into_iter()
        .map(|item| ("event", item))
        .chain(held.tasks.into_iter().map(|item| ("task", item)))
        .map(|(kind, item)| {
            let at_ms = centraid_domain::glance::instant_ms(&item.at, zone).unwrap_or(0);
            let parts = zone.zoned_parts(at_ms);
            let local_day = format!("{:04}-{:02}-{:02}", parts.year, parts.month, parts.day);
            // A date, or an event that began on an earlier day, reads as all day.
            let wall = (item.at.len() > 10 && local_day == day)
                .then(|| format!("{:02}:{:02}", parts.hour, parts.minute));
            Line {
                kind,
                item,
                at_ms,
                wall,
            }
        })
        .collect::<Vec<_>>();
    lines.sort_by_key(|line| (line.wall.is_none(), line.at_ms));
    lines
}

fn day_items(
    connection: &Connection,
    zone: &FireZone,
    day: &str,
    from: i64,
    to: i64,
    hidden_calendars: &BTreeSet<String>,
) -> Result<centraid_domain::glance::Today> {
    let from_text = centraid_vault::clock::format_iso_ms(from);
    let to_text = centraid_vault::clock::format_iso_ms(to);
    let floating_from = format!("{day}T00:00");
    let floating_to = format!("{day}T23:59");
    centraid_domain::glance::today(
        connection,
        &centraid_domain::glance::Day {
            day,
            from: &from_text,
            to: &to_text,
            floating_from: &floating_from,
            floating_to: &floating_to,
            hidden_calendars,
            zone,
        },
    )
    .map_err(|error| CoreError::Invariant {
        context: format!("the widget's read failed: {error}"),
    })
}

/// `8,412`, or `72.4` for a figure under a hundred that has a fraction.
fn format_number(value: f64) -> String {
    if value.abs() < 100.0 && value.fract().abs() >= 0.05 {
        return format!("{value:.1}");
    }
    let whole = value.round() as i64;
    let digits = whole.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if whole < 0 {
        grouped.insert(0, '-');
    }
    grouped
}

/// `7 h 12 min`, `7 h` or `48 min`.
fn format_sleep(value: f64) -> String {
    let total = value.round().max(0.0) as i64;
    let (h, m) = (total / 60, total % 60);
    match (h, m) {
        (0, m) => format!("{m} {}", crate::words::widget_min()),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} {}", crate::words::widget_min()),
    }
}

/// A metric's name on the widget and its figure split into number and unit, in the boards' order.
fn widget_figure(metric: &str, value: f64) -> Option<(usize, &'static str, String, &'static str)> {
    match metric {
        "steps" => Some((
            0,
            crate::words::widget_name_steps(),
            format_number(value),
            "",
        )),
        "sleep_min" => Some((
            1,
            crate::words::widget_name_slept(),
            format_sleep(value),
            "",
        )),
        "active_energy_kcal" => Some((
            2,
            crate::words::widget_name_energy(),
            format_number(value),
            crate::words::widget_kcal(),
        )),
        "exercise_min" => Some((
            3,
            crate::words::widget_name_exercise(),
            format_number(value),
            crate::words::widget_min(),
        )),
        "resting_hr_bpm" => Some((
            4,
            crate::words::widget_name_resting_hr(),
            format_number(value),
            crate::words::widget_bpm(),
        )),
        _ => None,
    }
}

fn format_metric_figure(metric: &str, value: f64, unit: &str) -> String {
    match metric {
        "steps" => crate::words::widget_steps(&format_number(value)),
        "sleep_min" => {
            let total = value.round().max(0.0) as i64;
            let h = total / 60;
            let m = total % 60;
            if h > 0 && m > 0 {
                crate::words::widget_sleep_hours_minutes(&h.to_string(), &m.to_string())
            } else if h > 0 {
                crate::words::widget_sleep_hours(&h.to_string())
            } else {
                crate::words::widget_sleep_minutes(&m.to_string())
            }
        }
        "resting_hr_bpm" => crate::words::widget_resting_hr(&format_number(value)),
        "active_energy_kcal" => crate::words::widget_active_energy(&format_number(value)),
        "exercise_min" => crate::words::widget_exercise(&format_number(value)),
        _ if unit == "count" => format_number(value),
        _ => crate::words::widget_generic_metric(&format_number(value), unit),
    }
}

fn invalidate_snapshot(store: &super::Checked<super::DirStore>, key: &str) {
    if let Err(reason) = store.delete_core_owned(key) {
        tracing::warn!(key, %reason, "could not invalidate a failed widget snapshot");
    }
}

pub(super) fn refresh_value(
    store: &super::Checked<super::DirStore>,
    key: &str,
    snapshot: Result<Value>,
) -> Result<bool> {
    let snapshot = match snapshot {
        Ok(snapshot) => snapshot.to_string(),
        Err(error) => {
            invalidate_snapshot(store, key);
            return Err(error);
        }
    };
    let current = match store.get(key) {
        Ok(current) => current,
        Err(reason) => {
            invalidate_snapshot(store, key);
            return Err(reason.into());
        }
    };
    if current.as_deref() == Some(snapshot.as_str()) {
        return Ok(false);
    }
    if let Err(reason) = store.put(key, &snapshot) {
        invalidate_snapshot(store, key);
        return Err(reason.into());
    }
    Ok(true)
}

/// Health's glance snapshot, as the JSON the Health widget reads (`widget.health`, D6).
///
/// # Errors
/// The vault's refusal to read.
pub fn health(
    connection: &Connection,
    now_ms: i64,
    zone_name: &str,
    owner_vault_id: &str,
    health_enrolled: bool,
    words: &dyn Words,
) -> Result<Value> {
    use centraid_domain::apps::{entity, health as health_reads};

    let zone = FireZone::named(zone_name)
        .or_else(|_| FireZone::named("UTC"))
        .map_err(|error| CoreError::Invariant {
            context: format!("no zone for the widget: {error:?}"),
        })?;
    let (day, from, to) = day_parts(&zone, now_ms);
    let owner = run_on(connection, &entity::VAULT_INFO, &Args::new())
        .map_err(|error| CoreError::Invariant {
            context: format!("the health widget's vault read failed: {error}"),
        })?
        .rows
        .into_iter()
        .next()
        .map(|info| info.self_id)
        .unwrap_or_default();

    let totals = if owner.is_empty() {
        Vec::new()
    } else {
        run_on(
            connection,
            &health_reads::DAY_TOTALS,
            &Args::new().text("person", &owner).day("day", &day),
        )
        .map_err(|error| CoreError::Invariant {
            context: format!("the health widget's totals read failed: {error}"),
        })?
        .rows
    };

    let today_workouts: Vec<_> = run_on(
        connection,
        &health_reads::WORKOUTS_IN_RANGE,
        &Args::new().int("from_iso", from).int("to_iso", to),
    )
    .map_err(|error| CoreError::Invariant {
        context: format!("the health widget's workouts read failed: {error}"),
    })?
    .rows
    .into_iter()
    .take(MOST)
    .collect();

    let mut summary_parts = Vec::new();
    let steps = totals.iter().find(|row| row.metric == "steps");
    let no_steps_yet = health_enrolled && steps.is_none_or(|row| row.value <= 0.0);
    for code in ["steps", "sleep_min", "exercise_min", "resting_hr_bpm"] {
        if code == "steps" && no_steps_yet {
            continue;
        }
        if let Some(row) = totals.iter().find(|r| r.metric == code) {
            summary_parts.push(format_metric_figure(&row.metric, row.value, &row.unit));
        }
    }
    if no_steps_yet {
        summary_parts.push(words.health_nothing_yet());
    }
    if !today_workouts.is_empty() {
        let count = today_workouts.len();
        summary_parts.push(crate::words::widget_workout_count(count));
    }
    let summary = if summary_parts.is_empty() && !health_enrolled {
        crate::words::widget_health_not_connected().to_owned()
    } else if summary_parts.is_empty() {
        crate::words::widget_no_health_data_today().to_owned()
    } else {
        summary_parts.join(" · ")
    };

    let lines: Vec<Value> = today_workouts
        .iter()
        .map(|w| {
            let label = if w.title.is_empty() {
                w.type_title.clone()
            } else {
                w.title.clone()
            };
            json!({
                "text": label,
                "url": open_url::link_owned("workout", &w.id, owner_vault_id),
                "kind": "workout",
            })
        })
        .collect();

    let mut ordered: Vec<_> = totals.iter().collect();
    ordered.sort_by_key(|row| widget_figure(&row.metric, row.value).map_or(usize::MAX, |f| f.0));
    let metrics: Vec<Value> = ordered
        .into_iter()
        .map(|row| {
            let nothing_yet = row.metric == "steps" && no_steps_yet;
            let (name, figure, figure_unit) = widget_figure(&row.metric, row.value)
                .map(|(_, name, figure, unit)| (name, figure, unit))
                .unwrap_or_default();
            json!({
                "metric": row.metric,
                "value": row.value,
                "unit": row.unit,
                "label": if nothing_yet {
                    words.health_nothing_yet()
                } else {
                    format_metric_figure(&row.metric, row.value, &row.unit)
                },
                "name": name,
                "figure": if nothing_yet { String::new() } else { figure },
                "figure_unit": figure_unit,
            })
        })
        .collect();
    let sleep_line = totals
        .iter()
        .find(|row| row.metric == "sleep_min")
        .map(|row| crate::words::widget_slept(&format_sleep(row.value)));

    Ok(json!({
        "v": 1,
        "owner_vault_id": owner_vault_id,
        "title": crate::words::widget_health_title(),
        "open": open_url::health_home_owned(owner_vault_id),
        "day": day,
        "refresh_after_ms": to,
        "stale_title": crate::words::widget_health_stale_title(),
        "stale_sentence": words.stale_sentence(),
        "summary": summary,
        "metrics": metrics,
        "lines": lines,
        "steps_caption": crate::words::widget_steps_today(),
        "sleep_line": sleep_line,
    }))
}

/// Write the Health glance snapshot when it differs from what is kept. Returns whether it was written.
///
/// # Errors
/// The vault's refusal to read, or the store's to write.
pub fn refresh_health(
    connection: &Connection,
    store: &super::Checked<super::DirStore>,
    now_ms: i64,
    zone: &str,
    owner_vault_id: &str,
    words: &dyn Words,
) -> Result<bool> {
    let snapshot = (|| {
        let health_enrolled = store
            .get("follow.health")?
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value.get("on").and_then(Value::as_bool))
            .unwrap_or(false);
        health(
            connection,
            now_ms,
            zone,
            owner_vault_id,
            health_enrolled,
            words,
        )
    })();
    refresh_value(store, HEALTH_KEY, snapshot)
}

/// Write the widget snapshots when they differ from what is kept. Returns whether any was written.
///
/// # Errors
/// The vault's refusal to read, or the store's to write.
pub fn refresh(
    connection: &Connection,
    store: &super::Checked<super::DirStore>,
    now_ms: i64,
    zone: &str,
    owner_vault_id: &str,
    words: &dyn Words,
    twelve: bool,
) -> Result<bool> {
    let member_result =
        super::member_widgets::refresh(connection, store, now_ms, zone, owner_vault_id, twelve);
    let snapshot = (|| {
        let hidden = super::CalendarVisibility::read(store)?.hidden;
        today(
            connection,
            now_ms,
            zone,
            owner_vault_id,
            words,
            twelve,
            &hidden,
        )
    })();
    let today_result = refresh_value(store, KEY, snapshot);
    // Evaluate Health even when Today failed; the snapshots have independent source reads.
    let health_result = refresh_health(connection, store, now_ms, zone, owner_vault_id, words);
    match (today_result, health_result) {
        (Ok(today), Ok(health)) => Ok(member_result? || today || health),
        (Err(today), Ok(_)) => Err(today),
        (Ok(_), Err(health)) => Err(health),
        (Err(today), Err(health)) => {
            tracing::warn!(%health, "Health widget refresh also failed after Today failed");
            Err(today)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Checked, DirStore};
    use centraid_vault::commands::Registry;
    use centraid_vault::{Command, CommandOutcome, Principal, Vault};

    struct TestWords;

    impl Words for TestWords {
        fn title(&self) -> String {
            "Today".to_owned()
        }
        fn empty(&self) -> String {
            "Nothing today".to_owned()
        }
        fn stale_sentence(&self) -> String {
            "Open Centraid to update.".to_owned()
        }
        fn counts(&self, events: u64, tasks: u64) -> String {
            format!("{events} events, {tasks} tasks")
        }

        fn reminders(&self, count: u64) -> String {
            format!("{count} today")
        }
        fn overdue(&self, count: u64) -> String {
            format!("{count} overdue")
        }
        fn starred(&self, count: u64) -> String {
            format!("{count} starred")
        }
        fn health_nothing_yet(&self) -> String {
            "Nothing yet today".to_owned()
        }
        fn nothing_else(&self) -> String {
            "Nothing else today".to_owned()
        }
        fn tomorrow(&self) -> String {
            "Tomorrow".to_owned()
        }
        fn time(&self, hhmm: Option<&str>, _twelve: bool) -> String {
            hhmm.unwrap_or("All day").to_owned()
        }
    }

    fn commit(vault: &Vault, registry: &Registry, cmd: &str, input: Value) -> CommandOutcome {
        vault
            .execute(
                registry,
                &Principal::owner("phone"),
                &Command::new(cmd, input),
            )
            .expect("commit")
    }

    #[test]
    fn a_cycle_entry_changes_neither_widget() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::create(dir.path().join("vault.db")).expect("vault");
        vault.found("Test", "Owner").expect("found");
        let registry = Registry::with_system_commands().expect("registry");
        let now = 1_795_773_600_000;
        let snapshot = || {
            vault
                .read(|connection| {
                    Ok((
                        health(connection, now, "UTC", "private", true, &TestWords)
                            .expect("health widget"),
                        today(
                            connection,
                            now,
                            "UTC",
                            "private",
                            &TestWords,
                            false,
                            &BTreeSet::new(),
                        )
                        .expect("today widget"),
                    ))
                })
                .expect("read widgets")
        };
        let before = snapshot();
        for day in ["2026-09-30", "2026-10-28", "2026-11-25", "2026-11-27"] {
            let written = commit(
                &vault,
                &registry,
                "cycle_day.add",
                json!({"id":vault.ids().next(),"day":day,"bleeding":"light","note":"Private marker"}),
            );
            assert_eq!(written.status, centraid_vault::CommandStatus::Executed);
        }
        assert_eq!(snapshot(), before);
    }

    #[test]
    fn freshness_deadline_is_the_next_local_midnight_across_dst() {
        let zone = FireZone::named("America/New_York").expect("zone");
        let now = centraid_vault::time::recurrence::parse_instant_ms("2026-03-08T12:00:00.000Z")
            .expect("instant");
        let (day, from, to) = day_parts(&zone, now);
        assert_eq!(day, "2026-03-08");
        assert_eq!(to - from, 23 * 60 * 60 * 1000);
    }

    #[test]
    fn today_lines_carry_an_events_place_and_counts_carry_what_is_overdue() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::create(dir.path().join("vault.db")).expect("vault");
        vault.found("Test", "Test Owner").expect("found");
        let registry = Registry::with_system_commands().expect("registry");
        let now_ms = 1_795_773_600_000; // 2026-11-27T10:00:00Z
        commit(
            &vault,
            &registry,
            "event.propose",
            json!({
                "id": "0194c5d0-0000-7000-8000-000000000001",
                "title": "Dentist",
                "starts": "2026-11-27T14:00:00.000Z",
                "timing": "zoned",
                "zone": "UTC",
                "location": "Main St Clinic"
            }),
        );
        commit(
            &vault,
            &registry,
            "event.propose",
            json!({
                "id": "0194c5d0-0000-7000-8000-000000000002",
                "title": "Call",
                "starts": "2026-11-27T15:00:00.000Z",
                "timing": "zoned",
                "zone": "UTC"
            }),
        );
        commit(
            &vault,
            &registry,
            "task.add",
            json!({
                "id": "0194c5d0-0000-7000-8000-000000000003",
                "title": "Pay rent",
                "due": "2026-11-27T16:00:00.000Z",
                "zone": "UTC"
            }),
        );
        commit(
            &vault,
            &registry,
            "task.add",
            json!({
                "id": "0194c5d0-0000-7000-8000-000000000004",
                "title": "Old one",
                "due": "2026-11-25T09:00:00.000Z",
                "zone": "UTC"
            }),
        );
        let snapshot = vault
            .read(|c| {
                Ok(today(
                    c,
                    now_ms,
                    "UTC",
                    "vault-test",
                    &TestWords,
                    false,
                    &BTreeSet::new(),
                ))
            })
            .expect("read")
            .expect("today");
        let lines = snapshot["lines"].as_array().expect("lines");
        let place = |title: &str| {
            lines
                .iter()
                .find(|line| line["text"] == title)
                .map(|line| line["place"].clone())
                .expect("line")
        };
        assert_eq!(place("Dentist"), "Main St Clinic");
        assert!(place("Call").is_null());
        assert!(place("Pay rent").is_null());
        assert_eq!(snapshot["reminder_overdue"], "1 overdue");
        assert!(snapshot["reminder_starred"].is_null());
    }

    #[test]
    fn overdue_count_shows_when_nothing_is_due_today() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::create(dir.path().join("vault.db")).expect("vault");
        vault.found("Test", "Test Owner").expect("found");
        let registry = Registry::with_system_commands().expect("registry");
        let now_ms = 1_795_773_600_000; // 2026-11-27T10:00:00Z
        for (n, day) in ["22", "23", "25"].iter().enumerate() {
            commit(
                &vault,
                &registry,
                "task.add",
                json!({
                    "id": format!("0194c5d0-0000-7000-8000-00000000010{n}"),
                    "title": format!("Late {n}"),
                    "due": format!("2026-11-{day}T09:00:00.000Z"),
                    "zone": "UTC"
                }),
            );
        }
        let snapshot = vault
            .read(|c| {
                Ok(today(
                    c,
                    now_ms,
                    "UTC",
                    "vault-test",
                    &TestWords,
                    false,
                    &BTreeSet::new(),
                ))
            })
            .expect("read")
            .expect("today");
        assert_eq!(snapshot["reminder_count"], 0);
        assert_eq!(snapshot["reminder_overdue"], "3 overdue");
    }

    #[test]
    fn health_glance_writes_versioned_snapshot_and_clears_on_trash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::create(dir.path().join("vault.db")).expect("vault");
        vault.found("Test", "Test Owner").expect("found");
        let registry = Registry::with_system_commands().expect("registry");
        let store = Checked::new(DirStore::open(dir.path().join("device")).expect("store"));
        let now_ms = 1_795_687_200_000; // 2026-11-27T10:00:00Z

        let wrote = vault
            .read(|c| {
                Ok(refresh_health(
                    c,
                    &store,
                    now_ms,
                    "UTC",
                    "vault-test",
                    &TestWords,
                ))
            })
            .expect("read")
            .expect("refresh");
        assert!(wrote);
        let raw = store.get(HEALTH_KEY).expect("get").expect("present");
        let parsed: Value = serde_json::from_str(&raw).expect("json");
        assert_eq!(parsed["v"], 1);
        assert_eq!(parsed["title"], "Health");
        assert_eq!(parsed["owner_vault_id"], "vault-test");
        assert_eq!(parsed["summary"], "Connect Health to see today");
        assert_eq!(
            parsed["open"],
            "centraid://open/health?owner_vault_id=vault-test"
        );
        assert_eq!(parsed["stale_title"], "Not updated today");
        assert_eq!(parsed["stale_sentence"], "Open Centraid to update.");
        assert!(parsed["refresh_after_ms"].as_i64().is_some());

        store
            .put_core_owned("follow.health", r#"{"v":1,"on":true}"#)
            .expect("health follow enrollment is stored by Core");
        let day = parsed["day"].as_str().expect("day").to_owned();
        commit(
            &vault,
            &registry,
            "measurement.log",
            json!({ "day": day, "metric": "steps", "value": 0 }),
        );
        vault
            .read(|c| {
                Ok(refresh_health(
                    c,
                    &store,
                    now_ms,
                    "UTC",
                    "vault-test",
                    &TestWords,
                ))
            })
            .expect("read")
            .expect("refresh");
        let connected: Value =
            serde_json::from_str(&store.get(HEALTH_KEY).expect("get").expect("present"))
                .expect("json");
        assert_eq!(connected["summary"], "Nothing yet today");
        assert_eq!(connected["metrics"][0]["value"], 0.0);
        assert_eq!(connected["metrics"][0]["label"], "Nothing yet today");

        commit(
            &vault,
            &registry,
            "measurement.log",
            json!({ "day": day, "metric": "steps", "value": 8420 }),
        );
        let logged = commit(
            &vault,
            &registry,
            "workout.log",
            json!({
                "type": "run",
                "title": "Morning run",
                "starts": format!("{day}T07:00:00.000Z"),
                "moving_s": 1800
            }),
        );
        let workout_id = logged.output["id"].as_str().expect("id").to_owned();

        let wrote_again = vault
            .read(|c| {
                Ok(refresh_health(
                    c,
                    &store,
                    now_ms,
                    "UTC",
                    "vault-test",
                    &TestWords,
                ))
            })
            .expect("read")
            .expect("refresh");
        assert!(wrote_again);
        let after: Value =
            serde_json::from_str(&store.get(HEALTH_KEY).expect("get").expect("present"))
                .expect("json");
        assert_eq!(after["v"], 1);
        assert!(
            after["summary"]
                .as_str()
                .expect("summary")
                .contains("8,420 steps")
        );
        assert_eq!(after["metrics"][0]["label"], "8,420 steps");
        assert_eq!(after["metrics"][0]["name"], "Steps");
        assert_eq!(after["metrics"][0]["figure"], "8,420");
        assert_eq!(after["steps_caption"], "steps today");
        assert!(
            !after["summary"]
                .as_str()
                .expect("summary")
                .contains("Nothing yet today")
        );
        assert!(
            after["summary"]
                .as_str()
                .expect("summary")
                .contains("1 workout")
        );
        assert_eq!(
            after["lines"][0]["url"],
            open_url::link_owned("workout", &workout_id, "vault-test")
        );

        commit(
            &vault,
            &registry,
            "entity.trash",
            json!({ "id": workout_id }),
        );
        vault
            .read(|c| {
                Ok(refresh_health(
                    c,
                    &store,
                    now_ms,
                    "UTC",
                    "vault-test",
                    &TestWords,
                ))
            })
            .expect("read")
            .expect("refresh");
        let trashed: Value =
            serde_json::from_str(&store.get(HEALTH_KEY).expect("get").expect("present"))
                .expect("json");
        assert_eq!(trashed["lines"].as_array().expect("lines").len(), 0);
        assert!(watches_health("measurement"));
        assert!(watches_health("workout"));
        assert!(watches_health("reading"));
    }

    #[test]
    fn a_bounded_today_failure_clears_only_today_and_still_refreshes_health() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = Vault::create(dir.path().join("vault.db")).expect("vault");
        vault.found("Test", "Test Owner").expect("found");
        let registry = Registry::with_system_commands().expect("registry");
        let store = Checked::new(DirStore::open(dir.path().join("device")).expect("store"));
        store
            .put_core_owned(KEY, r#"{"v":1,"summary":"stale event count"}"#)
            .expect("seed stale Today snapshot");
        store
            .put_core_owned(HEALTH_KEY, r#"{"v":1,"summary":"stale health"}"#)
            .expect("seed stale Health snapshot");
        store
            .put_core_owned("follow.health", r#"{"v":1,"on":true}"#)
            .expect("health is connected");

        // Seed one past glance's bounded 500-series read.
        for n in 0..=500 {
            let result = commit(
                &vault,
                &registry,
                "event.propose",
                json!({
                    "id": format!("01900000-0000-7000-8000-{n:012x}"),
                    "title": "Daily series",
                    "starts": "2026-11-20T09:00:00.000Z",
                    "timing": "zoned",
                    "zone": "UTC",
                    "rule": "FREQ=DAILY"
                }),
            );
            assert_eq!(result.status, centraid_vault::CommandStatus::Executed);
        }
        let health_write = commit(
            &vault,
            &registry,
            "measurement.log",
            json!({ "day": "2026-11-27", "metric": "steps", "value": 123 }),
        );
        assert_eq!(health_write.status, centraid_vault::CommandStatus::Executed);
        let now_ms = centraid_vault::time::recurrence::parse_instant_ms("2026-11-27T10:00:00.000Z")
            .expect("fixed widget day");

        let result = vault
            .read(|connection| {
                Ok(refresh(
                    connection,
                    &store,
                    now_ms,
                    "UTC",
                    "vault-test",
                    &TestWords,
                    false,
                ))
            })
            .expect("the outer vault read completes");
        assert!(
            result.is_err(),
            "more recurring series than the declared bound refuses the Today projection"
        );
        assert!(
            store.get(KEY).expect("Today key read").is_none(),
            "the stale event count is invalidated"
        );
        let health: Value = serde_json::from_str(
            &store
                .get(HEALTH_KEY)
                .expect("Health key read")
                .expect("independent Health snapshot is present"),
        )
        .expect("Health JSON");
        assert!(
            health["summary"]
                .as_str()
                .expect("Health summary")
                .contains("123 steps")
        );
        assert!(
            !health["summary"]
                .as_str()
                .expect("Health summary")
                .contains("stale")
        );
    }
}
