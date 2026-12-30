use std::collections::{BTreeMap, BTreeSet};

use centraid_vault::time::FireZone;
use centraid_vault::time::recurrence::{
    ExceptionAction, ExceptionScope, ExpandInput, Occurrence as Expanded, RecurrenceException,
    Semantics, apply_exceptions, expand, parse_instant_ms, shift_temporal,
};
use rusqlite::Connection;

use crate::apps::calendar::{self, EventSummary, OccurrenceOverride};
use crate::civil::{day_start, shift_day};
use crate::glance::instant_ms;
use crate::read::{Args, Read, ReadError, door::run_on};

pub const MAX_SERIES: usize = 500;
pub const MAX_OCCURRENCES: usize = 9_999;
pub const MAX_WINDOW_DAYS: i64 = 3_660;

#[derive(Debug, Clone, Copy)]
pub struct Window<'a> {
    pub first: &'a str,
    pub last: &'a str,
    pub zone: &'a FireZone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub id: String,
    pub title: String,
    pub starts: String,
    pub ends: Option<String>,
    pub timing: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Occurrences {
    pub rows: Vec<Occurrence>,
    pub capped: bool,
}

struct Bounds {
    first: String,
    last: String,
    from: String,
    to: String,
    floating_from: String,
    floating_to: String,
}

impl Bounds {
    fn of(window: &Window<'_>) -> rusqlite::Result<Self> {
        let invalid = || failed("the event window is invalid");
        let furthest = shift_day(window.first, MAX_WINDOW_DAYS).ok_or_else(invalid)?;
        let last = window.last.min(furthest.as_str()).to_owned();
        let after_last = shift_day(&last, 1).ok_or_else(invalid)?;
        Ok(Self {
            first: window.first.to_owned(),
            from: day_start(window.zone, window.first).ok_or_else(invalid)?,
            to: day_start(window.zone, &after_last).ok_or_else(invalid)?,
            floating_from: format!("{}T00:00", window.first),
            floating_to: format!("{after_last}T00:00"),
            last,
        })
    }

    fn high(&self) -> &str {
        self.to.as_str().max(self.floating_to.as_str())
    }

    fn range(&self, timing: &str, duration: i64) -> rusqlite::Result<(String, String)> {
        match timing {
            "zoned" => {
                let from = instant(&self.from)?;
                Ok((
                    centraid_vault::clock::format_iso_ms(from.saturating_sub(duration)),
                    self.to.clone(),
                ))
            }
            "floating" => Ok((
                shift_temporal(&self.floating_from, -duration),
                self.floating_to.clone(),
            )),
            "all-day" => {
                let days = duration.div_euclid(86_400_000);
                let start = shift_day(&self.first, -days)
                    .ok_or_else(|| failed("the event window is invalid"))?;
                Ok((
                    start,
                    self.floating_to
                        .get(..10)
                        .unwrap_or(&self.floating_to)
                        .to_owned(),
                ))
            }
            _ => Err(failed("a recurring event has an unknown timing")),
        }
    }

    fn overlaps(&self, timing: &str, starts: &str, ends: &str) -> rusqlite::Result<bool> {
        match timing {
            "zoned" => {
                Ok(instant(starts)? < instant(&self.to)? && instant(ends)? > instant(&self.from)?)
            }
            "floating" => {
                Ok(starts < self.floating_to.as_str() && ends > self.floating_from.as_str())
            }
            "all-day" => {
                let start = starts
                    .get(..10)
                    .ok_or_else(|| failed("an all-day start is invalid"))?;
                let end = ends
                    .get(..10)
                    .ok_or_else(|| failed("an all-day end is invalid"))?;
                Ok(start <= self.last.as_str() && end >= self.first.as_str())
            }
            _ => Err(failed("a recurring event has an unknown timing")),
        }
    }
}

fn failed(message: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(message.to_owned())))
}

fn instant(at: &str) -> rusqlite::Result<i64> {
    parse_instant_ms(at).ok_or_else(|| failed("a recurring event has an invalid instant"))
}

fn to_rusqlite(error: ReadError) -> rusqlite::Error {
    match error {
        ReadError::Sql(inner) => inner,
        other => rusqlite::Error::ToSqlConversionFailure(Box::new(other)),
    }
}

