use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;

use crate::apps::{self, calendar, entity, reminders};
use crate::read::{Args, Read, ReadError, door::run_on};

const MAX_GLANCE_ROWS: usize = 9_999;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub title: String,
    /// Effective start used to keep mixed one-off and recurring items in time order.
    pub at: String,
}

#[derive(Debug, Clone)]
pub struct Day<'a> {
    pub day: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub floating_from: &'a str,
    pub floating_to: &'a str,
    pub zone: &'a centraid_vault::time::FireZone,
    pub hidden_calendars: &'a BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Today {
    pub events: Vec<Item>,
    pub tasks: Vec<Item>,
}

fn to_rusqlite(error: ReadError) -> rusqlite::Error {
    match error {
        ReadError::Sql(inner) => inner,
        other => rusqlite::Error::ToSqlConversionFailure(Box::new(other)),
    }
}

fn visible_events(
    connection: &Connection,
    read: &Read<apps::Item>,
    args: &Args,
    hidden: &BTreeSet<String>,
) -> rusqlite::Result<Vec<apps::Item>> {
    let with_calendar = crate::read::read(read.decl, |row| {
        Ok((apps::Item::of(row)?, apps::opt_id(row, "calendar_id")?))
    });
    Ok(
        collect_limited(connection, &with_calendar, args, MAX_GLANCE_ROWS)?
            .into_iter()
            .filter(|(_, calendar)| calendar.as_ref().is_none_or(|id| !hidden.contains(id)))
            .map(|(item, _)| item)
            .collect(),
    )
}

const MAX_RECURRING_SERIES: usize = 500;
const MAX_RECURRING_OCCURRENCES: usize = MAX_GLANCE_ROWS;

fn collect_limited<R>(
    connection: &Connection,
    read: &Read<R>,
    args: &Args,
    limit: usize,
) -> rusqlite::Result<Vec<R>> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    let mut seen = BTreeSet::new();
    loop {
        let mut ask = args.clone();
        if let Some(cursor) = after.as_ref() {
            ask = ask.after(cursor.clone());
        }
        let page = run_on(connection, read, &ask).map_err(to_rusqlite)?;
        out.extend(page.rows);
        if out.len() > limit {
            return Err(to_rusqlite(ReadError::Bound {
                read: read.decl.name,
                bound: limit,
            }));
        }
        match page.next {
            Some(next) if seen.insert(next.clone()) => after = Some(next),
            Some(_) => return Err(to_rusqlite(ReadError::StaleCursor)),
            None => return Ok(out),
        }
    }
}

fn week_before(day: &str) -> String {
    let iso = format!("{day}T00:00:00.000Z");
    centraid_vault::time::recurrence::parse_instant_ms(&iso)
        .map(|ms| centraid_vault::clock::format_iso_ms(ms - 7 * 86_400_000)[..10].to_owned())
        .unwrap_or_else(|| day.to_owned())
}

fn merge_sorted(a: Vec<apps::Item>, b: Vec<apps::Item>) -> Vec<Item> {
    let mut by_id: BTreeMap<String, (String, String)> = BTreeMap::new();
    for item in a.into_iter().chain(b) {
        by_id
            .entry(item.id)
            .or_insert_with(|| (item.at, item.title));
    }
    let mut rows: Vec<(String, String, String)> = by_id
        .into_iter()
        .map(|(id, (at, title))| (at, id, title))
        .collect();
    rows.sort();
    rows.into_iter()
        .map(|(at, id, title)| Item { id, title, at })
        .collect()
}

/// The instant `at` falls on in `zone`: a bare date is its local midnight, a wall time is resolved
/// forward through the zone.
///
/// # Errors
/// When `at` is not a date, a wall time or an instant.
pub fn instant_ms(at: &str, zone: &centraid_vault::time::FireZone) -> rusqlite::Result<i64> {
    chronology_key(at, zone)
}

