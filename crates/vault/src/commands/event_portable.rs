//! CALENDAR AS A CALENDAR FILE (#1185): `event.export_ics`, the events of every calendar, of one
//! calendar, or one event (what an event page shares) as one RFC 5545 file. Writes nothing.
//!
//! An event is a VEVENT with its UID, DTSTAMP, times (a date for an all-day event, a wall clock
//! for a floating one, a wall clock in the event's own zone for a zoned one), title, place,
//! notes, link, status, alerts (VALARM), guests (ATTENDEE with their answer as PARTSTAT, role and
//! the guest's own address as `mailto:`), the travel allowance
//! (`X-APPLE-TRAVEL-DURATION`, the property calendar apps read it from) and, for a series, its
//! RRULE with a day the member cancelled as an EXDATE and a day moved, renamed or changed in any
//! way as a VEVENT with the same UID and a RECURRENCE-ID (it repeats the guests, which stay the
//! series'). A split series (L4) is two events and so two UIDs, the first ending in an UNTIL.
//! LOCATION is the free text the member (or the phone) wrote, else the place they picked.

use rusqlite::Connection;
use serde_json::Value as Json;

use crate::commands::event::moved_end;
use crate::commands::ical::{self, Writer};
use crate::commands::{CommandCtx, CommandDefinition, Idempotency, note_portable};
use crate::error::Result;
use crate::lookups::{EventStatus, GuestRole, GuestStatus};
use crate::time::recurrence::{Semantics, parse_instant_ms};
use crate::time::rrule;
use crate::time::zone::{FireZone, add_wall_days, parse_wall_iso};

/// One event row, as the export reads it.
struct Event {
    id: String,
    title: String,
    stamp: String,
    starts: String,
    ends: Option<String>,
    timing: String,
    zone: Option<String>,
    rule: Option<String>,
    status: String,
    busy: bool,
    place: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    url: Option<String>,
    conference_url: Option<String>,
    reminders: Vec<i64>,
    description: Option<String>,
    travel_min: Option<i64>,
    guests: Vec<Guest>,
}

/// One guest of an event: who, how to reach them and what they answered.
struct Guest {
    name: Option<String>,
    address: String,
    answer: &'static str,
    role: &'static str,
    organizer: bool,
}

/// A stored start or end as the property that carries it: `(parameters, value)`.
fn moment(
    timing: &str,
    zone: Option<&str>,
    value: &str,
    end_of_all_day: bool,
) -> Option<(String, String)> {
    match timing {
        "all-day" => {
            let mut wall = parse_wall_iso(value)?;
            if end_of_all_day {
                // The model keeps the LAST day; a calendar file keeps the day after it.
                wall = add_wall_days(wall, 1);
            }
            Some((
                ";VALUE=DATE".to_owned(),
                ical::compact_date(&crate::time::zone::wall_iso(wall, false))?,
            ))
        }
        "floating" => Some((String::new(), ical::compact_wall(parse_wall_iso(value)?))),
        _ => {
            let millis = parse_instant_ms(value)?;
            match zone.and_then(|name| FireZone::named(name).ok()) {
                Some(zone) => Some((
                    format!(";TZID={}", zone.name()),
                    ical::compact_wall(zone.zoned_parts(millis)),
                )),
                None => Some((String::new(), ical::compact_utc_ms(millis))),
            }
        }
    }
}

/// A day's key (`occurrence.original_start`: the series-local wall clock of a zoned series' day,
/// the wall clock of a floating one's, the date of an all-day one's) as a property: `(parameters, value)`.
fn series_key(timing: &str, zone: Option<&str>, key: &str) -> Option<(String, String)> {
    match timing {
        "all-day" => Some((";VALUE=DATE".to_owned(), ical::compact_date(key)?)),
        "floating" => Some((String::new(), ical::compact_wall(parse_wall_iso(key)?))),
        _ => {
            if let Some(wall) = parse_wall_iso(key) {
                return Some(match zone.and_then(|name| FireZone::named(name).ok()) {
                    Some(zone) => (format!(";TZID={}", zone.name()), ical::compact_wall(wall)),
                    None => (String::new(), ical::compact_wall(wall)),
                });
            }
            let millis = parse_instant_ms(key)?;
            Some(match zone.and_then(|name| FireZone::named(name).ok()) {
                Some(zone) => (
                    format!(";TZID={}", zone.name()),
                    ical::compact_wall(zone.zoned_parts(millis)),
                ),
                None => (String::new(), ical::compact_utc_ms(millis)),
            })
        }
    }
}

