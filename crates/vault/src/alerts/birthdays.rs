//! One choice that alerts for every person's birthday. It is worked out when the plan is read, so
//! no reminder is written for a person, and someone added later is included. A reminder set by hand
//! on a birthday stands in for it.
use rusqlite::{Connection, OptionalExtension, named_params};

use super::{Alert, DAY_LEAD_MIN, DAY_MS, MINUTE_MS, Notice, Timing, is_leap, wall_key};
use crate::clock::format_iso_ms;
use crate::error::Result;
use crate::time::zone::{FireZone, WallTime, wall_epoch, wall_from_epoch};

/// How long before the day the earlier alert may sound.
pub const BEFORE_DAYS: [i64; 4] = [1, 3, 7, 14];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub on: bool,
    /// Minutes after midnight, for the day itself and the earlier alert alike.
    pub minute: i64,
    pub before_days: Option<i64>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            on: false,
            minute: DAY_LEAD_MIN,
            before_days: None,
        }
    }
}

impl Rule {
    /// # Errors
    /// SQLite's refusal.
    pub fn read(connection: &Connection) -> Result<Self> {
        Ok(connection
            .prepare_cached("SELECT is_on, minute, before_days FROM birthday_alert WHERE id = 1")?
            .query_row([], |row| {
                Ok(Self {
                    on: row.get(0)?,
                    minute: row.get(1)?,
                    before_days: row.get(2)?,
                })
            })
            .optional()?
            .unwrap_or_default())
    }
}

/// `d` is the date and `e` its person: a birthday the rule alerts for while it is on.
macro_rules! covered {
    () => {
        "d.kind = 'birthday' AND e.deleted_at IS NULL
           AND d.person_id IS NOT (SELECT self_id FROM vault WHERE id = 1)
           AND NOT EXISTS (SELECT 1 FROM reminder r WHERE r.date_id = d.id)
           AND NOT EXISTS (SELECT 1 FROM birthday_alert_off o WHERE o.person_id = d.person_id)"
    };
}

/// The birthday the rule alerts for on this person.
///
/// # Errors
/// A malformed id, or SQLite's refusal.
pub fn covered(connection: &Connection, person: &str) -> Result<Option<String>> {
    if !Rule::read(connection)?.on {
        return Ok(None);
    }
    Ok(connection
        .prepare_cached(concat!(
            "SELECT d.id FROM person_date d INDEXED BY person_date_by_kind
               JOIN entity e ON e.id = d.person_id
              WHERE d.person_id = ?1 AND ",
            covered!()
        ))?
        .query_row([crate::id::parse_id_bytes(person)?], |row| {
            crate::id::get_id(row, 0)
        })
        .optional()?)
}

struct Due {
    date_id: String,
    person_id: String,
    n: i64,
    title: String,
    date: String,
    snoozed_until: Option<i64>,
}

impl Due {
    fn of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            date_id: crate::id::get_id(row, 0)?,
            person_id: crate::id::get_id(row, 1)?,
            n: row.get(2)?,
            title: row.get(3)?,
            date: row.get(4)?,
            snoozed_until: row.get(5)?,
        })
    }

    fn alert(
        self,
        timing: Timing,
        fire_key: String,
        day: Option<String>,
        lead: i64,
    ) -> (Alert, Notice) {
        let alert = Alert {
            reminder_id: self.date_id.clone(),
            n: self.n,
            timing,
            fire_key,
            repeats: true,
        };
        let notice = Notice {
            reminder_id: self.date_id,
            entity_id: self.person_id,
            kind: "person".to_owned(),
            title: self.title,
            at: day,
            timing: "date".to_owned(),
            what: Some("birthday".to_owned()),
            note: None,
            place: None,
            crossing: None,
            offset_min: lead,
        };
        (alert, notice)
    }
}

fn midnight(year: i64, month: i64, day: i64) -> i64 {
    wall_epoch(WallTime {
        year,
        month,
        day,
        hour: 0,
        minute: 0,
        second: 0,
        millisecond: 0,
    })
}

/// The day a birthday is kept in `year`: 29 February is kept on the 28th in an ordinary year.
/// `None` before the person was born.
fn kept_in(date: &str, year: i64) -> Option<i64> {
    let (born, month, day) = super::parse_date(date)?;
    if born.is_some_and(|born| born > year) {
        return None;
    }
    let day = if month == 2 && day == 29 && !is_leap(year) {
        28
    } else {
        day
    };
    Some(midnight(year, month, day))
}