fn chronology_key(at: &str, zone: &centraid_vault::time::FireZone) -> rusqlite::Result<i64> {
    use centraid_vault::time::zone::parse_wall_iso;

    // Persisted UTC instants sort by their real instant. Bare dates and wall times are member
    // calendar values and must be resolved through the day zone, not compared as UTC strings.
    let has_offset = at
        .get(10..)
        .is_some_and(|tail| tail.ends_with('Z') || tail.contains('+') || tail.rfind('-').is_some());
    if has_offset {
        return centraid_vault::time::recurrence::parse_instant_ms(at)
            .ok_or_else(|| glance_error("an event has an invalid instant"));
    }
    let wall =
        parse_wall_iso(at).ok_or_else(|| glance_error("an event has an invalid wall time"))?;
    let resolved = zone.resolve_wall_time_forward(wall);
    centraid_vault::time::recurrence::parse_instant_ms(&resolved.instant)
        .ok_or_else(|| glance_error("an event wall time could not be resolved"))
}

fn sort_chronologically(
    items: &mut Vec<Item>,
    zone: &centraid_vault::time::FireZone,
) -> rusqlite::Result<()> {
    let mut keyed = items
        .drain(..)
        .map(|item| {
            let instant = chronology_key(&item.at, zone)?;
            Ok((instant, item.id.clone(), item.title.clone(), item))
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    keyed.sort_by(|left, right| (&left.0, &left.1, &left.2).cmp(&(&right.0, &right.1, &right.2)));
    items.extend(keyed.into_iter().map(|(_, _, _, item)| item));
    Ok(())
}

fn recurrence_key(
    timing: &str,
    occurrence: &centraid_vault::time::recurrence::Occurrence,
) -> String {
    match timing {
        "zoned" => occurrence.wall_start.clone(),
        "floating" => occurrence.wall_start.chars().take(16).collect(),
        _ => occurrence.wall_start.chars().take(10).collect(),
    }
}

fn duration_ms(event: &calendar::EventSummary) -> rusqlite::Result<i64> {
    let parsed = event
        .ends
        .as_deref()
        .and_then(centraid_vault::time::recurrence::parse_instant_ms)
        .zip(centraid_vault::time::recurrence::parse_instant_ms(
            &event.starts,
        ));
    match parsed {
        Some((end, start)) if end >= start => Ok(end - start),
        Some(_) => Err(glance_error("a recurring event ends before it starts")),
        None if event.ends.is_none() => Ok(60 * 60 * 1000),
        None => Err(glance_error("a recurring event has an invalid duration")),
    }
}

fn glance_error(message: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(message.to_owned())))
}

fn recurring_range(
    day: &Day<'_>,
    timing: &str,
    duration: i64,
) -> rusqlite::Result<(String, String)> {
    use centraid_vault::time::recurrence::shift_temporal;

    let next_day = crate::civil::shift_day(day.day, 1)
        .ok_or_else(|| glance_error("the widget day is invalid"))?;
    match timing {
        "zoned" => {
            let from = centraid_vault::time::recurrence::parse_instant_ms(day.from)
                .ok_or_else(|| glance_error("the widget start is invalid"))?;
            Ok((
                centraid_vault::clock::format_iso_ms(from.saturating_sub(duration)),
                day.to.to_owned(),
            ))
        }
        "floating" => Ok((
            shift_temporal(day.floating_from, -duration),
            format!("{next_day}T00:00"),
        )),
        "all-day" => {
            let days = duration.div_euclid(86_400_000);
            let start = crate::civil::shift_day(day.day, -days)
                .ok_or_else(|| glance_error("the widget day is invalid"))?;
            Ok((start, next_day))
        }
        _ => Err(glance_error("a recurring event has an unknown timing")),
    }
}

