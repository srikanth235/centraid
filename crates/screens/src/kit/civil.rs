//! A CIVIL DAY, IN WORDS, and the arithmetic on one that needs no zone.
//!
//! Every input is a `YYYY-MM-DD` (or `YYYY-MM-DDTHH:MM`) the core already
//! placed in the member's zone (`editor_wall` and `editor_instant` are that
//! placing, for every editor that shows a time), and `today` is the core's answer, never the
//! device clock's UTC day. A day that does not parse is `None` or comes back as
//! itself, never a guess: `2026-02-31` is not the 3rd of March.

use crate::strings::{Locale, shared};
use centraid_vault::clock::{civil_from_days, days_from_civil};

/// Days since 1970-01-01 for `YYYY-MM-DD`, or `None` when it is not one real day.
#[must_use]
pub fn epoch_day_of(day: &str) -> Option<i64> {
    let bytes = day.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = day.get(0..4)?.parse().ok()?;
    let month: i64 = day.get(5..7)?.parse().ok()?;
    let dom: i64 = day.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&dom) {
        return None;
    }
    let epoch = days_from_civil(year, month, dom);
    // The round trip is the validation: the formula accepts the 31st of any
    // month and answers the day after the month's last.
    (civil_day_of(epoch) == day).then_some(epoch)
}

/// `YYYY-MM-DD` for days since 1970-01-01.
#[must_use]
pub fn civil_day_of(epoch_day: i64) -> String {
    let (year, month, day) = civil_from_days(epoch_day);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `day` moved by `days`, or `None` when `day` does not parse.
#[must_use]
pub fn plus_days(day: &str, days: i64) -> Option<String> {
    epoch_day_of(day).map(|epoch| civil_day_of(epoch + days))
}

/// ISO weekday of `day`: 1 is Monday, 7 is Sunday.
#[must_use]
pub fn iso_weekday_of(day: &str) -> Option<u32> {
    // 1970-01-01 was a Thursday, ISO 4.
    epoch_day_of(day).map(|epoch| u32::try_from((epoch + 3).rem_euclid(7)).unwrap_or(0) + 1)
}

/// The day of the month of `day`, 1 to 31.
#[must_use]
pub fn day_of_month_of(day: &str) -> Option<u32> {
    epoch_day_of(day)?;
    day.get(8..10)?.parse().ok()
}

pub(crate) fn days_to_ymd(days: i64) -> (i32, u32, u32) {
    let (year, month, day) = civil_from_days(days);
    (year as i32, month as u32, day as u32)
}

pub(crate) fn ymd_to_days(year: i32, month: u32, day: u32) -> i64 {
    days_from_civil(year.into(), month.into(), day.into())
}

/// `Wed`, or empty for a day that does not parse.
#[must_use]
pub fn weekday_short(locale: Locale, day: &str) -> String {
    match iso_weekday_of(day) {
        Some(1) => shared::weekday_mon(locale),
        Some(2) => shared::weekday_tue(locale),
        Some(3) => shared::weekday_wed(locale),
        Some(4) => shared::weekday_thu(locale),
        Some(5) => shared::weekday_fri(locale),
        Some(6) => shared::weekday_sat(locale),
        Some(7) => shared::weekday_sun(locale),
        _ => String::new(),
    }
}

/// `March` for 3, or empty outside 1..=12.
#[must_use]
pub fn month_name(locale: Locale, month: u32) -> String {
    match month {
        1 => shared::month_01(locale),
        2 => shared::month_02(locale),
        3 => shared::month_03(locale),
        4 => shared::month_04(locale),
        5 => shared::month_05(locale),
        6 => shared::month_06(locale),
        7 => shared::month_07(locale),
        8 => shared::month_08(locale),
        9 => shared::month_09(locale),
        10 => shared::month_10(locale),
        11 => shared::month_11(locale),
        12 => shared::month_12(locale),
        _ => String::new(),
    }
}

/// `Oct` for 10, or empty outside 1..=12.
#[must_use]
pub fn month_short(locale: Locale, month: u32) -> String {
    match month {
        1 => shared::month_short_01(locale),
        2 => shared::month_short_02(locale),
        3 => shared::month_short_03(locale),
        4 => shared::month_short_04(locale),
        5 => shared::month_short_05(locale),
        6 => shared::month_short_06(locale),
        7 => shared::month_short_07(locale),
        8 => shared::month_short_08(locale),
        9 => shared::month_short_09(locale),
        10 => shared::month_short_10(locale),
        11 => shared::month_short_11(locale),
        12 => shared::month_short_12(locale),
        _ => String::new(),
    }
}

/// `March` out of a `YYYY-MM-…` stamp, or empty.
#[must_use]
pub fn month_of(locale: Locale, stamp: &str) -> String {
    stamp
        .get(5..7)
        .and_then(|digits| digits.parse().ok())
        .map(|month| month_name(locale, month))
        .unwrap_or_default()
}

#[must_use]
pub fn month_year(locale: Locale, stamp: &str) -> String {
    match (month_of(locale, stamp), stamp.get(..4)) {
        (month, Some(year)) if !month.is_empty() => format!("{month} {year}"),
        _ => stamp.to_owned(),
    }
}

#[must_use]
pub fn months(locale: Locale, first: &str, last: &str) -> String {
    let short = |day: &str| {
        day.get(5..7)
            .and_then(|digits| digits.parse().ok())
            .map(|month| month_short(locale, month))
            .unwrap_or_default()
    };
    format!(
        "{} – {} {}",
        short(first),
        short(last),
        last.get(..4).unwrap_or_default()
    )
}

fn day_and_month(locale: Locale, day: &str, month: &str) -> Option<String> {
    let dom = day_of_month_of(day).filter(|_| !month.is_empty())?;
    Some(crate::strings::fill(
        &shared::short_date(locale),
        &[("day", &dom.to_string()), ("month", month)],
    ))
}

fn other_year<'a>(day: &'a str, today: &str) -> Option<&'a str> {
    day.get(..4).filter(|year| today.get(..4) != Some(*year))
}

