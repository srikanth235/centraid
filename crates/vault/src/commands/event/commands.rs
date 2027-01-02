//! Preconditions, handlers, schemas, and definitions for `event.*` commands.

use rusqlite::OptionalExtension;
use serde_json::{Value as Json, json};

use crate::commands::entity::{self, STALE_GUARD, lookup_live, with_rev};
use crate::commands::reminder::{self, MAX_OFFSET_MIN};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, Risk};
use crate::error::{Result, VaultError};
use crate::model::{DEFAULT_CALENDAR_ID, Kind};
use crate::time::recurrence::Semantics;
use crate::time::rrule;

use super::guests::{self, GuestIn};
use super::split;
use super::times::{
    DayTimes, Times, day_times, occurrence_at, rekey_stranded, row_of, rule_refusal, times,
};
use super::{AttachmentIn, NewEvent, found, reminders_held, set_attachments};

// ---------------------------------------------------------------------------
// Preconditions
// ---------------------------------------------------------------------------

fn live_event(ctx: &CommandCtx<'_, '_>, key: &str) -> Result<std::result::Result<(), String>> {
    Ok(
        match lookup_live(ctx.connection(), ctx.required_str(key)?)? {
            Err(sentence) => Err(sentence),
            Ok(found) if found.kind != Kind::Event => Err(format!(
                "“{}” is a {}, not an event",
                found.title,
                found.kind.noun()
            )),
            Ok(_) => Ok(()),
        },
    )
}

/// A live place a command points at.
fn place_refusal(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Option<String>> {
    Ok(match lookup_live(ctx.connection(), id)? {
        Err(sentence) => Some(sentence),
        Ok(found) if found.kind != Kind::Place => Some(format!(
            "“{}” is a {}, not a place",
            found.title,
            found.kind.noun()
        )),
        Ok(_) => None,
    })
}

fn coords_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    let has_lat = ctx.input.get("lat").is_some();
    let has_lon = ctx.input.get("lon").is_some();
    if has_lat != has_lon {
        return Some("Enter both latitude and longitude.".to_owned());
    }
    let lat = ctx.input.get("lat").filter(|v| !v.is_null());
    let lon = ctx.input.get("lon").filter(|v| !v.is_null());
    if lat.is_some() != lon.is_some() {
        return Some("Enter both latitude and longitude.".to_owned());
    }
    if let (Some(lat_v), Some(lon_v)) = (lat, lon) {
        if !lat_v
            .as_f64()
            .is_some_and(|v| v.is_finite() && (-90.0..=90.0).contains(&v))
        {
            return Some("Enter a latitude from -90 to 90.".to_owned());
        }
        if !lon_v
            .as_f64()
            .is_some_and(|v| v.is_finite() && (-180.0..=180.0).contains(&v))
        {
            return Some("Enter a longitude from -180 to 180.".to_owned());
        }
    }
    None
}

fn attachments_stated(ctx: &CommandCtx<'_, '_>) -> Result<Option<Vec<AttachmentIn>>> {
    match ctx.input.get("attachments") {
        None | Some(Json::Null) => Ok(None),
        Some(list) => serde_json::from_value(list.clone())
            .map(Some)
            .map_err(|error| VaultError::InvalidInput {
                name: "attachments".to_owned(),
                detail: error.to_string(),
            }),
    }
}

/// What a command's words about where and about whom point at: the place it names, the words it
/// gives for where, the guests it lists and the alerts it sets.
fn references_refusal(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(id) = ctx.optional_str("place_id")
        && let Some(sentence) = place_refusal(ctx, id)?
    {
        return Ok(Some(sentence));
    }
    if let Some(words) = ctx.optional_str("location")
        && words.trim().is_empty()
    {
        return Ok(Some(
            "where it is says something; clear it instead of leaving it blank".to_owned(),
        ));
    }
    if let Some(sentence) = coords_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(conf) = ctx.optional_str("conference_url")
        && conf.trim().is_empty()
    {
        return Ok(Some(
            "a conference link says something; clear it instead of leaving it blank".to_owned(),
        ));
    }
    if let Some(attachments) = attachments_stated(ctx)?
        && attachments.iter().any(|a| a.url.trim().is_empty())
    {
        return Ok(Some("an attachment needs a URL".to_owned()));
    }
    if let Some(guests) = guests_stated(ctx)?
        && let Some(sentence) = guests::refusal(ctx.connection(), &guests)?
    {
        return Ok(Some(sentence));
    }
    Ok(None)
}

pub(super) const LEAD_OUT_OF_RANGE: &str = "Choose an alert time up to a year before.";

/// Why the alerts a command states cannot go on an event of that timing which holds `held` now.
fn leads_refusal(ctx: &CommandCtx<'_, '_>, timing: Semantics, held: usize) -> Option<String> {
    let leads = ctx.input.get("reminders").and_then(Json::as_array)?;
    let within = crate::alerts::least_lead(timing == Semantics::AllDay)..=MAX_OFFSET_MIN;
    if leads
        .iter()
        .any(|lead| !lead.as_i64().is_some_and(|m| within.contains(&m)))
    {
        return Some(LEAD_OUT_OF_RANGE.to_owned());
    }
    let most = held.max(crate::alerts::MAX_ALERTS);
    (leads.len() > most).then(|| format!("An event can have up to {most} alerts."))
}

