//! REMINDERS AS A CALENDAR FILE (#1185): `task.export_ics`, the reminders of every list, of one
//! list, or one reminder (what a reminder page shares) as VTODOs in one RFC 5545 file, the form
//! other task apps read. Writes nothing.
//!
//! A task is a VTODO with its UID, DTSTAMP, title, notes, due (a date, a floating wall clock, or an
//! instant written as the wall clock of the task's zone, by its `due_timing`), status (done
//! carries COMPLETED), priority, link, one alert (VALARM, minutes before it is due) per reminder
//! row, and RRULE when it repeats. A sub-task names its parent (`RELATED-TO;RELTYPE=PARENT`), tags
//! are CATEGORIES, and what RFC 5545 has no property
//! for is `X-CENTRAID-LIST` (the task list it is in), `X-CENTRAID-SECTION` (the heading of the
//! list's section it is under), `X-CENTRAID-STARRED`,
//! `X-CENTRAID-SCHEDULED` (the day the member plans it) and `X-CENTRAID-SERIES` (the repeat's
//! stable identity).
//!
//! There is no import here: a reminders file from another app arrives through `task.add` (the
//! phone's own Reminders are followed, `task::PHONE_REMINDERS`).

use rusqlite::Connection;
use serde_json::Value as Json;

use crate::commands::ical::{self, Writer};
use crate::commands::{CommandCtx, CommandDefinition, Idempotency, note_portable};
use crate::error::Result;
use crate::time::recurrence::parse_instant_ms;
use crate::time::rrule;
use crate::time::zone::{FireZone, parse_wall_iso};

struct Task {
    id: String,
    title: String,
    stamp: String,
    status: String,
    priority: i64,
    due: Option<String>,
    due_timing: Option<String>,
    zone: Option<String>,
    scheduled_on: Option<String>,
    done_at: Option<String>,
    rule: Option<String>,
    anchor: String,
    series_id: Option<String>,
    url: Option<String>,
    description: Option<String>,
    /// The task this one is a subtask of.
    parent_task: Option<String>,
    list: Option<String>,
    /// The heading of its list's section.
    section: Option<String>,
    tags: Vec<String>,
    starred: bool,
    location_name: Option<String>,
    location_lat: Option<f64>,
    location_lon: Option<f64>,
    location_radius_m: Option<f64>,
    location_proximity: Option<String>,
    /// Minutes before the due, one alert each.
    leads: Vec<i64>,
}

/// The due date as the property that carries it: `(parameters, value)`.
fn due(task: &Task, value: &str) -> Option<(String, String)> {
    match task.due_timing.as_deref()? {
        "all-day" => Some((";VALUE=DATE".to_owned(), ical::compact_date(value)?)),
        "floating" => Some((String::new(), ical::compact_wall(parse_wall_iso(value)?))),
        _ => {
            let millis = parse_instant_ms(value)?;
            match task
                .zone
                .as_deref()
                .and_then(|name| FireZone::named(name).ok())
            {
                Some(zone) => Some((
                    format!(";TZID={}", zone.name()),
                    ical::compact_wall(zone.zoned_parts(millis)),
                )),
                None => Some((String::new(), ical::compact_utc_ms(millis))),
            }
        }
    }
}

/// The member's 1 (low) to 3 (high) marks as RFC 5545's 9, 5 and 1 (a higher mark is as high as
/// 3); none is not written.
const fn priority_of(mark: i64) -> Option<u8> {
    match mark {
        i64::MIN..=0 => None,
        1 => Some(9),
        2 => Some(5),
        _ => Some(1),
    }
}

/// Where a task is filed, from its home up: `(the task list, the parent task)`. A subtask's list is
/// the one its parent is filed in.
fn filed(
    connection: &Connection,
    mut home: Option<String>,
) -> Result<(Option<String>, Option<String>)> {
    let (mut list, mut parent) = (None, None);
    // A home has no loops (a trigger) and a hierarchy is shallow; the bound is a belt.
    for step in 0..64 {
        let Some(id) = home.take() else { break };
        let found: Option<(String, String, Option<String>)> = connection
            .prepare_cached("SELECT kind, title, parent_id FROM entity WHERE id = ?1")?
            .query_map([crate::id::parse_id_bytes(&id)?], |row| {
                Ok((row.get(0)?, row.get(1)?, crate::id::get_opt_id(row, 2)?))
            })?
            .next()
            .transpose()?;
        let Some((kind, title, above)) = found else {
            break;
        };
        if step == 0 && kind == "task" {
            parent = Some(id.clone());
        }
        if kind == "task_list" {
            list = Some(title);
            break;
        }
        home = above;
    }
    Ok((list, parent))
}

