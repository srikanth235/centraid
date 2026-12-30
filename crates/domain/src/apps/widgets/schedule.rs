use super::{
    Clock,
    facts::{Event, Exception, Fact, Place},
};
use crate::{
    civil::{civil_day, day_start, shift_day, twelve_hour},
    glance::instant_ms,
};
use centraid_vault::time::{
    FireZone,
    recurrence::{ExpandInput, Semantics, expand, shift_temporal},
    zone::{parse_wall_iso, wall_epoch, wall_weekday},
};
use std::collections::{BTreeMap, BTreeSet};

const DAY_MS: i64 = 86_400_000;
/// A repeating event is looked for this far ahead: past the next leap day.
const DATED_AHEAD: i64 = 1500;

pub(super) struct Times<'a> {
    pub clock: &'a Clock<'a>,
    pub day: String,
    pub tomorrow: String,
    pub changes: BTreeSet<i64>,
    midnight: i64,
}

impl<'a> Times<'a> {
    pub fn new(clock: &'a Clock<'a>) -> Option<Self> {
        let day = clock.day();
        let tomorrow = shift_day(&day, 1)?;
        let midnight = instant_ms(&tomorrow, clock.zone).ok()?;
        Some(Self {
            clock,
            day,
            tomorrow,
            changes: BTreeSet::from([midnight]),
            midnight,
        })
    }

    pub fn change(&mut self, ms: i64) {
        if ms > self.clock.now && ms < self.midnight {
            self.changes.insert(ms);
        }
    }

    pub fn change_at(&mut self, hour: u32) {
        if let Ok(ms) = instant_ms(&format!("{}T{hour:02}:00", self.day), self.clock.zone) {
            self.change(ms);
        }
    }

    pub fn wall(&self, hhmm: &str) -> String {
        if self.clock.twelve {
            twelve_hour(hhmm, "AM", "PM").unwrap_or_else(|| hhmm.to_owned())
        } else {
            hhmm.to_owned()
        }
    }

    pub fn time(&self, ms: i64) -> String {
        let wall = self.clock.zone.zoned_parts(ms);
        self.wall(&format!("{:02}:{:02}", wall.hour, wall.minute))
    }

    pub fn hour(&self, hhmm: &str) -> String {
        match hhmm.strip_suffix(":00") {
            Some(hour) if self.clock.twelve => twelve_hour(hhmm, "AM", "PM")
                .map_or_else(|| hour.to_owned(), |text| text.replace(":00", "")),
            Some(hour) => hour.to_owned(),
            None => self
                .wall(hhmm)
                .trim_end_matches([' ', 'A', 'P', 'M'])
                .to_owned(),
        }
    }

    pub fn day_of(&self, ms: i64) -> String {
        civil_day(self.clock.zone.zoned_parts(ms))
    }

    pub fn days_to(&self, day: &str) -> Option<i64> {
        Some((wall_epoch(parse_wall_iso(day)?) - wall_epoch(parse_wall_iso(&self.day)?)) / DAY_MS)
    }

    pub fn when(&self, day: &str) -> String {
        if day == self.day {
            "Today".into()
        } else if day == self.tomorrow {
            "Tomorrow".into()
        } else {
            short_date(day).unwrap_or_else(|| day.to_owned())
        }
    }

    pub fn birthday(&self, date: &str) -> Option<Birthday> {
        let year = self.day.get(..4)?.parse::<i64>().ok()?;
        let born = date.get(..4)?.parse::<i64>().ok();
        let suffix = date.get(date.len().checked_sub(5)?..)?;
        for y in [year, year + 1] {
            let mut next = format!("{y:04}-{suffix}");
            if suffix == "02-29" && parse_wall_iso(&next).is_none() {
                next = format!("{y:04}-02-28");
            }
            if next >= self.day {
                return Some(Birthday {
                    days: self.days_to(&next)?,
                    day: next,
                    turns: born.map(|b| y - b).filter(|age| *age > 0),
                });
            }
        }
        None
    }
}

pub(super) struct Birthday {
    pub days: i64,
    pub day: String,
    pub turns: Option<i64>,
}

pub(super) const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

pub(super) fn weekday(day: &str) -> Option<&'static str> {
    let wall = parse_wall_iso(day)?;
    WEEKDAYS
        .get(usize::try_from(wall_weekday(wall)).ok()?)
        .copied()
}

pub(super) fn short_date(day: &str) -> Option<String> {
    let wall = parse_wall_iso(day)?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(usize::try_from(wall.month - 1).ok()?)?;
    Some(format!("{} {} {month}", weekday(day)?.get(..3)?, wall.day))
}

#[derive(Debug, Clone)]
pub(super) struct Appointment {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub day: String,
    pub place: Place,
}

fn duration(start: &str, end: Option<&str>, timing: &str) -> i64 {
    let Some(end) = end else {
        return if timing == "all-day" { DAY_MS } else { 0 };
    };
    let utc = FireZone::named("UTC").ok();
    let ms = |s| utc.as_ref().and_then(|z| instant_ms(s, z).ok());
    ms(end)
        .zip(ms(start))
        .map_or(0, |(b, a)| b.saturating_sub(a))
}

type Exceptions<'f> = BTreeMap<(&'f str, &'f str), &'f Exception>;

fn exceptions(facts: &[Fact]) -> Exceptions<'_> {
    let mut held = BTreeMap::new();
    for fact in facts {
        if let Fact::Exception(change) = fact {
            held.entry((change.id.as_str(), change.key.as_str()))
                .or_insert(change);
        }
    }
    held
}

struct Expansion<'f> {
    changes: Exceptions<'f>,
    zone: &'f FireZone,
}

