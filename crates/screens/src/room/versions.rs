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
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;

const CURRENT: &str = "current";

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
    let (id, tail) = rest.split_once("/versions/")?;
    let seq = if tail == CURRENT {
        None
    } else {
        Some(tail.parse::<i64>().ok()?)
    };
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

/// A wall time with no zone (a floating due), worded as it is.
fn moment(door: &dyn Door, value: &str, zoned: bool) -> String {
    let local = if zoned {
        door.wall_time(value).unwrap_or_else(|| value.to_owned())
    } else {
        value.to_owned()
    };
    let Some(day) = local.get(..10) else {
        return value.to_owned();
    };
    let time = door.clock_at(&local);
    let day = civil::short_day(EN, day);
    if time.is_empty() {
        day
    } else {
        fill(&shared::version_when(EN), &[("day", &day), ("time", &time)])
    }
}

/// One thing a version holds, in the member's words.
#[derive(Clone, PartialEq, Eq)]
struct Field {
    key: Key,
    label: String,
    value: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Starts,
    Ends,
    Due,
    Reach,
    Date,
    Category,
    Other,
}

fn field(key: Key, label: String, value: String) -> Option<Field> {
    (!value.trim().is_empty()).then_some(Field { key, label, value })
}

fn text_of<'a>(row: &'a Value, column: &str) -> &'a str {
    row.get(column).and_then(Value::as_str).unwrap_or_default()
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect::<String>())
        .unwrap_or_default()
        .replace('_', " ")
}

fn rows_of<'a>(state: &'a Value, table: &str) -> impl Iterator<Item = &'a Value> {
    state
        .get(table)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn fields(b: &mut Build<'_>, key: &str, state: &Value, currency: &str) -> Vec<Field> {
    let mut out: Vec<Option<Field>> = Vec::new();
    if let Some(row) = state.get("event") {
        let zoned = text_of(row, "timing") == "zoned";
        for (key, column, label) in [
            (Key::Starts, "starts", shared::history_starts(EN)),
            (Key::Ends, "ends", shared::history_ends(EN)),
        ] {
            let value = text_of(row, column);
            if !value.is_empty() {
                out.push(field(key, label, moment(b.door, value, zoned)));
            }
        }
        out.push(field(
            Key::Other,
            shared::history_location(EN),
            text_of(row, "location").to_owned(),
        ));
    } else if let Some(row) = state.get("task") {
        let due = text_of(row, "due");
        if !due.is_empty() {
            let value = moment(b.door, due, text_of(row, "due_timing") == "zoned");
            out.push(field(Key::Due, shared::history_due(EN), value));
        }
        let priority = row.get("priority").and_then(Value::as_i64).unwrap_or(0);
        if priority != 0 {
            out.push(field(
                Key::Other,
                shared::history_priority(EN),
                reminders::priority_label(priority),
            ));
        }
        let rule = text_of(row, "rule");
        if !rule.is_empty() {
            out.push(field(
                Key::Other,
                shared::history_repeat(EN),
                super::schedule_words::repeat(EN, rule),
            ));
        }
        let day_only = text_of(row, "due_timing") == "all-day";
        let alerts: Vec<String> = rows_of(state, "reminder")
            .filter_map(|lead| lead.get("offset_min")?.as_i64())
            .map(|minutes| reminders::alert_label(minutes, day_only, b.door.hour_cycle()))
            .collect();
        out.push(field(
            Key::Other,
            shared::history_alert(EN),
            alerts.join(", "),
        ));
    } else if let Some(row) = state.get("person") {
        for point in rows_of(state, "contact_point") {
            let label = match text_of(point, "label") {
                "" => text_of(point, "kind"),
                label => label,
            };
            out.push(field(
                Key::Reach,
                capitalised(label),
                text_of(point, "value").to_owned(),
            ));
        }
        for date in rows_of(state, "person_date") {
            let label = match text_of(date, "label") {
                "" => text_of(date, "kind"),
                label => label,
            };
            out.push(field(
                Key::Date,
                capitalised(label),
                person_date(text_of(date, "date")),
            ));
        }
        for (column, label) in [
            ("nickname", shared::history_nickname(EN)),
            ("role", shared::history_role(EN)),
            ("department", shared::history_department(EN)),
            ("org", shared::history_org(EN)),
            ("met", shared::history_met(EN)),
            ("notes", shared::history_notes(EN)),
        ] {
            out.push(field(Key::Other, label, text_of(row, column).to_owned()));
        }
    } else if key.starts_with("money/txn/") {
        let row = state.get("txn");
        if let Some(amount) = row.and_then(|row| row.get("amount_minor")?.as_i64()) {
            out.push(field(
                Key::Other,
                shared::history_amount(EN),
                super::money::fmt_minor_signed(amount, currency),
            ));
        }
        if let Some(row) = row {
            let posted = text_of(row, "posted_on");
            if !posted.is_empty() {
                out.push(field(
                    Key::Other,
                    shared::history_date(EN),
                    civil::short_day(EN, posted),
                ));
            }
        }
        out.push(
            category_of(b, state)
                .and_then(|name| field(Key::Category, shared::history_category(EN), name)),
        );
        if let Some(row) = row {
            out.push(field(
                Key::Other,
                shared::history_note(EN),
                text_of(row, "memo").to_owned(),
            ));
        }
    } else if let Some(row) = state.get("activity") {
        if let Some(metres) = row.get("distance_m").and_then(Value::as_f64) {
            out.push(field(
                Key::Other,
                shared::history_distance(EN),
                super::health::distance_words(b.door, metres),
            ));
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "whole seconds of one workout"
        )]
        if let Some(seconds) = row.get("moving_s").and_then(Value::as_f64) {
            out.push(field(
                Key::Other,
                shared::history_time(EN),
                crate::kit::quantity::stopwatch(seconds as i64),
            ));
        }
    }
    out.into_iter().flatten().collect()
}