/// A parameter value in quotes (it may hold a comma, colon or semicolon; a quote cannot be
/// escaped inside one, so it is dropped).
fn quoted_param(value: &str) -> String {
    let clean: String = value
        .chars()
        .filter(|c| !matches!(c, '"' | '\r' | '\n'))
        .collect();
    format!("\"{clean}\"")
}

/// The event's guests that have an address to write: the organizer first, then by address.
fn guests(connection: &Connection, id: &str) -> Result<Vec<Guest>> {
    Ok(crate::commands::event::guests_of(connection, id)?
        .into_iter()
        .filter_map(|guest| Some((guest.address.clone()?, guest)))
        .map(|(address, guest)| Guest {
            name: guest.name,
            address: format!("mailto:{address}"),
            answer: match GuestStatus::parse(&guest.status) {
                Some(GuestStatus::Accepted) => "ACCEPTED",
                Some(GuestStatus::Declined) => "DECLINED",
                Some(GuestStatus::Tentative) => "TENTATIVE",
                Some(GuestStatus::NeedsAction) | None => "NEEDS-ACTION",
            },
            role: match GuestRole::parse(&guest.role) {
                Some(GuestRole::Optional) => "OPT-PARTICIPANT",
                Some(GuestRole::NonParticipant) => "NON-PARTICIPANT",
                Some(GuestRole::Required) | None => "REQ-PARTICIPANT",
            },
            organizer: guest.organizer,
        })
        .collect())
}

fn place_text(connection: &Connection, id: &str) -> Option<String> {
    let id_bytes = crate::id::try_parse_id_bytes(id)?;
    let (title, address): (String, Option<String>) = connection
        .query_row(
            "SELECT e.title, p.address FROM place p JOIN entity e ON e.id = p.id WHERE p.id = ?1",
            [id_bytes],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()?;
    Some(
        match address.filter(|a| !a.trim().is_empty() && *a != title) {
            Some(address) => format!("{title}, {address}"),
            None => title,
        },
    )
}

/// The lines every VEVENT of one event shares, with this day's own times, title and notes.
struct Day<'a> {
    event: &'a Event,
    recurrence_id: Option<(String, String)>,
    timing: &'a str,
    zone: Option<&'a str>,
    starts: &'a str,
    ends: Option<&'a str>,
    title: &'a str,
    description: Option<&'a str>,
    url: Option<&'a str>,
    conference_url: Option<&'a str>,
    place: Option<&'a str>,
    lat: Option<f64>,
    lon: Option<f64>,
    series: bool,
}