fn recurrence_overlap(
    day: &Day<'_>,
    timing: &str,
    starts: &str,
    ends: &str,
) -> rusqlite::Result<bool> {
    match timing {
        "zoned" => {
            let start = centraid_vault::time::recurrence::parse_instant_ms(starts)
                .ok_or_else(|| glance_error("a recurring event start is invalid"))?;
            let end = centraid_vault::time::recurrence::parse_instant_ms(ends)
                .ok_or_else(|| glance_error("a recurring event end is invalid"))?;
            let day_start = centraid_vault::time::recurrence::parse_instant_ms(day.from)
                .ok_or_else(|| glance_error("the widget start is invalid"))?;
            let day_end = centraid_vault::time::recurrence::parse_instant_ms(day.to)
                .ok_or_else(|| glance_error("the widget end is invalid"))?;
            Ok(start < day_end && end > day_start)
        }
        "floating" => {
            let next_midnight = format!(
                "{}T00:00",
                crate::civil::shift_day(day.day, 1)
                    .ok_or_else(|| glance_error("the widget day is invalid"))?
            );
            Ok(starts < next_midnight.as_str() && ends > day.floating_from)
        }
        "all-day" => {
            let start = starts
                .get(..10)
                .ok_or_else(|| glance_error("an all-day start is invalid"))?;
            let end = ends
                .get(..10)
                .ok_or_else(|| glance_error("an all-day end is invalid"))?;
            Ok(start <= day.day && end >= day.day)
        }
        _ => Err(glance_error("a recurring event has an unknown timing")),
    }
}