fn guests_stated(ctx: &CommandCtx<'_, '_>) -> Result<Option<Vec<GuestIn>>> {
    match ctx.input.get("guests") {
        None | Some(Json::Null) => Ok(None),
        Some(list) => serde_json::from_value(list.clone())
            .map(Some)
            .map_err(|error| VaultError::InvalidInput {
                name: "guests".to_owned(),
                detail: error.to_string(),
            }),
    }
}

fn rule_stated_refusal(ctx: &CommandCtx<'_, '_>) -> Option<String> {
    ctx.optional_str("rule").and_then(rule_refusal)
}

fn pre_propose(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if ctx.required_str("title")?.trim().is_empty() {
        return Ok(Some("Enter a title for the event.".to_owned()));
    }
    if let Some(id) = ctx.optional_str("id")
        && entity::find(ctx.connection(), id)?.is_some()
    {
        return Ok(Some("an event with that id already exists".to_owned()));
    }
    if let Some(sentence) = rule_stated_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = entity::home_refusal(
        ctx.connection(),
        Kind::Event,
        None,
        Some(ctx.optional_str("parent_id").unwrap_or(DEFAULT_CALENDAR_ID)),
    )? {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = references_refusal(ctx)? {
        return Ok(Some(sentence));
    }
    Ok(match times(ctx, None) {
        Ok(after) => leads_refusal(ctx, after.timing, 0),
        Err(sentence) => Some(sentence),
    })
}

/// The page and the write transaction agree even if the calendar starts
/// following a store without changing this event's revision. The member can
/// be listed as the organizer of their own event without being a guest.
pub const INLINE_ELIGIBLE: &str = "SELECT count(*) > 0
    FROM entity e JOIN event v ON v.id = e.id
    JOIN entity c ON c.id = e.parent_id
    WHERE e.id = :id AND e.deleted_at IS NULL AND e.arrived_via IS NULL
      AND c.kind = 'calendar' AND c.deleted_at IS NULL AND c.arrived_via IS NULL
      AND v.rule IS NULL AND v.status <> 'cancelled'
      AND NOT EXISTS (SELECT 1 FROM source WHERE entity_id = e.id)
      AND NOT EXISTS (SELECT 1 FROM origin WHERE fills = c.id
                      AND system = 'calendar' AND retired_at IS NULL)
      AND NOT EXISTS (SELECT 1 FROM event_guest g WHERE g.event_id = e.id
                      AND (g.organizer = 0 OR g.person_id IS NULL
                           OR g.person_id IS NOT (SELECT self_id FROM vault WHERE id = 1)))";

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_event(ctx, "id")? {
        return Ok(Some(sentence));
    }
    // A calendar can start following the phone without moving the event's
    // revision. Verify eligibility inside the same transaction as the edit.
    if ctx.input.get("inline").is_some() {
        let eligible: bool = ctx.connection().query_row(
            INLINE_ELIGIBLE,
            [crate::id::parse_id_bytes(ctx.required_str("id")?)?],
            |row| row.get(0),
        )?;
        if !eligible {
            return Ok(Some(
                "It changed somewhere else since you opened it".to_owned(),
            ));
        }
    }
    if ctx.input.get("title").is_some() && ctx.required_str("title")?.trim().is_empty() {
        return Ok(Some("Enter a title for the event.".to_owned()));
    }
    if let Some(sentence) = rule_stated_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(sentence) = references_refusal(ctx)? {
        return Ok(Some(sentence));
    }
    let row = row_of(ctx.connection(), ctx.required_str("id")?)?;
    let held = reminders_held(ctx.connection(), ctx.required_str("id")?)?.len();
    Ok(match times(ctx, Some(&row.times)) {
        Ok(after) => leads_refusal(ctx, after.timing, held),
        Err(sentence) => Some(sentence),
    })
}

fn pre_split(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = pre_edit(ctx)? {
        return Ok(Some(sentence));
    }
    let row = row_of(ctx.connection(), ctx.required_str("id")?)?;
    let Some(rule) = row.rule.as_deref() else {
        return Ok(Some("That event doesn’t repeat.".to_owned()));
    };
    if rrule::inspect(rule).is_err() {
        return Ok(Some(
            "Centraid can’t split this repeating event. Change every event in the series instead."
                .to_owned(),
        ));
    }
    if occurrence_at(&row.times, rule, ctx.required_str("original_start")?).is_none() {
        return Ok(Some("The event doesn’t happen on that day.".to_owned()));
    }
    Ok(None)
}

fn pre_cancel(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    live_event(ctx, "id").map(std::result::Result::err)
}

fn pre_respond(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_event(ctx, "id")? {
        return Ok(Some(sentence));
    }
    let id = ctx.required_str("id")?;
    if row_of(ctx.connection(), id)?.status == "cancelled" {
        return Ok(Some("That event is cancelled.".to_owned()));
    }
    let (address, person) = (ctx.optional_str("address"), ctx.optional_str("person_id"));
    if address.is_none() && person.is_none() {
        return Ok(Some(
            "say which guest answers: a person or an address".to_owned(),
        ));
    }
    let invited: bool = ctx.connection().query_row(
        "SELECT EXISTS (SELECT 1 FROM event_guest
                         WHERE event_id = ?1
                           AND ((?2 IS NOT NULL AND address = ?2) OR (?3 IS NOT NULL AND person_id = ?3)))",
        rusqlite::params![
            crate::id::parse_id_bytes(id)?,
            address.map(guests::address_key),
            crate::id::parse_opt_id_bytes(person)?,
        ],
        |row| row.get(0),
    )?;
    Ok((!invited).then(|| "That guest isn’t invited to this event.".to_owned()))
}