fn collect_capped<R>(
    connection: &Connection,
    read: &Read<R>,
    args: &Args,
    cap: usize,
) -> rusqlite::Result<(Vec<R>, bool)> {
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
        if out.len() > cap {
            out.truncate(cap);
            return Ok((out, true));
        }
        match page.next {
            Some(next) if seen.insert(next.clone()) => after = Some(next),
            Some(_) => return Err(to_rusqlite(ReadError::StaleCursor)),
            None => return Ok((out, false)),
        }
    }
}

/// How long a timed event with no end is taken to last.
pub const NO_END_MS: i64 = 60 * 60 * 1000;

fn duration_ms(event: &EventSummary) -> rusqlite::Result<i64> {
    let parsed = event
        .ends
        .as_deref()
        .and_then(parse_instant_ms)
        .zip(parse_instant_ms(&event.starts));
    match parsed {
        Some((end, start)) if end >= start => Ok(end - start),
        Some(_) => Err(failed("a recurring event ends before it starts")),
        None if event.ends.is_none() => Ok(NO_END_MS),
        None => Err(failed("a recurring event has an invalid duration")),
    }
}

fn occurrence_key(timing: &str, wall_start: &str) -> String {
    let width = match timing {
        "zoned" => return wall_start.to_owned(),
        "floating" => 16,
        _ => 10,
    };
    wall_start.chars().take(width).collect()
}

fn summary_of(connection: &Connection, id: &str) -> rusqlite::Result<Option<EventSummary>> {
    let found = run_on(connection, &calendar::BY_ID, &Args::new().text("id", id))
        .map_err(to_rusqlite)?
        .rows
        .into_iter()
        .next();
    Ok(found
        .filter(|detail| detail.rule.is_some() && detail.status != "cancelled")
        .map(|detail| EventSummary {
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
        }))
}

struct Expansion<'a> {
    bounds: Bounds,
    zone: &'a FireZone,
    out: Occurrences,
    spent: usize,
    overrides: usize,
    expanded: BTreeSet<(String, String)>,
}

