//! Lists the vault cannot page in SQL: events once repeating ones are placed on their days, and
//! the tasks under one list in the member's own order. Read whole under a cap, ordered here.

use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::apps::calendar;
use centraid_domain::chat_query::{self as compile, Compiled, EventRows, Filter, Predicate};
use centraid_domain::civil::{civil_day, civil_minute, shift_day};
use centraid_domain::glance::instant_ms;
use centraid_domain::occurrences::{self, Occurrence, Window};
use centraid_domain::read::{Args, door::run_on};
use centraid_vault::rusqlite::{Connection, params_from_iter};
use centraid_vault::time::zone::FireZone;

pub(super) const ROW_CAP: usize = 1_000;
const OPEN_DAYS: i64 = 366;
const FAR_DAYS: i64 = 5 * OPEN_DAYS;

#[derive(Clone)]
pub(super) struct Row {
    pub key: Vec<u8>,
    pub order: i64,
    pub title: String,
    pub facts: String,
    pub day: String,
    pub minutes: Option<i64>,
    /// Never makes the member busy: marked free, cancelled, or a whole day that is not part of a longer one.
    pub open: bool,
}

pub(super) struct Listing {
    /// One row per item, in order.
    pub rows: Vec<Row>,
    /// Every occurrence, in order; the rows again where nothing repeats.
    pub every: Vec<Row>,
    pub capped: bool,
}

impl Listing {
    fn of(mut every: Vec<Row>, capped: bool) -> Self {
        every.sort_by(|a, b| (a.order, &a.key).cmp(&(b.order, &b.key)));
        let mut seen = BTreeSet::new();
        let mut rows: Vec<Row> = every
            .iter()
            .filter(|row| seen.insert(row.key.clone()))
            .cloned()
            .collect();
        let capped = capped || rows.len() > ROW_CAP;
        rows.truncate(ROW_CAP);
        Self {
            rows,
            every,
            capped,
        }
    }

    /// The keys of the listed items, last first, as a working set holds them.
    pub(super) fn ids(&self) -> Vec<[u8; 16]> {
        self.rows
            .iter()
            .rev()
            .filter_map(|row| <[u8; 16]>::try_from(row.key.as_slice()).ok())
            .collect()
    }
}

struct RawEvent {
    key: Vec<u8>,
    starts: String,
    ends: Option<String>,
    title: String,
    facts: String,
    availability: String,
    cancelled: bool,
    timing: String,
}

impl RawEvent {
    fn open(&self, timing: &str, starts: &str, ends: Option<&str>) -> bool {
        self.availability == "free"
            || self.cancelled
            || (timing == "all-day"
                && ends.is_none_or(|end| end.is_empty() || end.get(..10) == starts.get(..10)))
    }
}

fn event_read(conn: &Connection, query: &Compiled) -> Result<Vec<RawEvent>, String> {
    let mut stmt = conn.prepare_cached(&query.sql).map_err(|e| e.to_string())?;
    stmt.query_map(
        params_from_iter(super::query::values(&query.binds)),
        |row| {
            Ok(RawEvent {
                key: row.get(0)?,
                starts: row.get(1)?,
                ends: row.get(2)?,
                title: row.get(3)?,
                facts: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                availability: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                timing: row.get(6)?,
                cancelled: row.get(7)?,
            })
        },
    )
    .map_err(|e| e.to_string())?
    .collect::<Result<_, _>>()
    .map_err(|e| e.to_string())
}

/// The facts of one occurrence: the series' own, with that occurrence's start and end.
pub(super) fn placed(facts: &str, starts: &str, ends: Option<&str>) -> String {
    let rest = facts.split_once(' ').map_or("", |(_, rest)| rest);
    match ends.filter(|end| !end.is_empty()) {
        Some(end) => format!("{starts}–{end} {rest}"),
        None => format!("{starts} {rest}"),
    }
}

fn date_cmp(name: &str) -> Option<&'static str> {
    let suffix = name
        .strip_prefix("start")
        .or_else(|| name.strip_prefix("date"))?;
    ["", "_before", "_through", "_after", "_from", "_not"]
        .into_iter()
        .find(|known| *known == suffix)
}

fn is_dated(filter: &Filter) -> bool {
    filter.name == "upcoming" || date_cmp(&filter.name).is_some()
}

fn any_dated(pred: &Predicate) -> bool {
    pred.fields.iter().any(is_dated) || pred.except.iter().any(any_dated)
}

