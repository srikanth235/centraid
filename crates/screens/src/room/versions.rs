use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity::{self as entity_reads, EarlierVersionRow};
use centraid_domain::apps::{
    calendar as calendar_reads, health as health_reads, money as money_reads,
    people as people_reads, reminders as task_reads,
};
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::blocks::{self, glyph};
use super::door::Door;
use super::frame::room;
use super::reminders;
use super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen, Status};
use super::selector::{Act, Handler};
use crate::kit::civil;
use crate::strings::{Locale, fill, money as money_words, reminders as words, shared};

const EN: Locale = Locale::En;

/// The values a version's summary line and preview show, at most.
const SUMMARY_VALUES: usize = 3;

pub fn page(key: &str, id: &str, parent_title: &str) -> Box<dyn RoomScreen> {
    Box::new(VersionPage {
        key: key.to_owned(),
        id: id.to_owned(),
        parent_title: parent_title.to_owned(),
    })
}

/// `<prefix>/<id>/versions` is the list, `<prefix>/<id>/versions/<seq>` one version's preview.
pub fn resolve(prefix: &str, rest: &str, parent_title: &str) -> Option<Box<dyn RoomScreen>> {
    if let Some(id) = rest.strip_suffix("/versions") {
        return Some(page(&format!("{prefix}/{id}/versions"), id, parent_title));
    }
    let (id, seq) = rest.split_once("/versions/")?;
    let seq = seq.parse::<i64>().ok()?;
    Some(Box::new(VersionPreview {
        list_key: format!("{prefix}/{id}/versions"),
        id: id.to_owned(),
        seq,
    }))
}

struct VersionPage {
    key: String,
    id: String,
    parent_title: String,
}

/// `Mon 2 November · 08:30`, in the vault's own time zone.
/// [`when`] for a list: `Today · 07:55`.
fn listed(door: &dyn Door, instant: &str) -> String {
    let full = when(door, instant);
    match full.split_once(" · ") {
        Some((_, time)) => fill(
            &shared::version_when(EN),
            &[
                ("day", &super::said::day(EN, door, instant)),
                ("time", time),
            ],
        ),
        None => full,
    }
}

pub(super) fn when(door: &dyn Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    let Some(day) = local.get(..10) else {
        return instant.to_owned();
    };
    let time = civil::clock_for(EN, &local, civil::HourCycle::H24);
    if time.is_empty() {
        return civil::day_month(EN, day);
    }
    fill(
        &shared::version_when(EN),
        &[("day", &civil::day_month(EN, day)), ("time", &time)],
    )
}

/// A wall time with no zone (a floating due), worded as it is.
fn wall(local: &str) -> String {
    let day = civil::day_month(EN, &local[..10]);
    let time = civil::clock_for(EN, local, civil::HourCycle::H24);
    fill(&shared::version_when(EN), &[("day", &day), ("time", &time)])
}

/// The record's own row in a version: its kind row, the one object beside `entity`.
fn kind_row(state: &Value) -> Option<&serde_json::Map<String, Value>> {
    state
        .as_object()?
        .iter()
        .find(|(key, value)| key.as_str() != "entity" && value.is_object())
        .and_then(|(_, value)| value.as_object())
}

/// What a member can read of one value: never an id, a stamp or a flag.
fn readable(door: &dyn Door, column: &str, value: &Value) -> Option<String> {
    if column == "id"
        || column.ends_with("_id")
        || column.ends_with("_at")
        || column.ends_with("_ref")
        || matches!(
            column,
            "position" | "zone" | "rule" | "timing" | "n" | "blob" | "media_type" | "body"
        )
    {
        return None;
    }
    match value {
        Value::String(text) if text.trim().is_empty() => None,
        Value::String(text) if text.len() >= 16 && text.as_bytes().get(10) == Some(&b'T') => {
            if text.ends_with('Z') || text.get(19..).is_some_and(|tail| tail.contains(['+', '-'])) {
                Some(when(door, text))
            } else {
                Some(wall(text))
            }
        }
        // A code the vault keeps (`scheduled`, `floating`, `run`) is not a word for a member.
        Value::String(text)
            if text
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_') =>
        {
            None
        }
        Value::String(text) if civil::epoch_day_of(text).is_some() && text.len() == 10 => {
            Some(civil::short_day(EN, text))
        }
        Value::String(text) => Some(text.clone()),
        // A bare number carries no unit or currency here (minor units, seconds, metres), so the
        // generic preview leaves it out rather than show a figure that reads wrong.
        _ => None,
    }
}