/// `10 December`, with the year when the date has one.
fn person_date(date: &str) -> String {
    match date.strip_prefix("--") {
        Some(rest) => civil::day_month(EN, &format!("2000-{rest}")),
        None => civil::long_day(EN, date),
    }
}

fn noun(key: &str) -> String {
    if key.starts_with("calendar/") {
        shared::history_noun_event(EN)
    } else if key.starts_with("reminders/") {
        shared::history_noun_reminder(EN)
    } else if key.starts_with("person/") {
        shared::history_noun_person(EN)
    } else if key.starts_with("money/") {
        shared::history_noun_transaction(EN)
    } else if key.starts_with("health/") {
        shared::history_noun_workout(EN)
    } else {
        shared::history_noun_photo(EN)
    }
}

/// One version's own reading: its name and what it holds.
struct Entry {
    seq: Option<i64>,
    since: String,
    title: String,
    fields: Vec<Field>,
    canceled: bool,
    body: Option<String>,
}

/// What made `newer` out of `older`, in one line. Both are the stored versions, never a guess.
fn change_line(key: &str, newer: &Entry, older: Option<&Entry>) -> String {
    let Some(older) = older else {
        return fill(&shared::history_added(EN), &[("noun", &noun(key))]);
    };
    let mut phrases = Vec::new();
    let photo = key.starts_with("photos/");
    if newer.title != older.title {
        phrases.push(if !photo {
            fill(&shared::history_renamed(EN), &[("title", &older.title)])
        } else if older.title.is_empty() {
            shared::history_caption_added(EN)
        } else if newer.title.is_empty() {
            shared::history_caption_removed(EN)
        } else {
            fill(
                &shared::history_caption_changed(EN),
                &[("title", &newer.title)],
            )
        });
    }
    if newer.canceled != older.canceled {
        phrases.push(if newer.canceled {
            shared::history_canceled(EN)
        } else {
            shared::history_uncanceled(EN)
        });
    }
    let moved = |key: Key| {
        newer.fields.iter().find(|field| field.key == key)
            != older.fields.iter().find(|field| field.key == key)
    };
    let started_later = moved(Key::Starts);
    for now in &newer.fields {
        let before = older.fields.iter().find(|before| before.label == now.label);
        match before {
            Some(before) if before.value == now.value => {}
            Some(before) => match now.key {
                Key::Starts => {
                    let (day, time) = now.value.split_once(" · ").unwrap_or((&now.value, ""));
                    let same_day = before.value.split(" · ").next() == Some(day);
                    phrases.push(if same_day && !time.is_empty() {
                        fill(&shared::history_time_moved(EN), &[("value", time)])
                    } else {
                        fill(&shared::history_date_moved(EN), &[("value", day)])
                    });
                }
                Key::Ends if started_later => {}
                Key::Due => phrases.push(fill(
                    &shared::history_due_moved(EN),
                    &[("value", &now.value)],
                )),
                Key::Reach => {
                    phrases.push(fill(&shared::history_changed(EN), &[("label", &now.label)]))
                }
                _ => phrases.push(fill(
                    &shared::history_changed_to(EN),
                    &[("label", &now.label), ("value", &now.value)],
                )),
            },
            None => phrases.push(match now.key {
                Key::Reach | Key::Date => {
                    fill(&shared::history_field_added(EN), &[("label", &now.label)])
                }
                _ => fill(
                    &shared::history_set_to(EN),
                    &[("label", &now.label), ("value", &now.value)],
                ),
            }),
        }
    }
    for before in &older.fields {
        if !newer.fields.iter().any(|now| now.label == before.label) {
            phrases.push(fill(
                &shared::history_removed(EN),
                &[("label", &before.label)],
            ));
        }
    }
    joined_changes(&phrases)
}