fn near(locale: Locale, day: &str, today: &str) -> Option<String> {
    match epoch_day_of(day)? - epoch_day_of(today)? {
        0 => Some(shared::today(locale)),
        1 => Some(shared::tomorrow(locale)),
        -1 => Some(shared::yesterday(locale)),
        _ => None,
    }
}

fn stamped(locale: Locale, day: &str, today: &str) -> Option<String> {
    let month = month_short(locale, day.get(5..7)?.parse().ok()?);
    let date = day_and_month(locale, day, &month)?;
    Some(match other_year(day, today) {
        Some(year) => format!("{date} {year}"),
        None => date,
    })
}

/// The short form without its relative words: what today's own card names.
#[must_use]
pub fn dated(locale: Locale, day: &str) -> String {
    stamped(locale, day, day).map_or_else(
        || day.to_owned(),
        |date| format!("{} {date}", weekday_short(locale, day)),
    )
}

/// The short form, for rows, facts, forms and chips. Every date a member reads is this or [`long`].
#[must_use]
pub fn short(locale: Locale, day: &str, today: &str) -> String {
    near(locale, day, today).unwrap_or_else(|| calendar_date(locale, day, today))
}

pub(crate) fn calendar_date(locale: Locale, day: &str, today: &str) -> String {
    match stamped(locale, day, today) {
        Some(date) if other_year(day, today).is_some() => date,
        _ => dated(locale, day),
    }
}

#[must_use]
pub fn short_in_line(locale: Locale, day: &str, today: &str) -> String {
    near(locale, day, today).map_or_else(|| short(locale, day, today), |near| near.to_lowercase())
}

/// The long form, for page titles and spoken labels.
#[must_use]
pub fn long(locale: Locale, day: &str, today: &str) -> String {
    let Some(date) = day_and_month(locale, day, &month_of(locale, day)) else {
        return day.to_owned();
    };
    let named = format!("{} {date}", weekday_full(locale, day));
    match other_year(day, today) {
        Some(year) => format!("{named} {year}"),
        None => named,
    }
}

#[must_use]
pub fn heading(locale: Locale, day: &str, today: &str) -> String {
    near(locale, day, today).unwrap_or_else(|| long(locale, day, today))
}

#[must_use]
pub fn days(locale: Locale, first: &str, last: &str, today: &str) -> String {
    let end = |day: &str| stamped(locale, day, today).unwrap_or_else(|| day.to_owned());
    format!("{} – {}", end(first), end(last))
}