fn write_day(writer: &mut Writer, exdates: &[(String, String)], day: &Day<'_>) {
    let event = day.event;
    writer.line("BEGIN:VEVENT");
    writer.line(&format!("UID:{}@centraid", event.id));
    writer.line(&format!("DTSTAMP:{}", event.stamp));
    if let Some((params, value)) = &day.recurrence_id {
        writer.line(&format!("RECURRENCE-ID{params}:{value}"));
    }
    if let Some((params, value)) = moment(day.timing, day.zone, day.starts, false) {
        writer.line(&format!("DTSTART{params}:{value}"));
    }
    if let Some((params, value)) = day
        .ends
        .and_then(|ends| moment(day.timing, day.zone, ends, true))
    {
        writer.line(&format!("DTEND{params}:{value}"));
    }
    if day.series
        && let Some(rule) = event.rule.as_deref()
    {
        let line = rrule::rrule_line(rule);
        if !line.is_empty() {
            writer.line(&line);
        }
        for (params, value) in exdates {
            writer.line(&format!("EXDATE{params}:{value}"));
        }
    }
    writer.text("SUMMARY", day.title);
    if let Some(place) = day.place {
        writer.text("LOCATION", place);
    }
    if let (Some(lat), Some(lon)) = (day.lat, day.lon) {
        writer.line(&format!("GEO:{lat};{lon}"));
    }
    if let Some(notes) = day.description.filter(|d| !d.is_empty()) {
        writer.text("DESCRIPTION", notes);
    }
    if let Some(url) = day.url.filter(|u| !u.trim().is_empty()) {
        writer.line(&format!("URL:{}", ical::escape_uri(url)));
    }
    if let Some(conf) = day.conference_url.filter(|u| !u.trim().is_empty()) {
        writer.line(&format!(
            "X-CENTRAID-CONFERENCE-URL:{}",
            ical::escape_uri(conf.trim())
        ));
    }
    writer.line(&format!(
        "STATUS:{}",
        match EventStatus::parse(&event.status) {
            Some(EventStatus::Tentative) => "TENTATIVE",
            Some(EventStatus::Cancelled) => "CANCELLED",
            Some(EventStatus::Confirmed) | None => "CONFIRMED",
        }
    ));
    writer.line(if event.busy {
        "TRANSP:OPAQUE"
    } else {
        "TRANSP:TRANSPARENT"
    });
    if let Some(organizer) = event.guests.iter().find(|guest| guest.organizer) {
        writer.line(&format!(
            "ORGANIZER{}:{}",
            organizer
                .name
                .as_deref()
                .map_or_else(String::new, |name| format!(";CN={}", quoted_param(name))),
            organizer.address
        ));
    }
    for guest in &event.guests {
        let name = guest
            .name
            .as_deref()
            .unwrap_or_else(|| guest.address.trim_start_matches("mailto:"));
        writer.line(&format!(
            "ATTENDEE;CN={};ROLE={};PARTSTAT={}:{}",
            quoted_param(name),
            guest.role,
            guest.answer,
            guest.address
        ));
    }
    if let Some(minutes) = event.travel_min.filter(|m| *m > 0) {
        writer.line(&format!(
            "X-APPLE-TRAVEL-DURATION;VALUE=DURATION:PT{minutes}M"
        ));
    }
    for minutes in event.reminders.iter().copied() {
        writer.line("BEGIN:VALARM");
        writer.line("ACTION:DISPLAY");
        writer.text("DESCRIPTION", day.title);
        let minutes = crate::alerts::lead_for_file(minutes, day.timing == "all-day");
        writer.line(&match minutes {
            0 => "TRIGGER:PT0S".to_owned(),
            1.. => format!("TRIGGER:-PT{minutes}M"),
            _ => format!("TRIGGER:PT{}M", -minutes),
        });
        writer.line("END:VALARM");
    }
    writer.line("END:VEVENT");
}