/// The first two changes of a version, and how many more.
pub(super) fn joined_changes(phrases: &[String]) -> String {
    match phrases.len() {
        0 => shared::history_edited(EN),
        1 | 2 => phrases.join(", "),
        more => fill(
            &shared::history_and_more(EN, (more - 2) as u64),
            &[
                ("summary", &phrases[..2].join(", ")),
                ("n", &(more - 2).to_string()),
            ],
        ),
    }
}

/// When the state `at` places back from the live one (0) began.
pub(super) fn began_at(versions: &[EarlierVersionRow], at: usize, created: Option<&str>) -> String {
    versions.get(at).map_or_else(
        || created.unwrap_or_default().to_owned(),
        |older| older.touched_at.clone().unwrap_or_else(|| older.at.clone()),
    )
}

pub(super) fn title_in(state: &str) -> String {
    title_of(&serde_json::from_str(state).unwrap_or_default())
}

/// The live record in a version's shape, then every stored one, newest first.
fn entries(
    b: &mut Build<'_>,
    id: &str,
    key: &str,
    versions: &[EarlierVersionRow],
    created: Option<&str>,
) -> Vec<Entry> {
    let current = current_state(b, id, key).unwrap_or_default();
    let currency = if key.starts_with("money/txn/") {
        b.run(&money_reads::TXN_BY_ID, &Args::new().text("id", id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next())
            .map(|row| row.currency)
            .unwrap_or_default()
    } else {
        String::new()
    };
    let states = std::iter::once((None, current, None)).chain(versions.iter().map(|version| {
        (
            Some(version.seq),
            serde_json::from_str(&version.state).unwrap_or_default(),
            version.body.clone(),
        )
    }));
    states
        .enumerate()
        .map(|(at, (seq, state, body))| Entry {
            seq,
            since: began_at(versions, at, created),
            title: title_of(&state),
            fields: fields(b, key, &state, &currency),
            canceled: state.pointer("/event/status").and_then(Value::as_str) == Some("cancelled"),
            body,
        })
        .collect()
}

/// The live record in a version's shape, so it compares with the stored ones.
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
                       "location": row.location, "status": row.status },
        }));
    }
    if key.starts_with("person/") {
        let row = b
            .run(&people_reads::BY_ID, &args)
            .ok()?
            .rows
            .into_iter()
            .next()?;
        let person = Args::new().text("person", id);
        let points: Vec<Value> = b
            .run(&people_reads::CONTACT_POINTS, &person)
            .ok()?
            .rows
            .into_iter()
            .map(|point| json!({ "kind": point.kind, "label": point.label, "value": point.value }))
            .collect();
        let dates: Vec<Value> = b
            .run(&people_reads::DATES, &person)
            .ok()?
            .rows
            .into_iter()
            .map(|date| json!({ "kind": date.kind, "label": date.label, "date": date.date }))
            .collect();
        return Some(json!({
            "contact_point": points,
            "person_date": dates,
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
        return Some(json!({
            "entity": { "title": row.title },
            "txn": { "amount_minor": row.amount_minor, "posted_on": row.posted_on,
                     "memo": row.memo },
            "txn_split": splits,
        }));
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

impl RoomScreen for VersionPage {
    fn key(&self) -> String {
        self.key.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let (versions, created) = match read_versions(b, &self.id) {
            Ok(read) => read,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key)
                    .title(&shared::history_title(EN))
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
            let entries = entries(b, &self.id, &self.key, &versions, created.as_deref());
            let mut days: Vec<(String, Vec<wire::RoomBlock>)> = Vec::new();
            for (at, entry) in entries.iter().enumerate() {
                let heading = super::timeline::day_heading(b.door, &entry.since);
                let tail = entry
                    .seq
                    .map_or_else(|| CURRENT.to_owned(), |seq| seq.to_string());
                let mut row = blocks::row(
                    &mut b.sel,
                    &format!("version/{tail}"),
                    &change_line(&self.key, entry, entries.get(at + 1)),
                    Handler::Open(format!("{}/{tail}", self.key)),
                )
                .trailing(
                    &super::timeline::clock(b.door, &entry.since),
                    wire::RoomTone::Neutral,
                )
                .strong_title()
                .chevron();
                if entry.seq.is_none() {
                    row = row.meta(&shared::history_current(EN));
                }
                let row = row.into_block();
                match days.last_mut() {
                    Some((day, rows)) if *day == heading => rows.push(row),
                    _ => days.push((heading, vec![row])),
                }
            }
            days.into_iter()
                .enumerate()
                .map(|(at, (heading, rows))| {
                    blocks::section(&mut b.sel, &format!("section/day/{at}"), &heading)
                        .style(wire::RoomSectionStyle::Eyebrow)
                        .blocks(rows)
                        .into_block()
                })
                .collect()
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
            .title(&shared::history_title(EN))
            .back(&mut b.sel, &parent)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

/// One version, read only, its differences from today marked.
struct VersionPreview {
    list_key: String,
    id: String,
    seq: Option<i64>,
}

impl RoomScreen for VersionPreview {
    fn key(&self) -> String {
        let tail = self
            .seq
            .map_or_else(|| CURRENT.to_owned(), |seq| seq.to_string());
        format!("{}/{tail}", self.list_key)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = read_versions(b, &self.id).and_then(|(versions, created)| {
            let entries = entries(b, &self.id, &self.list_key, &versions, created.as_deref());
            let at = entries
                .iter()
                .position(|entry| entry.seq == self.seq)
                .ok_or_else(|| shared::read_failed(EN))?;
            Ok((entries, at))
        });
        let (entries, at) = match read {
            Ok(read) => read,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&shared::history_title(EN))
                    .back(&mut b.sel, &shared::history_title(EN))
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        };
        let (entry, current) = (&entries[at], &entries[0]);
        let mut content = Vec::new();
        if self.list_key.starts_with("photos/photo/") {
            content.push(blocks::media_block(blocks::media(
                &mut b.sel,
                "version/photo",
                wire::RoomMediaKind::Image,
                wire::RoomThumb {
                    r#ref: self.id.clone(),
                    alt: entry.title.clone(),
                    ..Default::default()
                },
                Handler::Tag("photo".to_owned()),
            )));
        }
        let facts: Vec<wire::RoomFact> = entry
            .fields
            .iter()
            .map(|field| {
                let mut fact = blocks::fact(&field.label, &field.value, wire::RoomFactKind::Text);
                let now = current
                    .fields
                    .iter()
                    .find(|now| now.label == field.label)
                    .map(|now| now.value.as_str());
                if at != 0 && now != Some(field.value.as_str()) {
                    fact.changed = true;
                    fact.note = now.map_or_else(
                        || shared::history_gone(EN),
                        |now| fill(&shared::history_now(EN), &[("value", now)]),
                    );
                }
                fact
            })
            .collect();
        let name = if entry.title.is_empty() && self.list_key.starts_with("photos/") {
            shared::version_no_caption(EN)
        } else {
            entry.title.clone()
        };
        let mut section = blocks::section(&mut b.sel, "section/version", &name);
        if !facts.is_empty() {
            section = section.block(blocks::facts(facts));
        }
        if let Some(body) = entry.body.as_deref().filter(|body| !body.trim().is_empty()) {
            section = section.block(blocks::prose(body));
        }
        content.push(section.into_block());
        if self.seq.is_some() {
            let mut restore = blocks::action(
                &mut b.sel,
                "version/restore",
                &shared::restore_version(EN),
                "",
                Handler::Tag("restore".to_owned()),
            );
            restore.primary = true;
            content.push(
                blocks::section(&mut b.sel, "section/version-foot", "")
                    .pinned()
                    .ruled()
                    .block(blocks::footer(&shared::history_restore_line(EN)))
                    .block(blocks::action_pills(vec![restore]))
                    .into_block(),
            );
        }
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&super::timeline::page_title(b.door, &entry.since))
            .subtitle(&shared::history_read_only(EN))
            .back(&mut b.sel, &shared::history_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(seq) = self.seq.filter(|_| tag == "restore") else {
            return Outcome::default();
        };
        let act = Act::new(
            "history.restore_version",
            json!({ "id": self.id, "seq": seq }),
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
