//! One preflighted calendar-file arrival. UID retry keys and events share one commit.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value as Json, json};

use crate::action_key::{self, KeyMark};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, reminder};
use crate::error::{Result, VaultError};
use crate::model::DEFAULT_CALENDAR_ID;
use crate::time::recurrence::Semantics;

use super::{NewEvent, follow, found, guests};

const MAX_EVENTS: usize = 10_000;
const FIELDS: &[&str] = &[
    "description",
    "url",
    "location",
    "starts",
    "ends",
    "timing",
    "zone",
    "rule",
    "busy",
    "reminders",
    "guests",
];

#[derive(Deserialize)]
struct Input {
    events: Vec<Json>,
    #[serde(default)]
    calendar_id: Option<String>,
    arrived_label: String,
    arrived_via: String,
    #[serde(default)]
    rejected: usize,
    #[serde(default)]
    require_complete: bool,
    #[serde(default)]
    dry_run: bool,
}

struct Prepared {
    uid: String,
    event: Map<String, Json>,
}

fn home_id(input: &Input) -> &str {
    input.calendar_id.as_deref().unwrap_or(DEFAULT_CALENDAR_ID)
}

fn live_calendar(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<bool> {
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(false);
    };
    Ok(ctx.connection().query_row(
        "SELECT EXISTS (SELECT 1 FROM entity WHERE id = ?1 AND kind = 'calendar' AND deleted_at IS NULL)",
        [id_bytes],
        |row| row.get(0),
    )?)
}

fn pre_import(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: Input = ctx.parse_input()?;
    if input.events.len().saturating_add(input.rejected) > MAX_EVENTS {
        return Ok(Some(format!(
            "A calendar file can have at most {MAX_EVENTS} events."
        )));
    }
    if input.arrived_via != "ics" {
        return Ok(Some("Choose a calendar file to import.".to_owned()));
    }
    if input.arrived_label.trim().is_empty() || input.arrived_label.chars().count() > 200 {
        return Ok(Some("Name the calendar file.".to_owned()));
    }
    if !live_calendar(ctx, home_id(&input))? {
        return Ok(Some("Choose a calendar that is still here.".to_owned()));
    }
    Ok(None)
}

fn fields_of(event: &Json) -> Option<Map<String, Json>> {
    let mut fields = event.as_object()?.clone();
    for meta in ["uid", "sequence", "recurrence_id", "parse_error"] {
        fields.remove(meta);
    }
    fields
        .keys()
        .all(|name| FIELDS.contains(&name.as_str()) || name == "title")
        .then_some(fields)
}

fn preflight_event(
    ctx: &CommandCtx<'_, '_>,
    raw: &Json,
) -> std::result::Result<Prepared, &'static str> {
    if raw.get("parse_error").and_then(Json::as_bool) == Some(true) {
        return Err("unreadable_event");
    }
    if raw
        .get("recurrence_id")
        .is_some_and(|value| !value.is_null())
    {
        return Err("detached_recurrence");
    }
    let uid = raw
        .get("uid")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|uid| !uid.is_empty() && uid.chars().count() <= 4_000)
        .ok_or("missing_uid")?
        .to_owned();
    let mut fields = fields_of(raw).ok_or("unsupported_fields")?;
    let title = fields
        .get("title")
        .and_then(Json::as_str)
        .filter(|title| !title.trim().is_empty() && title.chars().count() <= 1_000)
        .ok_or("invalid_title")?
        .trim()
        .to_owned();
    fields.insert("title".to_owned(), Json::String(title));
    for (key, maximum) in [("description", 8_000), ("location", 1_000), ("url", 2_000)] {
        if fields
            .get(key)
            .and_then(Json::as_str)
            .is_some_and(|value| value.chars().count() > maximum)
        {
            return Err("text_too_long");
        }
    }
    if fields
        .get("rule")
        .and_then(Json::as_str)
        .is_some_and(|rule| rule.len() > 2_000)
    {
        return Err("unsupported_rule");
    }
    follow::shape(ctx, &mut fields).map_err(|_| "invalid_time")?;
    if let Some(guests_value) = fields.get("guests") {
        let parsed: Vec<guests::GuestIn> =
            serde_json::from_value(guests_value.clone()).map_err(|_| "invalid_guest")?;
        if guests::refusal(ctx.connection(), &parsed)
            .map_err(|_| "invalid_guest")?
            .is_some()
        {
            return Err("invalid_guest");
        }
    }
    if let Some(reminders) = fields.get("reminders") {
        let parsed: Vec<i64> =
            serde_json::from_value(reminders.clone()).map_err(|_| "invalid_reminder")?;
        if parsed
            .iter()
            .any(|minutes| !(0..=reminder::MAX_OFFSET_MIN).contains(minutes))
        {
            return Err("invalid_reminder");
        }
    }
    if fields.get("starts").and_then(Json::as_str).is_none() {
        return Err("invalid_time");
    }
    Ok(Prepared { uid, event: fields })
}

/// The retry key an imported event is remembered by.
#[must_use]
pub fn uid_key(uid: &str) -> String {
    format!("ics:{}", blake3::hash(uid.as_bytes()).to_hex())
}