fn undated(pred: &Predicate) -> Predicate {
    let mut out = pred.clone();
    out.fields.retain(|filter| !is_dated(filter));
    out.except = pred
        .except
        .iter()
        .filter(|except| !any_dated(except))
        .cloned()
        .collect();
    out
}

#[derive(Default)]
struct Span {
    first: Option<String>,
    last: Option<String>,
    /// The window names whole days, so what is already running on the first one belongs to it.
    covering: bool,
    times: Option<(i64, i64)>,
    live_at: Option<i64>,
    begins_before: Option<i64>,
    upcoming: Option<(i64, String)>,
    not: Vec<(String, String)>,
}

fn later(held: &mut Option<String>, day: String) {
    if held.as_ref().is_none_or(|h| *h < day) {
        *held = Some(day);
    }
}

fn earlier(held: &mut Option<String>, day: String) {
    if held.as_ref().is_none_or(|h| *h > day) {
        *held = Some(day);
    }
}

impl Span {
    /// None when no filter bounds the events from below: the list is then read as stored.
    fn of(pred: &Predicate, zone: &FireZone) -> Option<Self> {
        let mut span = Self::default();
        let mut excluding = false;
        for filter in &pred.fields {
            let value = filter.value.as_str();
            if filter.name == "upcoming" {
                let at = instant_ms(value, zone).ok()?;
                later(&mut span.first, value.get(..10)?.to_owned());
                span.upcoming = Some((at, value.get(..16)?.to_owned()));
                continue;
            }
            let Some(cmp) = date_cmp(&filter.name) else {
                continue;
            };
            let days = compile::day_span(value)?;
            let minute = (value.len() == 16)
                .then(|| instant_ms(value, zone).ok())
                .flatten();
            match cmp {
                "" => {
                    later(&mut span.first, days.first);
                    earlier(&mut span.last, days.last);
                    span.covering = true;
                    if let Some((lo, hi)) = &days.times {
                        span.times = instant_ms(lo, zone).ok().zip(instant_ms(hi, zone).ok());
                    }
                }
                "_from" | "_after" if minute.is_some() => {
                    later(&mut span.first, days.first);
                    span.live_at = minute;
                }
                "_through" | "_before" if minute.is_some() => {
                    earlier(&mut span.last, days.last);
                    span.begins_before = minute;
                }
                "_from" => later(&mut span.first, days.first),
                "_after" => later(&mut span.first, shift_day(&days.last, 1)?),
                "_through" => earlier(&mut span.last, days.last),
                "_before" => earlier(&mut span.last, shift_day(&days.first, -1)?),
                _ => {
                    excluding = true;
                    span.not.push((days.first, days.last));
                }
            }
        }
        if excluding {
            span.covering = false;
        }
        span.first.is_some().then_some(span)
    }

    fn last_day(&self) -> Option<String> {
        match &self.last {
            Some(last) => Some(last.clone()),
            None => shift_day(self.first.as_deref()?, OPEN_DAYS),
        }
    }

    /// Whether a timed event is running inside the time of day asked for.
    fn overlaps(&self, starts: &str, ends: Option<&str>, timing: &str, zone: &FireZone) -> bool {
        let Some((lo, hi)) = self.times else {
            return true;
        };
        if timing == "all-day" {
            return true;
        }
        let Ok(at) = instant_ms(starts, zone) else {
            return false;
        };
        let end = end_ms(at, ends, zone);
        at < hi && end > lo
    }

    fn holds(&self, occurrence: &Occurrence, at: i64, day: &str, zone: &FireZone) -> bool {
        let Some(first) = self.first.as_deref() else {
            return false;
        };
        let all_day = occurrence.timing == "all-day";
        if day < first && !(self.covering && all_day) {
            return false;
        }
        if self
            .not
            .iter()
            .any(|(lo, hi)| lo.as_str() <= day && day <= hi.as_str())
        {
            return false;
        }
        let end = end_ms(at, occurrence.ends.as_deref(), zone);
        if !self.overlaps(
            &occurrence.starts,
            occurrence.ends.as_deref(),
            &occurrence.timing,
            zone,
        ) {
            return false;
        }
        if let Some(live) = self.live_at
            && !all_day
            && end <= live
        {
            return false;
        }
        if self.begins_before.is_some_and(|limit| at >= limit) && !all_day {
            return false;
        }
        match &self.upcoming {
            Some((now, _)) if occurrence.timing == "zoned" => at >= *now,
            Some((_, wall)) => occurrence.starts.as_str() >= wall.as_str(),
            None => true,
        }
    }
}

