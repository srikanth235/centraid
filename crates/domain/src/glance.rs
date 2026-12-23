use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;

use crate::apps::{self, calendar, entity, reminders};
use crate::occurrences;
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

fn collect_all(
    connection: &Connection,
    read: &Read<apps::Item>,
    args: &Args,
) -> rusqlite::Result<Vec<apps::Item>> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    let mut seen = BTreeSet::new();
    loop {
        let mut ask = args.clone();
        if let Some(cursor) = after {
            ask = ask.after(cursor);
        }
        let page = run_on(connection, read, &ask).map_err(to_rusqlite)?;
        out.extend(page.rows);
        if out.len() > MAX_GLANCE_ROWS {
            return Err(to_rusqlite(ReadError::Bound {
                read: read.decl.name,
                bound: MAX_GLANCE_ROWS,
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

fn glance_error(message: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(message.to_owned())))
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
    let short_events = collect_all(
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
    )?;
    let long_events = collect_all(
        connection,
        &calendar::TODAY_LONG,
        &Args::new().day("day", day.day),
    )?;
    let task_low = day.day.min(day.from);
    let task_high = day.to.max(day.floating_to);
    let due_tasks = collect_all(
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
    )?;
    let scheduled_tasks = collect_all(
        connection,
        &reminders::TODAY_SCHEDULED,
        &Args::new().day("day", day.day),
    )?;
    let mut events = merge_sorted(short_events, long_events);
    let window = occurrences::Window {
        first: day.day,
        last: day.day,
        zone: day.zone,
    };
    let repeating = occurrences::in_window(connection, &window, None)?;
    if repeating.capped {
        return Err(to_rusqlite(ReadError::Bound {
            read: "glance.today.series",
            bound: occurrences::MAX_SERIES,
        }));
    }
    events.extend(repeating.rows.into_iter().map(|row| Item {
        id: row.id,
        title: row.title,
        at: row.starts,
    }));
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