fn asked_digest(event: &Map<String, Json>) -> Result<String> {
    let bytes = serde_json::to_vec(event).map_err(|error| VaultError::Invariant {
        context: format!("an ICS event could not be encoded after preflight: {error}"),
    })?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

fn create_event(ctx: &CommandCtx<'_, '_>, prepared: &Prepared, home: &str) -> Result<String> {
    let event = &prepared.event;
    let text = |key: &str| event.get(key).and_then(Json::as_str);
    let reminders: Vec<i64> = event
        .get("reminders")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_i64)
        .collect();
    let timing = Semantics::from_stored(text("timing"));
    let id = found(
        ctx,
        &NewEvent {
            title: text("title").unwrap_or_default(),
            starts: text("starts").unwrap_or_default(),
            ends: text("ends"),
            timing,
            zone: text("zone"),
            rule: text("rule"),
            calendar_id: Some(home),
            reminders: &reminders,
            description: text("description"),
            location: text("location"),
            url: text("url"),
            availability: text("availability"),
            ..NewEvent::default()
        },
    )?;
    if let Some(guests_value) = event.get("guests") {
        let guests: Vec<guests::GuestIn> =
            serde_json::from_value(guests_value.clone()).map_err(|error| {
                VaultError::Invariant {
                    context: format!("preflighted ICS guests no longer decode: {error}"),
                }
            })?;
        guests::set_guests(ctx, &id, &guests)?;
    }
    crate::commands::arrival::record(ctx, &id, crate::model::Kind::Event)?;
    Ok(id)
}

fn import(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: Input = ctx.parse_input()?;
    let mut uid_counts = BTreeMap::<String, usize>::new();
    for event in &input.events {
        if let Some(uid) = event.get("uid").and_then(Json::as_str) {
            *uid_counts.entry(uid.trim().to_owned()).or_default() += 1;
        }
    }
    let mut prepared = Vec::new();
    let mut skipped = Vec::new();
    for (index, raw) in input.events.iter().enumerate() {
        let uid = raw.get("uid").and_then(Json::as_str).map(str::trim);
        if uid.is_some_and(|uid| uid_counts.get(uid).copied().unwrap_or_default() > 1) {
            skipped.push((index + 1, "duplicate_uid"));
            continue;
        }
        match preflight_event(ctx, raw) {
            Ok(event) => prepared.push((index + 1, event)),
            Err(reason) => skipped.push((index + 1, reason)),
        }
    }

    if input.require_complete && (input.rejected > 0 || !skipped.is_empty()) {
        skipped.extend(
            prepared
                .drain(..)
                .map(|(index, _)| (index, "incomplete_file")),
        );
    }
    if input.dry_run {
        let readable: Vec<usize> = prepared.iter().map(|(index, _)| *index).collect();
        return Ok(json!({"readable": readable}));
    }
    let home = home_id(&input).to_owned();
    let mut created_items = Vec::new();
    let mut imported = 0usize;
    for (index, event) in prepared {
        let key = uid_key(&event.uid);
        if action_key::recall(ctx.connection(), &key)?.is_some() {
            skipped.push((index, "already_imported"));
            continue;
        }
        let asked = asked_digest(&event.event)?;
        let id = create_event(ctx, &event, &home)?;
        action_key::remember_at(
            ctx.connection(),
            &KeyMark {
                key: &key,
                asked: &asked,
            },
            crate::clock::parse_iso_ms(&ctx.now).ok_or_else(|| VaultError::Invariant {
                context: "the command clock did not produce an ISO instant".to_owned(),
            })?,
        )?;
        created_items.push(
            json!({"id": id, "expected_rev": crate::history::edit_version(ctx.connection(), &id)?}),
        );
        imported += 1;
    }
    skipped.sort_by_key(|(index, _)| *index);
    Ok(json!({
        "imported": imported,
        "skipped": skipped.len() + input.rejected,
        "created": created_items.len(),
        "updated": 0,
        "unchanged": 0,
        "created_items": created_items,
        "updated_items": [],
        "skip_reasons": skipped.into_iter().map(|(index, reason)| json!({"event": index, "reason": reason})).collect::<Vec<_>>()
    }))
}

pub fn definitions() -> Vec<CommandDefinition> {
    const PRE: &[CommandCondition] = &[CommandCondition {
        predicate: "the calendar file has a live selected home and a bounded event list",
        check: pre_import,
    }];
    vec![CommandDefinition::plain(
        "event.import_ics",
        "event",
        r#"{
          "type":"object","required":["events","arrived_label","arrived_via"],"additionalProperties":false,
          "properties":{
            "events":{"type":"array","maxItems":10000,"items":{"type":"object","additionalProperties":true}},
            "calendar_id":{"type":"string","minLength":1,"maxLength":96},
            "arrived_label":{"type":"string","minLength":1,"maxLength":200},
            "arrived_via":{"type":"string","const":"ics"},
            "rejected":{"type":"integer","minimum":0,"maximum":10000},
            "require_complete":{"type":"boolean"},
            "dry_run":{"type":"boolean"}
          }
        }"#,
        Idempotency::Idempotent,
        PRE,
        import,
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_retry_key_is_opaque_and_stable() {
        assert_eq!(uid_key("uid-a"), uid_key("uid-a"));
        assert_ne!(uid_key("uid-a"), uid_key("uid-b"));
        assert!(!uid_key("uid-a").contains("uid-a"));
    }
}
