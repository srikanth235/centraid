use centraid_domain::civil::{civil_day, civil_minute, shift_day};
use centraid_domain::money::{Amount, format, minor_units};
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::{FireZone, parse_wall_iso, wall_weekday};

use crate::words::{self, fill};

pub struct Context {
    pub zone: FireZone,
    pub now_ms: i64,
    pub today: String,
    pub twelve: bool,
    pub imperial: bool,
}

impl Context {
    #[must_use]
    pub fn new(zone: &str, now_ms: i64, twelve: bool, imperial: bool) -> Option<Self> {
        let zone = FireZone::named(if zone.is_empty() { "UTC" } else { zone }).ok()?;
        let today = civil_day(zone.zoned_parts(now_ms));
        Some(Self {
            zone,
            now_ms,
            today,
            twelve,
            imperial,
        })
    }

    pub(super) fn wall(&self, at: &str) -> Option<String> {
        if at.ends_with('Z') {
            Some(civil_minute(self.zone.zoned_parts(parse_instant_ms(at)?)))
        } else {
            parse_wall_iso(at)?;
            Some(at.to_owned())
        }
    }

    pub(super) fn now(&self) -> String {
        civil_minute(self.zone.zoned_parts(self.now_ms))
    }

    pub(super) fn clock(&self, wall: &str) -> Option<String> {
        wall.get(11..16).map(|time| words::clock(time, self.twelve))
    }

    pub(super) fn day(&self, day: &str) -> String {
        self.near(day).unwrap_or_else(|| self.dated(day))
    }

    pub(super) fn near_or_weekday(&self, day: &str) -> String {
        match days_between(&self.today, day) {
            Some(2..=6) => weekday(day).to_owned(),
            _ => self.day(day),
        }
    }

    pub(super) fn short(&self, day: &str) -> String {
        match days_between(&self.today, day) {
            Some(-6..=6) => weekday(day).chars().take(3).collect(),
            _ => format!("{} {}", number_of_day(day), month_short(day)),
        }
    }

    pub(super) fn on_day(&self, day: &str) -> String {
        self.near(day)
            .unwrap_or_else(|| fill(words::reply_on(), &[("day", &self.dated(day))]))
    }

    fn near(&self, day: &str) -> Option<String> {
        [
            (0, words::said_today()),
            (1, words::said_tomorrow()),
            (-1, words::said_yesterday()),
        ]
        .into_iter()
        .find(|(away, _)| shift_day(&self.today, *away).as_deref() == Some(day))
        .map(|(_, said)| said.to_owned())
    }

    fn needs_year(&self, day: &str) -> bool {
        day.get(..4) != self.today.get(..4)
            && days_between(&self.today, day).is_none_or(|away| away.abs() > NEAR_DAYS)
    }

    pub(super) fn dated(&self, day: &str) -> String {
        let (template, year) = if self.needs_year(day) {
            (words::reply_day_year(), day.get(..4).unwrap_or_default())
        } else {
            (words::reply_day(), "")
        };
        fill(
            template,
            &[
                ("weekday", weekday(day)),
                ("n", number_of_day(day)),
                ("month", month(day)),
                ("year", year),
            ],
        )
    }

    pub(super) fn range(&self, days: &Days) -> String {
        let (from, to) = (days.from.as_str(), days.to.as_str());
        let spelled = self.needs_year(from) || self.needs_year(to);
        if spelled && from.get(..4) != to.get(..4) {
            let short = |day: &str| {
                format!(
                    "{} {} {}",
                    number_of_day(day),
                    month_short(day),
                    day.get(..4).unwrap_or_default()
                )
            };
            return fill(
                words::reply_range(),
                &[("from", &short(from)), ("to", &short(to))],
            );
        }
        let year = if spelled {
            format!(" {}", to.get(..4).unwrap_or_default())
        } else {
            String::new()
        };
        let end = format!("{} {}{year}", number_of_day(to), month(to));
        if from == to {
            return end;
        }
        let start = if from.get(..7) == to.get(..7) {
            number_of_day(from).to_owned()
        } else {
            format!("{} {}", number_of_day(from), month(from))
        };
        fill(words::reply_range(), &[("from", &start), ("to", &end)])
    }