/// The tasks to write: every live task, or those under one holder (a task list and
/// its tasks and subtasks), or one.
fn tasks(connection: &Connection, list: Option<&str>, one: Option<&str>) -> Result<Vec<Task>> {
    let mut statement = connection.prepare_cached(
        "WITH RECURSIVE under(id) AS (
           SELECT ?1 WHERE ?1 IS NOT NULL
           UNION ALL SELECT e.id FROM entity e JOIN under u ON e.parent_id = u.id)
         SELECT e.id, e.title, e.updated_at, t.status, t.priority, t.due, t.due_timing, t.zone,
                t.scheduled_on, t.done_at, t.rule, t.anchor, t.series_id, t.url, t.description,
                e.parent_id, e.starred_at IS NOT NULL, s.title,
                t.location_name, t.location_lat, t.location_lon, t.location_radius_m, t.location_proximity
           FROM task t JOIN entity e ON e.id = t.id
           LEFT JOIN task_section s ON s.id = t.section_id
          WHERE e.deleted_at IS NULL
            AND (?1 IS NULL OR e.id IN (SELECT id FROM under))
            AND (?2 IS NULL OR e.id = ?2)
          ORDER BY t.due IS NULL, t.due, t.position, e.created_at, e.id",
    )?;
    let rows = statement
        .query_map(
            rusqlite::params![
                crate::id::parse_opt_id_bytes(list)?,
                crate::id::parse_opt_id_bytes(one)?,
            ],
            |row| {
                Ok((
                    Task {
                        id: crate::id::get_id(row, 0)?,
                        title: row.get(1)?,
                        stamp: crate::clock::format_iso_ms(row.get::<_, i64>(2)?),
                        status: row.get(3)?,
                        priority: row.get(4)?,
                        due: row.get(5)?,
                        due_timing: row.get(6)?,
                        zone: row.get(7)?,
                        scheduled_on: row.get(8)?,
                        done_at: row
                            .get::<_, Option<i64>>(9)?
                            .map(crate::clock::format_iso_ms),
                        rule: row.get(10)?,
                        anchor: row.get(11)?,
                        series_id: crate::id::get_opt_id(row, 12)?,
                        url: row.get(13)?,
                        description: row.get(14)?,
                        parent_task: None,
                        list: None,
                        section: row.get(17)?,
                        tags: Vec::new(),
                        starred: row.get(16)?,
                        location_name: row.get(18)?,
                        location_lat: row.get(19)?,
                        location_lon: row.get(20)?,
                        location_radius_m: row.get(21)?,
                        location_proximity: row.get(22)?,
                        leads: Vec::new(),
                    },
                    crate::id::get_opt_id(row, 15)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut labels = connection.prepare_cached(
        "SELECT t.title FROM edge a JOIN entity t ON t.id = a.to_id
          WHERE a.from_id = ?1 AND a.rel = 'tagged' AND t.deleted_at IS NULL
          ORDER BY t.title, t.id",
    )?;
    let mut out = Vec::with_capacity(rows.len());
    for (mut task, home) in rows {
        (task.list, task.parent_task) = filed(connection, home)?;
        task.tags = labels
            .query_map([crate::id::parse_id_bytes(&task.id)?], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        task.leads = crate::commands::reminder::list(connection, &task.id)?
            .into_iter()
            .filter(|row| row.date_id.is_none() && row.field_id.is_none())
            .map(|row| row.offset_min)
            .collect();
        out.push(task);
    }
    Ok(out)
}

fn file(tasks: &[Task]) -> String {
    let mut writer = Writer::calendar();
    for task in tasks {
        writer.line("BEGIN:VTODO");
        writer.line(&format!("UID:{}@centraid", task.id));
        writer.line(&format!(
            "DTSTAMP:{}",
            ical::compact_utc(&task.stamp).unwrap_or_else(|| "19700101T000000Z".to_owned())
        ));
        writer.text("SUMMARY", &task.title);
        if let Some(notes) = task.description.as_deref().filter(|d| !d.is_empty()) {
            writer.text("DESCRIPTION", notes);
        }
        let due = task.due.as_deref().and_then(|value| due(task, value));
        if let Some((params, value)) = &due {
            writer.line(&format!("DUE{params}:{value}"));
        }
        if due.is_some()
            && let Some(rule) = task.rule.as_deref()
        {
            let line = rrule::rrule_line(rule);
            if !line.is_empty() {
                writer.line(&line);
            }
        }
        writer.line(&format!(
            "STATUS:{}",
            match task.status.as_str() {
                "done" => "COMPLETED",
                "cancelled" => "CANCELLED",
                _ => "NEEDS-ACTION",
            }
        ));
        if let Some(done) = task.done_at.as_deref().and_then(ical::compact_utc) {
            writer.line(&format!("COMPLETED:{done}"));
        }
        if let Some(priority) = priority_of(task.priority) {
            writer.line(&format!("PRIORITY:{priority}"));
        }
        if let Some(url) = task.url.as_deref().filter(|u| !u.trim().is_empty()) {
            writer.line(&format!("URL:{url}"));
        }
        if let Some(parent) = &task.parent_task {
            writer.line(&format!("RELATED-TO;RELTYPE=PARENT:{parent}@centraid"));
        }
        if !task.tags.is_empty() {
            let tags: Vec<String> = task.tags.iter().map(|t| ical::escape_text(t)).collect();
            writer.line(&format!("CATEGORIES:{}", tags.join(",")));
        }
        if let Some(list) = task.list.as_deref() {
            writer.text("X-CENTRAID-LIST", list);
        }
        if let Some(section) = task.section.as_deref() {
            writer.text("X-CENTRAID-SECTION", section);
        }
        if task.starred {
            writer.line("X-CENTRAID-STARRED:TRUE");
        }
        if let Some(day) = task.scheduled_on.as_deref().and_then(ical::compact_date) {
            writer.line(&format!("X-CENTRAID-SCHEDULED:{day}"));
        }
        if let Some(series) = task.series_id.as_deref() {
            writer.line(&format!("X-CENTRAID-SERIES:{series}"));
        }
        if task.rule.is_some() && task.anchor == "completion" {
            writer.line("X-CENTRAID-ANCHOR:completion");
        }
        if let Some(name) = task
            .location_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            writer.text("X-CENTRAID-LOCATION-NAME", name);
        }
        if let (Some(lat), Some(lon)) = (task.location_lat, task.location_lon) {
            let mut params = String::from(";VALUE=URI");
            if let Some(radius) = task.location_radius_m {
                params.push_str(&format!(";X-APPLE-RADIUS={radius}"));
            }
            if let Some(title) = task
                .location_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
            {
                let clean: String = title
                    .chars()
                    .filter(|c| !matches!(c, '"' | '\r' | '\n'))
                    .collect();
                params.push_str(&format!(";X-TITLE=\"{clean}\""));
            }
            writer.line(&format!(
                "X-APPLE-STRUCTURED-LOCATION{params}:geo:{lat},{lon}"
            ));
            writer.line(&format!("X-CENTRAID-LOCATION-LAT:{lat}"));
            writer.line(&format!("X-CENTRAID-LOCATION-LON:{lon}"));
            if let Some(radius) = task.location_radius_m {
                writer.line(&format!("X-CENTRAID-LOCATION-RADIUS-M:{radius}"));
            }
            if let Some(proximity) = task.location_proximity.as_deref() {
                writer.line(&format!("X-CENTRAID-LOCATION-PROXIMITY:{proximity}"));
            }
        }
        if due.is_some() {
            for minutes in &task.leads {
                writer.line("BEGIN:VALARM");
                writer.line("ACTION:DISPLAY");
                writer.text("DESCRIPTION", &task.title);
                writer.line(&if *minutes == 0 {
                    "TRIGGER:PT0S".to_owned()
                } else {
                    format!("TRIGGER:-PT{minutes}M")
                });
                writer.line("END:VALARM");
            }
        }
        writer.line("END:VTODO");
    }
    writer.finish()
}

/// The calendar file of every reminder (or one list's, or one reminder) and how many it holds.
/// `task.export_ics` answers it; the whole-vault export writes the same text as
/// `Reminders/reminders.ics`.
pub(crate) fn reminders_text(
    connection: &Connection,
    list: Option<&str>,
    one: Option<&str>,
) -> Result<(String, usize)> {
    let rows = tasks(connection, list, one)?;
    Ok((file(&rows), rows.len()))
}

/// `task.export_ics`: every list's reminders, one list's (`list_id`), or one reminder
/// (`task_id`, what a reminder page shares) as a calendar file. Writes nothing. Trashed
/// reminders are not in it.
fn export_ics(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let list = ctx.optional_str("list_id");
    let one = ctx.optional_str("task_id");
    let mut file_name = "Reminders".to_owned();
    if let Some(id) = one.or(list)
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
        file_name = title.map_or_else(
            || "Reminders".to_owned(),
            |title| note_portable::file_stem(&title),
        );
    }
    let (text, count) = reminders_text(ctx.connection(), list, one)?;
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
        "task.export_ics",
        "task",
        r#"{
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "list_id": { "type": ["string", "null"] },
            "task_id": { "type": ["string", "null"] }
          }
        }"#,
        Idempotency::Idempotent,
        &[],
        export_ics,
    )]
}
