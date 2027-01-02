//! `event.set_new_alerts`: the alert a new event starts with.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value as Json, json};

use crate::commands::reminder::MAX_OFFSET_MIN;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::time::recurrence::Semantics;

/// `null` is "None" on a calendar, and "no alert" for a kind of event.
#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
struct NewAlerts {
    timed: Option<i64>,
    all_day: Option<i64>,
    calendars: Vec<CalendarAlert>,
}

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct CalendarAlert {
    calendar_id: String,
    offset_min: Option<i64>,
}

fn of_kind(connection: &Connection, all_day: bool) -> Result<Option<i64>> {
    Ok(connection
        .query_row(
            "SELECT offset_min FROM event_alert WHERE all_day = ?1",
            [all_day],
            |row| row.get(0),
        )
        .optional()?)
}

fn held(connection: &Connection) -> Result<NewAlerts> {
    let mut calendars = connection
        .prepare_cached(
            "SELECT calendar_id, offset_min FROM calendar_alert WHERE calendar_id > x''",
        )?
        .query_map([], |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get(1)?)))?
        .map(|row| {
            let (id, offset_min) = row?;
            Ok(CalendarAlert {
                calendar_id: crate::id::format_id_bytes(&id)?,
                offset_min,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    calendars.sort();
    Ok(NewAlerts {
        timed: of_kind(connection, false)?,
        all_day: of_kind(connection, true)?,
        calendars,
    })
}

/// What a new event on a calendar starts with. A calendar's own alert counts from a time, so an
/// all-day event takes it only when it is none or whole days.
#[must_use]
pub fn new_event_alert(
    of_kind: Option<i64>,
    own: Option<Option<i64>>,
    all_day: bool,
) -> Option<i64> {
    match own {
        Some(None) => None,
        Some(Some(lead)) if !all_day || lead % (24 * 60) == 0 => Some(lead),
        _ => of_kind,
    }
}

pub(super) fn starting_leads(
    connection: &Connection,
    calendar_id: &str,
    timing: Semantics,
) -> Result<Vec<i64>> {
    let all_day = timing == Semantics::AllDay;
    let own: Option<Option<i64>> = connection
        .query_row(
            "SELECT offset_min FROM calendar_alert WHERE calendar_id = ?1",
            [crate::id::parse_id_bytes(calendar_id)?],
            |row| row.get(0),
        )
        .optional()?;
    let of_kind = of_kind(connection, all_day)?;
    Ok(new_event_alert(of_kind, own, all_day).into_iter().collect())
}

fn pre_set(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: NewAlerts = ctx.parse_input()?;
    let within = |lead: Option<i64>, all_day: bool| {
        lead.is_none_or(|lead| {
            (crate::alerts::least_lead(all_day)..=MAX_OFFSET_MIN).contains(&lead)
        })
    };
    if !within(input.timed, false)
        || !within(input.all_day, true)
        || !input
            .calendars
            .iter()
            .all(|own| within(own.offset_min, false))
    {
        return Ok(Some(super::commands::LEAD_OUT_OF_RANGE.to_owned()));
    }
    let mut calendar = ctx
        .connection()
        .prepare_cached("SELECT 1 FROM entity WHERE id = ?1 AND kind = 'calendar'")?;
    let mut seen = std::collections::BTreeSet::new();
    for own in &input.calendars {
        let id = crate::id::parse_id_bytes(&own.calendar_id)?;
        if !calendar.exists([&id])? || !seen.insert(id) {
            return Ok(Some("That calendar is no longer here.".to_owned()));
        }
    }
    Ok(None)
}

fn set(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let mut input: NewAlerts = ctx.parse_input()?;
    input.calendars.sort();
    let connection = ctx.connection();
    let before = held(connection)?;
    if before == input {
        return Ok(json!({ "changed": false }));
    }
    connection.execute("DELETE FROM event_alert", [])?;
    connection.execute("DELETE FROM calendar_alert", [])?;
    for (all_day, lead) in [(false, input.timed), (true, input.all_day)] {
        if let Some(lead) = lead {
            connection.execute(
                "INSERT INTO event_alert (all_day, offset_min) VALUES (?1, ?2)",
                rusqlite::params![all_day, lead],
            )?;
        }
    }
    let mut own = connection
        .prepare_cached("INSERT INTO calendar_alert (calendar_id, offset_min) VALUES (?1, ?2)")?;
    for calendar in &input.calendars {
        own.execute(rusqlite::params![
            crate::id::parse_id_bytes(&calendar.calendar_id)?,
            calendar.offset_min
        ])?;
    }
    Ok(json!({ "changed": true, "replaced": before }))
}

pub fn definitions() -> Vec<CommandDefinition> {
    const SET: &[CommandCondition] = &[CommandCondition {
        predicate: "leads_are_in_range_and_calendars_are_here",
        check: pre_set,
    }];
    vec![CommandDefinition::plain(
        "event.set_new_alerts",
        "event",
        r#"{
          "type": "object",
          "required": ["timed", "all_day", "calendars"],
          "additionalProperties": false,
          "properties": {
            "timed": { "type": ["integer", "null"], "minimum": 0, "maximum": 525600,
              "description": "Minutes before a new event with a time starts; null is no alert." },
            "all_day": { "type": ["integer", "null"], "minimum": -899, "maximum": 525600,
              "description": "Minutes back from 09:00 on the day of a new all-day event; null is no alert." },
            "calendars": { "type": "array", "maxItems": 198,
              "description": "The calendars with an alert of their own. One that is not here takes the two above.",
              "items": {
                "type": "object",
                "required": ["calendar_id", "offset_min"],
                "additionalProperties": false,
                "properties": {
                  "calendar_id": { "type": "string", "minLength": 1 },
                  "offset_min": { "type": ["integer", "null"], "minimum": 0, "maximum": 525600 }
                }
              } }
          }
        }"#,
        Idempotency::Idempotent,
        SET,
        set,
    )]
}