fn pre_add_guest(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_event(ctx, "id")? {
        return Ok(Some(sentence));
    }
    if row_of(ctx.connection(), ctx.required_str("id")?)?.status == "cancelled" {
        return Ok(Some("That event is cancelled.".to_owned()));
    }
    let guest: GuestIn = ctx.parse_input()?;
    guests::refusal(ctx.connection(), &[guest])
}

fn occurrence_matches_expected_current(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let exact = ctx
        .input
        .get("preserve_exact")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    if exact
        && ctx
            .input
            .get("expected_rev")
            .and_then(Json::as_i64)
            .is_none()
    {
        return Ok(Some(
            "an exact occurrence replay needs its expected revision".to_owned(),
        ));
    }
    let Some(expected) = ctx.input.get("expected_current") else {
        return Ok(
            exact.then(|| "an exact occurrence replay needs its current snapshot".to_owned())
        );
    };
    let actual = occurrence_state(
        ctx.connection(),
        ctx.required_str("id")?,
        ctx.required_str("original_start")?,
    )?;
    Ok((actual != *expected)
        .then(|| "That day changed somewhere else since you opened it.".to_owned()))
}

fn occurrence_times(
    ctx: &CommandCtx<'_, '_>,
    base: &Times,
) -> std::result::Result<DayTimes, String> {
    let mut stated = ctx.input.as_object().cloned().unwrap_or_default();
    // For a one-day override, null means the series supplies that value. The general time
    // resolver treats an explicit null zone as clearing the zone, which is not the same as
    // inheriting a zoned series; remove null time fields before resolving this occurrence.
    for field in ["starts", "ends", "timing", "zone"] {
        if stated.get(field).is_some_and(Json::is_null) {
            stated.remove(field);
        }
    }
    day_times(&stated, base)
}

fn pre_occurrence(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Err(sentence) = live_event(ctx, "id")? {
        return Ok(Some(sentence));
    }
    let id = ctx.required_str("id")?;
    let row = row_of(ctx.connection(), id)?;
    let Some(rule) = row.rule.as_deref() else {
        return Ok(Some("That event doesn’t repeat.".to_owned()));
    };
    let (key, action) = (
        ctx.required_str("original_start")?,
        ctx.required_str("action")?,
    );
    if action == "restore" {
        return Ok(None);
    }
    if occurrence_at(&row.times, rule, key).is_none() {
        return Ok(Some("The event doesn’t happen on that day.".to_owned()));
    }
    if action != "override" {
        return Ok(None);
    }
    if let Err(sentence) = occurrence_times(ctx, &row.times) {
        return Ok(Some(sentence));
    }
    if let Some(words) = ctx.optional_str("location")
        && words.trim().is_empty()
    {
        return Ok(Some(
            "where it is says something; clear it instead of leaving it blank".to_owned(),
        ));
    }
    if let Some(sentence) = coords_refusal(ctx) {
        return Ok(Some(sentence));
    }
    if let Some(conf) = ctx.optional_str("conference_url")
        && conf.trim().is_empty()
    {
        return Ok(Some(
            "a conference link says something; clear it instead of leaving it blank".to_owned(),
        ));
    }
    if let Some(place) = ctx.optional_str("place_id") {
        return place_refusal(ctx, place);
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

fn refused(sentence: String) -> VaultError {
    VaultError::Refused { sentence }
}

#[derive(serde::Deserialize)]
struct ProposeInput {
    id: Option<String>,
    title: String,
    rule: Option<String>,
    parent_id: Option<String>,
    description: Option<String>,
    location: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    place_id: Option<String>,
    url: Option<String>,
    conference_url: Option<String>,
    travel_min: Option<i64>,
    status: Option<String>,
    busy: Option<bool>,
    availability: Option<String>,
    reminders: Option<Vec<i64>>,
    guests: Option<Vec<GuestIn>>,
    attachments: Option<Vec<AttachmentIn>>,
}

fn propose(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ProposeInput = ctx.parse_input()?;
    let times = times(ctx, None).map_err(refused)?;
    let typed = ctx.input.get("arrived_via").is_none_or(Json::is_null);
    let reminders = match input.reminders {
        None if typed && ctx.input.get("reminders").is_none() => super::new_alerts::starting_leads(
            ctx.connection(),
            input.parent_id.as_deref().unwrap_or(DEFAULT_CALENDAR_ID),
            times.timing,
        )?,
        stated => stated.unwrap_or_default(),
    };
    let attachments = input.attachments.unwrap_or_default();
    let rule = input.rule.as_deref().map(rrule::canonicalize);
    let id = found(
        ctx,
        &NewEvent {
            id: input.id.as_deref(),
            title: &input.title,
            starts: &times.starts,
            ends: times.ends.as_deref(),
            timing: times.timing,
            zone: times.zone.as_deref(),
            rule: rule.as_deref(),
            parent_id: input.parent_id.as_deref(),
            reminders: &reminders,
            description: input.description.as_deref(),
            location: input.location.as_deref().map(str::trim),
            lat: input.lat,
            lon: input.lon,
            place_id: input.place_id.as_deref(),
            url: input.url.as_deref(),
            conference_url: input.conference_url.as_deref(),
            travel_min: input.travel_min,
            status: input.status.as_deref(),
            busy: input.busy,
            availability: input.availability.as_deref(),
            attachments: &attachments,
        },
    )?;
    crate::commands::arrival::record(ctx, &id, Kind::Event)?;
    crate::commands::mention::stage_item_pins(ctx, &id, Kind::Event)?;
    let invited = input.guests.unwrap_or_default();
    guests::set_guests(ctx, &id, &invited)?;
    Ok(json!({ "id": id, "guests": invited.len() }))
}

/// What an edit (or a split) states: a key that is present is set (`null` clears it), one that is
/// absent is left alone. `original_start` names the day a split begins at.
#[derive(serde::Deserialize)]
pub(super) struct EditInput {
    pub(super) id: String,
    pub(super) original_start: Option<String>,
    pub(super) title: Option<String>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) description: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) location: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) lat: Option<Option<f64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) lon: Option<Option<f64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) place_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) url: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) conference_url: Option<Option<String>>,
    pub(super) status: Option<String>,
    pub(super) busy: Option<bool>,
    pub(super) availability: Option<String>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) travel_min: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) reminders: Option<Option<Vec<i64>>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) rule: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) guests: Option<Option<Vec<GuestIn>>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    pub(super) attachments: Option<Option<Vec<AttachmentIn>>>,
}

