//! `alert.snooze` (#1214 S9, V11): move one alert later, for every kind a reminder may be on, and
//! for a repeating payment that asks, where `reminder_id` is the day it asks about.
//!
//! A snooze names the item and an instant, and may name which of its reminders to move; without one
//! it moves the alert that rang last or rings next. It moves that alert and nothing else: the item,
//! its due and its other alerts are untouched, and a snooze is not an edit of the item, so it leaves
//! no earlier version. The database ends it when the item's moment or its leads change
//! (`*_clears_its_snooze` triggers). Dismissing an alert writes nothing.
//!
//! Done is not a snooze verb: it exists only on a task's alert and is `task.complete`. On an event,
//! a birthday or a Locker expiry it would read as cancelling or deleting the thing.

use rusqlite::Connection;

use crate::alerts::{self, TARGET_KINDS, birthdays};
use crate::commands::entity::lookup_live;
use crate::commands::money_repeat;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::model::Kind;
use crate::time::{recurrence::parse_instant_ms, temporal};

enum Moved {
    /// The reminder, and the day of the medicine dose it rings for.
    Reminder(String, Option<String>),
    /// The person's birthday, which has an alert and no reminder of its own.
    Birthday,
}

fn moved(ctx: &CommandCtx<'_, '_>, kind: Kind) -> Result<Option<Moved>> {
    if let Some((reminder, dose_day)) = reminder_of(ctx, kind)? {
        return Ok(Some(Moved::Reminder(reminder, dose_day)));
    }
    if kind != Kind::Person {
        return Ok(None);
    }
    let covered = birthdays::covered(ctx.connection(), ctx.required_str("entity_id")?)?;
    let named = ctx.optional_str("reminder_id");
    Ok(covered
        .filter(|date| named.is_none_or(|named| named == date))
        .map(|_| Moved::Birthday))
}

fn reminder_of(ctx: &CommandCtx<'_, '_>, kind: Kind) -> Result<Option<(String, Option<String>)>> {
    let entity_id = ctx.required_str("entity_id")?;
    let connection = ctx.connection();
    let alert = if let Some(named) = ctx.optional_str("reminder_id") {
        named.to_owned()
    } else {
        let now = parse_instant_ms(ctx.now.as_str()).unwrap_or_default();
        match alerts::rang_or_next(connection, entity_id, kind.as_str(), now)? {
            Some(alert) => alert,
            None => return Ok(None),
        }
    };
    if alert == entity_id && kind == Kind::Task {
        return Ok(
            alerts::places::snoozed_until(connection, entity_id)?.map(|_| (alert.clone(), None))
        );
    }
    let (reminder, dose) = alerts::named(&alert);
    if let Some((day, slot)) = &dose
        && alerts::recorded(connection, crate::id::parse_id_bytes(entity_id)?, day, slot)?
    {
        return Ok(None);
    }
    let held = alerts::reminders_of(connection, entity_id)?;
    Ok(held
        .into_iter()
        .map(|row| row.id)
        .find(|id| id == reminder)
        .map(|id| (id, dose.map(|(day, _)| day))))
}

fn until_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let until = ctx.required_str("until")?;
    if !matches!(temporal::classify(until), Some(temporal::Kind::Instant)) {
        return Ok(Some(temporal::refusal(
            "until",
            until,
            &[temporal::Kind::Instant],
        )));
    }
    let past = parse_instant_ms(&temporal::canonical(until)) <= parse_instant_ms(ctx.now.as_str());
    Ok(past.then(|| "Choose a time later than now.".to_owned()))
}

fn pre_snooze(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let entity_id = ctx.required_str("entity_id")?;
    if money_repeat::is_repeat(ctx.connection(), entity_id)? {
        let day = ctx.optional_str("reminder_id").unwrap_or_default();
        return Ok(
            money_repeat::snooze_refusal(ctx.connection(), entity_id, day)?.or(until_refusal(ctx)?),
        );
    }
    let found = match lookup_live(ctx.connection(), entity_id)? {
        Ok(found) => found,
        Err(sentence) => return Ok(Some(sentence)),
    };
    let title = &found.title;
    if !TARGET_KINDS.contains(&found.kind.as_str()) {
        return Ok(Some(format!(
            "“{title}” is a {}, which has no alert to snooze",
            found.kind.noun()
        )));
    }
    if let Some(refusal) = until_refusal(ctx)? {
        return Ok(Some(refusal));
    }
    if found.kind == Kind::Task && !is_open(ctx.connection(), entity_id)? {
        return Ok(Some("Only an open task can be snoozed.".to_owned()));
    }
    Ok(moved(ctx, found.kind)?
        .is_none()
        .then(|| format!("“{title}” has no alert to snooze")))
}

fn is_open(connection: &Connection, id: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT status = 'open' FROM task WHERE id = ?1",
        [crate::id::parse_id_bytes(id)?],
        |row| row.get(0),
    )?)
}

fn snooze(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let entity_id = ctx.required_str("entity_id")?;
    let until = temporal::canonical(ctx.required_str("until")?);
    let until_ms = crate::clock::parse_iso_ms(&until).ok_or_else(|| {
        crate::error::VaultError::InvalidInput {
            name: "until".to_owned(),
            detail: "not an ISO-8601 UTC instant".to_owned(),
        }
    })?;
    if let Some(day) = ctx.optional_str("reminder_id")
        && money_repeat::is_repeat(ctx.connection(), entity_id)?
    {
        money_repeat::snooze(ctx.connection(), entity_id, day, until_ms)?;
        return Ok(serde_json::json!({ "entity_id": entity_id, "until": until }));
    }
    let refused = |sentence: String| crate::error::VaultError::Refused { sentence };
    let found = lookup_live(ctx.connection(), entity_id)?.map_err(refused)?;
    let moved = moved(ctx, found.kind)?
        .ok_or_else(|| refused(format!("“{}” has no alert to snooze", found.title)))?;
    match moved {
        Moved::Reminder(reminder, _) if reminder == entity_id => {
            ctx.connection().execute(
                "UPDATE task SET place_snoozed_until = ?2 WHERE id = ?1",
                rusqlite::params![crate::id::parse_id_bytes(entity_id)?, until_ms],
            )?;
        }
        Moved::Reminder(reminder, dose_day) => {
            ctx.connection().execute(
                "UPDATE reminder SET snoozed_until = ?2, snoozed_day = ?3 WHERE id = ?1",
                rusqlite::params![crate::id::parse_id_bytes(&reminder)?, until_ms, dose_day],
            )?;
        }
        Moved::Birthday => {
            let now = parse_instant_ms(ctx.now.as_str()).unwrap_or_default();
            super::birthday::snooze(ctx.connection(), entity_id, until_ms, now)?;
        }
    }
    ctx.mark_for_index(entity_id);
    Ok(serde_json::json!({ "entity_id": entity_id, "until": until }))
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![CommandDefinition::plain(
        "alert.snooze",
        "alert",
        r#"{
          "type": "object",
          "required": ["entity_id", "until"],
          "additionalProperties": false,
          "properties": {
            "entity_id": { "type": "string", "minLength": 1 },
            "reminder_id": { "type": "string", "minLength": 1, "description": "The alert to move: a reminder, the birthday that one choice alerts for, or a task's own id for the alert at its place. Without it, the one that rang last or rings next." },
            "until": { "type": "string", "minLength": 1, "description": "A UTC instant: the alert sounds again then." }
          }
        }"#,
        Idempotency::Idempotent,
        &[CommandCondition {
            predicate: "the_alert_is_there_to_snooze",
            check: pre_snooze,
        }],
        snooze,
    )]
}
