use std::collections::BTreeMap;

use centraid_domain::apps::calendar;
use centraid_domain::apps::cards::{self, EventCard};
use centraid_domain::civil::shift_day;
use centraid_domain::read::Args;
use centraid_vault::clock::format_iso_ms;
use centraid_vault::time::recurrence::{
    NextOccurrenceInput, RecurrenceAnchor, next_occurrence, parse_instant_ms, shift_temporal,
};
use centraid_vault::time::temporal::floating_minute;
use centraid_vault::time::zone::{FireZone, parse_wall_iso, wall_iso};

use super::say::{Context, Days};
use super::{Item, Reads};

const AHEAD: i64 = 400;

pub(super) struct Series<'a> {
    pub id: &'a str,
    pub rule: &'a str,
    pub starts: &'a str,
    pub ends: Option<&'a str>,
    pub timing: &'a str,
    pub zone: Option<&'a str>,
}

pub(super) fn next(
    reads: &mut impl Reads,
    cx: &Context,
    series: &Series<'_>,
    days: Option<&Days>,
) -> Option<(String, Option<String>)> {
    let day = days.map_or(cx.today.as_str(), |days| days.from.as_str());
    let zone = series.zone.and_then(|zone| FireZone::named(zone).ok());
    let zoned = series.timing == "zoned";
    let mut after = if series.timing == "all-day" {
        shift_day(day, -1)?
    } else if zoned {
        let from = days.map_or(cx.now_ms, |_| {
            parse_wall_iso(&format!("{day}T00:00")).map_or(cx.now_ms, |midnight| {
                parse_instant_ms(&cx.zone.resolve_wall_time_forward(midnight).instant)
                    .map_or(cx.now_ms, |midnight| midnight - 1)
            })
        });
        format_iso_ms(from)
    } else if days.is_some() {
        format!("{}T23:59", shift_day(day, -1)?)
    } else {
        cx.now()
    };
    let changed = reads.rows(
        &calendar::OCCURRENCES_BY_SERIES,
        &Args::new()
            .text("series_id", series.id)
            .text("low", shift_day(day, -2)?)
            .text("high", shift_day(day, AHEAD)?),
    );
    let length = series.ends.and_then(|ends| {
        parse_instant_ms(ends)
            .zip(parse_instant_ms(series.starts))
            .map(|(end, start)| end - start)
    });
    for _ in 0..=changed.len() {
        let next = next_occurrence(&NextOccurrenceInput {
            rrule: series.rule,
            scheduled_start: series.starts,
            after: &after,
            zone: zone.as_ref(),
            anchor: RecurrenceAnchor::Scheduled,
        })?;
        let key = match (&zone, zoned) {
            (Some(zone), true) => wall_iso(zone.zoned_parts(parse_instant_ms(&next)?), true),
            _ => next.clone(),
        };
        let own = changed
            .iter()
            .find(|row| key.starts_with(&row.original_start));
        if own.is_none_or(|row| !row.cancelled) {
            let starts = own.and_then(|row| row.starts.clone()).unwrap_or(next);
            let ends = own.and_then(|row| row.ends.clone()).or_else(|| {
                length.map(|ms| {
                    let end = shift_temporal(&starts, ms);
                    floating_minute(&end).unwrap_or(end)
                })
            });
            return Some((starts, ends));
        }
        after = next;
    }
    None
}

pub(super) fn placed(
    reads: &mut impl Reads,
    cx: &Context,
    held: &[Item],
    days: Option<&Days>,
) -> Vec<(String, EventCard)> {
    let mut events: Vec<EventCard> = Vec::new();
    for batch in held.chunks(cards::BATCH) {
        let ids: Vec<String> = batch.iter().map(|item| item.id.clone()).collect();
        events.extend(reads.rows(&cards::EVENTS, &cards::args(&ids)));
    }
    let far = shift_day(&cx.today, AHEAD).unwrap_or_else(|| cx.today.clone());
    let repeats: BTreeMap<String, calendar::EventSummary> = if events.is_empty() {
        BTreeMap::new()
    } else {
        reads
            .every(&calendar::RECURRING, &Args::new().text("high", far))
            .into_iter()
            .map(|event| (event.id.clone(), event))
            .collect()
    };
    for event in &mut events {
        if let Some(series) = repeats.get(&event.id)
            && let Some((starts, ends)) = next(
                reads,
                cx,
                &Series {
                    id: &series.id,
                    rule: series.rule.as_deref().unwrap_or_default(),
                    starts: &series.starts,
                    ends: series.ends.as_deref(),
                    timing: &series.timing,
                    zone: series.zone.as_deref(),
                },
                days,
            )
        {
            event.starts = starts;
            event.ends = ends;
        }
    }
    let now = cx.now();
    let mut coming = Vec::new();
    let mut over = Vec::new();
    for event in events {
        let start = cx.wall(&event.starts).unwrap_or_default();
        let last = event
            .ends
            .as_deref()
            .and_then(|end| cx.wall(end))
            .unwrap_or_else(|| start.clone());
        let past = if last.len() > 10 {
            last < now
        } else {
            last < cx.today
        };
        if past { &mut over } else { &mut coming }.push((start, event));
    }
    coming.sort_by(|a, b| a.0.cmp(&b.0));
    over.sort_by(|a, b| b.0.cmp(&a.0));
    coming.extend(over);
    coming
}