fn recurring_today(connection: &Connection, day: &Day<'_>) -> rusqlite::Result<Vec<Item>> {
    use centraid_vault::time::recurrence::{
        ExceptionAction, ExceptionScope, ExpandInput, RecurrenceException, apply_exceptions,
        expand, shift_temporal,
    };

    // Floating wall times are compared as local strings, while day.to is a UTC instant and
    // floating_to may stop at 23:59. Query through the exclusive next-day wall boundary.
    let floating_high = format!(
        "{}T00:00",
        crate::civil::shift_day(day.day, 1)
            .ok_or_else(|| glance_error("the widget day is invalid"))?
    );
    let occurrence_high = day.to.max(floating_high.as_str());
    let series = collect_limited(
        connection,
        &calendar::RECURRING,
        &Args::new().text("high", occurrence_high),
        MAX_RECURRING_SERIES,
    )?;
    let mut by_id: BTreeMap<String, calendar::EventSummary> = series
        .iter()
        .cloned()
        .map(|row| (row.id.clone(), row))
        .collect();
    let mut occurrences_used = 0usize;
    let mut overrides_used = 0usize;
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();

    for event in &series {
        if event
            .calendar_id
            .as_ref()
            .is_some_and(|id| day.hidden_calendars.contains(id))
        {
            continue;
        }
        let Some(rule) = event.rule.as_deref() else {
            continue;
        };
        if centraid_vault::time::rrule::parse(rule).is_none() {
            return Err(glance_error("a recurring event has an unsupported rule"));
        }
        let duration = duration_ms(event)?;
        let (range_from, range_to) = recurring_range(day, &event.timing, duration)?;
        let semantics = match event.timing.as_str() {
            "zoned" => centraid_vault::time::recurrence::Semantics::Zoned,
            "floating" => centraid_vault::time::recurrence::Semantics::Floating,
            "all-day" => centraid_vault::time::recurrence::Semantics::AllDay,
            _ => return Err(glance_error("a recurring event has an unknown timing")),
        };
        let series_zone = if event.timing == "zoned" {
            let name = event.zone.as_deref().unwrap_or(day.zone.name());
            Some(
                centraid_vault::time::FireZone::named(name)
                    .map_err(|_| glance_error("a recurring event has an invalid time zone"))?,
            )
        } else {
            None
        };
        let input = ExpandInput::new(rule, &event.starts, &range_from, &range_to)
            .with_semantics(semantics)
            .at_most(MAX_RECURRING_OCCURRENCES - occurrences_used + 1);
        let expanded = if let Some(zone) = series_zone.as_ref() {
            expand(&input.in_zone(zone))
        } else {
            expand(&input)
        };
        if expanded.len() > MAX_RECURRING_OCCURRENCES - occurrences_used {
            return Err(glance_error(
                "today has too many recurring event occurrences",
            ));
        }
        occurrences_used += expanded.len();

        let mut wall_keys = BTreeMap::new();
        for occurrence in &expanded {
            let key = recurrence_key(&event.timing, occurrence);
            seen.insert((event.id.clone(), key.clone()));
            wall_keys.insert(key, occurrence.wall_start.clone());
        }

        let exception_limit = MAX_RECURRING_OCCURRENCES - overrides_used;
        let (occ_low, occ_high) = if let Some(zone) = series_zone.as_ref() {
            let start_ms = centraid_vault::time::recurrence::parse_instant_ms(&range_from)
                .ok_or_else(|| glance_error("recurring range start is invalid"))?
                - 86_400_000;
            let end_ms = centraid_vault::time::recurrence::parse_instant_ms(&range_to)
                .ok_or_else(|| glance_error("recurring range end is invalid"))?
                + 86_400_000;
            (
                centraid_vault::time::zone::wall_iso(zone.zoned_parts(start_ms), true),
                centraid_vault::time::zone::wall_iso(zone.zoned_parts(end_ms), true),
            )
        } else {
            (range_from.clone(), range_to.clone())
        };
        let overrides = collect_limited(
            connection,
            &calendar::OCCURRENCES_BY_SERIES,
            &Args::new()
                .text("series_id", event.id.clone())
                .text("low", occ_low)
                .text("high", occ_high),
            exception_limit,
        )?;
        overrides_used += overrides.len();
        let mut by_key = BTreeMap::new();
        let mut exceptions = Vec::with_capacity(overrides.len());
        for row in overrides {
            if row.series_timing != event.timing {
                return Err(glance_error("a recurring exception has mismatched timing"));
            }
            let match_key = wall_keys
                .get(&row.original_start)
                .cloned()
                .unwrap_or_else(|| row.original_start.clone());
            exceptions.push(RecurrenceException {
                original_start: match_key,
                action: if row.cancelled {
                    ExceptionAction::Skip
                } else {
                    ExceptionAction::Override
                },
                scope: ExceptionScope::Occurrence,
                start: row.starts.clone(),
            });
            by_key.insert(row.original_start.clone(), row);
        }

        for occurrence in apply_exceptions(&expanded, &exceptions) {
            let key = recurrence_key(
                &event.timing,
                &centraid_vault::time::recurrence::Occurrence {
                    original_start: occurrence.original_start.clone(),
                    start: occurrence.start.clone(),
                    wall_start: occurrence.wall_start.clone(),
                    overlap: occurrence.overlap,
                },
            );
            let override_row = by_key.get(&key);
            let ends = override_row
                .and_then(|row| row.ends.clone())
                .unwrap_or_else(|| shift_temporal(&occurrence.start, duration));
            let timing = override_row
                .and_then(|row| row.timing.as_deref())
                .unwrap_or(&event.timing);
            if recurrence_overlap(day, timing, &occurrence.start, &ends)? {
                items.push(Item {
                    id: event.id.clone(),
                    title: override_row
                        .and_then(|row| row.title.clone())
                        .unwrap_or_else(|| event.title.clone()),
                    at: occurrence.start,
                });
            }
        }
    }

    let moved = collect_limited(
        connection,
        &calendar::MOVED_OCCURRENCES,
        &Args::new()
            .text("low", "0000")
            .text("high", occurrence_high),
        MAX_RECURRING_OCCURRENCES,
    )?;
    for row in moved {
        if seen.contains(&(row.series_id.clone(), row.original_start.clone())) {
            continue;
        }
        let event = if let Some(event) = by_id.get(&row.series_id) {
            event.clone()
        } else {
            // A moved occurrence may be inside Today even when its recurring anchor is in the
            // future, so that series cannot appear in the anchor-bounded RECURRING page.
            let Some(detail) = run_on(
                connection,
                &calendar::BY_ID,
                &Args::new().text("id", row.series_id.clone()),
            )
            .map_err(to_rusqlite)?
            .rows
            .into_iter()
            .next() else {
                continue;
            };
            if detail.rule.is_none() || detail.status == "cancelled" {
                continue;
            }
            let event = calendar::EventSummary {
                id: detail.id,
                title: detail.title,
                calendar_id: detail.calendar_id,
                starts: detail.starts,
                ends: detail.ends,
                timing: detail.timing,
                zone: detail.zone,
                rule: detail.rule,
                status: detail.status,
                busy: detail.busy,
                location: detail.location,
                starred_at: detail.starred_at,
            };
            by_id.insert(event.id.clone(), event.clone());
            event
        };
        if event
            .calendar_id
            .as_ref()
            .is_some_and(|id| day.hidden_calendars.contains(id))
        {
            continue;
        }
        let Some(starts) = row.starts.as_deref() else {
            continue;
        };
        let duration = duration_ms(&event)?;
        let ends = row
            .ends
            .as_deref()
            .map(str::to_owned)
            .unwrap_or_else(|| shift_temporal(starts, duration));
        let timing = row.timing.as_deref().unwrap_or(&event.timing);
        if recurrence_overlap(day, timing, starts, &ends)? {
            items.push(Item {
                id: event.id.clone(),
                title: row.title.clone().unwrap_or_else(|| event.title.clone()),
                at: starts.to_owned(),
            });
        }
    }
    items.sort_by(|left, right| {
        (&left.at, &left.id, &left.title).cmp(&(&right.at, &right.id, &right.title))
    });
    Ok(items)
}

