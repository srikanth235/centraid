use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};

use super::{DAY_MS, Fire, KEEP_PAST_MS, MINUTE_MS, Refs, ReminderRow, Timing, wall_key};
use crate::error::Result;
use crate::time::recurrence::{ExpandInput, Semantics, expand};
use crate::time::zone::{parse_wall_iso, wall_epoch};

/// The lead of the reminder that says a medicine runs low. A dose time's lead is never above zero.
pub const SUPPLY_LEAD: i64 = 1;
/// The most doses of one medicine that ring ahead: two weeks of two a day.
const AHEAD: usize = 28;
const AHEAD_DAYS: i64 = 100;
const ID_LEN: usize = 36;

/// The lead of the reminder for one dose time: the minutes after midnight, counted below zero.
#[must_use]
pub fn slot_lead(slot: &str) -> Option<i64> {
    let (hour, minute) = slot.split_once(':')?;
    Some(-(hour.parse::<i64>().ok()? * 60 + minute.parse::<i64>().ok()?))
}

pub(super) fn moment_of(day: &str, lead: i64) -> String {
    format!("{day}T{:02}:{:02}", -lead / 60, -lead % 60)
}

/// The name a phone keeps for one alert: the reminder, and the day and time of the dose it rings
/// for (`2026-11-26T08:00`), so a press days later records that dose and no other.
#[must_use]
pub fn firing_id(reminder_id: &str, dose: Option<&str>) -> String {
    dose.map_or_else(
        || reminder_id.to_owned(),
        |dose| {
            let digits: String = dose.chars().filter(char::is_ascii_digit).collect();
            let (day, time) = digits.split_at(digits.len().min(8));
            format!("{reminder_id}-{day}-{time}")
        },
    )
}

/// A name [`firing_id`] made: the reminder, and the dose's day and time when it rings for one.
#[must_use]
pub fn named(id: &str) -> (&str, Option<(String, String)>) {
    let dose = || {
        let (day, time) = id.get(ID_LEN..)?.strip_prefix('-')?.split_once('-')?;
        let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
        (day.len() == 8 && time.len() == 4 && digits(day) && digits(time)).then(|| {
            (
                format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]),
                format!("{}:{}", &time[..2], &time[2..]),
            )
        })
    };
    match dose() {
        Some(dose) => (&id[..ID_LEN], Some(dose)),
        None => (id, None),
    }
}

pub(super) fn firing_of(row: &ReminderRow, fire: &Fire) -> String {
    let day = match fire.space {
        Timing::Floating => Some(wall_key(fire.at)),
        Timing::Fixed => row.snoozed_day.clone(),
    };
    let dose = day
        .filter(|_| row.offset_min <= 0)
        .map(|day| moment_of(day.get(..10).unwrap_or(&day), row.offset_min));
    firing_id(&row.id, dose.as_deref())
}

pub(crate) fn recorded(
    connection: &Connection,
    medicine: [u8; 16],
    day: &str,
    slot: &str,
) -> Result<bool> {
    Ok(connection
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM medicine_dose WHERE medicine_id = ?1 AND day = ?2 AND slot = ?3)",
        )?
        .query_row(params![medicine, day, slot], |row| row.get(0))?)
}

struct Planned {
    starts_on: String,
    rule: String,
    times: Vec<String>,
}

fn plans(connection: &Connection, id: [u8; 16], from: &str) -> Result<Vec<Planned>> {
    connection
        .prepare_cached(
            "SELECT starts_on, rule, times FROM medicine_plan
              WHERE medicine_id = ?1 AND starts_on >= ifnull((SELECT max(starts_on) FROM medicine_plan
                    WHERE medicine_id = ?1 AND starts_on <= ?2), '')
              ORDER BY starts_on",
        )?
        .query_map(params![id, from], |row| {
            Ok(Planned {
                starts_on: row.get(0)?,
                rule: row.get(1)?,
                times: crate::commands::health_log::column(row, "times")?,
            })
        })?
        .collect::<rusqlite::Result<_>>()
        .map_err(Into::into)
}