impl EditInput {
    /// Whether the command states a time or a rule: what a split must move the days for.
    pub(super) fn states_when(&self, ctx: &CommandCtx<'_, '_>) -> bool {
        self.rule.is_some()
            || ["starts", "ends", "timing", "zone"]
                .iter()
                .any(|key| ctx.input.get(key).is_some())
    }
}

/// Set the event's own columns from what a command states, and its guests and alerts.
fn write_event(ctx: &CommandCtx<'_, '_>, input: &EditInput, after: &Times) -> Result<()> {
    let connection = ctx.connection();
    let id = input.id.as_str();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    crate::commands::mention::stage_item_pins(ctx, id, Kind::Event)?;
    let before = row_of(connection, id)?;
    let rule_after = match &input.rule {
        Some(rule) => rule.as_deref().map(rrule::canonicalize),
        None => before.rule.clone(),
    };
    // A day override is keyed by the series' own form of time and held to its timing by a key:
    // when the series changes form, or stops repeating, its days have nothing to name.
    if after.timing != before.times.timing || rule_after.is_none() {
        connection.execute("DELETE FROM occurrence WHERE series_id = ?1", [id_bytes])?;
    }
    connection.execute(
        "UPDATE event SET starts = ?2, ends = ?3, timing = ?4, zone = ?5 WHERE id = ?1",
        rusqlite::params![
            id_bytes,
            after.starts,
            after.ends,
            after.timing.as_str(),
            after.zone
        ],
    )?;
    if let Some(rule) = &input.rule {
        let rule = rule.as_deref().map(rrule::canonicalize);
        connection.execute(
            "UPDATE event SET rule = ?2, rule_supported = 1 WHERE id = ?1",
            rusqlite::params![id_bytes, rule],
        )?;
    }
    if rule_after.is_some() && (after != &before.times || rule_after != before.rule) {
        rekey_stranded(connection, id)?;
    }
    if let Some(description) = &input.description {
        connection.execute(
            "UPDATE event SET description = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, description],
        )?;
    }
    if let Some(location) = &input.location {
        connection.execute(
            "UPDATE event SET location = ?2,
                    lat = CASE WHEN location = ?2 THEN lat END,
                    lon = CASE WHEN location = ?2 THEN lon END,
                    place_id = CASE WHEN location = ?2 THEN place_id END
              WHERE id = ?1",
            rusqlite::params![id_bytes, location.as_deref().map(str::trim)],
        )?;
    }
    if let (Some(lat), Some(lon)) = (input.lat, input.lon) {
        connection.execute(
            "UPDATE event SET lat = ?2, lon = ?3 WHERE id = ?1",
            rusqlite::params![id_bytes, lat, lon],
        )?;
    }
    if let Some(place_id) = &input.place_id {
        connection.execute(
            "UPDATE event SET place_id = ?2 WHERE id = ?1",
            rusqlite::params![
                id_bytes,
                crate::id::parse_opt_id_bytes(place_id.as_deref())?
            ],
        )?;
    }
    if let Some(url) = &input.url {
        connection.execute(
            "UPDATE event SET url = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, url],
        )?;
    }
    if let Some(conference_url) = &input.conference_url {
        connection.execute(
            "UPDATE event SET conference_url = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, conference_url.as_deref().map(str::trim)],
        )?;
    }
    if let Some(status) = &input.status {
        connection.execute(
            "UPDATE event SET status = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, status],
        )?;
    }
    if let Some(availability) = input
        .availability
        .as_deref()
        .or(input.busy.map(|busy| if busy { "busy" } else { "free" }))
    {
        connection.execute(
            "UPDATE event SET availability = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, availability],
        )?;
    }
    if let Some(travel_min) = input.travel_min {
        connection.execute(
            "UPDATE event SET travel_min = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, travel_min],
        )?;
    }
    if let Some(reminders) = &input.reminders {
        reminder::set_leads(ctx, id, reminders.as_deref().unwrap_or_default())?;
    } else if after.timing != Semantics::AllDay {
        let held = reminders_held(connection, id)?;
        if held.iter().any(|lead| *lead < 0) {
            let leads: Vec<i64> = held.into_iter().map(|lead| lead.max(0)).collect();
            reminder::set_leads(ctx, id, &leads)?;
        }
    }
    if let Some(title) = input.title.as_deref() {
        entity::rename(ctx, id, title.trim())?;
    }
    if let Some(guests) = &input.guests {
        guests::set_guests(ctx, id, guests.as_deref().unwrap_or_default())?;
    }
    if let Some(attachments) = &input.attachments {
        set_attachments(ctx, id, attachments.as_deref().unwrap_or_default())?;
    }
    ctx.touch(id)
}

