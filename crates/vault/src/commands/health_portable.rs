//! HEALTH AS A SPREADSHEET FILE (#1185): `health.export_csv`, the daily totals (every one or one
//! metric's), the readings (every one or one metric's) or the workouts (every one, or one: what a
//! workout page shares) as one CSV file (RFC 4180, see [`csv`](super::csv)). Writes nothing.
//!
//! Every value is the vault's own, as the store stated it: a daily total or a reading in the unit
//! its metric is kept in (named in its own column, from `health_metric`), a workout's or a
//! reading's moment as the instant it is kept as but written in the member's own time (the
//! vault's zone) with its offset, like `2026-11-11T07:30:00+05:30`, a workout's distance in
//! metres, its energy in kilocalories, its time in seconds. Nothing is converted to the member's
//! units or derived. What is in the trash is not in it.
//!
//! The earlier versions of a workout or a reading are the shared history's (`history.*`), not a
//! file of this module's.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value as Json, json};

use crate::commands::csv::{self, row, text_row, words};
use crate::commands::entity::lookup_live;
use crate::commands::note_portable::file_stem;
use crate::commands::tag::ensure_concept;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::{Result, VaultError};
use crate::model::Kind;
use crate::time::recurrence::parse_instant_ms;
use crate::time::zone::{FireZone, parse_wall_iso, wall_epoch, wall_from_epoch, wall_iso};

const WORKOUTS: &str = "workouts";
const READINGS: &str = "readings";

/// A daily total's header row.
const MEASUREMENT_HEADER: [&str; 4] = ["Date", "Metric", "Value", "Unit"];

/// A reading's header row.
const READING_HEADER: [&str; 6] = ["Time", "Metric", "Value", "Second value", "Unit", "Context"];

/// A workout's header row.
const WORKOUT_HEADER: [&str; 13] = [
    "Start",
    "End",
    "Type",
    "Title",
    "Moving time (s)",
    "Distance (m)",
    "Energy (kcal)",
    "Heart rate (bpm)",
    "Climb (m)",
    "Recorded by",
    "Place",
    "With",
    "Notes",
];

/// A metric's name for a file: the code's words ("resting_hr_bpm" reads "Resting hr bpm").
fn metric_name(code: &str) -> String {
    let mut name = code.replace('_', " ");
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    name
}

/// The zone the member's times are written in: the vault's own, else UTC (as a task's repeat
/// does), so an unset zone is a stated offset and never a guess.
fn member_zone(connection: &Connection) -> Option<FireZone> {
    let vault: Option<String> = connection
        .query_row("SELECT zone FROM vault", [], |row| row.get(0))
        .optional()
        .ok()
        .flatten()
        .flatten();
    FireZone::resolve(None, vault.as_deref())
        .or_else(|_| FireZone::named("Etc/UTC"))
        .ok()
}

fn format_local_ms(zone: Option<&FireZone>, millis: i64, offset_min: Option<i64>) -> String {
    let minutes = match offset_min {
        Some(m) => i32::try_from(m).unwrap_or(0),
        None => match zone {
            Some(z) => z.offset_minutes(millis),
            None => 0,
        },
    };
    let shifted_ms = millis + i64::from(minutes) * 60_000;
    let wall = wall_from_epoch(shifted_ms);
    let sign = if minutes < 0 { '-' } else { '+' };
    let abs_min = minutes.abs();
    format!(
        "{}{sign}{:02}:{:02}",
        wall_iso(wall, true),
        abs_min / 60,
        abs_min % 60
    )
}

/// A stored instant as local ISO 8601 with its offset (an empty end stays empty).
fn local_time_with_offset(
    zone: Option<&FireZone>,
    stored: &str,
    offset_min: Option<i64>,
) -> String {
    let (true, Some(millis)) = (stored.len() > 10, parse_instant_ms(stored)) else {
        return stored.to_owned();
    };
    if offset_min.is_none() && zone.is_none() {
        return stored.to_owned();
    }
    format_local_ms(zone, millis, offset_min)
}

/// A stored number as the file spells it: the shortest text that reads back as the same value.
fn number(value: f64) -> String {
    value.to_string()
}

fn optional<T>(value: Option<T>, spell: impl Fn(T) -> String) -> String {
    value.map(spell).unwrap_or_default()
}