/// `4 to 6 November 2026`, with the month or the year said twice only when the days straddle it.
#[must_use]
pub fn days_through(locale: Locale, first: &str, last: &str) -> String {
    let said = |day: &str, parts: usize| {
        let whole = day_and_month(locale, day, &month_of(locale, day))?;
        Some(match parts {
            0 => day_of_month_of(day)?.to_string(),
            1 => whole,
            _ => format!("{whole} {}", day.get(..4)?),
        })
    };
    let parts = if first.get(..7) == last.get(..7) {
        0
    } else {
        1 + usize::from(first.get(..4) != last.get(..4))
    };
    match (said(first, parts), said(last, 2)) {
        (Some(from), Some(to)) => crate::strings::fill(
            &crate::strings::calendar::days_through(locale),
            &[("first", &from), ("last", &to)],
        ),
        _ => first.to_owned(),
    }
}

/// A birthday: never relative, because the stored day is not the coming one.
#[must_use]
pub fn yearly(locale: Locale, stored: &str) -> String {
    let (day, year) = match stored.strip_prefix("--") {
        Some(rest) => (format!("2000-{rest}"), None),
        None => (stored.to_owned(), stored.get(..4)),
    };
    let month = day
        .get(5..7)
        .and_then(|digits| digits.parse().ok())
        .map(|month| month_short(locale, month))
        .unwrap_or_default();
    match (day_and_month(locale, &day, &month), year) {
        (Some(date), Some(year)) => format!("{date} {year}"),
        (Some(date), None) => date,
        (None, _) => stored.to_owned(),
    }
}

/// `1st`, `2nd`, `3rd`, `4th` … `11th`, `12th`, `13th` … `21st`.
#[must_use]
pub fn ordinal(n: u32) -> String {
    let suffix = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// How the phone words a time of day: its own 12 or 24 hour setting
/// (`Environment.hour_cycle_12`), decided once here and nowhere else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HourCycle {
    /// `09:00`, `21:05`: the default, and what a shell that never says gets.
    #[default]
    H24,
    /// `9:00 AM`, `9:05 PM`, `12:00 AM` at midnight, `12:00 PM` at noon.
    H12,
}

impl HourCycle {
    /// The cycle the phone's `hour_cycle_12` flag names.
    #[must_use]
    pub fn of(twelve: bool) -> Self {
        if twelve { Self::H12 } else { Self::H24 }
    }
}

/// `08:15` out of `YYYY-MM-DDTHH:MM…`, or empty. Always 24-hour: this is the
/// machine reading the screens compare and parse (midnight, minutes of the day).
/// What a member reads goes through [`clock_for`].
#[must_use]
pub fn clock(local_iso: &str) -> String {
    if local_iso.len() >= 16 && local_iso.as_bytes()[10] == b'T' {
        local_iso.get(11..16).unwrap_or_default().to_owned()
    } else {
        String::new()
    }
}

/// The time of day in `YYYY-MM-DDTHH:MM…` as the phone words it: `08:15`, or
/// `8:15 AM` on a 12-hour phone. Empty when `local_iso` has no time.
#[must_use]
pub fn clock_for(locale: Locale, local_iso: &str, cycle: HourCycle) -> String {
    let hhmm = clock(local_iso);
    time_for(locale, &hhmm, cycle)
}

/// A bare `HH:MM` (a task's due time) as the phone words it; anything that is
/// not one comes back as it was, never a guess.
#[must_use]
pub fn time_for(locale: Locale, hhmm: &str, cycle: HourCycle) -> String {
    if cycle == HourCycle::H24 {
        return hhmm.to_owned();
    }
    centraid_domain::civil::twelve_hour(hhmm, &shared::clock_am(locale), &shared::clock_pm(locale))
        .unwrap_or_else(|| hhmm.to_owned())
}

/// The time of a typed example, the way the member would type it: `13:00`, or `1pm`.
#[must_use]
pub fn typed_time(hhmm: &str, cycle: HourCycle) -> String {
    if cycle == HourCycle::H24 {
        return hhmm.to_owned();
    }
    centraid_domain::civil::twelve_hour(hhmm, "am", "pm").map_or_else(
        || hhmm.to_owned(),
        |time| time.replace(":00", "").replace(' ', ""),
    )
}

/// `08:15 – 09:45`, `08:15` with no end, or `All day` (12-hour on a 12-hour phone).
#[must_use]
pub fn span(locale: Locale, start: &str, end: &str, all_day: bool, cycle: HourCycle) -> String {
    if all_day {
        return shared::all_day(locale);
    }
    let (from, to) = (
        clock_for(locale, start, cycle),
        clock_for(locale, end, cycle),
    );
    if to.is_empty() {
        from
    } else {
        format!("{from} – {to}")
    }
}