/// The days from `first` to `last` as one range of month-days per calendar year.
fn years(first: i64, last: i64) -> Vec<(i64, String, String)> {
    let (from, to) = (wall_from_epoch(first), wall_from_epoch(last));
    (from.year..=to.year)
        .map(|year| {
            let start = if year == from.year {
                format!("{:02}-{:02}", from.month, from.day)
            } else {
                "01-01".to_owned()
            };
            let end = if year == to.year {
                format!("{:02}-{:02}", to.month, to.day)
            } else {
                "12-31".to_owned()
            };
            let end = if end == "02-28" && !is_leap(year) {
                "02-29".to_owned()
            } else {
                end
            };
            (year, start, end)
        })
        .collect()
}

/// The alerts the rule gives between two instants, read in the member's `zone`: at most `limit` for
/// the day itself, for the earlier alert and for the snoozed ones, each soonest first within a year.
///
/// # Errors
/// SQLite's refusal.
pub fn between(
    connection: &Connection,
    zone: &FireZone,
    from: i64,
    to: i64,
    limit: usize,
) -> Result<Vec<(Alert, Notice)>> {
    let rule = Rule::read(connection)?;
    if !rule.on {
        return Ok(Vec::new());
    }
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let wall = |at: i64| wall_epoch(zone.zoned_parts(at));
    let (first, last) = (wall(from), wall(to));
    let mut out = Vec::new();
    let mut days = connection.prepare_cached(concat!(
        "SELECT d.id, d.person_id, e.n, e.title, d.date, s.until
           FROM person_date d INDEXED BY person_date_by_day
           CROSS JOIN entity e ON e.id = d.person_id
           LEFT JOIN birthday_snooze s ON s.person_id = d.person_id
          WHERE substr(d.date, -5) BETWEEN :from AND :to AND ",
        covered!(),
        " ORDER BY substr(d.date, -5), d.person_id LIMIT :limit"
    ))?;
    for lead in [Some(0), rule.before_days].into_iter().flatten() {
        let sounds = rule.minute * MINUTE_MS - lead * DAY_MS;
        let first_day = (first - sounds + DAY_MS - 1).div_euclid(DAY_MS) * DAY_MS;
        let last_day = (last - sounds).div_euclid(DAY_MS) * DAY_MS;
        if first_day > last_day {
            continue;
        }
        for (year, start, end) in years(first_day, last_day) {
            let rows = days.query_map(
                named_params! { ":from": start, ":to": end, ":limit": limit },
                Due::of,
            )?;
            for due in rows {
                let due = due?;
                let Some(day) = kept_in(&due.date, year) else {
                    continue;
                };
                let fire = day + sounds;
                // A snooze stands in for what would sound before it.
                if due.snoozed_until.is_some_and(|until| fire <= wall(until)) {
                    continue;
                }
                let day = wall_key(day).get(..10).map(str::to_owned);
                out.push(due.alert(Timing::Floating, wall_key(fire), day, lead * 24 * 60));
            }
        }
    }
    let mut snoozed = connection.prepare_cached(concat!(
        "SELECT d.id, d.person_id, e.n, e.title, d.date, s.until
           FROM birthday_snooze s
           CROSS JOIN person_date d INDEXED BY person_date_by_kind ON d.person_id = s.person_id
           CROSS JOIN entity e ON e.id = d.person_id
          WHERE s.until BETWEEN :from AND :to AND ",
        covered!(),
        " ORDER BY s.until, s.person_id LIMIT :limit"
    ))?;
    let rows = snoozed.query_map(
        named_params! { ":from": from, ":to": to, ":limit": limit },
        Due::of,
    )?;
    for due in rows {
        let due = due?;
        let until = due.snoozed_until.unwrap_or(from);
        let today = wall(until).div_euclid(DAY_MS) * DAY_MS;
        let year = wall_from_epoch(today).year;
        let day = [year, year + 1]
            .into_iter()
            .filter_map(|year| kept_in(&due.date, year))
            .find(|day| *day >= today)
            .and_then(|day| wall_key(day).get(..10).map(str::to_owned));
        out.push(due.alert(Timing::Fixed, format_iso_ms(until), day, 0));
    }
    Ok(out)
}
