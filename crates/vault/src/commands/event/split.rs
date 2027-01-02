//! "This and following" (L4): the series splits the RFC 5545 way.
//!
//! The old series' `rule` ends at the day before the split (an `UNTIL` on the last occurrence it
//! keeps, replacing a `COUNT`), and a NEW event starts at the split day with whatever the member
//! changed, a change of timing included. The two halves keep no link: they are two events.
//!
//! What the new half carries over from the old one: its calendar, its words, its guests with their
//! answers, its alerts, its tags and attachments; what the command states replaces it. A `COUNT`
//! is shared out (the new half repeats what the old one had left). The one-day overrides from the
//! split day on move to the new half when the change leaves the days where they were, and are
//! dropped when it moves them (a skipped day that no day of the new series lands on would come
//! back as a plain one). Splitting at the very first day is no split: it is the edit of the whole
//! series.

use serde_json::{Value as Json, json};

use crate::error::{Result, VaultError};
use crate::time::recurrence::{Occurrence, Semantics};
use crate::time::rrule;

use super::commands::{EditInput, apply_edit};
use super::guests;
use super::times::{
    Times, day_start, expand_series, moved_end, occurrence_at, resolve_times, row_of,
};
use super::{AttachmentIn, NewEvent, attachments_of, found, reminders_held};

/// What the old half has that the new one starts from.
struct Old {
    title: String,
    calendar: String,
    description: Option<String>,
    location: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    place_id: Option<String>,
    url: Option<String>,
    conference_url: Option<String>,
    travel_min: Option<i64>,
    status: String,
    availability: String,
    attachments: Vec<AttachmentIn>,
}

fn old_of(connection: &rusqlite::Connection, id: &str) -> Result<Old> {
    let attachments = attachments_of(connection, id)?;
    Ok(connection.query_row(
        "SELECT e.title, e.parent_id, v.description, v.location, v.lat, v.lon, v.place_id,
                v.url, v.conference_url, v.travel_min, v.status, v.availability
           FROM event v JOIN entity e ON e.id = v.id WHERE v.id = ?1",
        [crate::id::parse_id_bytes(id)?],
        |row| {
            Ok(Old {
                title: row.get(0)?,
                calendar: crate::id::get_id(row, 1)?,
                description: row.get(2)?,
                location: row.get(3)?,
                lat: row.get(4)?,
                lon: row.get(5)?,
                place_id: crate::id::get_opt_id(row, 6)?,
                url: row.get(7)?,
                conference_url: row.get(8)?,
                travel_min: row.get(9)?,
                status: row.get(10)?,
                availability: row.get(11)?,
                attachments: attachments.clone(),
            })
        },
    )?)
}

/// A rule's `UNTIL` for the last occurrence the old half keeps, in the spelling its timing reads:
/// a day for an all-day series, a wall clock for a floating one, an instant for a zoned one.
fn until_of(timing: Semantics, last: &Occurrence) -> String {
    let digits = |text: &str| -> String {
        text.chars()
            .take_while(|c| *c != '.' && *c != 'Z')
            .filter(char::is_ascii_alphanumeric)
            .collect()
    };
    match timing {
        Semantics::AllDay => digits(last.wall_start.get(..10).unwrap_or(&last.wall_start)),
        Semantics::Floating => {
            let wall = digits(&last.wall_start);
            if wall.len() == 13 {
                format!("{wall}00")
            } else {
                wall
            }
        }
        Semantics::Zoned => format!("{}Z", digits(&last.start)),
    }
}

fn invalid(name: &str, detail: &str) -> VaultError {
    VaultError::InvalidInput {
        name: name.to_owned(),
        detail: detail.to_owned(),
    }
}

fn ended_with(
    rule: rrule::ParsedRrule,
    timing: Semantics,
    last: &Occurrence,
) -> rrule::ParsedRrule {
    rrule::ParsedRrule {
        count: None,
        until: Some(until_of(timing, last)),
        ..rule
    }
}