/// `Wednesday`, or empty for a day that does not parse.
#[must_use]
pub fn weekday_full(locale: Locale, day: &str) -> String {
    match iso_weekday_of(day) {
        Some(1) => shared::weekday_full_mon(locale),
        Some(2) => shared::weekday_full_tue(locale),
        Some(3) => shared::weekday_full_wed(locale),
        Some(4) => shared::weekday_full_thu(locale),
        Some(5) => shared::weekday_full_fri(locale),
        Some(6) => shared::weekday_full_sat(locale),
        Some(7) => shared::weekday_full_sun(locale),
        _ => String::new(),
    }
}

/// The zone an editor reads a stored moment in: the record's own zone when it names one, else
/// the phone's.
fn editor_zone(
    zone_name: Option<&str>,
    phone: Option<centraid_vault::time::FireZone>,
) -> Option<centraid_vault::time::FireZone> {
    match zone_name {
        Some(name) => centraid_vault::time::FireZone::named(name).ok(),
        None => phone,
    }
}

/// A stored moment as the `YYYY-MM-DDTHH:MM` wall an editor shows and takes back (`YYYY-MM-DD`
/// for all-day): a zoned instant read in its zone, a floating wall cut to the minute. `None`
/// when the value is not what its timing says, so an editor never shows raw stored text.
#[must_use]
pub fn editor_wall(
    value: &str,
    timing: &str,
    zone_name: Option<&str>,
    phone: Option<centraid_vault::time::FireZone>,
) -> Option<String> {
    match timing {
        "zoned" => {
            let millis = centraid_vault::time::recurrence::parse_instant_ms(value)?;
            let zone = editor_zone(zone_name, phone)?;
            Some(centraid_domain::civil::civil_minute(
                zone.zoned_parts(millis),
            ))
        }
        "all-day" => value
            .get(..10)
            .filter(|day| epoch_day_of(day).is_some())
            .map(str::to_owned),
        _ => {
            if centraid_vault::time::has_zone_designator(value) || value.len() < 16 {
                return None;
            }
            centraid_vault::time::zone::parse_wall_iso(value)
                .map(centraid_domain::civil::civil_minute)
        }
    }
}

/// The instant an editor's `YYYY-MM-DDTHH:MM` wall names in the record's zone (else the
/// phone's). `None` for a wall that is not one, or a clock time the zone skips.
#[must_use]
pub fn editor_instant(
    wall: &str,
    zone_name: Option<&str>,
    phone: Option<centraid_vault::time::FireZone>,
) -> Option<String> {
    edited_instant(wall, zone_name, phone, None)
}