    pub(super) fn during(&self, days: &Days) -> String {
        let live = days.from <= self.today && self.today <= days.to;
        if days.from == days.to {
            return self.on_day(&days.from);
        }
        if let Some(monday) = days.week() {
            if live {
                return words::reply_this_week().to_owned();
            }
            if shift_day(&monday, 7).as_deref() == Some(monday_of(&self.today).as_str()) {
                return words::reply_last_week().to_owned();
            }
        }
        if let Some(months) = days.whole_months() {
            let ends = days.to.get(..7) == self.today.get(..7);
            if months == 1 {
                let year = days.from.get(..4) != self.today.get(..4);
                let named = if year {
                    format!("{} {}", month(&days.from), &days.from[..4])
                } else {
                    month(&days.from).to_owned()
                };
                return fill(words::reply_in(), &[("month", &named)]);
            }
            if ends && months > 1 {
                return fill(words::reply_last_months(), &[("n", &months.to_string())]);
            }
            if months == 12 && days.from.get(5..7) == Some("01") {
                return fill(words::reply_in(), &[("month", &days.from[..4])]);
            }
        }
        if days.to == self.today {
            return fill(
                words::reply_last_days(),
                &[("n", &days.count().to_string())],
            );
        }
        fill(words::reply_from(), &[("range", &self.range(days))])
    }

    pub(super) fn so_far(&self, days: &Days) -> String {
        let said = self.during(days);
        let running = days.from <= self.today && self.today < days.to;
        let today = days.from == days.to && days.to == self.today;
        if running || today {
            fill(words::reply_so_far(), &[("when", &said)])
        } else {
            said
        }
    }
}

const NEAR_DAYS: i64 = 180;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Days {
    pub from: String,
    pub to: String,
}

impl Days {
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
        }
    }

    pub(super) fn months_to(end: &str, months: i64) -> Option<Self> {
        let first = shift_month(end, 1 - months)?;
        Some(Self::new(first, last_of_month(end)?))
    }

    pub(super) fn ending(to: &str, days: i64) -> Option<Self> {
        Some(Self::new(shift_day(to, 1 - days)?, to))
    }

    #[must_use]
    pub fn count(&self) -> i64 {
        day_number(&self.to)
            .zip(day_number(&self.from))
            .map_or(1, |(to, from)| (to - from + 1).max(1))
    }

    pub(super) fn week(&self) -> Option<String> {
        (self.count() == 7 && monday_of(&self.from) == self.from).then(|| self.from.clone())
    }

    pub(super) fn whole_months(&self) -> Option<i64> {
        (self.from.ends_with("-01") && last_of_month(&self.to).as_deref() == Some(self.to.as_str()))
            .then(|| month_index(&self.to).zip(month_index(&self.from)))
            .flatten()
            .map(|(to, from)| to - from + 1)
    }

    pub(super) fn step(&self, way: i64) -> Option<Self> {
        if let Some(months) = self.whole_months() {
            let from = shift_month(&self.from, way * months)?;
            let last = shift_month(&from, months - 1)?;
            return Some(Self::new(from, last_of_month(&last)?));
        }
        let away = way * self.count();
        Some(Self::new(
            shift_day(&self.from, away)?,
            shift_day(&self.to, away)?,
        ))
    }

    pub(super) fn each_day(&self) -> Vec<Self> {
        (0..self.count())
            .filter_map(|away| shift_day(&self.from, away))
            .map(|day| Self::new(day.clone(), day))
            .collect()
    }

    pub(super) fn each_week(&self) -> Vec<Self> {
        let mut weeks = Vec::new();
        let mut from = self.from.clone();
        while from <= self.to && weeks.len() < 60 {
            let Some(sunday) = shift_day(&monday_of(&from), 6) else {
                break;
            };
            let to = sunday.min(self.to.clone());
            let Some(next) = shift_day(&to, 1) else {
                break;
            };
            weeks.push(Self::new(from, to));
            from = next;
        }
        weeks
    }

    pub(super) fn each_month(&self) -> Vec<Self> {
        let mut months = Vec::new();
        let mut from = self.from.clone();
        while from <= self.to && months.len() < 120 {
            let Some(last) = last_of_month(&from) else {
                break;
            };
            let to = last.min(self.to.clone());
            let Some(next) = shift_day(&to, 1) else {
                break;
            };
            months.push(Self::new(from, to));
            from = next;
        }
        months
    }
}