impl Expansion<'_> {
    fn made(
        &self,
        id: &str,
        title: &str,
        at: &str,
        end: &str,
        place: Place,
    ) -> Option<Appointment> {
        let start = instant_ms(at, self.zone).ok()?;
        Some(Appointment {
            id: id.to_owned(),
            title: title.to_owned(),
            start,
            end: instant_ms(end, self.zone).ok()?.max(start),
            all_day: at.len() == 10,
            day: civil_day(self.zone.zoned_parts(start)),
            place,
        })
    }

    fn moved(&self, change: &Exception) -> Option<Appointment> {
        if change.cancelled {
            return None;
        }
        let at = change.starts.as_ref()?;
        let end = change.ends.clone().unwrap_or_else(|| {
            shift_temporal(
                at,
                duration(&change.base, change.base_end.as_deref(), &change.timing),
            )
        });
        self.made(&change.id, &change.title, at, &end, change.place.clone())
    }

    fn of(&self, event: &Event, from: &str, through: &str, most: usize) -> Vec<Appointment> {
        let delta = duration(&event.starts, event.ends.as_deref(), &event.timing);
        let Some(rule) = &event.rule else {
            return self
                .made(
                    &event.id,
                    &event.title,
                    &event.starts,
                    &shift_temporal(&event.starts, delta),
                    Place::default(),
                )
                .into_iter()
                .collect();
        };
        self.repeats(event, rule, delta, from, through, most)
            .unwrap_or_default()
    }

    fn repeats(
        &self,
        event: &Event,
        rule: &str,
        delta: i64,
        from: &str,
        through: &str,
        most: usize,
    ) -> Option<Vec<Appointment>> {
        let lo = shift_day(from, -(delta / DAY_MS + 1))?;
        let (from, to, semantics) = match &*event.timing {
            "zoned" => (
                day_start(self.zone, &lo)?,
                day_start(self.zone, through)?,
                Semantics::Zoned,
            ),
            "floating" => (
                format!("{lo}T00:00"),
                format!("{through}T00:00"),
                Semantics::Floating,
            ),
            _ => (lo, through.to_owned(), Semantics::AllDay),
        };
        let input = ExpandInput::new(rule, &event.starts, &from, &to)
            .with_semantics(semantics)
            .at_most(most);
        let named = event
            .zone
            .as_deref()
            .map(FireZone::named)
            .transpose()
            .ok()?;
        let items = if let Some(z) = &named {
            expand(&input.in_zone(z))
        } else {
            expand(&input)
        };
        Some(
            items
                .into_iter()
                .filter_map(|item| {
                    let key = crate::glance::recurrence_key(&event.timing, &item);
                    let change = self
                        .changes
                        .get(&(event.id.as_str(), key.as_str()))
                        .or_else(|| {
                            self.changes
                                .get(&(event.id.as_str(), item.original_start.as_str()))
                        });
                    if change.is_some_and(|c| c.cancelled || c.starts.is_some()) {
                        return None;
                    }
                    let end = change
                        .and_then(|c| c.ends.clone())
                        .unwrap_or_else(|| shift_temporal(&item.start, delta));
                    self.made(
                        &event.id,
                        change.map_or(event.title.as_str(), |c| c.title.as_str()),
                        &item.start,
                        &end,
                        change.map(|c| c.place.clone()).unwrap_or_default(),
                    )
                })
                .collect(),
        )
    }
}

/// Everything on today and the days after it that is not over before today starts.
pub(super) fn events(times: &mut Times<'_>, facts: &[Fact], days: i64) -> Option<Vec<Appointment>> {
    let zone = times.clock.zone;
    let through = shift_day(&times.day, days)?;
    let since = instant_ms(&times.day, zone).ok()?;
    let until = instant_ms(&through, zone).ok()?;
    let expansion = Expansion {
        changes: exceptions(facts),
        zone,
    };
    let mut out = BTreeMap::new();
    let listed = facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::Event(event) => Some(event.id.as_str()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let dated = facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::Dated(event, _) => Some(event.id.as_str()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let moved = expansion
        .changes
        .values()
        .filter(|change| listed.contains(&*change.id) || !dated.contains(&*change.id))
        .filter_map(|change| expansion.moved(change));
    let planned = facts.iter().flat_map(|fact| match fact {
        Fact::Event(event) => expansion.of(event, &times.day, &through, 64),
        _ => Vec::new(),
    });
    for item in moved.chain(planned) {
        if item.end.max(item.start.saturating_add(1)) > since && item.start < until {
            out.insert((item.start, item.id.clone()), item);
        }
    }
    let out = out.into_values().collect::<Vec<_>>();
    for item in &out {
        times.change(item.start);
        times.change(item.end);
        times.change(item.start - super::LAST_HOUR);
    }
    Some(out)
}

/// The next time a chosen event comes round, or the last time it did.
pub(super) fn dated(times: &Times<'_>, facts: &[Fact], id: &str) -> Option<Appointment> {
    let event = facts.iter().find_map(|fact| match fact {
        Fact::Dated(event, _) if event.id == id => Some(event),
        _ => None,
    })?;
    let expansion = Expansion {
        changes: exceptions(facts),
        zone: times.clock.zone,
    };
    let through = shift_day(&times.day, DATED_AHEAD)?;
    let mut found = expansion.of(event, &times.day, &through, 16);
    found.extend(
        expansion
            .changes
            .values()
            .filter(|change| change.id == id)
            .filter_map(|change| expansion.moved(change)),
    );
    found.sort_by_key(|item| item.start);
    let now = times.clock.now;
    let ahead = found
        .iter()
        .position(|item| item.end.max(item.start.saturating_add(1)) > now);
    match ahead {
        Some(at) => Some(found.swap_remove(at)),
        None => found.pop(),
    }
}