/// The doses still to record from `from` on, soonest first, each with its wall moment.
fn unrecorded(
    connection: &Connection,
    id: [u8; 16],
    from: &str,
    to: &str,
) -> Result<Vec<(String, String, i64)>> {
    let recorded: HashSet<(String, String)> = connection
        .prepare_cached("SELECT day, slot FROM medicine_dose WHERE medicine_id = ?1 AND day >= ?2")?
        .query_map(params![id, from], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let plans = plans(connection, id, from)?;
    let mut due = Vec::new();
    for (at, plan) in plans.iter().enumerate() {
        let start = from.max(plan.starts_on.as_str());
        let end = plans
            .get(at + 1)
            .map_or(to, |next| next.starts_on.as_str().min(to));
        if start >= end {
            continue;
        }
        let days = expand(
            &ExpandInput::new(&plan.rule, &plan.starts_on, start, end)
                .with_semantics(Semantics::AllDay)
                .at_most(AHEAD + 3),
        );
        for day in days {
            let day: String = day.wall_start.chars().take(10).collect();
            for slot in &plan.times {
                let dose = (day.clone(), slot.clone());
                let wall = parse_wall_iso(&format!("{day}T{slot}")).map(wall_epoch);
                if let Some(ms) = wall.filter(|_| !recorded.contains(&dose)) {
                    due.push((dose.0, dose.1, ms));
                }
            }
        }
    }
    due.sort_by_key(|(_, _, ms)| *ms);
    Ok(due)
}

/// When the dose was taken that left `low_at` of the current supply, or `None` while there is more.
fn ran_low(connection: &Connection, id: [u8; 16], today: &str) -> Result<Option<i64>> {
    let stock: Option<(String, i64)> = connection
        .prepare_cached(
            "SELECT p.starts_on, p.supply - m.low_at FROM medicine m
               JOIN medicine_plan p ON p.medicine_id = m.id
              WHERE m.id = ?1 AND m.low_at IS NOT NULL AND p.supply IS NOT NULL AND p.starts_on <= ?2
              ORDER BY p.starts_on DESC LIMIT 1",
        )?
        .query_row(params![id, today], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((since, spare @ 1..)) = stock else {
        return Ok(None);
    };
    Ok(connection
        .prepare_cached(
            "SELECT at FROM medicine_dose INDEXED BY doses_taken
              WHERE medicine_id = ?1 AND status = 'taken' AND day >= ?2
              ORDER BY at LIMIT 1 OFFSET ?3",
        )?
        .query_row(params![id, since, spare - 1], |row| row.get(0))
        .optional()?)
}

pub(super) fn fires(
    connection: &Connection,
    id: &str,
    reminders: &[ReminderRow],
    refs: Refs,
) -> Result<Vec<(String, Fire)>> {
    let key = crate::id::parse_id_bytes(id)?;
    let day = |ms: i64| wall_key(ms).chars().take(10).collect::<String>();
    let mut out = Vec::new();
    for reminder in reminders.iter().filter(|row| row.offset_min <= 0) {
        let (Some(until), Some(day)) = (reminder.snoozed_until, &reminder.snoozed_day) else {
            continue;
        };
        let moment = moment_of(day, reminder.offset_min);
        if !recorded(connection, key, day, moment.get(11..).unwrap_or_default())? {
            out.push((reminder.id.clone(), Fire::once(Timing::Fixed, until)));
        }
    }
    let from = day(refs.floating - KEEP_PAST_MS);
    let to = day(refs.floating + AHEAD_DAYS * DAY_MS);
    let mut ahead = 0;
    for (day, slot, ms) in unrecorded(connection, key, &from, &to)? {
        let Some(reminder) = reminders
            .iter()
            .find(|row| Some(row.offset_min) == slot_lead(&slot))
        else {
            continue;
        };
        if reminder.snoozed_until.is_some() && reminder.snoozed_day.as_ref() == Some(&day) {
            continue;
        }
        ahead += usize::from(ms >= refs.floating);
        if ahead > AHEAD {
            break;
        }
        out.push((reminder.id.clone(), Fire::once(Timing::Floating, ms)));
    }
    // The soonest one ahead is the one whose passing works the medicine out again.
    if let Some((_, next)) = out
        .iter_mut()
        .filter(|(_, fire)| fire.at >= refs.of(fire.space))
        .min_by_key(|(_, fire)| refs.instant(fire.space, fire.at))
    {
        next.repeats = true;
    }
    if let Some(low) = reminders.iter().find(|row| row.offset_min == SUPPLY_LEAD)
        && let Some(at) = ran_low(connection, key, &day(refs.floating))?
    {
        let snoozed = low.snoozed_until.filter(|until| *until > refs.fixed);
        out.push((
            low.id.clone(),
            Fire::once(Timing::Fixed, snoozed.unwrap_or(at + MINUTE_MS)),
        ));
    }
    Ok(out)
}