fn day_number(day: &str) -> Option<i64> {
    parse_wall_iso(day).map(|wall| centraid_vault::time::zone::wall_epoch(wall) / 86_400_000)
}

pub(super) fn days_between(from: &str, to: &str) -> Option<i64> {
    Some(day_number(to)? - day_number(from)?)
}

fn month_index(day: &str) -> Option<i64> {
    Some(day.get(..4)?.parse::<i64>().ok()? * 12 + day.get(5..7)?.parse::<i64>().ok()? - 1)
}

pub(super) fn shift_month(day: &str, away: i64) -> Option<String> {
    let at = month_index(day)? + away;
    Some(format!(
        "{:04}-{:02}-01",
        at.div_euclid(12),
        at.rem_euclid(12) + 1
    ))
}

pub(super) fn last_of_month(day: &str) -> Option<String> {
    shift_day(&shift_month(day, 1)?, -1)
}

pub(super) fn monday_of(day: &str) -> String {
    parse_wall_iso(day)
        .and_then(|wall| shift_day(day, -((wall_weekday(wall) + 6) % 7)))
        .unwrap_or_else(|| day.to_owned())
}

pub(super) fn weekday(day: &str) -> &'static str {
    parse_wall_iso(day)
        .and_then(|wall| usize::try_from(wall_weekday(wall)).ok())
        .and_then(|at| words::reply_weekdays().split(' ').nth(at))
        .unwrap_or_default()
}

pub(super) fn month(day: &str) -> &'static str {
    named_month(day, words::reply_months())
}

pub(super) fn month_short(day: &str) -> &'static str {
    named_month(day, words::said_months())
}

fn named_month(day: &str, names: &'static str) -> &'static str {
    day.get(5..7)
        .and_then(|month| month.parse::<usize>().ok())
        .and_then(|month| names.split(' ').nth(month.checked_sub(1)?))
        .unwrap_or_default()
}

pub(super) fn number_of_day(day: &str) -> &str {
    day.get(8..10).unwrap_or_default().trim_start_matches('0')
}

pub(super) fn count(n: u64) -> String {
    usize::try_from(n)
        .ok()
        .and_then(|n| words::reply_numbers().split(' ').nth(n.checked_sub(1)?))
        .map_or_else(|| grouped(n as f64), str::to_owned)
}

pub(super) fn grouped(value: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a figure of steps, minutes or kcal, rounded"
    )]
    let whole = value.round() as i64;
    centraid_domain::money::grouped_digits(&Amount::new(whole, "", 0), "en")
}

pub(super) fn money(minor: i64, currency: &str) -> String {
    let exponent = u32::from(minor_units(currency));
    let scale = 10_i64.pow(exponent);
    let amount = if minor % scale == 0 {
        Amount::new(minor / scale, currency, 0)
    } else {
        Amount::new(minor, currency, exponent)
    };
    format(&amount, "en")
}

pub(super) fn hours(minutes: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "minutes of a night, rounded"
    )]
    let minutes = minutes.round() as i64;
    let (h, m) = (minutes / 60, minutes % 60);
    if h == 0 {
        return minutes_of(m);
    }
    let (h, two) = (h.to_string(), format!("{m:02}"));
    if m == 0 {
        fill(words::reply_hours(), &[("h", &h)])
    } else {
        fill(words::reply_hours_minutes(), &[("h", &h), ("m", &two)])
    }
}

pub(super) fn minutes_of(n: i64) -> String {
    let template = if n == 1 {
        words::reply_minute()
    } else {
        words::reply_minutes()
    };
    fill(template, &[("n", &n.to_string())])
}