/// The edit of a whole event, or of a whole series.
pub(super) fn apply_edit(ctx: &CommandCtx<'_, '_>, input: &EditInput) -> Result<()> {
    let row = row_of(ctx.connection(), &input.id)?;
    let after = times(ctx, Some(&row.times)).map_err(refused)?;
    write_event(ctx, input, &after)
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditInput = ctx.parse_input()?;
    apply_edit(ctx, &input)?;
    with_rev(ctx, &input.id, json!({ "id": input.id }))
}

fn split_command(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditInput = ctx.parse_input()?;
    let answer = split::split(ctx, &input)?;
    with_rev(ctx, &input.id, answer)
}

#[derive(serde::Deserialize)]
struct CancelEventInput {
    id: String,
}

fn cancel(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: CancelEventInput = ctx.parse_input()?;
    ctx.connection().execute(
        "UPDATE event SET status = 'cancelled' WHERE id = ?1",
        [crate::id::parse_id_bytes(&input.id)?],
    )?;
    with_rev(ctx, &input.id, json!({ "id": input.id }))
}

#[derive(serde::Deserialize)]
struct RespondInput {
    id: String,
    address: Option<String>,
    person_id: Option<String>,
    status: String,
}

fn respond(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: RespondInput = ctx.parse_input()?;
    guests::respond(
        ctx,
        &input.id,
        input.address.as_deref(),
        input.person_id.as_deref(),
        &input.status,
    )?;
    Ok(json!({ "id": input.id, "status": input.status }))
}

#[derive(serde::Deserialize)]
struct AddGuestInput {
    id: String,
    #[serde(flatten)]
    guest: GuestIn,
}

fn add_guest(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddGuestInput = ctx.parse_input()?;
    let added = guests::add_guest(ctx, &input.id, input.guest)?;
    Ok(json!({ "id": input.id, "added": added }))
}

#[derive(serde::Deserialize)]
struct EditOccurrenceInput {
    id: String,
    original_start: String,
    action: String,
    preserve_exact: Option<bool>,
    starts: Option<String>,
    ends: Option<String>,
    timing: Option<String>,
    zone: Option<String>,
    title: Option<String>,
    description: Option<String>,
    url: Option<String>,
    conference_url: Option<String>,
    location: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    place_id: Option<String>,
}

/// Exact stored state for the one day being edited. SQL NULLs mean the series supplies that
/// value, and are kept as NULL here so stale saves and inverses distinguish inheritance from an
/// explicit empty string.
fn occurrence_state(connection: &rusqlite::Connection, id: &str, key: &str) -> Result<Json> {
    let state: Option<Json> = connection
        .query_row(
            "SELECT e.timing, o.cancelled, o.starts, o.ends, o.timing, o.zone, o.title,
                    o.description, o.url, o.conference_url, o.location, o.lat, o.lon, o.place_id
               FROM occurrence o JOIN event e ON e.id = o.series_id
              WHERE o.series_id = ?1 AND o.original_start = ?2",
            rusqlite::params![crate::id::parse_id_bytes(id)?, key],
            |row| {
                Ok(json!({
                    "exists": true,
                    "series_timing": row.get::<_, String>(0)?,
                    "cancelled": row.get::<_, bool>(1)?,
                    "starts": row.get::<_, Option<String>>(2)?,
                    "ends": row.get::<_, Option<String>>(3)?,
                    "timing": row.get::<_, Option<String>>(4)?,
                    "zone": row.get::<_, Option<String>>(5)?,
                    "title": row.get::<_, Option<String>>(6)?,
                    "description": row.get::<_, Option<String>>(7)?,
                    "url": row.get::<_, Option<String>>(8)?,
                    "conference_url": row.get::<_, Option<String>>(9)?,
                    "location": row.get::<_, Option<String>>(10)?,
                    "lat": row.get::<_, Option<f64>>(11)?,
                    "lon": row.get::<_, Option<f64>>(12)?,
                    "place_id": crate::id::get_opt_id(row, 13)?
                }))
            },
        )
        .optional()?;
    Ok(state.unwrap_or_else(|| {
        json!({
            "exists": false,
            "series_timing": null,
            "cancelled": null,
            "starts": null,
            "ends": null,
            "timing": null,
            "zone": null,
            "title": null,
            "description": null,
            "url": null,
            "conference_url": null,
            "location": null,
            "lat": null,
            "lon": null,
            "place_id": null
        })
    }))
}