/// `rule` ended so that its last day is the one before the day at `key`. `None` when the series
/// has no such day, or that is its first.
#[must_use]
pub fn rule_before(
    starts: &str,
    timing: &str,
    zone: Option<&str>,
    rule: &str,
    key: &str,
) -> Option<String> {
    let times = Times {
        starts: starts.to_owned(),
        ends: None,
        timing: Semantics::from_stored(Some(timing)),
        zone: zone.map(str::to_owned),
    };
    let day = occurrence_at(&times, rule, key)?;
    let kept = expand_series(&times, rule, starts, &day.start, 10_000);
    let ended = ended_with(rrule::inspect(rule).ok()?, times.timing, kept.last()?);
    Some(ended.to_canonical())
}

/// Split the series at `original_start`; the answer names the event that now starts there.
pub(super) fn split(ctx: &crate::commands::CommandCtx<'_, '_>, input: &EditInput) -> Result<Json> {
    let connection = ctx.connection();
    let id = input.id.as_str();
    let key = input
        .original_start
        .as_deref()
        .ok_or_else(|| invalid("original_start", "a split names the day it begins at"))?;
    let row = row_of(connection, id)?;
    let rule = row
        .rule
        .clone()
        .ok_or_else(|| invalid("id", "a precondition said this event repeats"))?;
    let day = occurrence_at(&row.times, &rule, key).ok_or_else(|| {
        invalid(
            "original_start",
            "a precondition said the series lands there",
        )
    })?;
    let kept = expand_series(&row.times, &rule, &row.times.starts, &day.start, 10_000);
    let Some(last) = kept.last() else {
        // The first day: the whole series is what changes.
        apply_edit(ctx, input)?;
        return Ok(json!({ "id": id, "split": false }));
    };
    let old = old_of(connection, id)?;
    let parsed =
        rrule::inspect(&rule).map_err(|_| invalid("rule", "a precondition said it reads"))?;

    // The new half's times: from the split day, the length the series had, then what is stated.
    let split_starts = day_start(row.times.timing, &day);
    let base = Times {
        starts: split_starts.clone(),
        ends: row
            .times
            .ends
            .as_deref()
            .map(|ends| moved_end(row.times.timing, &row.times.starts, ends, &split_starts)),
        timing: row.times.timing,
        zone: row.times.zone.clone(),
    };
    let after = resolve_times(
        ctx.input.as_object().unwrap_or(&serde_json::Map::new()),
        Some(&base),
    )
    .map_err(|sentence| VaultError::Refused { sentence })?;

    // The new half's rule: the one stated, else the old one less what the old half keeps.
    let new_rule = match &input.rule {
        Some(rule) => rule.as_deref().map(rrule::canonicalize),
        None => {
            let mut next = parsed.clone();
            if let Some(count) = next.count {
                next.count = Some((count - i64::try_from(kept.len()).unwrap_or(0)).max(1));
            }
            Some(next.to_canonical())
        }
    };

    // The old half ends the day before.
    let ended = ended_with(parsed, row.times.timing, last);
    let id_bytes = crate::id::parse_id_bytes(id)?;
    connection.execute(
        "UPDATE event SET rule = ?2 WHERE id = ?1",
        rusqlite::params![id_bytes, ended.to_canonical()],
    )?;
    ctx.touch(id)?;

    let leads: Vec<i64> = match &input.reminders {
        Some(leads) => leads.clone().unwrap_or_default(),
        None => reminders_held(connection, id)?,
    };
    let text = |patch: &Option<Option<String>>, was: &Option<String>| match patch {
        Some(value) => value.clone(),
        None => was.clone(),
    };
    let (description, location, url, conference_url) = (
        text(&input.description, &old.description),
        text(&input.location, &old.location).map(|words| words.trim().to_owned()),
        text(&input.url, &old.url),
        text(&input.conference_url, &old.conference_url).map(|words| words.trim().to_owned()),
    );
    let same_place = input.location.is_none() || (location.is_some() && location == old.location);
    let place_id = match &input.place_id {
        Some(id) => id.clone(),
        None if same_place => old.place_id,
        None => None,
    };
    let (lat, lon) = match (input.lat, input.lon) {
        (Some(lat), Some(lon)) => (lat, lon),
        _ if same_place => (old.lat, old.lon),
        _ => (None, None),
    };
    let attachments = match &input.attachments {
        Some(list) => list.clone().unwrap_or_default(),
        None => old.attachments,
    };
    let travel_min = match input.travel_min {
        Some(minutes) => minutes,
        None => old.travel_min,
    };
    let title = input.title.as_deref().map_or(old.title.as_str(), str::trim);
    let new_id = found(
        ctx,
        &NewEvent {
            id: None,
            title,
            starts: &after.starts,
            ends: after.ends.as_deref(),
            timing: after.timing,
            zone: after.zone.as_deref(),
            rule: new_rule.as_deref(),
            parent_id: Some(&old.calendar),
            reminders: &leads,
            description: description.as_deref(),
            location: location.as_deref(),
            lat,
            lon,
            place_id: place_id.as_deref(),
            url: url.as_deref(),
            conference_url: conference_url.as_deref(),
            travel_min,
            status: Some(input.status.as_deref().unwrap_or(&old.status)),
            busy: input.busy,
            availability: Some(
                input
                    .availability
                    .as_deref()
                    .or(input.busy.map(|busy| if busy { "busy" } else { "free" }))
                    .unwrap_or(&old.availability),
            ),
            attachments: &attachments,
        },
    )?;
    let new_id_bytes = crate::id::parse_id_bytes(&new_id)?;

    // Guests: the list stated, else the old half's, answers and all.
    match &input.guests {
        Some(list) => {
            guests::set_guests(ctx, &new_id, list.as_deref().unwrap_or_default())?;
        }
        None => {
            for guest in guests::guests_of(connection, id)? {
                connection.execute(
                    "INSERT INTO event_guest (id, event_id, address, person_id, name, role, status, organizer)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    rusqlite::params![
                        crate::id::parse_id_bytes(&ctx.next_id())?,
                        new_id_bytes,
                        guest.address,
                        crate::id::parse_opt_id_bytes(guest.person_id.as_deref())?,
                        guest.name,
                        guest.role,
                        guest.status,
                        guest.organizer,
                    ],
                )?;
            }
        }
    }
    // What is hung on the event, not part of its time: its tags, attachments and links.
    connection.execute(
        "INSERT INTO edge (from_id, rel, to_id, label_key, position, anchor, created_at)
         SELECT ?2, rel, to_id, label_key, position, anchor, ?3 FROM edge
          WHERE from_id = ?1 AND rel IN ('tagged', 'attached', 'linked')",
        rusqlite::params![id_bytes, new_id_bytes, ctx.now_ms],
    )?;
    connection.execute(
        "INSERT INTO edge (from_id, rel, to_id, label_key, position, anchor, created_at)
         SELECT to_id, 'linked', ?2, label_key, position, anchor, ?3 FROM edge
          WHERE from_id = ?1 AND rel = 'linked'",
        rusqlite::params![id_bytes, new_id_bytes, ctx.now_ms],
    )?;
    // One-day overrides from the split day on go with the days when they are still the days.
    if input.states_when(ctx) {
        connection.execute(
            "DELETE FROM occurrence WHERE series_id = ?1 AND original_start >= ?2",
            rusqlite::params![id_bytes, key],
        )?;
    } else {
        connection.execute(
            "UPDATE occurrence SET series_id = ?2 WHERE series_id = ?1 AND original_start >= ?3",
            rusqlite::params![id_bytes, new_id_bytes, key],
        )?;
    }
    ctx.touch(&new_id)?;
    Ok(json!({ "id": id, "split": true, "new_id": new_id }))
}