pub(super) fn inside(name: &str) -> String {
    let mut letters = name.chars();
    match (letters.next(), letters.next()) {
        (Some(first), Some(second)) if first.is_uppercase() && second.is_lowercase() => {
            first.to_lowercase().chain(name.chars().skip(1)).collect()
        }
        _ => name.to_owned(),
    }
}

/// A sentence or a title with its capital. "iPhone case" keeps the one it has.
pub(in crate::assist) fn opening(sentence: &str) -> String {
    let first = sentence.split(' ').next().unwrap_or_default();
    if first.chars().any(char::is_uppercase) {
        return sentence.to_owned();
    }
    let mut letters = sentence.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_gets_its_capital_unless_its_first_word_has_one() {
        assert_eq!(opening("bring Ana a card"), "Bring Ana a card");
        assert_eq!(opening("iPhone case"), "iPhone case");
    }

    fn at(now: &str) -> Context {
        let now = centraid_vault::clock::parse_iso_ms(now).unwrap();
        Context::new("Asia/Kolkata", now, false, false).unwrap()
    }

    #[test]
    fn a_period_is_named_the_way_a_person_would() {
        let cx = at("2026-11-04T06:00:00.000Z");
        for (from, to, said) in [
            ("2026-11-04", "2026-11-04", "today"),
            ("2026-11-12", "2026-11-12", "on Thursday 12 November"),
            ("2026-11-02", "2026-11-08", "this week"),
            ("2026-10-26", "2026-11-01", "last week"),
            ("2026-10-29", "2026-11-04", "in the last 7 days"),
            ("2026-10-01", "2026-10-31", "in October"),
            ("2025-10-01", "2025-10-31", "in October 2025"),
            ("2025-12-01", "2026-11-30", "in the last 12 months"),
            ("2025-01-01", "2025-12-31", "in 2025"),
            ("2026-10-14", "2026-10-18", "from 14 to 18 October"),
            ("2026-10-29", "2026-11-03", "from 29 October to 3 November"),
        ] {
            assert_eq!(cx.during(&Days::new(from, to)), said, "{from} {to}");
        }
        assert_eq!(
            cx.so_far(&Days::new("2026-11-02", "2026-11-08")),
            "so far this week"
        );
        assert_eq!(
            cx.so_far(&Days::new("2026-10-01", "2026-10-31")),
            "in October"
        );
    }

    #[test]
    fn an_older_date_gains_its_year_at_local_new_year() {
        let day = Days::new("2026-03-02", "2026-03-02");
        assert_eq!(at("2026-12-31T18:29:00Z").during(&day), "on Monday 2 March");
        assert_eq!(
            at("2026-12-31T18:30:00Z").during(&day),
            "on Monday 2 March 2026"
        );
    }

    #[test]
    fn a_step_keeps_the_kind_of_period() {
        let october = Days::new("2026-10-01", "2026-10-31");
        assert_eq!(
            october.step(-1),
            Some(Days::new("2026-09-01", "2026-09-30"))
        );
        assert_eq!(october.step(1), Some(Days::new("2026-11-01", "2026-11-30")));
        let week = Days::new("2026-10-29", "2026-11-04");
        assert_eq!(week.step(-1), Some(Days::new("2026-10-22", "2026-10-28")));
        assert_eq!(
            october.each_week().first(),
            Some(&Days::new("2026-10-01", "2026-10-04"))
        );
        assert_eq!(october.each_week().len(), 5);
        assert_eq!(
            Days::months_to("2026-11-04", 12),
            Some(Days::new("2025-12-01", "2026-11-30"))
        );
    }

    #[test]
    fn amounts_hours_and_names_read_plainly() {
        assert_eq!(money(3_200_000, "INR"), "₹32,000");
        assert_eq!(money(31_050, "INR"), "₹310.50");
        assert_eq!(hours(432.0), "7 h 12");
        assert_eq!(hours(425.0), "7 h 05");
        assert_eq!(hours(480.0), "8 h");
        assert_eq!(hours(45.0), "45 minutes");
        assert_eq!(inside("Eating out"), "eating out");
        assert_eq!(inside("EMI"), "EMI");
        assert_eq!(count(3), "three");
        assert_eq!(count(1234), "1,234");
    }
}