fn local_day(starts: &str, at: i64, zone: &FireZone) -> String {
    if starts.ends_with('Z') {
        civil_day(zone.zoned_parts(at))
    } else {
        starts.get(..10).unwrap_or(starts).to_owned()
    }
}

fn end_ms(at: i64, ends: Option<&str>, zone: &FireZone) -> i64 {
    match ends.filter(|end| !end.is_empty()) {
        Some(end) => instant_ms(end, zone).map_or(at + 1, |end| end.max(at + 1)),
        None => at + occurrences::NO_END_MS,
    }
}

fn minutes(starts: &str, ends: Option<&str>, zone: &FireZone) -> Option<i64> {
    let start = instant_ms(starts, zone).ok()?;
    let end = instant_ms(ends?, zone).ok()?;
    (end >= start).then_some((end - start) / 60_000)
}

fn event_row(event: RawEvent, first: &str, zone: &FireZone) -> Result<Row, String> {
    let at = instant_ms(&event.starts, zone).map_err(|e| e.to_string())?;
    let day = local_day(&event.starts, at, zone);
    Ok(Row {
        open: event.open(&event.timing, &event.starts, event.ends.as_deref()),
        key: event.key,
        order: at,
        title: event.title,
        minutes: minutes(&event.starts, event.ends.as_deref(), zone),
        facts: event.facts,
        day: if day.as_str() < first {
            first.to_owned()
        } else {
            day
        },
    })
}

fn zone_of(tz: &str) -> Result<FireZone, String> {
    FireZone::named(if tz.is_empty() { "UTC" } else { tz })
        .or_else(|_| FireZone::named("UTC"))
        .map_err(|e| e.to_string())
}

fn zone_in<'a>(pred: &'a Predicate, tz: &'a str) -> &'a str {
    pred.fields
        .iter()
        .find(|filter| is_dated(filter))
        .map_or(tz, |filter| filter.zone.as_str())
}

/// The events a predicate with a date window matches, repeating ones on their days.
pub(super) fn events(
    conn: &Connection,
    pred: &Predicate,
    tz: &str,
) -> Result<Option<Listing>, String> {
    let zone = zone_of(zone_in(pred, tz))?;
    let Some(span) = Span::of(pred, &zone) else {
        return Ok(None);
    };
    let (Some(first), Some(last)) = (span.first.clone(), span.last_day()) else {
        return Ok(None);
    };
    let read = |predicate: &Predicate, rows: EventRows| {
        compile::event_rows(predicate, &rows)
            .map_err(|e| e.0)
            .and_then(|query| event_read(conn, &query))
    };
    let mut every = Vec::new();
    let single = read(
        pred,
        EventRows::Single {
            descending: false,
            limit: ROW_CAP + 1,
        },
    )?;
    let mut capped = single.len() > ROW_CAP;
    for event in single.into_iter().take(ROW_CAP) {
        every.push(event_row(event, &first, &zone)?);
    }
    let bare = undated(pred);
    if span.covering && span.upcoming.is_none() && first <= last {
        let low = shift_day(&first, -8).ok_or("Invalid calendar day.")?;
        let running = [
            EventRows::OngoingShort {
                low,
                first: first.clone(),
            },
            EventRows::OngoingLong {
                first: first.clone(),
            },
        ];
        for rows in running {
            for event in read(&bare, rows)? {
                if span.overlaps(&event.starts, event.ends.as_deref(), &event.timing, &zone) {
                    every.push(event_row(event, &first, &zone)?);
                }
            }
        }
    }

    let series: BTreeMap<String, RawEvent> = read(
        &bare,
        EventRows::Series {
            limit: occurrences::MAX_SERIES,
        },
    )?
    .into_iter()
    .filter_map(|event| {
        centraid_vault::id::format_id_bytes(&event.key)
            .ok()
            .map(|id| (id, event))
    })
    .collect();
    let wanted: BTreeSet<String> = series.keys().cloned().collect();
    let window = Window {
        first: &first,
        last: &last,
        zone: &zone,
    };
    let walked = occurrences::in_window(conn, &window, Some(&wanted)).map_err(|e| e.to_string())?;
    capped |= walked.capped;
    let mut dropped = BTreeSet::new();
    for except in pred.except.iter().filter(|except| any_dated(except)) {
        if let Some(listing) = events(conn, except, tz)? {
            dropped.extend(listing.every.into_iter().map(|row| (row.key, row.order)));
        }
    }
    for occurrence in walked.rows {
        let Some(event) = series.get(&occurrence.id) else {
            continue;
        };
        let at = instant_ms(&occurrence.starts, &zone).map_err(|e| e.to_string())?;
        let day = local_day(&occurrence.starts, at, &zone);
        if !span.holds(&occurrence, at, &day, &zone) || dropped.contains(&(event.key.clone(), at)) {
            continue;
        }
        let ends = occurrence.ends.as_deref();
        every.push(Row {
            open: event.open(&occurrence.timing, &occurrence.starts, ends),
            key: event.key.clone(),
            order: at,
            minutes: minutes(&occurrence.starts, ends, &zone),
            facts: placed(&event.facts, &occurrence.starts, ends),
            title: occurrence.title,
            day: if day < first { first.clone() } else { day },
        });
    }
    Ok(Some(Listing::of(every, capped)))
}