pub fn entity_held(connection: &Connection, id: &str) -> rusqlite::Result<bool> {
    if id.is_empty() || id.contains(char::is_whitespace) {
        return Ok(false);
    }
    let answer =
        run_on(connection, &entity::HELD, &Args::new().text("id", id)).map_err(to_rusqlite)?;
    Ok(!answer.rows.is_empty())
}

pub fn today(connection: &Connection, day: &Day<'_>) -> rusqlite::Result<Today> {
    let week_back = week_before(day.day);
    let event_low = week_back.as_str().min(day.from);
    let event_high = day.to.max(day.floating_to);
    let short_events = visible_events(
        connection,
        &calendar::TODAY_SHORT,
        &Args::new()
            .day("day", day.day)
            .text("from", day.from)
            .text("to", day.to)
            .text("floating_from", day.floating_from)
            .text("floating_to", day.floating_to)
            .text("low", event_low)
            .text("high", event_high),
        day.hidden_calendars,
    )?;
    let long_events = visible_events(
        connection,
        &calendar::TODAY_LONG,
        &Args::new().day("day", day.day),
        day.hidden_calendars,
    )?;
    let task_low = day.day.min(day.from);
    let task_high = day.to.max(day.floating_to);
    let due_tasks = collect_limited(
        connection,
        &reminders::TODAY_DUE,
        &Args::new()
            .day("day", day.day)
            .text("from", day.from)
            .text("to", day.to)
            .text("floating_from", day.floating_from)
            .text("floating_to", day.floating_to)
            .text("low", task_low)
            .text("high", task_high),
        MAX_GLANCE_ROWS,
    )?;
    let scheduled_tasks = collect_limited(
        connection,
        &reminders::TODAY_SCHEDULED,
        &Args::new().day("day", day.day),
        MAX_GLANCE_ROWS,
    )?;
    let mut events = merge_sorted(short_events, long_events);
    events.extend(recurring_today(connection, day)?);
    if events.len() > MAX_GLANCE_ROWS {
        return Err(to_rusqlite(ReadError::Bound {
            read: "glance.today.events",
            bound: MAX_GLANCE_ROWS,
        }));
    }
    sort_chronologically(&mut events, day.zone)?;
    let tasks = merge_sorted(due_tasks, scheduled_tasks);
    if tasks.len() > MAX_GLANCE_ROWS {
        return Err(to_rusqlite(ReadError::Bound {
            read: "glance.today.tasks",
            bound: MAX_GLANCE_ROWS,
        }));
    }
    Ok(Today { events, tasks })
}