fn events(
    connection: &Connection,
    calendar: Option<&str>,
    one: Option<&str>,
) -> Result<Vec<Event>> {
    let mut statement = connection.prepare_cached(
        "SELECT e.id, e.title, e.updated_at, v.starts, v.ends, v.timing, v.zone, v.rule, v.status,
                v.busy, v.location, v.place_id, v.url, v.description, v.travel_min,
                v.conference_url, v.lat, v.lon
           FROM event v JOIN entity e ON e.id = v.id
          WHERE e.kind = 'event' AND e.deleted_at IS NULL
            AND (?1 IS NULL OR e.parent_id = ?1)
            AND (?2 IS NULL OR e.id = ?2)
          ORDER BY v.starts, e.created_at, e.id",
    )?;
    let rows = statement
        .query_map(
            rusqlite::params![
                crate::id::parse_opt_id_bytes(calendar)?,
                crate::id::parse_opt_id_bytes(one)?,
            ],
            |row| {
                Ok((
                    Event {
                        id: crate::id::get_id(row, 0)?,
                        title: row.get(1)?,
                        stamp: crate::clock::format_iso_ms(row.get::<_, i64>(2)?),
                        starts: row.get(3)?,
                        ends: row.get(4)?,
                        timing: row.get(5)?,
                        zone: row.get(6)?,
                        rule: row.get(7)?,
                        status: row.get(8)?,
                        busy: row.get::<_, i64>(9)? != 0,
                        place: row.get(10)?,
                        lat: row.get(16)?,
                        lon: row.get(17)?,
                        url: row.get(12)?,
                        conference_url: row.get(15)?,
                        reminders: Vec::new(),
                        description: row.get(13)?,
                        travel_min: row.get(14)?,
                        guests: Vec::new(),
                    },
                    crate::id::get_opt_id(row, 11)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (mut event, place) in rows {
        if event.place.is_none() {
            event.place = place.and_then(|id| place_text(connection, &id));
        }
        event.guests = guests(connection, &event.id)?;
        event.reminders = crate::alerts::longest_first(crate::commands::event::reminders_held(
            connection, &event.id,
        )?);
        event.stamp =
            ical::compact_utc(&event.stamp).unwrap_or_else(|| "19700101T000000Z".to_owned());
        out.push(event);
    }
    Ok(out)
}

/// One override row of a series: a day moved, renamed or cancelled.
struct Occurrence {
    original_start: String,
    cancelled: bool,
    starts: Option<String>,
    ends: Option<String>,
    timing: Option<String>,
    zone: Option<String>,
    title: Option<String>,
    description: Option<String>,
    url: Option<String>,
    conference_url: Option<String>,
    place: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
}

fn occurrences(connection: &Connection, series: &str) -> Result<Vec<Occurrence>> {
    let mut statement = connection.prepare_cached(
        "SELECT original_start, cancelled, starts, ends, timing, zone, title, description, url,
                location, place_id, conference_url, lat, lon
           FROM occurrence WHERE series_id = ?1 ORDER BY original_start",
    )?;
    let rows = statement
        .query_map([crate::id::parse_id_bytes(series)?], |row| {
            Ok((
                Occurrence {
                    original_start: row.get(0)?,
                    cancelled: row.get::<_, i64>(1)? != 0,
                    starts: row.get(2)?,
                    ends: row.get(3)?,
                    timing: row.get(4)?,
                    zone: row.get(5)?,
                    title: row.get(6)?,
                    description: row.get(7)?,
                    url: row.get(8)?,
                    conference_url: row.get(11)?,
                    place: row.get(9)?,
                    lat: row.get(12)?,
                    lon: row.get(13)?,
                },
                crate::id::get_opt_id(row, 10)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(mut day, place)| {
            if day.place.is_none() {
                day.place = place.and_then(|id| place_text(connection, &id));
            }
            day
        })
        .collect())
}

/// The file's text for these events.
fn file(connection: &Connection, events: &[Event]) -> Result<String> {
    let mut writer = Writer::calendar();
    for event in events {
        let days = if event.rule.is_some() {
            occurrences(connection, &event.id)?
        } else {
            Vec::new()
        };
        let zone = event.zone.as_deref();
        let exdates: Vec<(String, String)> = days
            .iter()
            .filter(|day| day.cancelled)
            .filter_map(|day| series_key(&event.timing, zone, &day.original_start))
            .collect();
        write_day(
            &mut writer,
            &exdates,
            &Day {
                event,
                recurrence_id: None,
                timing: &event.timing,
                zone,
                starts: &event.starts,
                ends: event.ends.as_deref(),
                title: &event.title,
                description: event.description.as_deref(),
                url: event.url.as_deref(),
                conference_url: event.conference_url.as_deref(),
                place: event.place.as_deref(),
                lat: event.lat,
                lon: event.lon,
                series: true,
            },
        );
        for day in days.iter().filter(|day| !day.cancelled) {
            let changed = day.starts.is_some()
                || day.ends.is_some()
                || day.timing.is_some()
                || day.title.is_some()
                || day.description.is_some()
                || day.url.is_some()
                || day.conference_url.is_some()
                || day.place.is_some()
                || day.lat.is_some()
                || day.lon.is_some();
            let Some(recurrence_id) = series_key(&event.timing, zone, &day.original_start) else {
                continue;
            };
            if !changed {
                continue;
            }
            let timing = day.timing.as_deref().unwrap_or(&event.timing);
            let day_zone = if day.timing.is_some() {
                day.zone.as_deref()
            } else {
                zone
            };
            let resolved_original;
            let starts = match day.starts.as_deref() {
                Some(starts) => starts,
                None if event.timing == "zoned" => {
                    resolved_original = parse_wall_iso(&day.original_start)
                        .and_then(|wall| {
                            zone.and_then(|name| FireZone::named(name).ok())
                                .map(|z| z.resolve_wall_time_forward(wall).instant)
                        })
                        .unwrap_or_else(|| day.original_start.clone());
                    &resolved_original
                }
                None => &day.original_start,
            };
            let derived_ends = event.ends.as_deref().map(|series_ends| {
                let semantics = match timing {
                    "floating" => Semantics::Floating,
                    "all-day" => Semantics::AllDay,
                    _ => Semantics::Zoned,
                };
                moved_end(semantics, &event.starts, series_ends, starts)
            });
            write_day(
                &mut writer,
                &[],
                &Day {
                    event,
                    recurrence_id: Some(recurrence_id),
                    timing,
                    zone: day_zone,
                    starts,
                    // The series' absolute end belongs to its first occurrence only. An
                    // override without its own end retains the event's duration at this start.
                    ends: day.ends.as_deref().or(derived_ends.as_deref()),
                    title: day.title.as_deref().unwrap_or(&event.title),
                    description: day.description.as_deref().or(event.description.as_deref()),
                    url: day.url.as_deref().or(event.url.as_deref()),
                    conference_url: day
                        .conference_url
                        .as_deref()
                        .or(event.conference_url.as_deref()),
                    place: day.place.as_deref().or(event.place.as_deref()),
                    lat: day.lat.or(event.lat),
                    lon: day.lon.or(event.lon),
                    series: false,
                },
            );
        }
    }
    Ok(writer.finish())
}

/// The calendar file of every event (or one calendar's, or one event) and how many events it
/// holds. `event.export_ics` answers it; the whole-vault export writes the same text as
/// `Calendar/calendar.ics`.
pub(crate) fn calendar_text(
    connection: &Connection,
    calendar: Option<&str>,
    one: Option<&str>,
) -> Result<(String, usize)> {
    let rows = events(connection, calendar, one)?;
    Ok((file(connection, &rows)?, rows.len()))
}

/// `event.export_ics`: every calendar's events, one calendar's (`calendar_id`), or one event
/// (`event_id`, what an event page shares) as a calendar file. Writes nothing. Trashed events
/// are not in it.
fn export_ics(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let calendar = ctx.optional_str("calendar_id");
    let one = ctx.optional_str("event_id");
    let mut file_name = "Calendar".to_owned();
    if let Some(id) = one.or(calendar)
        && let Some(id_bytes) = crate::id::try_parse_id_bytes(id)
    {
        let title: Option<String> = ctx
            .connection()
            .query_row(
                "SELECT title FROM entity WHERE id = ?1",
                [id_bytes],
                |row| row.get(0),
            )
            .ok();
        file_name = title.map_or_else(|| "Calendar".to_owned(), |t| note_portable::file_stem(&t));
    }
    let (text, count) = calendar_text(ctx.connection(), calendar, one)?;
    Ok(serde_json::json!({
        "name": format!("{file_name}.ics"),
        "media_type": "text/calendar",
        "count": count,
        "content": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, text),
    }))
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![CommandDefinition::plain(
        "event.export_ics",
        "event",
        r#"{
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "calendar_id": { "type": ["string", "null"] },
            "event_id": { "type": ["string", "null"] }
          }
        }"#,
        Idempotency::Idempotent,
        &[],
        export_ics,
    )]
}