/// The version's values in its own column order, the title first.
fn values(door: &dyn Door, state: &Value) -> Vec<String> {
    kind_row(state)
        .into_iter()
        .flatten()
        .filter_map(|(column, value)| readable(door, column, value))
        .collect()
}

/// `Wed 4 Nov, 14:00 – 15:00` from a stored start, its end and its timing.
fn span(door: &dyn Door, starts: &str, ends: &str, timing: &str) -> String {
    let local = |value: &str| {
        if timing == "zoned" {
            door.wall_time(value).unwrap_or_else(|| value.to_owned())
        } else {
            value.to_owned()
        }
    };
    let from = local(starts);
    let Some(day) = from.get(..10) else {
        return String::new();
    };
    let day = civil::short_day(EN, day);
    let Some(time) = from.get(11..16) else {
        return day;
    };
    match local(ends).get(11..16) {
        Some(until) => format!("{day}, {time} – {until}"),
        None => format!("{day}, {time}"),
    }
}

/// An event or a reminder says when it was, not its columns; the title shows only where it
/// differs from today's.
fn scheduled_summary(door: &dyn Door, state: &Value, current_title: &str) -> Option<String> {
    let text = |row: &serde_json::Map<String, Value>, column: &str| {
        row.get(column)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let title = title_of(state);
    let title = (title != current_title).then_some(title);
    let parts: Vec<String> = if let Some(row) = state.get("event").and_then(Value::as_object) {
        vec![
            span(
                door,
                &text(row, "starts"),
                &text(row, "ends"),
                &text(row, "timing"),
            ),
            text(row, "location"),
        ]
    } else if let Some(row) = state.get("task").and_then(Value::as_object) {
        let rule = text(row, "rule");
        let day_only = text(row, "due_timing") == "all-day";
        let priority = row.get("priority").and_then(Value::as_i64).unwrap_or(0);
        let leads = state.get("reminder").and_then(Value::as_array);
        let mut parts = vec![
            span(door, &text(row, "due"), "", &text(row, "due_timing")),
            if priority == 0 {
                words::version_no_priority(EN)
            } else {
                reminders::priority_label(priority)
            },
        ];
        parts.extend(leads.into_iter().flatten().filter_map(|lead| {
            let minutes = lead.get("offset_min")?.as_i64()?;
            Some(reminders::alert_label(minutes, day_only))
        }));
        if !rule.is_empty() {
            parts.push(super::schedule_words::repeat(EN, &rule));
        }
        parts
    } else {
        return None;
    };
    Some(
        title
            .into_iter()
            .chain(parts)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

/// The live record in a version's shape, so Current reads like the rows under it.
fn current_state(b: &mut Build<'_>, id: &str, key: &str) -> Option<Value> {
    let args = Args::new().text("id", id);
    if key.starts_with("calendar/event/") {
        let row = b
            .run(&calendar_reads::BY_ID, &args)
            .ok()?
            .rows
            .into_iter()
            .next()?;
        return Some(json!({
            "entity": { "title": row.title },
            "event": { "starts": row.starts, "ends": row.ends, "timing": row.timing,
                       "location": row.location },
        }));
    }
    if key.starts_with("person/") {
        let row = b
            .run(&people_reads::BY_ID, &args)
            .ok()?
            .rows
            .into_iter()
            .next()?;
        return Some(json!({
            "entity": { "title": row.title },
            "person": { "prefix": row.prefix, "given": row.given, "middle": row.middle,
                        "family": row.family, "suffix": row.suffix, "nickname": row.nickname,
                        "role": row.role, "department": row.department, "org": row.org,
                        "met": row.met, "notes": row.notes },
        }));
    }
    if key.starts_with("health/workout/") {
        let row = b
            .run(&health_reads::WORKOUT_BY_ID, &args)
            .ok()?
            .rows
            .into_iter()
            .next()?;
        return Some(json!({
            "entity": { "title": row.title },
            "activity": { "distance_m": row.distance_m, "moving_s": row.moving_s },
        }));
    }
    if key.starts_with("money/txn/") {
        let row = b
            .run(&money_reads::TXN_BY_ID, &args)
            .ok()?
            .rows
            .into_iter()
            .next()?;
        let splits: Vec<Value> = b
            .run(&money_reads::TXN_SPLITS, &Args::new().text("txn", id))
            .ok()?
            .rows
            .into_iter()
            .map(|split| json!({ "category_id": split.category_id }))
            .collect();
        return Some(json!({ "entity": { "title": row.title }, "txn_split": splits }));
    }
    if !key.starts_with("reminders/task/") {
        let meta = b
            .run(&entity_reads::META_BY_ID, &args)
            .ok()?
            .rows
            .into_iter()
            .next()?;
        return Some(json!({ "entity": { "title": meta.title } }));
    }
    let row = b
        .run(&task_reads::BY_ID, &args)
        .ok()?
        .rows
        .into_iter()
        .next()?;
    let leads: Vec<Value> = b
        .run(&task_reads::REMINDERS, &Args::new().text("task_id", id))
        .ok()?
        .rows
        .into_iter()
        .map(|alert| json!({ "offset_min": alert.offset_min }))
        .collect();
    Some(json!({
        "entity": { "title": row.title },
        "task": { "due": row.due, "due_timing": row.due_timing, "rule": row.rule,
                  "priority": row.priority },
        "reminder": leads,
    }))
}

/// What tells one version of a record from another, in its app's own terms.
fn summary(b: &mut Build<'_>, key: &str, state: &Value, current_title: &str) -> String {
    let title = title_of(state);
    let row = kind_row(state);
    let number = |column: &str| row.and_then(|row| row.get(column)).and_then(Value::as_f64);
    let parts: Vec<String> = if key.starts_with("photos/photo/") {
        vec![if title.is_empty() {
            shared::version_no_caption(EN)
        } else {
            fill(&shared::version_caption(EN), &[("caption", &title)])
        }]
    } else if key.starts_with("health/workout/") {
        let distance =
            number("distance_m").map(|metres| super::health::distance_words(b.door, metres));
        #[expect(
            clippy::cast_possible_truncation,
            reason = "whole seconds of one workout"
        )]
        let time = number("moving_s").map(|secs| crate::kit::quantity::stopwatch(secs as i64));
        std::iter::once((title != current_title).then_some(title))
            .chain([distance, time])
            .flatten()
            .filter(|part| !part.is_empty())
            .collect()
    } else if key.starts_with("money/txn/") {
        std::iter::once(Some(title))
            .chain([Some(
                category_of(b, state).unwrap_or_else(|| money_words::no_category_chip(EN)),
            )])
            .flatten()
            .filter(|part| !part.is_empty())
            .collect()
    } else {
        values(b.door, state)
            .into_iter()
            .take(SUMMARY_VALUES)
            .collect()
    };
    parts.join(" · ")
}

/// The name of the first category a version of a transaction was filed under.
fn category_of(b: &mut Build<'_>, state: &Value) -> Option<String> {
    let id = state
        .as_object()?
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .find_map(|line| line.get("category_id").and_then(Value::as_str))?;
    let read = b
        .run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
        .ok()?;
    read.rows.into_iter().next().map(|meta| meta.title)
}

fn title_of(state: &Value) -> String {
    state
        .pointer("/entity/title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn read_versions(
    b: &mut Build<'_>,
    id: &str,
) -> Result<(Vec<EarlierVersionRow>, Option<String>), String> {
    let versions = b
        .run(&entity_reads::EARLIER_VERSIONS, &Args::new().text("id", id))
        .map_err(|error| error.0)?
        .rows;
    let created = b
        .run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
        .map_err(|error| error.0)?
        .rows
        .into_iter()
        .next()
        .map(|meta| meta.created_at);
    Ok((versions, created))
}

/// When version `at` of `versions` (newest first) began: the moment the one before it was
/// replaced, else the record's birth.
pub(super) fn began(
    versions: &[EarlierVersionRow],
    at: usize,
    created: Option<&str>,
) -> Option<String> {
    versions
        .get(at + 1)
        .map(|older| older.at.clone())
        .or_else(|| created.map(str::to_owned))
}

impl RoomScreen for VersionPage {
    fn key(&self) -> String {
        self.key.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let (versions, created) = match read_versions(b, &self.id) {
            Ok(read) => read,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key)
                    .title(&shared::versions_title(EN))
                    .back(&mut b.sel, &self.parent_title)
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        };
        let content = if versions.is_empty() {
            vec![blocks::empty(
                glyph("History", ""),
                &shared::empty_versions_title(EN),
                &shared::empty_versions_body(EN),
                None,
            )]
        } else {
            let current_since = versions[0].at.clone();
            let current = current_state(b, &self.id, &self.key);
            let current_title = current.as_ref().map(title_of).unwrap_or_default();
            let current_line = current.as_ref().map_or_else(String::new, |state| {
                scheduled_summary(b.door, state, &current_title)
                    .unwrap_or_else(|| summary(b, &self.key, state, &current_title))
            });
            let mut rows = vec![
                blocks::still_row(
                    &mut b.sel,
                    "version/current",
                    &listed(b.door, &current_since),
                )
                .meta(&current_line)
                .strong_title()
                .trailing(&shared::version_current(EN), wire::RoomTone::Neutral)
                .into_block(),
            ];
            for (at, version) in versions.iter().enumerate() {
                let state: Value = serde_json::from_str(&version.state).unwrap_or_default();
                let since = began(&versions, at, created.as_deref()).map_or_else(
                    || listed(b.door, &version.at),
                    |since| listed(b.door, &since),
                );
                let summary = scheduled_summary(b.door, &state, &current_title)
                    .unwrap_or_else(|| summary(b, &self.key, &state, &current_title));
                let seq = version.seq;
                rows.push(
                    blocks::row(
                        &mut b.sel,
                        &format!("version/{seq}"),
                        &since,
                        Handler::Open(format!("{}/{seq}", self.key)),
                    )
                    .meta(&summary)
                    .strong_title()
                    .trailing_key(
                        &mut b.sel,
                        &format!("version/{seq}/restore"),
                        &shared::restore_version(EN),
                        Handler::Act(Act::new(
                            "history.restore_version",
                            json!({ "id": self.id, "seq": seq }),
                        )),
                    )
                    .into_block(),
                );
            }
            vec![
                blocks::section(&mut b.sel, "section/versions", "")
                    .blocks(rows)
                    .into_block(),
            ]
        };
        // Opened from the item's own page, so the back key names the item.
        let parent = if self.key.starts_with("health/workout/") {
            super::health::name_of(b.door, &self.id)
        } else {
            b.run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                .ok()
                .and_then(|read| read.rows.into_iter().next())
                .map(|meta| meta.title)
        }
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| self.parent_title.clone());
        room(wire::RoomKind::PushedPage, &self.key)
            .title(&shared::versions_title(EN))
            .back(&mut b.sel, &parent)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

/// One earlier version, read only, until the member restores it.
struct VersionPreview {
    list_key: String,
    id: String,
    seq: i64,
}

impl RoomScreen for VersionPreview {
    fn key(&self) -> String {
        format!("{}/{}", self.list_key, self.seq)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = read_versions(b, &self.id).and_then(|(versions, created)| {
            let at = versions
                .iter()
                .position(|version| version.seq == self.seq)
                .ok_or_else(|| shared::read_failed(EN))?;
            Ok((versions, created, at))
        });
        let (versions, created, at) = match read {
            Ok(read) => read,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&shared::version_title(EN))
                    .back(&mut b.sel, &shared::versions_title(EN))
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        };
        let version = &versions[at];
        let state: Value = serde_json::from_str(&version.state).unwrap_or_default();
        let since = began(&versions, at, created.as_deref()).unwrap_or_else(|| version.at.clone());
        let next = match at.checked_sub(1) {
            Some(newer) => serde_json::from_str::<Value>(&versions[newer].state).ok(),
            None => current_state(b, &self.id, &self.list_key),
        };
        let next = next.map_or_else(String::new, |next| {
            scheduled_summary(b.door, &next, "")
                .unwrap_or_else(|| summary(b, &self.list_key, &next, ""))
        });
        let changed = if next.is_empty() {
            fill(
                &shared::version_changed_on(EN),
                &[("when", &when(b.door, &version.at))],
            )
        } else {
            fill(
                &shared::version_changed_to(EN),
                &[("when", &when(b.door, &version.at)), ("values", &next)],
            )
        };
        let mut content = vec![
            blocks::section(
                &mut b.sel,
                "version/banner",
                &fill(
                    &shared::version_as_it_was(EN),
                    &[("when", &when(b.door, &since))],
                ),
            )
            .block(blocks::prose(&changed))
            .block(blocks::prose(&shared::version_read_only(EN)))
            .into_block(),
        ];
        let name = title_of(&state);
        if !name.is_empty() {
            content.push(blocks::prose(&name));
        }
        let facts: Vec<wire::RoomFact> = values(b.door, &state)
            .iter()
            .map(|value| blocks::fact("", value, wire::RoomFactKind::Text))
            .collect();
        if !facts.is_empty() {
            content.push(blocks::facts(facts));
        }
        if let Some(body) = version
            .body
            .as_deref()
            .filter(|body| !body.trim().is_empty())
        {
            content.push(blocks::prose(body));
        }
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&shared::version_title(EN))
            .back(&mut b.sel, &shared::versions_title(EN))
            .action_bar(
                &mut b.sel,
                vec![
                    (
                        "version/close",
                        "X",
                        &shared::version_close(EN),
                        false,
                        false,
                        Handler::Back,
                    ),
                    (
                        "version/restore",
                        "History",
                        &shared::version_restore_this(EN),
                        false,
                        false,
                        Handler::Tag("restore".to_owned()),
                    ),
                ],
            )
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "restore" {
            return Outcome::default();
        }
        let act = Act::new(
            "history.restore_version",
            json!({ "id": self.id, "seq": self.seq }),
        );
        match e.door.act(&act) {
            Ok(done) => Outcome {
                nav: Nav::Pop,
                status: Some(Status {
                    sentence: shared::version_restored(EN),
                    undo: done.undo,
                    refused: false,
                    seq: 0,
                }),
                ..Outcome::default()
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

pub fn key(app: &str, kind: &str, id: &str) -> String {
    format!("{app}/{kind}/{id}/versions")
}

#[cfg(test)]
mod tests {
    #[test]
    fn promised_app_routes_resolve_to_the_shared_versions_page() {
        let routes = [
            (super::super::money::registry(), "money/txn/id/versions"),
            (super::super::people::registry(), "person/id/versions"),
            (
                super::super::calendar::registry(),
                "calendar/event/id/versions",
            ),
            (
                super::super::reminders::registry(),
                "reminders/task/id/versions",
            ),
            (
                super::super::health::registry(),
                "health/workout/id/versions",
            ),
            (super::super::photos::registry(), "photos/photo/id/versions"),
        ];
        for (registry, route) in routes {
            for route in [route.to_owned(), format!("{route}/3")] {
                let page = registry
                    .make(&route)
                    .unwrap_or_else(|| panic!("route {route}"));
                assert_eq!(page.key(), route);
            }
        }
    }
}