/// A date-only edit keeps the part of an imported timestamp the minute picker cannot show.
/// When the member changes the clock, the newly selected minute starts at zero seconds.
pub(crate) fn edited_instant(
    wall: &str,
    zone_name: Option<&str>,
    phone: Option<centraid_vault::time::FireZone>,
    original: Option<&str>,
) -> Option<String> {
    if centraid_vault::time::has_zone_designator(wall) {
        return None;
    }
    let zone = editor_zone(zone_name, phone)?;
    let mut wall = centraid_vault::time::zone::parse_wall_iso(wall)?;
    if let Some(instant) = original {
        let prior = zone.zoned_parts(centraid_vault::time::recurrence::parse_instant_ms(instant)?);
        if (wall.hour, wall.minute) == (prior.hour, prior.minute) {
            wall.second = prior.second;
            wall.millisecond = prior.millisecond;
        }
    }
    zone.resolve_wall_time(wall)
        .map(|resolved| resolved.instant)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: Locale = Locale::En;

    #[test]
    fn epoch_days_turn_into_civil_days_and_back_across_leap_years() {
        assert_eq!(days_to_ymd(-1), (1969, 12, 31));
        assert_eq!(days_to_ymd(0), (1970, 1, 1));
        for (year, month, day) in [(1900, 2, 28), (2000, 2, 29), (2025, 12, 31), (2026, 1, 1)] {
            let epoch = ymd_to_days(year, month, day);
            assert_eq!(days_to_ymd(epoch), (year, month, day));
        }
    }

    #[test]
    fn a_day_that_is_not_one_is_none() {
        assert_eq!(epoch_day_of("2026-02-31"), None);
        assert_eq!(epoch_day_of("2026-13-01"), None);
        assert_eq!(epoch_day_of("tomorrow"), None);
        assert_eq!(epoch_day_of("2024-02-29"), Some(19_782));
    }

    #[test]
    fn days_step_across_months_years_and_leap_days() {
        assert_eq!(plus_days("2026-12-31", 1).as_deref(), Some("2027-01-01"));
        assert_eq!(plus_days("2024-02-28", 1).as_deref(), Some("2024-02-29"));
        assert_eq!(plus_days("2026-03-01", -1).as_deref(), Some("2026-02-28"));
        assert_eq!(plus_days("2026-03-01", 120).as_deref(), Some("2026-06-29"));
    }

    #[test]
    fn the_weekday_is_isos_monday_first_even_before_1970() {
        assert_eq!(iso_weekday_of("1970-01-01"), Some(4));
        assert_eq!(iso_weekday_of("2026-03-11"), Some(3));
        assert_eq!(iso_weekday_of("1969-12-31"), Some(3));
    }

    #[test]
    fn a_short_day_is_relative_near_today_and_dated_beyond() {
        const TODAY: &str = "2026-12-23";
        assert_eq!(short(EN, "2026-12-23", TODAY), "Today");
        assert_eq!(short(EN, "2026-12-24", TODAY), "Tomorrow");
        assert_eq!(short(EN, "2026-12-22", TODAY), "Yesterday");
        assert_eq!(short(EN, "2026-12-30", TODAY), "Wed 30 Dec");
        assert_eq!(short(EN, "2026-12-02", TODAY), "Wed 2 Dec");
        assert_eq!(short(EN, "2025-12-23", TODAY), "23 Dec 2025");
        assert_eq!(short(EN, "2027-01-22", TODAY), "22 Jan 2027");
        assert_eq!(short(EN, "nope", TODAY), "nope");
        assert_eq!(dated(EN, TODAY), "Wed 23 Dec");
        assert_eq!(typed_time("13:00", HourCycle::H12), "1pm");
        assert_eq!(typed_time("13:30", HourCycle::H12), "1:30pm");
        assert_eq!(typed_time("13:00", HourCycle::H24), "13:00");
        assert_eq!(short_in_line(EN, "2026-12-22", TODAY), "yesterday");
        assert_eq!(short_in_line(EN, "2026-12-02", TODAY), "Wed 2 Dec");
    }

    #[test]
    fn days_through_says_the_month_and_year_twice_only_across_them() {
        let said = |first, last| days_through(EN, first, last);
        assert_eq!(said("2026-11-04", "2026-11-06"), "4 to 6 November 2026");
        assert_eq!(
            said("2026-11-30", "2026-12-02"),
            "30 November to 2 December 2026"
        );
        assert_eq!(
            said("2026-12-31", "2027-01-02"),
            "31 December 2026 to 2 January 2027"
        );
    }

    #[test]
    fn yesterday_is_yesterday_across_a_new_year() {
        assert_eq!(short(EN, "2026-12-31", "2027-01-01"), "Yesterday");
        assert_eq!(heading(EN, "2027-01-01", "2026-12-31"), "Tomorrow");
        assert_eq!(short(EN, "2026-12-30", "2027-01-01"), "30 Dec 2026");
    }

    #[test]
    fn a_long_day_spells_everything_and_names_another_year() {
        const TODAY: &str = "2026-12-23";
        assert_eq!(long(EN, "2026-12-23", TODAY), "Wednesday 23 December");
        assert_eq!(long(EN, "2025-12-23", TODAY), "Tuesday 23 December 2025");
        assert_eq!(long(EN, "nope", TODAY), "nope");
        assert_eq!(heading(EN, "2026-12-23", TODAY), "Today");
        assert_eq!(heading(EN, "2026-11-02", TODAY), "Monday 2 November");
    }

    #[test]
    fn a_range_a_month_and_a_yearly_date_use_the_same_words() {
        const TODAY: &str = "2026-11-02";
        assert_eq!(days(EN, "2026-10-27", TODAY, TODAY), "27 Oct – 2 Nov");
        assert_eq!(
            days(EN, "2025-12-29", "2026-01-04", TODAY),
            "29 Dec 2025 – 4 Jan"
        );
        assert_eq!(months(EN, "2026-06-01", TODAY), "Jun – Nov 2026");
        assert_eq!(month_year(EN, "2026-12"), "December 2026");
        assert_eq!(month_year(EN, "?"), "?");
        assert_eq!(yearly(EN, "--08-14"), "14 Aug");
        assert_eq!(yearly(EN, "1990-08-14"), "14 Aug 1990");
        assert_eq!(yearly(EN, "someday"), "someday");
    }

    #[test]
    fn ordinals_know_the_teens() {
        let said: Vec<_> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 31]
            .map(ordinal)
            .to_vec();
        assert_eq!(
            said,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "23rd", "31st"
            ]
        );
    }

    #[test]
    fn a_span_is_a_clock_range_a_clock_or_all_day() {
        assert_eq!(
            span(
                EN,
                "2026-03-11T08:15",
                "2026-03-11T09:45",
                false,
                HourCycle::H24
            ),
            "08:15 – 09:45"
        );
        assert_eq!(
            span(EN, "2026-03-11T08:15", "", false, HourCycle::H24),
            "08:15"
        );
        assert_eq!(span(EN, "", "", true, HourCycle::H24), "All day");
        assert_eq!(clock("2026-03-11"), "");
    }

    #[test]
    fn a_time_is_worded_in_the_cycle_the_phone_keeps() {
        let day = |hhmm: &str| format!("2026-03-11T{hhmm}");
        let said = |hhmm: &str, cycle| clock_for(EN, &day(hhmm), cycle);
        let h24 = [
            "00:00", "00:05", "01:00", "09:00", "11:59", "12:00", "13:00", "23:59",
        ];
        assert_eq!(h24.map(|t| said(t, HourCycle::H24)), h24);
        assert_eq!(
            h24.map(|t| said(t, HourCycle::H12)),
            [
                "12:00 AM", "12:05 AM", "1:00 AM", "9:00 AM", "11:59 AM", "12:00 PM", "1:00 PM",
                "11:59 PM"
            ]
        );
        assert_eq!(said("21:05", HourCycle::H12), "9:05 PM");
    }

    #[test]
    fn a_time_that_is_not_one_comes_back_as_it_was() {
        assert_eq!(clock_for(EN, "2026-03-11", HourCycle::H12), "");
        assert_eq!(time_for(EN, "", HourCycle::H12), "");
        assert_eq!(time_for(EN, "soon", HourCycle::H12), "soon");
        assert_eq!(time_for(EN, "24:00", HourCycle::H12), "24:00");
        assert_eq!(time_for(EN, "09:00", HourCycle::H12), "9:00 AM");
        assert_eq!(time_for(EN, "09:00", HourCycle::H24), "09:00");
    }

    #[test]
    fn a_span_follows_the_cycle_too() {
        assert_eq!(
            span(
                EN,
                "2026-03-11T09:00",
                "2026-03-11T13:30",
                false,
                HourCycle::H12
            ),
            "9:00 AM – 1:30 PM"
        );
        assert_eq!(
            span(EN, "2026-03-11T09:00", "", false, HourCycle::H12),
            "9:00 AM"
        );
    }

    #[test]
    fn an_editor_wall_is_the_stored_moment_in_its_zone_and_back() {
        let kolkata = Some("Asia/Kolkata");
        let wall = editor_wall("2026-12-01T05:45:00.000Z", "zoned", kolkata, None);
        assert_eq!(wall.as_deref(), Some("2026-12-01T11:15"));
        let back = editor_instant("2026-12-01T11:15", kolkata, None).expect("resolves");
        assert_eq!(
            centraid_vault::time::recurrence::parse_instant_ms(&back),
            centraid_vault::time::recurrence::parse_instant_ms("2026-12-01T05:45:00.000Z")
        );
        assert_eq!(
            editor_wall(
                "2027-01-12T15:00:00.000Z",
                "zoned",
                Some("America/New_York"),
                None
            )
            .as_deref(),
            Some("2027-01-12T10:00")
        );
        assert_eq!(
            editor_wall(
                "2026-07-12T14:00:00.000Z",
                "zoned",
                Some("America/New_York"),
                None
            )
            .as_deref(),
            Some("2026-07-12T10:00")
        );
        assert_eq!(
            editor_instant("2026-03-08T02:30", Some("America/New_York"), None),
            None
        );
    }

    #[test]
    fn an_editor_wall_is_a_minute_and_never_raw_stored_text() {
        assert_eq!(
            editor_wall("2026-12-02T09:30:00", "floating", None, None).as_deref(),
            Some("2026-12-02T09:30")
        );
        assert_eq!(
            editor_wall("2026-12-02", "all-day", None, None).as_deref(),
            Some("2026-12-02")
        );
        assert_eq!(
            editor_wall("2026-12-02T04:00:00.000Z", "floating", None, None),
            None
        );
        assert_eq!(
            editor_wall("not a time", "zoned", Some("Asia/Kolkata"), None),
            None
        );
    }
}