/// The tasks under one list or task, in the member's order.
pub(super) fn children(conn: &Connection, pred: &Predicate) -> Result<Listing, String> {
    let query = compile::child_rows(pred, ROW_CAP + 1).map_err(|e| e.0)?;
    let mut stmt = conn.prepare_cached(&query.sql).map_err(|e| e.to_string())?;
    let mut rows = stmt
        .query_map(
            params_from_iter(super::query::values(&query.binds)),
            |row| {
                let position: f64 = row.get(1)?;
                let bits = i64::from_ne_bytes(position.to_bits().to_ne_bytes());
                Ok(Row {
                    key: row.get(0)?,
                    order: bits ^ (((bits >> 63).cast_unsigned() >> 1).cast_signed()),
                    title: row.get(2)?,
                    facts: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    day: String::new(),
                    minutes: None,
                    open: false,
                })
            },
        )
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let capped = rows.len() > ROW_CAP;
    rows.truncate(ROW_CAP);
    Ok(Listing::of(rows, capped))
}

/// For repeating events listed outside any date window: the start and end of each one's next
/// occurrence that is not over, or of its last when the series has ended.
pub(super) fn current(
    conn: &Connection,
    ids: &BTreeSet<String>,
    tz: &str,
    now_ms: i64,
) -> Result<BTreeMap<String, (String, Option<String>)>, String> {
    let mut found = BTreeMap::new();
    if ids.is_empty() {
        return Ok(found);
    }
    let zone = zone_of(tz)?;
    let today = civil_day(zone.zoned_parts(now_ms));
    let now_wall = civil_minute(zone.zoned_parts(now_ms));
    let over = |occurrence: &Occurrence| {
        let end = occurrence.ends.as_deref().unwrap_or(&occurrence.starts);
        match occurrence.timing.as_str() {
            "all-day" => end < today.as_str(),
            "floating" => end <= now_wall.as_str(),
            _ => instant_ms(end, &zone).is_ok_and(|end| end <= now_ms),
        }
    };
    let walk = |first: &str, last: &str, wanted: &BTreeSet<String>| {
        occurrences::in_window(
            conn,
            &Window {
                first,
                last,
                zone: &zone,
            },
            Some(wanted),
        )
        .map_err(|e| e.to_string())
    };
    let mut missing = ids.clone();
    for days in [OPEN_DAYS, FAR_DAYS] {
        if missing.is_empty() {
            return Ok(found);
        }
        let last = shift_day(&today, days).ok_or("Invalid calendar day.")?;
        for occurrence in walk(&today, &last, &missing)?.rows {
            if !over(&occurrence) && !found.contains_key(&occurrence.id) {
                found.insert(occurrence.id, (occurrence.starts, occurrence.ends));
            }
        }
        missing.retain(|id| !found.contains_key(id));
    }
    let floor = shift_day(&today, -occurrences::MAX_WINDOW_DAYS).ok_or("Invalid calendar day.")?;
    for id in missing {
        let Some(anchor) = run_on(conn, &calendar::EVENT_START, &Args::new().text("id", &id))
            .map_err(|e| e.to_string())?
            .rows
            .into_iter()
            .next()
            .and_then(|starts| starts.get(..10).map(str::to_owned))
        else {
            continue;
        };
        let wanted = BTreeSet::from([id.clone()]);
        if let Some(last) = walk(&anchor.max(floor.clone()), &today, &wanted)?
            .rows
            .pop()
        {
            found.insert(id, (last.starts, last.ends));
        }
    }
    Ok(found)
}