fn inverse_occurrence(before: &Json, after: Json, id: &str, key: &str, expected_rev: i64) -> Json {
    let mut inverse = json!({
        "id": id,
        "original_start": key,
        "expected_rev": expected_rev,
        "expected_current": after
    });
    inverse["action"] = if !before["exists"].as_bool().unwrap_or(false) {
        json!("restore")
    } else if before["cancelled"].as_bool().unwrap_or(false) {
        json!("skip")
    } else {
        json!("override")
    };
    if inverse["action"] == "override" || inverse["action"] == "skip" {
        inverse["preserve_exact"] = json!(true);
        for field in [
            "starts",
            "ends",
            "timing",
            "zone",
            "title",
            "description",
            "url",
            "conference_url",
            "location",
            "lat",
            "lon",
            "place_id",
        ] {
            inverse[field] = before[field].clone();
        }
    }
    inverse
}

/// What happened to one day of a series: skipped, moved or renamed, or put back.
fn edit_occurrence(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditOccurrenceInput = ctx.parse_input()?;
    let id = input.id.as_str();
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let key = input.original_start.as_str();
    crate::commands::mention::stage_pins(ctx, id, key)?;
    let connection = ctx.connection();
    let before = occurrence_state(connection, id, key)?;
    if input.action == "restore" {
        connection.execute(
            "DELETE FROM occurrence WHERE series_id = ?1 AND original_start = ?2",
            rusqlite::params![id_bytes, key],
        )?;
    } else {
        let skipped = input.action == "skip";
        let (starts, ends, timing, zone) = if skipped {
            (input.starts, input.ends, input.timing, input.zone)
        } else {
            let row = row_of(connection, id)?;
            // Only what was stated is the day's own; the rest is the series'.
            let day = occurrence_times(ctx, &row.times).map_err(refused)?;
            (
                day.starts,
                day.ends,
                day.own
                    .as_ref()
                    .map(|(timing, _)| timing.as_str().to_owned()),
                day.own.and_then(|(_, zone)| zone),
            )
        };
        let location = input.location.as_deref().map(|location| {
            if input.preserve_exact == Some(true) {
                location
            } else {
                location.trim()
            }
        });
        let conference_url = input.conference_url.as_deref().map(|url| {
            if input.preserve_exact == Some(true) {
                url
            } else {
                url.trim()
            }
        });
        connection.execute(
            "INSERT INTO occurrence (series_id, original_start, cancelled, starts,
                                     ends, timing, zone, title, description, url,
                                     conference_url, location, lat, lon, place_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT (series_id, original_start)
             DO UPDATE SET cancelled = ?3, starts = ?4, ends = ?5, timing = ?6, zone = ?7,
                           title = ?8, description = ?9, url = ?10, conference_url = ?11,
                           location = ?12, lat = ?13, lon = ?14, place_id = ?15",
            rusqlite::params![
                id_bytes,
                key,
                skipped,
                starts,
                ends,
                timing,
                zone,
                input.title,
                input.description,
                input.url,
                conference_url,
                location,
                input.lat,
                input.lon,
                crate::id::parse_opt_id_bytes(input.place_id.as_deref())?,
            ],
        )?;
    }
    let after = occurrence_state(connection, id, key)?;
    let changed = before != after;
    ctx.touch(id)?;
    let mut answer = with_rev(
        ctx,
        id,
        json!({ "id": id, "original_start": key, "changed": changed }),
    )?;
    if changed {
        let expected_rev = crate::history::edit_version_after(connection, id)?;
        answer["replaced"] = inverse_occurrence(&before, after, id, key, expected_rev);
    }
    Ok(answer)
}

// ---------------------------------------------------------------------------
// The catalogue
// ---------------------------------------------------------------------------