pub(crate) fn measurements(connection: &Connection, only: Option<&str>) -> Result<(String, i64)> {
    // One person at a time, by the table's primary key (person, day, metric): a read of every
    // measurement in one statement is a scan of the biggest table a vault holds.
    let people = connection
        .prepare_cached(
            "SELECT id FROM entity WHERE kind = 'person' AND deleted_at IS NULL ORDER BY id",
        )?
        .query_map([], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut statement = connection.prepare_cached(
        "SELECT m.day, m.metric, m.value, h.unit FROM measurement m
           JOIN health_metric h ON h.code = m.metric
          WHERE m.person_id = ?1 AND (?2 IS NULL OR m.metric = ?2)",
    )?;
    let mut rows = Vec::new();
    for person in &people {
        for found in statement.query_map(
            rusqlite::params![crate::id::parse_id_bytes(person)?, only],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )? {
            rows.push((person.as_str(), found?));
        }
    }
    // The file reads by day, then metric, then person.
    rows.sort_by(|a, b| (&a.1.0, &a.1.1, a.0).cmp(&(&b.1.0, &b.1.1, b.0)));
    let rows: Vec<(String, String, f64, String)> =
        rows.into_iter().map(|(_, found)| found).collect();
    let mut text = text_row(&MEASUREMENT_HEADER);
    for (day, key, value, unit) in &rows {
        text.push_str(&row(&[
            words(day),
            words(&metric_name(key)),
            csv::number(&number(*value)),
            words(unit),
        ]));
    }
    Ok((text, i64::try_from(rows.len()).unwrap_or(i64::MAX)))
}

/// The live readings, oldest first (every metric, or one).
pub(crate) fn readings(connection: &Connection, only: Option<&str>) -> Result<(String, i64)> {
    let mut statement = connection.prepare_cached(
        "SELECT r.at, r.offset_min, r.metric, r.value, r.value2, h.unit, r.context
           FROM reading r
           JOIN entity e ON e.id = r.id
           JOIN health_metric h ON h.code = r.metric
          WHERE e.deleted_at IS NULL AND (?1 IS NULL OR r.metric = ?1)
          ORDER BY r.at, r.id",
    )?;
    let rows = statement
        .query_map([only], |row| {
            Ok((
                crate::clock::format_iso_ms(row.get::<_, i64>(0)?),
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, f64>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let zone = member_zone(connection);
    let mut text = text_row(&READING_HEADER);
    for (at, offset_min, metric, value, second, unit, context) in &rows {
        text.push_str(&row(&[
            words(&local_time_with_offset(zone.as_ref(), at, *offset_min)),
            words(&metric_name(metric)),
            csv::number(&number(*value)),
            csv::number(&optional(*second, number)),
            words(unit),
            words(context.as_deref().unwrap_or_default()),
        ]));
    }
    Ok((text, i64::try_from(rows.len()).unwrap_or(i64::MAX)))
}

/// A workouts file: its text, how many workouts it holds and the title and day of the first (a
/// single workout's file name).
type Workouts = (String, i64, Option<(String, String)>);

pub(crate) fn workouts(connection: &Connection, one: Option<&str>) -> Result<Workouts> {
    let mut statement = connection.prepare_cached(
        "SELECT w.starts, w.ends, w.offset_min, t.title, e.title, w.moving_s, w.distance_m,
                w.energy_kcal, w.heart_bpm, w.climb_m, w.recorded_by,
                (SELECT p.title FROM entity p WHERE p.id = w.place_id),
                (SELECT group_concat(q.title, '; ') FROM edge ed JOIN entity q ON q.id = ed.to_id
                  WHERE ed.from_id = w.id AND ed.rel = 'with'),
                w.notes
           FROM activity w
           JOIN entity e ON e.id = w.id
           JOIN entity t ON t.id = w.type_id
          WHERE w.kind = 'workout' AND e.deleted_at IS NULL AND (?1 IS NULL OR w.id = ?1)
          ORDER BY w.starts, w.id",
    )?;
    let rows = statement
        .query_map([crate::id::parse_opt_id_bytes(one)?], |row| {
            Ok((
                crate::clock::format_iso_ms(row.get::<_, i64>(0)?),
                row.get::<_, Option<i64>>(1)?
                    .map(crate::clock::format_iso_ms),
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                (
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<f64>>(6)?,
                    row.get::<_, Option<f64>>(7)?,
                    row.get::<_, Option<i64>>(8)?,
                    row.get::<_, Option<f64>>(9)?,
                ),
                (
                    row.get::<_, Option<String>>(10)?,
                    row.get::<_, Option<String>>(11)?,
                    row.get::<_, Option<String>>(12)?,
                    row.get::<_, Option<String>>(13)?,
                ),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let zone = member_zone(connection);
    let mut text = text_row(&WORKOUT_HEADER);
    for (
        starts,
        ends,
        offset_min,
        kind,
        title,
        (moving, distance, energy, heart, climb),
        words_of,
    ) in &rows
    {
        let (by, place, with, notes) = words_of;
        text.push_str(&row(&[
            words(&local_time_with_offset(zone.as_ref(), starts, *offset_min)),
            words(&local_time_with_offset(
                zone.as_ref(),
                ends.as_deref().unwrap_or_default(),
                *offset_min,
            )),
            words(kind),
            words(title),
            csv::number(&optional(*moving, |n| n.to_string())),
            csv::number(&optional(*distance, number)),
            csv::number(&optional(*energy, number)),
            csv::number(&optional(*heart, |n| n.to_string())),
            csv::number(&optional(*climb, number)),
            words(by.as_deref().unwrap_or_default()),
            words(place.as_deref().unwrap_or_default()),
            words(with.as_deref().unwrap_or_default()),
            words(notes.as_deref().unwrap_or_default()),
        ]));
    }
    let first = rows.first().map(|(starts, _, offset_min, _, title, ..)| {
        let day = local_time_with_offset(zone.as_ref(), starts, *offset_min);
        (title.clone(), day.chars().take(10).collect())
    });
    Ok((text, i64::try_from(rows.len()).unwrap_or(i64::MAX), first))
}

/// A sentence when `metric` is not one the file knows, or not of the cadence `what` holds.
fn pre_export(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let Some(metric) = ctx.optional_str("metric") else {
        return Ok(None);
    };
    let what = ctx.required_str("what")?;
    if what == WORKOUTS {
        return Ok(Some("A workouts file has no metric to pick.".to_owned()));
    }
    let wanted = if what == READINGS { "reading" } else { "total" };
    let cadence: Option<String> = ctx
        .connection()
        .query_row(
            "SELECT cadence FROM health_metric WHERE code = ?1",
            [metric],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match cadence {
        None => Some(format!("`{metric}` is not a figure Health keeps.")),
        Some(found) if found != wanted => Some(format!(
            "`{metric}` is a {}, not a {}.",
            if found == "reading" {
                "reading"
            } else {
                "daily total"
            },
            if wanted == "reading" {
                "reading"
            } else {
                "daily total"
            },
        )),
        Some(_) => None,
    })
}

/// `health.export_csv`: the daily totals (`what` = `measurements`, every metric or one `metric`),
/// the readings (`what` = `readings`, the same) or the workouts (`what` = `workouts`, every one or
/// one `id`) as a spreadsheet file. Writes nothing.
fn export_csv(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let connection = ctx.connection();
    let what = ctx.required_str("what")?;
    let (name, text, count) = if what == WORKOUTS {
        let one = ctx.optional_str("id");
        let (text, count, first) = workouts(connection, one)?;
        let name = match (one, first) {
            (Some(_), Some((title, day))) => format!("{} {day}", file_stem(&title)),
            _ => "Workouts".to_owned(),
        };
        (name, text, count)
    } else if what == READINGS {
        let only = ctx.optional_str("metric");
        let (text, count) = readings(connection, only)?;
        let name = only.map_or_else(
            || "Readings".to_owned(),
            |key| format!("{} readings", metric_name(key)),
        );
        (name, text, count)
    } else {
        let only = ctx.optional_str("metric");
        let (text, count) = measurements(connection, only)?;
        let name = only.map_or_else(
            || "Daily totals".to_owned(),
            |key| format!("{} by day", metric_name(key)),
        );
        (name, text, count)
    };
    Ok(serde_json::json!({
        "name": format!("{name}.csv"),
        "media_type": "text/csv",
        "count": count,
        "content": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, text),
    }))
}

/// The command's input. A metric is a row of `health_metric`, so the schema lists none: the
/// precondition asks the file.
const SCHEMA: &str = r#"{
  "type": "object",
  "required": ["what"],
  "additionalProperties": false,
  "properties": {
    "what": { "enum": ["measurements", "readings", "workouts"] },
    "metric": { "type": ["string", "null"] },
    "id": { "type": ["string", "null"] }
  }
}"#;

// ---------------------------------------------------------------------------
// Streaming Apple Health export.xml importer (bounded BufRead scanner)
// ---------------------------------------------------------------------------

const MAX_TAG_BYTES: usize = 64 * 1024;
const MAX_PENDING_BP: usize = 64;

fn unescape_xml(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(c) = ch {
                out.push(c);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn next_xml_tag(reader: &mut dyn BufRead, buf: &mut Vec<u8>) -> Result<Option<String>> {
    loop {
        buf.clear();
        let read_to_lt = reader.read_until(b'<', buf)?;
        if read_to_lt == 0 {
            return Ok(None);
        }
        buf.clear();
        let read_to_gt = reader.read_until(b'>', buf)?;
        if read_to_gt == 0 {
            return Ok(None);
        }
        if buf.len() > MAX_TAG_BYTES {
            return Err(VaultError::InvalidInput {
                name: "xml".to_owned(),
                detail: "XML tag exceeded streaming 64 KiB tag limit".to_owned(),
            });
        }
        let s = std::str::from_utf8(buf).map_err(|_| VaultError::InvalidInput {
            name: "xml".to_owned(),
            detail: "Apple Health XML must be UTF-8".to_owned(),
        })?;
        let trimmed = s.trim_end_matches('>').trim();
        if trimmed.starts_with('?') {
            continue;
        }
        if trimmed.starts_with("!--") {
            let mut joined = s.to_owned();
            while !joined.trim_end().ends_with("-->") {
                buf.clear();
                if reader.read_until(b'>', buf)? == 0 {
                    return Ok(None);
                }
                if joined.len() + buf.len() > MAX_TAG_BYTES * 4 {
                    return Err(VaultError::InvalidInput {
                        name: "xml".to_owned(),
                        detail: "XML comment exceeded streaming limit".to_owned(),
                    });
                }
                joined.push_str(std::str::from_utf8(buf).unwrap_or_default());
            }
            continue;
        }
        if trimmed.starts_with("!DOCTYPE") {
            if trimmed.contains('[') && !trimmed.contains(']') {
                buf.clear();
                if reader.read_until(b']', buf)? == 0 {
                    return Ok(None);
                }
                buf.clear();
                if reader.read_until(b'>', buf)? == 0 {
                    return Ok(None);
                }
            }
            continue;
        }
        if trimmed.starts_with('!') || trimmed.starts_with('/') {
            continue;
        }
        return Ok(Some(trimmed.to_owned()));
    }
}

fn parse_tag_attrs(tag: &str) -> (&str, Vec<(String, String)>) {
    let tag = tag.trim_end_matches('/').trim();
    let bytes = tag.as_bytes();
    let mut name_end = 0usize;
    while name_end < bytes.len() && !bytes[name_end].is_ascii_whitespace() {
        name_end += 1;
    }
    let name = &tag[..name_end];
    let mut attrs = Vec::new();
    let mut rest = tag[name_end..].trim_start();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else {
            break;
        };
        let key = rest[..eq].trim();
        let after_eq = rest[eq + 1..].trim_start();
        let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let after_q = &after_eq[1..];
        let Some(end_q) = after_q.find(quote) else {
            break;
        };
        let val = unescape_xml(&after_q[..end_q]);
        if !key.is_empty() {
            attrs.push((key.to_owned(), val));
        }
        rest = after_q[end_q + 1..].trim_start();
    }
    (name, attrs)
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn parse_apple_health_ts(raw: &str) -> Option<(i64, Option<i64>, String)> {
    let trimmed = raw.trim();
    if trimmed.len() < 19 {
        return None;
    }
    let date_part = trimmed.get(0..10)?;
    let time_part = trimmed.get(11..19)?;
    let wall_text = format!("{date_part}T{time_part}");
    let wall = parse_wall_iso(&wall_text)?;
    let tz = trimmed[19..].trim();
    let offset_min = if tz.is_empty() {
        None
    } else if tz == "Z" || tz == "z" {
        Some(0_i64)
    } else {
        let sign = match tz.chars().next()? {
            '+' => 1_i64,
            '-' => -1_i64,
            _ => return None,
        };
        let digits: String = tz[1..].chars().filter(char::is_ascii_digit).collect();
        if digits.len() != 4 {
            return None;
        }
        let hh: i64 = digits[0..2].parse().ok()?;
        let mm: i64 = digits[2..4].parse().ok()?;
        if hh > 18 || mm >= 60 {
            return None;
        }
        let off = sign * (hh * 60 + mm);
        (-1080..=1080).contains(&off).then_some(off)
    };
    let utc_ms = wall_epoch(wall) - offset_min.unwrap_or(0) * 60_000;
    let local_day = format!("{:04}-{:02}-{:02}", wall.year, wall.month, wall.day);
    Some((utc_ms, offset_min, local_day))
}

fn humanize_workout_type(raw: &str) -> String {
    let stripped = raw.strip_prefix("HKWorkoutActivityType").unwrap_or(raw);
    let mut out = String::new();
    for (i, ch) in stripped.chars().enumerate() {
        if i > 0 && ch.is_ascii_uppercase() && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push(ch);
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "Workout".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn reading_exists_at_second(
    connection: &Connection,
    person_bytes: &[u8; 16],
    metric: &str,
    at_ms: i64,
) -> Result<bool> {
    let sec = at_ms.div_euclid(1000);
    Ok(connection.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM reading r JOIN entity e ON e.id = r.id
             WHERE r.person_id = ?1 AND r.metric = ?2 AND (r.at / 1000) = ?3 AND e.deleted_at IS NULL
        )",
        rusqlite::params![person_bytes, metric, sec],
        |row| row.get(0),
    )?)
}

struct ImportedReading<'a> {
    person_bytes: &'a [u8; 16],
    metric: &'a str,
    at_ms: i64,
    offset_min: Option<i64>,
    sleep_on: Option<&'a str>,
    value: f64,
    value2: Option<f64>,
    context: Option<&'a str>,
    label: &'a str,
}

fn insert_imported_reading(ctx: &CommandCtx<'_, '_>, item: &ImportedReading<'_>) -> Result<bool> {
    if !item.value.is_finite() || item.value2.is_some_and(|v| !v.is_finite()) {
        return Ok(false);
    }
    if super::reading::metric_refusal(
        ctx.connection(),
        item.metric,
        Some(item.value),
        item.value2.is_some(),
    )?
    .is_some()
    {
        return Ok(false);
    }
    if reading_exists_at_second(ctx.connection(), item.person_bytes, item.metric, item.at_ms)? {
        return Ok(false);
    }
    let id = ctx.insert_entity(Kind::Reading, "")?;
    let id_bytes = crate::id::parse_id_bytes(&id)?;
    ctx.connection().execute(
        "UPDATE entity SET arrived_via = 'apple_health', arrived_label = ?2 WHERE id = ?1",
        rusqlite::params![id_bytes, item.label],
    )?;
    ctx.connection().execute(
        "INSERT INTO reading (id, person_id, metric, at, offset_min, sleep_on, value, value2, context)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            id_bytes,
            item.person_bytes,
            item.metric,
            item.at_ms,
            item.offset_min,
            item.sleep_on,
            item.value,
            item.value2,
            item.context.map(str::trim).filter(|s| !s.is_empty()),
        ],
    )?;
    Ok(true)
}

fn pre_import_apple_xml(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let has_path = ctx.optional_str("path").is_some();
    let has_xml = ctx.optional_str("xml").is_some();
    if has_path == has_xml {
        return Ok(Some(
            "Provide either `path` or `xml` for the Apple Health export.".to_owned(),
        ));
    }
    if let Some(path) = ctx.optional_str("path") {
        let p = Path::new(path);
        if !p.is_file() {
            return Ok(Some(
                "Couldn’t read that Apple Health export. Choose the file again.".to_owned(),
            ));
        }
    }
    if let Some(person_id) = ctx.optional_str("person_id") {
        match lookup_live(ctx.connection(), person_id)? {
            Err(sentence) => return Ok(Some(sentence)),
            Ok(found) if found.kind != Kind::Person => {
                return Ok(Some(format!(
                    "“{}” is a {}, not a person",
                    found.title,
                    found.kind.noun()
                )));
            }
            Ok(_) => {}
        }
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct ImportAppleXmlInput {
    path: Option<String>,
    xml: Option<String>,
    label: Option<String>,
    person_id: Option<String>,
}

fn import_apple_xml(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ImportAppleXmlInput = ctx.parse_input()?;
    let label = input
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            input
                .path
                .as_deref()
                .and_then(|p| Path::new(p).file_name())
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "export.xml".to_owned());
    let person_id = match input.person_id {
        Some(p) => p,
        None => {
            ctx.connection()
                .query_row("SELECT self_id FROM vault WHERE id = 1", [], |row| {
                    crate::id::get_id(row, 0)
                })?
        }
    };
    let person_bytes = crate::id::parse_id_bytes(&person_id)?;

    let mut file_reader: Option<BufReader<File>> = None;
    let mut mem_reader: Option<BufReader<&[u8]>> = None;
    if let Some(path) = input.path.as_deref() {
        let file = File::open(path).map_err(|error| VaultError::InvalidInput {
            name: "path".to_owned(),
            detail: format!("could not open Apple Health export: {error}"),
        })?;
        file_reader = Some(BufReader::with_capacity(64 * 1024, file));
    } else if let Some(xml) = input.xml.as_deref() {
        mem_reader = Some(BufReader::new(xml.as_bytes()));
    }
    let reader: &mut dyn BufRead = match (&mut file_reader, &mut mem_reader) {
        (Some(f), _) => f,
        (_, Some(m)) => m,
        _ => unreachable!("precondition requires path or xml"),
    };

    type PendingBp = BTreeMap<i64, (Option<f64>, Option<f64>, Option<i64>)>;
    let mut buf = Vec::with_capacity(4096);
    let mut daily_sums: BTreeMap<(String, &'static str), f64> = BTreeMap::new();
    let mut resting_hr: BTreeMap<String, (f64, usize)> = BTreeMap::new();
    let mut pending_bp: PendingBp = BTreeMap::new();
    let mut readings_added = 0usize;
    let mut workouts_added = 0usize;
    let mut skipped_existing = 0usize;

    while let Some(tag) = next_xml_tag(reader, &mut buf)? {
        let (elem, attrs) = parse_tag_attrs(&tag);
        if elem == "Record" {
            let Some(kind) = attr(&attrs, "type") else {
                continue;
            };
            let Some(start_str) = attr(&attrs, "startDate") else {
                continue;
            };
            let Some((start_ms, start_off, start_day)) = parse_apple_health_ts(start_str) else {
                continue;
            };
            let end_parsed = attr(&attrs, "endDate").and_then(parse_apple_health_ts);
            let unit = attr(&attrs, "unit").unwrap_or_default();
            let val_str = attr(&attrs, "value").unwrap_or_default();

            let mass_to_kg = |raw_val: f64, unit_str: &str| match unit_str {
                "lb" | "lbs" => raw_val * 0.453_592_37,
                "g" => raw_val / 1_000.0,
                "st" => raw_val * 6.350_293_18,
                _ => raw_val,
            };
            let pct_to_100 = |raw_val: f64| {
                if (0.0..=1.0).contains(&raw_val) {
                    raw_val * 100.0
                } else {
                    raw_val
                }
            };

            match kind {
                "HKQuantityTypeIdentifierBodyMass" | "HKQuantityTypeIdentifierLeanBodyMass" => {
                    if let Ok(raw_val) = val_str.parse::<f64>() {
                        let metric = if kind == "HKQuantityTypeIdentifierBodyMass" {
                            "weight_kg"
                        } else {
                            "lean_body_mass_kg"
                        };
                        let kg = mass_to_kg(raw_val, unit);
                        if kg >= 0.0
                            && insert_imported_reading(
                                ctx,
                                &ImportedReading {
                                    person_bytes: &person_bytes,
                                    metric,
                                    at_ms: start_ms,
                                    offset_min: start_off,
                                    sleep_on: None,
                                    value: kg,
                                    value2: None,
                                    context: None,
                                    label: &label,
                                },
                            )?
                        {
                            readings_added += 1;
                        } else if kg >= 0.0 {
                            skipped_existing += 1;
                        }
                    }
                }
                "HKQuantityTypeIdentifierBloodGlucose" => {
                    if let Ok(raw_val) = val_str.parse::<f64>() {
                        let mmol = if unit.eq_ignore_ascii_case("mg/dL") {
                            raw_val / 18.0182
                        } else {
                            raw_val
                        };
                        if insert_imported_reading(
                            ctx,
                            &ImportedReading {
                                person_bytes: &person_bytes,
                                metric: "glucose_mmol",
                                at_ms: start_ms,
                                offset_min: start_off,
                                sleep_on: None,
                                value: mmol,
                                value2: None,
                                context: None,
                                label: &label,
                            },
                        )? {
                            readings_added += 1;
                        } else {
                            skipped_existing += 1;
                        }
                    }
                }
                "HKQuantityTypeIdentifierBodyTemperature" => {
                    if let Ok(raw_val) = val_str.parse::<f64>() {
                        let degc = if unit.eq_ignore_ascii_case("degF")
                            || unit == "°F"
                            || unit.eq_ignore_ascii_case("F")
                        {
                            (raw_val - 32.0) * 5.0 / 9.0
                        } else {
                            raw_val
                        };
                        if insert_imported_reading(
                            ctx,
                            &ImportedReading {
                                person_bytes: &person_bytes,
                                metric: "body_temp_c",
                                at_ms: start_ms,
                                offset_min: start_off,
                                sleep_on: None,
                                value: degc,
                                value2: None,
                                context: None,
                                label: &label,
                            },
                        )? {
                            readings_added += 1;
                        } else {
                            skipped_existing += 1;
                        }
                    }
                }
                "HKQuantityTypeIdentifierHeartRateVariabilitySDNN"
                | "HKQuantityTypeIdentifierRespiratoryRate"
                | "HKQuantityTypeIdentifierVO2Max"
                | "HKQuantityTypeIdentifierBodyMassIndex"
                | "HKQuantityTypeIdentifierHeight"
                | "HKQuantityTypeIdentifierOxygenSaturation"
                | "HKQuantityTypeIdentifierBodyFatPercentage" => {
                    if let Ok(raw_val) = val_str.parse::<f64>() {
                        let mapped = match kind {
                            "HKQuantityTypeIdentifierHeartRateVariabilitySDNN" => (
                                "hrv_sdnn_ms",
                                if unit.eq_ignore_ascii_case("s") {
                                    raw_val * 1_000.0
                                } else {
                                    raw_val
                                },
                                None,
                            ),
                            "HKQuantityTypeIdentifierRespiratoryRate" => {
                                ("respiratory_rate_bpm", raw_val, None)
                            }
                            "HKQuantityTypeIdentifierVO2Max" => ("vo2_max", raw_val, None),
                            "HKQuantityTypeIdentifierBodyMassIndex" => ("bmi", raw_val, None),
                            "HKQuantityTypeIdentifierHeight" => {
                                let cm = match unit {
                                    "m" => raw_val * 100.0,
                                    "in" => raw_val * 2.54,
                                    "ft" => raw_val * 30.48,
                                    "mm" => raw_val / 10.0,
                                    _ => raw_val,
                                };
                                ("height_cm", cm, None)
                            }
                            "HKQuantityTypeIdentifierOxygenSaturation" => {
                                ("spo2_pct", pct_to_100(raw_val), Some(100.0))
                            }
                            "HKQuantityTypeIdentifierBodyFatPercentage" => {
                                ("body_fat_pct", pct_to_100(raw_val), Some(100.0))
                            }
                            _ => unreachable!(),
                        };
                        let in_bounds = mapped.1.is_finite()
                            && mapped.1 >= 0.0
                            && mapped.2.is_none_or(|max| mapped.1 <= max);
                        if in_bounds {
                            if insert_imported_reading(
                                ctx,
                                &ImportedReading {
                                    person_bytes: &person_bytes,
                                    metric: mapped.0,
                                    at_ms: start_ms,
                                    offset_min: start_off,
                                    sleep_on: None,
                                    value: mapped.1,
                                    value2: None,
                                    context: None,
                                    label: &label,
                                },
                            )? {
                                readings_added += 1;
                            } else {
                                skipped_existing += 1;
                            }
                        }
                    }
                }
                "HKCategoryTypeIdentifierSleepAnalysis" => {
                    if let Some((end_ms, _, wake_day)) = end_parsed
                        && end_ms > start_ms
                    {
                        let mins = (end_ms - start_ms) as f64 / 60_000.0;
                        let stage = if val_str.contains("AsleepCore") {
                            Some("sleep_core_min")
                        } else if val_str.contains("AsleepDeep") {
                            Some("sleep_deep_min")
                        } else if val_str.contains("AsleepREM") {
                            Some("sleep_rem_min")
                        } else if val_str.contains("Awake") {
                            Some("sleep_awake_min")
                        } else if val_str.contains("InBed") {
                            Some("sleep_in_bed_min")
                        } else {
                            None
                        };
                        if val_str.contains("Asleep") {
                            *daily_sums
                                .entry((wake_day.clone(), "sleep_min"))
                                .or_default() += mins;
                        }
                        if let Some(metric) = stage {
                            *daily_sums.entry((wake_day, metric)).or_default() += mins;
                        }
                    }
                }
                "HKQuantityTypeIdentifierBloodPressureSystolic"
                | "HKQuantityTypeIdentifierBloodPressureDiastolic" => {
                    if let Ok(raw_val) = val_str.parse::<f64>() {
                        let sec_key = start_ms.div_euclid(1000);
                        if pending_bp.len() >= MAX_PENDING_BP
                            && !pending_bp.contains_key(&sec_key)
                            && let Some(oldest) = pending_bp.keys().next().copied()
                        {
                            pending_bp.remove(&oldest);
                        }
                        let entry = pending_bp.entry(sec_key).or_insert((None, None, start_off));
                        if kind.ends_with("Systolic") {
                            entry.0 = Some(raw_val);
                        } else {
                            entry.1 = Some(raw_val);
                        }
                        if let (Some(sys), Some(dia), off) = *entry {
                            pending_bp.remove(&sec_key);
                            if insert_imported_reading(
                                ctx,
                                &ImportedReading {
                                    person_bytes: &person_bytes,
                                    metric: "blood_pressure",
                                    at_ms: start_ms,
                                    offset_min: off,
                                    sleep_on: None,
                                    value: sys,
                                    value2: Some(dia),
                                    context: None,
                                    label: &label,
                                },
                            )? {
                                readings_added += 1;
                            } else {
                                skipped_existing += 1;
                            }
                        }
                    }
                }
                "HKQuantityTypeIdentifierStepCount" => {
                    if let Ok(v) = val_str.parse::<f64>()
                        && v >= 0.0
                    {
                        *daily_sums.entry((start_day, "steps")).or_default() += v;
                    }
                }
                "HKQuantityTypeIdentifierActiveEnergyBurned"
                | "HKQuantityTypeIdentifierBasalEnergyBurned" => {
                    if let Ok(v) = val_str.parse::<f64>()
                        && v >= 0.0
                    {
                        let kcal = if unit.eq_ignore_ascii_case("kJ") {
                            v / 4.184
                        } else {
                            v
                        };
                        let metric = if kind == "HKQuantityTypeIdentifierActiveEnergyBurned" {
                            "active_energy_kcal"
                        } else {
                            "basal_energy_kcal"
                        };
                        *daily_sums.entry((start_day, metric)).or_default() += kcal;
                    }
                }
                "HKQuantityTypeIdentifierAppleExerciseTime" => {
                    if let Ok(v) = val_str.parse::<f64>()
                        && v >= 0.0
                    {
                        let mins = if unit.eq_ignore_ascii_case("s") {
                            v / 60.0
                        } else {
                            v
                        };
                        *daily_sums.entry((start_day, "exercise_min")).or_default() += mins;
                    }
                }
                "HKCategoryTypeIdentifierAppleStandHour" => {
                    if val_str.contains("Stood") {
                        *daily_sums.entry((start_day, "stand_hours")).or_default() += 1.0;
                    }
                }
                "HKQuantityTypeIdentifierFlightsClimbed" => {
                    if let Ok(v) = val_str.parse::<f64>()
                        && v >= 0.0
                    {
                        *daily_sums
                            .entry((start_day, "flights_climbed"))
                            .or_default() += v;
                    }
                }
                "HKQuantityTypeIdentifierDistanceWalkingRunning" => {
                    if let Ok(v) = val_str.parse::<f64>()
                        && v >= 0.0
                    {
                        let meters = match unit {
                            "km" => v * 1_000.0,
                            "mi" => v * 1_609.344,
                            "ft" => v * 0.3048,
                            "yd" => v * 0.9144,
                            _ => v,
                        };
                        *daily_sums
                            .entry((start_day, "distance_walk_run_m"))
                            .or_default() += meters;
                    }
                }
                "HKQuantityTypeIdentifierRestingHeartRate" => {
                    if let Ok(v) = val_str.parse::<f64>()
                        && v > 0.0
                    {
                        let entry = resting_hr.entry(start_day).or_insert((0.0, 0));
                        entry.0 += v;
                        entry.1 += 1;
                    }
                }
                _ => {}
            }
        } else if elem == "Workout" {
            let Some(raw_type) = attr(&attrs, "workoutActivityType") else {
                continue;
            };
            let Some(start_str) = attr(&attrs, "startDate") else {
                continue;
            };
            let Some((starts_ms, offset_min, _)) = parse_apple_health_ts(start_str) else {
                continue;
            };
            let ends_ms = attr(&attrs, "endDate")
                .and_then(parse_apple_health_ts)
                .map(|(ms, _, _)| ms)
                .filter(|&e| e >= starts_ms);
            let kind_word = humanize_workout_type(raw_type);
            let type_id = ensure_concept(ctx, Kind::WorkoutKind, &kind_word)?;
            let type_bytes = crate::id::parse_id_bytes(&type_id)?;
            let sec = starts_ms.div_euclid(1000);
            let exists: bool = ctx.connection().query_row(
                "SELECT EXISTS (
                    SELECT 1 FROM activity w JOIN entity e ON e.id = w.id
                     WHERE w.kind = 'workout' AND w.type_id = ?1 AND (w.starts / 1000) = ?2 AND e.deleted_at IS NULL
                )",
                rusqlite::params![type_bytes, sec],
                |row| row.get(0),
            )?;
            if exists {
                skipped_existing += 1;
                continue;
            }
            let title: String = ctx.connection().query_row(
                "SELECT title FROM entity WHERE id = ?1",
                [type_bytes],
                |row| row.get(0),
            )?;
            let moving_s = attr(&attrs, "duration")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|&v| v > 0.0)
                .map(|v| match attr(&attrs, "durationUnit") {
                    Some("hr") | Some("h") => (v * 3600.0).round() as i64,
                    Some("s") | Some("sec") => v.round() as i64,
                    _ => (v * 60.0).round() as i64,
                })
                .filter(|&s| s > 0);
            let distance_m = attr(&attrs, "totalDistance")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|&v| v >= 0.0)
                .map(|v| match attr(&attrs, "totalDistanceUnit") {
                    Some("km") => v * 1_000.0,
                    Some("mi") => v * 1_609.344,
                    _ => v,
                });
            let energy_kcal = attr(&attrs, "totalEnergyBurned")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|&v| v >= 0.0)
                .map(|v| match attr(&attrs, "totalEnergyBurnedUnit") {
                    Some(u) if u.eq_ignore_ascii_case("kJ") => v / 4.184,
                    _ => v,
                });
            let recorded_by = attr(&attrs, "sourceName")
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let id = ctx.insert_entity(Kind::Workout, &title)?;
            let id_bytes = crate::id::parse_id_bytes(&id)?;
            ctx.connection().execute(
                "UPDATE entity SET arrived_via = 'apple_health', arrived_label = ?2 WHERE id = ?1",
                rusqlite::params![id_bytes, &label],
            )?;
            ctx.connection().execute(
                "INSERT INTO activity (is_exercise, kind, id, type_id, starts, ends, offset_min, recorded_by, moving_s, distance_m, energy_kcal)
                 VALUES (1, 'workout', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![
                    id_bytes,
                    type_bytes,
                    starts_ms,
                    ends_ms,
                    offset_min,
                    recorded_by,
                    moving_s,
                    distance_m,
                    energy_kcal,
                ],
            )?;
            workouts_added += 1;
        }
    }

    for (day, (sum, count)) in resting_hr {
        if count > 0 {
            daily_sums.insert((day, "resting_hr_bpm"), sum / count as f64);
        }
    }

    let mut measurements_written = 0usize;
    let mut upsert_day = ctx.connection().prepare_cached(
        "INSERT OR IGNORE INTO measurement (person_id, day, metric, manual_value)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for ((day, metric), val) in daily_sums {
        if val.is_finite()
            && val >= 0.0
            && upsert_day.execute(rusqlite::params![person_bytes, &day, metric, val])? > 0
        {
            measurements_written += 1;
        }
    }

    Ok(json!({
        "readings_added": readings_added,
        "workouts_added": workouts_added,
        "measurements_written": measurements_written,
        "skipped_existing": skipped_existing,
    }))
}

const IMPORT_APPLE_XML_SCHEMA: &str = r#"{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "path": { "type": "string", "minLength": 1 },
    "xml": { "type": "string", "minLength": 1 },
    "label": { "type": "string", "minLength": 1, "maxLength": 200 },
    "person_id": { "type": "string", "minLength": 1 }
  }
}"#;

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const EXPORT: &[CommandCondition] = &[CommandCondition {
        predicate: "a_metric_is_one_the_file_knows_of_the_kind_the_file_holds",
        check: pre_export,
    }];
    const IMPORT: &[CommandCondition] = &[CommandCondition {
        predicate: "apple_health_export_is_readable",
        check: pre_import_apple_xml,
    }];
    vec![
        CommandDefinition::plain(
            "health.export_csv",
            "health",
            SCHEMA,
            Idempotency::Idempotent,
            EXPORT,
            export_csv,
        ),
        CommandDefinition::plain(
            "health.import_apple_xml",
            "health",
            IMPORT_APPLE_XML_SCHEMA,
            Idempotency::Idempotent,
            IMPORT,
            import_apple_xml,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{metric_name, number};

    #[test]
    fn names_and_numbers_read_back_as_stored() {
        assert_eq!(metric_name("steps"), "Steps");
        assert_eq!(metric_name("resting_hr_bpm"), "Resting hr bpm");
        assert_eq!(number(7500.0), "7500");
        assert_eq!(number(72.45), "72.45");
    }
}