impl Expansion<'_> {
    fn push(
        &mut self,
        event: &EventSummary,
        row: Option<&OccurrenceOverride>,
        starts: String,
    ) -> rusqlite::Result<()> {
        let duration = duration_ms(event)?;
        let ends = row
            .and_then(|row| row.ends.clone())
            .unwrap_or_else(|| shift_temporal(&starts, duration));
        let timing = row
            .and_then(|row| row.timing.as_deref())
            .unwrap_or(&event.timing);
        if !self.bounds.overlaps(timing, &starts, &ends)? {
            return Ok(());
        }
        if self.out.rows.len() >= MAX_OCCURRENCES {
            self.out.capped = true;
            return Ok(());
        }
        let ends =
            (event.ends.is_some() || row.is_some_and(|row| row.ends.is_some())).then_some(ends);
        self.out.rows.push(Occurrence {
            id: event.id.clone(),
            title: row
                .and_then(|row| row.title.clone())
                .unwrap_or_else(|| event.title.clone()),
            timing: timing.to_owned(),
            starts,
            ends,
        });
        Ok(())
    }

    fn series(&mut self, connection: &Connection, event: &EventSummary) -> rusqlite::Result<()> {
        let Some(rule) = event.rule.as_deref() else {
            return Ok(());
        };
        if centraid_vault::time::rrule::parse(rule).is_none() {
            return Ok(());
        }
        let left = MAX_OCCURRENCES - self.spent;
        if left == 0 {
            self.out.capped = true;
            return Ok(());
        }
        let duration = duration_ms(event)?;
        let (range_from, range_to) = self.bounds.range(&event.timing, duration)?;
        let semantics = match event.timing.as_str() {
            "zoned" => Semantics::Zoned,
            "floating" => Semantics::Floating,
            "all-day" => Semantics::AllDay,
            _ => return Err(failed("a recurring event has an unknown timing")),
        };
        let series_zone = if event.timing == "zoned" {
            let name = event.zone.as_deref().unwrap_or(self.zone.name());
            Some(
                FireZone::named(name)
                    .map_err(|_| failed("a recurring event has an invalid time zone"))?,
            )
        } else {
            None
        };
        let input = ExpandInput::new(rule, &event.starts, &range_from, &range_to)
            .with_semantics(semantics)
            .at_most(left + 1);
        let mut walked = if let Some(zone) = series_zone.as_ref() {
            expand(&input.in_zone(zone))
        } else {
            expand(&input)
        };
        if walked.len() > left {
            walked.truncate(left);
            self.out.capped = true;
        }
        if walked.is_empty() {
            return Ok(());
        }
        self.spent += walked.len();

        let mut wall_keys = BTreeMap::new();
        for occurrence in &walked {
            let key = occurrence_key(&event.timing, &occurrence.wall_start);
            self.expanded.insert((event.id.clone(), key.clone()));
            wall_keys.insert(key, occurrence.wall_start.clone());
        }

        let (low, high) = if let Some(zone) = series_zone.as_ref() {
            let wall = |ms| centraid_vault::time::zone::wall_iso(zone.zoned_parts(ms), true);
            (
                wall(instant(&range_from)? - 86_400_000),
                wall(instant(&range_to)? + 86_400_000),
            )
        } else {
            (range_from, range_to)
        };
        let (overrides, capped) = collect_capped(
            connection,
            &calendar::OCCURRENCES_BY_SERIES,
            &Args::new()
                .text("series_id", event.id.clone())
                .text("low", low)
                .text("high", high),
            MAX_OCCURRENCES - self.overrides,
        )?;
        self.out.capped |= capped;
        self.overrides += overrides.len();
        let mut by_key = BTreeMap::new();
        let mut exceptions = Vec::with_capacity(overrides.len());
        for row in overrides {
            if row.series_timing != event.timing {
                return Err(failed("a recurring exception has mismatched timing"));
            }
            exceptions.push(RecurrenceException {
                original_start: wall_keys
                    .get(&row.original_start)
                    .cloned()
                    .unwrap_or_else(|| row.original_start.clone()),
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

        for occurrence in apply_exceptions(&walked, &exceptions) {
            let key = occurrence_key(&event.timing, &occurrence.wall_start);
            let Expanded { start, .. } = occurrence;
            self.push(event, by_key.get(&key), start)?;
        }
        Ok(())
    }
}

/// Every occurrence of every live series that overlaps the window's days, with overrides applied,
/// in time order. `wanted` narrows it to those series. It stops at its caps and says so.
///
/// # Errors
/// When the store cannot be read or holds an event that cannot be placed in time.
pub fn in_window(
    connection: &Connection,
    window: &Window<'_>,
    wanted: Option<&BTreeSet<String>>,
) -> rusqlite::Result<Occurrences> {
    let mut walk = Expansion {
        bounds: Bounds::of(window)?,
        zone: window.zone,
        out: Occurrences::default(),
        spent: 0,
        overrides: 0,
        expanded: BTreeSet::new(),
    };
    if wanted.is_some_and(BTreeSet::is_empty) || walk.bounds.last < walk.bounds.first {
        return Ok(walk.out);
    }
    let high = walk.bounds.high().to_owned();
    let (series, capped) = collect_capped(
        connection,
        &calendar::RECURRING,
        &Args::new().text("high", high.clone()),
        MAX_SERIES,
    )?;
    walk.out.capped |= capped;
    let mut by_id = BTreeMap::new();
    for event in series {
        if wanted.is_none_or(|ids| ids.contains(&event.id)) {
            walk.series(connection, &event)?;
        }
        by_id.insert(event.id.clone(), event);
    }

    let (moved, capped) = collect_capped(
        connection,
        &calendar::MOVED_OCCURRENCES,
        &Args::new().text("low", "0000").text("high", high),
        MAX_OCCURRENCES,
    )?;
    walk.out.capped |= capped;
    for row in moved {
        if walk
            .expanded
            .contains(&(row.series_id.clone(), row.original_start.clone()))
            || wanted.is_some_and(|ids| !ids.contains(&row.series_id))
        {
            continue;
        }
        if !by_id.contains_key(&row.series_id) {
            // A moved occurrence may land in the window while its series begins after it.
            let Some(event) = summary_of(connection, &row.series_id)? else {
                continue;
            };
            by_id.insert(row.series_id.clone(), event);
        }
        if let (Some(event), Some(starts)) = (by_id.get(&row.series_id), row.starts.clone()) {
            walk.push(event, Some(&row), starts)?;
        }
    }

    let mut keyed = walk
        .out
        .rows
        .into_iter()
        .map(|row| Ok((instant_ms(&row.starts, window.zone)?, row)))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    keyed.sort_by(|left, right| {
        (left.0, &left.1.id, &left.1.title).cmp(&(right.0, &right.1.id, &right.1.title))
    });
    walk.out.rows = keyed.into_iter().map(|(_, row)| row).collect();
    Ok(walk.out)
}