const ADD_GUEST_SCHEMA: &str = concat!(
    r#"{ "type": "object", "required": ["id"], "additionalProperties": false,
  "description": "One guest is a person or an address: a person with no email is a guest too.",
  "properties": {
    "id": { "type": "string", "minLength": 1 },
    "address": { "type": "string", "minLength": 1 },
    "person_id": { "type": "string", "minLength": 1 },
    "name": { "type": ["string", "null"] },
    "role": { "type": "string", "enum": "#,
    crate::lookups::vocab_json!(event_guest_role),
    r#" },
    "status": { "type": "string", "enum": "#,
    crate::lookups::vocab_json!(event_guest_status),
    r#" },
    "organizer": { "type": "boolean" } } }"#
);

macro_rules! guests_schema {
    () => {
        concat!(
            r#"{ "type": ["array", "null"],
      "description": "The whole list: a guest left out is taken off, one already invited keeps their answer unless this states it. A guest is a person or an address.",
      "items": { "type": "object", "additionalProperties": false,
        "properties": {
          "address": { "type": "string", "minLength": 1, "description": "An email address: a guest's identity on the event, in People or not." },
          "name": { "type": ["string", "null"] },
          "role": { "type": "string", "enum": "#,
            $crate::lookups::vocab_json!(event_guest_role),
            r#" },
          "status": { "type": "string", "enum": "#,
            $crate::lookups::vocab_json!(event_guest_status),
            r#" },
          "organizer": { "type": "boolean" },
          "person_id": { "type": "string", "minLength": 1 } } } }"#
        )
    };
}

macro_rules! attachments_schema {
    () => {
        r#"{ "type": ["array", "null"], "maxItems": 100,
      "items": { "type": "object", "required": ["url"], "additionalProperties": false,
        "properties": {
          "url": { "type": "string", "minLength": 1, "maxLength": 2048 },
          "title": { "type": ["string", "null"], "maxLength": 500 },
          "media_type": { "type": ["string", "null"], "maxLength": 200 }
        } } }"#
    };
}

const PROPOSE_SCHEMA: &str = concat!(
    r#"{
  "type": "object", "required": ["title", "starts"], "additionalProperties": false,
  "properties": {
    "id": { "type": "string", "minLength": 1 },
    "title": { "type": "string", "maxLength": 1000 },
    "description": { "type": ["string", "null"] },
    "#,
    crate::commands::mention::pins_property!(),
    r#",
    "starts": { "type": "string", "minLength": 1,
      "description": "An instant (...Z), a wall clock in `zone`, a floating wall clock to the minute, or a date for an all-day event." },
    "ends": { "type": ["string", "null"],
      "description": "Exclusive for a timed event; the LAST day, inclusive, for an all-day one." },
    "timing": { "type": "string", "enum": ["zoned", "floating", "all-day"] },
    "zone": { "type": ["string", "null"], "description": "An IANA zone; with it a wall clock is that zone's." },
    "rule": { "type": ["string", "null"], "description": "An RFC 5545 recurrence rule." },
    "parent_id": { "type": "string", "minLength": 1, "description": "The calendar it is on (its home); the vault's own when none." },
    "location": { "type": ["string", "null"], "description": "Free text for where; it never becomes a place." },
    "lat": { "type": ["number", "null"], "minimum": -90, "maximum": 90 },
    "lon": { "type": ["number", "null"], "minimum": -180, "maximum": 180 },
    "place_id": { "type": ["string", "null"], "description": "A place the member has." },
    "url": { "type": ["string", "null"] },
    "conference_url": { "type": ["string", "null"], "maxLength": 2048 },
    "travel_min": { "type": ["integer", "null"], "minimum": 0,
      "description": "Minutes of travel to allow before it starts." },
    "reminders": { "type": ["array", "null"], "items": { "type": "integer", "minimum": -899, "maximum": 525600 },
      "description": "Minutes before it starts, one per alert. An all-day event counts back from 09:00 on its day, and takes a negative one for later that day. An event typed without this starts with the alert the member chose for new events, or none." },
    "guests": "#,
    guests_schema!(),
    r#",
    "attachments": "#,
    attachments_schema!(),
    r#",
    "status": { "type": "string", "enum": "#,
    crate::lookups::vocab_json!(event_status),
    r#" },
    "busy": { "type": "boolean" },
    "availability": { "type": "string", "enum": "#,
    crate::lookups::vocab_json!(event_availability),
    r#" },
    "#,
    crate::commands::arrival::arrived_property!(),
    r#"
  }
}"#
);

macro_rules! edit_schema {
    ($required:literal, $key:literal) => {
        concat!(
            r#"{
  "type": "object", "required": "#,
            $required,
            r#", "additionalProperties": false,
  "properties": {
    "id": { "type": "string", "minLength": 1 },
    "#,
            $key,
            r#"
    "title": { "type": "string", "maxLength": 1000 },
    "description": { "type": ["string", "null"] },
    "#,
            crate::commands::mention::pins_property!(),
            r#",
    "starts": { "type": "string", "minLength": 1 },
    "ends": { "type": ["string", "null"] },
    "timing": { "type": "string", "enum": ["zoned", "floating", "all-day"] },
    "zone": { "type": ["string", "null"] },
    "rule": { "type": ["string", "null"] },
    "location": { "type": ["string", "null"] },
    "lat": { "type": ["number", "null"], "minimum": -90, "maximum": 90 },
    "lon": { "type": ["number", "null"], "minimum": -180, "maximum": 180 },
    "place_id": { "type": ["string", "null"] },
    "url": { "type": ["string", "null"] },
    "conference_url": { "type": ["string", "null"], "maxLength": 2048 },
    "travel_min": { "type": ["integer", "null"], "minimum": 0 },
    "reminders": { "type": ["array", "null"], "items": { "type": "integer", "minimum": -899, "maximum": 525600 } },
    "guests": "#,
            guests_schema!(),
            r#",
    "attachments": "#,
            attachments_schema!(),
            r#",
    "status": { "type": "string", "enum": "#,
            $crate::lookups::vocab_json!(event_status),
            r#" },
    "busy": { "type": "boolean" },
    "availability": { "type": "string", "enum": "#,
            $crate::lookups::vocab_json!(event_availability),
            r#" },
    "expected_rev": { "type": "integer", "minimum": 0 }
  }
}"#
        )
    };
}

const EDIT_SCHEMA: &str = edit_schema!(
    r#"["id"]"#,
    r#""inline": { "type": "boolean", "const": true },"#
);

const SPLIT_SCHEMA: &str = edit_schema!(
    r#"["id", "original_start"]"#,
    r#""original_start": { "type": "string", "minLength": 1,
      "description": "The series-local wall clock of the first day the change is for." },"#
);

const OCCURRENCE_SCHEMA: &str = concat!(
    r#"{
  "type": "object", "required": ["id", "original_start", "action"], "additionalProperties": false,
  "properties": {
    "id": { "type": "string", "minLength": 1 },
    "original_start": { "type": "string", "minLength": 1,
      "description": "The series-local wall clock the rule produced for the day." },
    "action": { "type": "string", "enum": ["skip", "override", "restore"] },
    "preserve_exact": { "type": "boolean",
      "description": "Internal guarded history replay: keep stored text byte-for-byte when expected_current matches." },
    "title": { "type": ["string", "null"] },
    "description": { "type": ["string", "null"] },
    "#,
    crate::commands::mention::pins_property!(),
    r#",
    "starts": { "type": ["string", "null"], "minLength": 1 },
    "ends": { "type": ["string", "null"] },
    "timing": { "type": ["string", "null"], "enum": ["zoned", "floating", "all-day", null],
      "description": "How this one day reads, when not as its series does." },
    "zone": { "type": ["string", "null"] },
    "url": { "type": ["string", "null"], "description": "This day's own link; the series' when none." },
    "conference_url": { "type": ["string", "null"], "maxLength": 2048 },
    "location": { "type": ["string", "null"], "description": "This day's own words for where; the series' when none." },
    "lat": { "type": ["number", "null"], "minimum": -90, "maximum": 90 },
    "lon": { "type": ["number", "null"], "minimum": -180, "maximum": 180 },
    "place_id": { "type": ["string", "null"], "description": "This day's own place; the series' when none." },
    "expected_rev": { "type": "integer", "minimum": 0 },
    "expected_current": {
      "type": "object",
      "required": ["exists", "series_timing", "cancelled", "starts", "ends", "timing", "zone", "title", "description", "url", "conference_url", "location", "lat", "lon", "place_id"],
      "additionalProperties": false,
      "properties": {
        "exists": { "type": "boolean" },
        "series_timing": { "type": ["string", "null"], "enum": ["zoned", "floating", "all-day", null] },
        "cancelled": { "type": ["boolean", "null"] },
        "starts": { "type": ["string", "null"] },
        "ends": { "type": ["string", "null"] },
        "timing": { "type": ["string", "null"], "enum": ["zoned", "floating", "all-day", null] },
        "zone": { "type": ["string", "null"] },
        "title": { "type": ["string", "null"] },
        "description": { "type": ["string", "null"] },
        "url": { "type": ["string", "null"] },
        "conference_url": { "type": ["string", "null"] },
        "location": { "type": ["string", "null"] },
        "lat": { "type": ["number", "null"] },
        "lon": { "type": ["number", "null"] },
        "place_id": { "type": ["string", "null"] }
      }
    }
  }
}"#
);

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const PROPOSE: &[CommandCondition] = &[CommandCondition {
        predicate: "event_has_a_title_a_calendar_and_a_time",
        check: pre_propose,
    }];
    const EDIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "event_is_live_and_its_change_resolves",
            check: pre_edit,
        },
    ];
    const SPLIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "series_has_that_day_and_the_change_resolves",
            check: pre_split,
        },
    ];
    const CANCEL: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "event_is_live",
            check: pre_cancel,
        },
    ];
    const RESPOND: &[CommandCondition] = &[CommandCondition {
        predicate: "guest_is_invited_and_event_is_not_cancelled",
        check: pre_respond,
    }];
    const ADD_GUEST: &[CommandCondition] = &[CommandCondition {
        predicate: "event_is_live_and_the_guest_is_a_person_or_an_address",
        check: pre_add_guest,
    }];
    const OCCURRENCE: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "occurrence_matches_expected_current",
            check: occurrence_matches_expected_current,
        },
        CommandCondition {
            predicate: "day_is_one_the_series_lands_on",
            check: pre_occurrence,
        },
    ];
    // An edit, a cancellation, a split and a change to one day each restate a commitment other
    // people may hold: they are medium risk.
    let medium = |definition: CommandDefinition| CommandDefinition {
        risk: Risk::Medium,
        ..definition
    };
    vec![
        CommandDefinition::plain(
            "event.add",
            "event",
            PROPOSE_SCHEMA,
            Idempotency::Once,
            PROPOSE,
            propose,
        ),
        medium(CommandDefinition::plain(
            "event.edit",
            "event",
            EDIT_SCHEMA,
            Idempotency::Idempotent,
            EDIT,
            edit,
        )),
        medium(CommandDefinition::plain(
            "event.split",
            "event",
            SPLIT_SCHEMA,
            Idempotency::Once,
            SPLIT,
            split_command,
        )),
        medium(CommandDefinition::plain(
            "event.cancel",
            "event",
            r#"{ "type": "object", "required": ["id"], "additionalProperties": false,
                 "properties": {
                   "id": { "type": "string", "minLength": 1 },
                   "expected_rev": { "type": "integer", "minimum": 0 }
                 } }"#,
            Idempotency::RetrySafe,
            CANCEL,
            cancel,
        )),
        CommandDefinition::plain(
            "event.respond",
            "event",
            status_schema!(
                r#"{ "type": "object", "required": ["id", "status"], "additionalProperties": false,
                 "properties": {
                   "id": { "type": "string", "minLength": 1 },
                   "address": { "type": "string", "minLength": 1 },
                   "person_id": { "type": "string", "minLength": 1 },
                   "status": { "type": "string", "enum": "#,
                crate::lookups::GUEST_RESPONSE,
                r#" } } }"#
            ),
            Idempotency::Idempotent,
            RESPOND,
            respond,
        ),
        CommandDefinition::plain(
            "event.add_guest",
            "event",
            ADD_GUEST_SCHEMA,
            Idempotency::Idempotent,
            ADD_GUEST,
            add_guest,
        ),
        medium(CommandDefinition::plain(
            "event.edit_occurrence",
            "event",
            OCCURRENCE_SCHEMA,
            Idempotency::Idempotent,
            OCCURRENCE,
            edit_occurrence,
        )),
    ]
}
