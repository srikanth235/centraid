use super::{Clock, Fact};
use crate::{
    civil::{civil_day, day_start, shift_day, twelve_hour},
    glance::instant_ms,
};
use centraid_vault::{
    commands::widget::Layout,
    time::{
        FireZone,
        recurrence::{ExpandInput, Semantics, expand, shift_temporal},
        zone::{parse_wall_iso, wall_epoch},
    },
};
use std::collections::{BTreeMap, BTreeSet};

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

    pub fn time(&self, ms: i64) -> String {
        let wall = self.clock.zone.zoned_parts(ms);
        let value = format!("{:02}:{:02}", wall.hour, wall.minute);
        if self.clock.twelve {
            twelve_hour(&value, "AM", "PM").unwrap_or(value)
        } else {
            value
        }
    }

    pub fn when(&self, day: &str) -> String {
        if day == self.day {
            "Today".into()
        } else if day == self.tomorrow {
            "Tomorrow".into()
        } else {
            day.to_owned()
        }
    }

    pub fn due(&mut self, at: &str) -> Option<String> {
        let ms = instant_ms(at, self.clock.zone).ok()?;
        self.change(ms);
        let date = civil_day(self.clock.zone.zoned_parts(ms));
        let day = self.when(&date);
        Some(if at.len() == 10 {
            day
        } else {
            format!("{day} {}", self.time(ms))
        })
    }

    pub fn birthday(&self, date: &str) -> Option<(i64, String, Option<i64>)> {
        let year = self.day.get(..4)?.parse::<i64>().ok()?;
        let born = date.get(..4)?.parse::<i64>().ok();
        let suffix = date.get(date.len().checked_sub(5)?..)?;
        for y in [year, year + 1] {
            let mut next = format!("{y:04}-{suffix}");
            if suffix == "02-29" && parse_wall_iso(&next).is_none() {
                next = format!("{y:04}-02-28");
            }
            if next >= self.day {
                let days = (wall_epoch(parse_wall_iso(&next)?)
                    - wall_epoch(parse_wall_iso(&self.day)?))
                    / 86_400_000;
                return Some((days, next, born.map(|b| y - b).filter(|age| *age > 0)));
            }
        }
        None
    }
}

pub(super) struct Appointment {
    pub id: String,
    pub title: String,
    pub when: String,
    pub tomorrow: bool,
}

fn duration(start: &str, end: Option<&str>, timing: &str) -> i64 {
    let Some(end) = end else {
        return if timing == "all-day" { 86_400_000 } else { 0 };
    };
    let utc = FireZone::named("UTC").ok();
    let ms = |s| utc.as_ref().and_then(|z| instant_ms(s, z).ok());
    ms(end)
        .zip(ms(start))
        .map_or(0, |(b, a)| b.saturating_sub(a))
}

pub(super) fn events(
    times: &mut Times<'_>,
    facts: &[Fact],
    layout: Layout,
) -> Option<Vec<Appointment>> {
    let zone = times.clock.zone;
    let through = shift_day(
        &times.day,
        match layout {
            Layout::Week => 7,
            Layout::Evening => 2,
            _ => 1,
        },
    )?;
    let until = instant_ms(&through, zone).ok()?;
    let mut out = BTreeMap::new();
    let mut exceptions = BTreeMap::new();
    let today = times.day.clone();
    let mut emit = |id: &str, title: &str, at: &str, end: &str| {
        let Ok(start) = instant_ms(at, zone) else {
            return;
        };
        let Ok(finish) = instant_ms(end, zone) else {
            return;
        };
        if finish.max(start.saturating_add(1)) <= times.clock.now || start >= until {
            return;
        }
        times.change(start);
        times.change(finish.max(start.saturating_add(1)));
        let day = civil_day(zone.zoned_parts(start));
        let mut when = if at.len() == 10 {
            "All day".into()
        } else {
            times.time(start)
        };
        if day > times.day {
            when = format!("{} {when}", times.when(&day));
        } else if start < times.clock.now && at.len() > 10 {
            when = format!("Until {}", times.time(finish));
        }
        out.insert(
            (start, id.to_owned()),
            Appointment {
                id: id.to_owned(),
                title: title.to_owned(),
                when,
                tomorrow: day == times.tomorrow,
            },
        );
    };
    for fact in facts {
        if let Fact::Exception(id, title, key, start, end, cancelled, base, stop, timing) = fact {
            if exceptions
                .insert((id, key.as_str()), (*cancelled, title, start, end))
                .is_some()
                || *cancelled
            {
                continue;
            }
            if let Some(at) = start {
                let finish = end
                    .clone()
                    .unwrap_or_else(|| shift_temporal(at, duration(base, stop.as_deref(), timing)));
                emit(id, title, at, &finish);
            }
        }
    }
    for fact in facts {
        let Fact::Event(event) = fact else { continue };
        let delta = duration(&event.starts, event.ends.as_deref(), &event.timing);
        let Some(rule) = &event.rule else {
            emit(
                &event.id,
                &event.title,
                &event.starts,
                &shift_temporal(&event.starts, delta),
            );
            continue;
        };
        let lo = shift_day(&today, -(delta / 86_400_000 + 1))?;
        let (from, to, semantics) = match &*event.timing {
            "zoned" => (
                day_start(zone, &lo)?,
                day_start(zone, &through)?,
                Semantics::Zoned,
            ),
            "floating" => (
                format!("{lo}T00:00"),
                format!("{through}T00:00"),
                Semantics::Floating,
            ),
            _ => (lo, through.clone(), Semantics::AllDay),
        };
        let input = ExpandInput::new(rule, &event.starts, &from, &to)
            .with_semantics(semantics)
            .at_most(64);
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
        for item in items {
            let key = crate::glance::recurrence_key(&event.timing, &item);
            let change = exceptions
                .get(&(&event.id, key.as_str()))
                .or_else(|| exceptions.get(&(&event.id, item.original_start.as_str())));
            let (title, finish) = match change {
                Some((true, ..) | (_, _, Some(_), _)) => continue,
                Some((_, title, _, end)) => (*title, (*end).clone()),
                None => (&event.title, None),
            };
            emit(
                &event.id,
                title,
                &item.start,
                &finish.unwrap_or_else(|| shift_temporal(&item.start, delta)),
            );
        }
    }
    Some(out.into_values().collect())
}
