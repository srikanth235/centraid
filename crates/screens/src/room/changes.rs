use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use centraid_vault::clock::{format_iso_ms, parse_iso_ms};
use serde_json::Value;

use super::door::Door;
use super::reminders;
use super::screen::Build;
use crate::kit::civil;
use crate::strings::{Locale, fill, people, shared};

const EN: Locale = Locale::En;

const SITTING_MS: i64 = 10 * 60 * 1000;

const NAMED: usize = 3;

const PHRASES: usize = 2;

type Word = fn(Locale) -> String;
type Is = fn(&Value) -> bool;

/// The versions that end a sitting, newest first, each with the version the sitting began from.
/// Edits no more than ten minutes apart are one sitting.
pub(super) fn sittings(since: &[String]) -> Vec<(usize, Option<usize>)> {
    let at = |index: usize| parse_iso_ms(&since[index]);
    let mut out: Vec<(usize, Option<usize>)> = Vec::new();
    for index in 0..since.len() {
        let same = index > 0
            && at(index - 1)
                .zip(at(index))
                .is_some_and(|(newer, older)| newer - older <= SITTING_MS);
        if same {
            continue;
        }
        if let Some(last) = out.last_mut() {
            last.1 = Some(index);
        }
        out.push((index, None));
    }
    out
}

fn text_of<'a>(row: &'a Value, column: &str) -> &'a str {
    row.get(column).and_then(Value::as_str).unwrap_or_default()
}

fn rows_of<'a>(state: &'a Value, table: &str) -> impl Iterator<Item = &'a Value> {
    state
        .get(table)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

pub(super) fn title_of(state: &Value) -> &str {
    state
        .pointer("/entity/title")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn home(state: &Value) -> Option<&str> {
    state.pointer("/entity/parent_id").and_then(Value::as_str)
}

fn raw(row: &Value, column: &str) -> String {
    match row.get(column) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.trim().to_owned(),
        Some(value) => value.to_string(),
    }
}

/// The columns that make up one thing the member sees, as one value.
fn joined(row: &Value, columns: &[&str]) -> String {
    let cells: Vec<String> = columns
        .iter()
        .map(|column| raw(row, column))
        .filter(|cell| !cell.is_empty())
        .collect();
    cells.join("|")
}

/// A stored instant (a number, or its text), as the clock on the wall read.
fn on_the_wall(door: &dyn Door, value: &Value) -> String {
    let instant = match value {
        Value::Number(at) => at.as_i64().map(format_iso_ms).unwrap_or_default(),
        Value::String(text) => text.clone(),
        _ => String::new(),
    };
    door.wall_time(&instant).unwrap_or(instant)
}

/// When a record is, as `(days, times)`: two versions compare day with day and time with time.
fn when(door: &dyn Door, state: &Value) -> Option<(String, String)> {
    let cut = |local: &str| {
        let day = local.get(..10).unwrap_or(local).to_owned();
        let time = local.get(11..16).unwrap_or_default().to_owned();
        (day, time)
    };
    let wall = |row: &Value, column: &str, zoned: bool| {
        let value = row.get(column).unwrap_or(&Value::Null);
        if zoned {
            on_the_wall(door, value)
        } else {
            value.as_str().unwrap_or_default().to_owned()
        }
    };
    let (starts, ends) = if let Some(event) = state.get("event") {
        let zoned = text_of(event, "timing") == "zoned";
        (wall(event, "starts", zoned), wall(event, "ends", zoned))
    } else if let Some(task) = state.get("task") {
        let zoned = text_of(task, "due_timing") == "zoned";
        (wall(task, "due", zoned), String::new())
    } else if let Some(txn) = state.get("txn") {
        (raw(txn, "posted_on"), String::new())
    } else if let Some(activity) = state.get("activity") {
        (wall(activity, "starts", true), String::new())
    } else if let Some(photo) = state.get("photo") {
        (wall(photo, "taken_at", true), String::new())
    } else {
        return None;
    };
    if starts.is_empty() {
        return None;
    }
    let ((day, time), (last_day, last_time)) = (cut(&starts), cut(&ends));
    Some((format!("{day}|{last_day}"), format!("{time}|{last_time}")))
}

/// Each thing a record holds, named as a change of it is told ("a place"), with the stored value.
fn held(state: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut take = |row: &Value, columns: &[(&[&str], Word)]| {
        for (columns, word) in columns {
            out.push((word(EN), joined(row, columns)));
        }
    };
    if let Some(event) = state.get("event") {
        take(
            event,
            &[
                (
                    &["location", "place_id", "lat", "lon"],
                    shared::history_a_place,
                ),
                (&["rule"], shared::history_a_repeat),
                (&["conference_url"], shared::history_a_joining_link),
                (&["url"], shared::history_a_link),
                (&["travel_min"], shared::history_a_travel_time),
                (&["availability", "busy"], shared::history_an_availability),
                (&["description"], shared::history_some_notes),
            ],
        );
    } else if let Some(task) = state.get("task") {
        take(
            task,
            &[
                (&["rule"], shared::history_a_repeat),
                (&["url"], shared::history_a_link),
                (
                    &[
                        "location_name",
                        "location_lat",
                        "location_lon",
                        "location_radius_m",
                        "location_proximity",
                    ],
                    shared::history_a_place,
                ),
                (&["section_id"], shared::history_a_section),
                (&["description"], shared::history_some_notes),
            ],
        );
        let priority = task.get("priority").and_then(Value::as_i64).unwrap_or(0);
        if priority != 0 {
            out.push((shared::history_a_priority(EN), priority.to_string()));
        }
    } else if let Some(person) = state.get("person") {
        take(
            person,
            &[
                (&["nickname"], shared::history_a_nickname),
                (&["phonetic"], shared::history_a_pronunciation),
                (&["role"], shared::history_a_role),
                (&["department"], shared::history_a_department),
                (&["org"], shared::history_an_org),
                (&["met"], shared::history_a_meeting),
                (&["cadence_days"], shared::history_a_cadence),
                (&["notes"], shared::history_some_notes),
            ],
        );
    } else if let Some(txn) = state.get("txn") {
        take(
            txn,
            &[
                (
                    &["amount_minor", "original_amount_minor", "original_currency"],
                    shared::history_an_amount,
                ),
                (&["account_id"], shared::history_an_account),
                (&["check_number"], shared::history_a_check_number),
                (&["value_date"], shared::history_a_value_date),
                (&["memo"], shared::history_a_note),
            ],
        );
    } else if let Some(activity) = state.get("activity") {
        take(
            activity,
            &[
                (&["type_id"], shared::history_a_type),
                (&["distance_m"], shared::history_a_distance),
                (&["moving_s"], shared::history_a_duration),
                (&["energy_kcal"], shared::history_an_energy),
                (&["heart_bpm"], shared::history_a_heart_rate),
                (&["notes"], shared::history_some_notes),
            ],
        );
    } else if let Some(photo) = state.get("photo") {
        take(
            photo,
            &[(&["place_id", "lat", "lon"], shared::history_a_place)],
        );
        out.push((shared::history_a_caption(EN), title_of(state).to_owned()));
    }
    for point in rows_of(state, "contact_point") {
        let word = match text_of(point, "kind") {
            "phone" => shared::history_a_phone(EN),
            "email" => shared::history_an_email(EN),
            "address" => shared::history_an_address(EN),
            "url" => shared::history_a_website(EN),
            _ => shared::history_a_handle(EN),
        };
        out.push((word, joined(point, &["label", "value"])));
    }
    for date in rows_of(state, "person_date") {
        let word = match text_of(date, "kind") {
            "birthday" => shared::history_a_birthday(EN),
            "anniversary" => shared::history_an_anniversary(EN),
            _ => shared::history_a_date(EN),
        };
        out.push((word, joined(date, &["label", "date"])));
    }
    if state.get("person").is_none() {
        for alert in rows_of(state, "reminder") {
            out.push((shared::history_an_alert(EN), raw(alert, "offset_min")));
        }
    }
    for guest in rows_of(state, "event_guest") {
        out.push((
            shared::history_a_guest(EN),
            joined(guest, &["person_id", "address", "name", "status"]),
        ));
    }
    let splits: Vec<&Value> = rows_of(state, "txn_split").collect();
    let categories: Vec<String> = splits
        .iter()
        .map(|split| {
            let columns: &[&str] = if splits.len() > 1 {
                &["category_id", "amount_minor"]
            } else {
                &["category_id"]
            };
            joined(split, columns)
        })
        .collect();
    out.push((shared::history_a_category(EN), categories.join("|")));
    out.retain(|(_, value)| !value.is_empty());
    out
}

fn without_article(word: &str) -> &str {
    word.strip_prefix("a ")
        .or_else(|| word.strip_prefix("an "))
        .unwrap_or(word)
}

fn listed(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [only] => (*only).to_owned(),
        _ if words.len() > NAMED => fill(
            &shared::history_and_more(EN, (words.len() - PHRASES) as u64),
            &[
                ("summary", &words[..PHRASES].join(", ")),
                ("n", &(words.len() - PHRASES).to_string()),
            ],
        ),
        [first @ .., last] => fill(
            &shared::history_two(EN),
            &[("first", &first.join(", ")), ("last", last)],
        ),
    }
}

/// The fields that came, went and changed, a phrase each.
pub(super) fn told(added: &[String], changed: &[String], removed: &[String]) -> Vec<String> {
    let bare = |words: &[String]| {
        let words: Vec<&str> = words.iter().map(|word| without_article(word)).collect();
        listed(&words)
    };
    let whole: Vec<&str> = added.iter().map(String::as_str).collect();
    [
        (!changed.is_empty())
            .then(|| fill(&shared::history_changed(EN), &[("list", &bare(changed))])),
        (!added.is_empty()).then(|| {
            fill(
                &shared::history_added_part(EN),
                &[("list", &listed(&whole))],
            )
        }),
        (!removed.is_empty())
            .then(|| fill(&shared::history_removed(EN), &[("list", &bare(removed))])),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What made `newer` out of `older`, a phrase each. Both are stored versions, never a guess.
pub(super) fn between(door: &dyn Door, newer: &Value, older: &Value) -> Vec<String> {
    let mut phrases = Vec::new();
    if newer.get("photo").is_none() && title_of(newer) != title_of(older) {
        phrases.push(renamed(title_of(older)));
    }
    let flips: [(&str, Is, Word, Word); 3] = [
        (
            "event",
            |event| text_of(event, "status") == "cancelled",
            shared::history_canceled,
            shared::history_uncanceled,
        ),
        (
            "task",
            |task| !raw(task, "cancelled_at").is_empty(),
            shared::history_canceled,
            shared::history_uncanceled,
        ),
        (
            "task",
            |task| !raw(task, "done_at").is_empty(),
            shared::history_completed,
            shared::history_reopened,
        ),
    ];
    for (table, is, on, off) in flips {
        if let (Some(now), Some(then)) = (newer.get(table), older.get(table))
            && is(now) != is(then)
        {
            phrases.push(if is(now) { on(EN) } else { off(EN) });
        }
    }
    if newer.get("event").is_some() && home(newer) != home(older) {
        phrases.push(shared::history_moved_calendar(EN));
    }
    if newer.get("task").is_some() && home(newer) != home(older) {
        phrases.push(match (home(older), home(newer)) {
            (None, _) => shared::history_moved_to_list(EN),
            (_, None) => shared::history_moved_from_list(EN),
            _ => shared::history_moved_list(EN),
        });
    }
    let (mut added, mut changed, mut removed) = (Vec::new(), Vec::new(), Vec::new());
    match (when(door, newer), when(door, older)) {
        (Some((days, times)), Some((old_days, old_times))) => {
            if days != old_days {
                changed.push(shared::history_a_date(EN));
            }
            if times != old_times {
                changed.push(shared::history_a_time(EN));
            }
        }
        (Some(_), None) => added.push(shared::history_a_date(EN)),
        (None, Some(_)) => removed.push(shared::history_a_date(EN)),
        (None, None) => {}
    }
    let (now, then) = (held(newer), held(older));
    let came: Vec<_> = now.iter().filter(|field| !then.contains(field)).collect();
    let mut went: Vec<_> = then.iter().filter(|field| !now.contains(field)).collect();
    let push = |to: &mut Vec<String>, word: &String| {
        if !to.contains(word) {
            to.push(word.clone());
        }
    };
    for (word, _) in came {
        if let Some(at) = went.iter().position(|(gone, _)| gone == word) {
            went.remove(at);
            push(&mut changed, word);
        } else {
            push(&mut added, word);
        }
    }
    for (word, _) in went {
        push(&mut removed, word);
    }
    phrases.extend(told(&added, &changed, &removed));
    if newer.get("occurrence") != older.get("occurrence") {
        phrases.push(shared::history_one_day(EN));
    }
    phrases
}

pub(super) fn renamed(before: &str) -> String {
    if before.trim().is_empty() {
        return told(&[shared::history_a_name(EN)], &[], &[]).join("");
    }
    fill(&shared::history_renamed(EN), &[("title", before)])
}

/// The first two changes in one sentence, and how many more.
pub(super) fn line(noun: &str, phrases: &[String]) -> String {
    if phrases.is_empty() {
        return fill(&shared::history_edited(EN), &[("noun", noun)]);
    }
    let more = phrases.len().saturating_sub(PHRASES);
    let said = phrases
        .iter()
        .take(PHRASES)
        .enumerate()
        .map(|(at, phrase)| {
            if at == 0 {
                phrase.clone()
            } else {
                in_sentence(phrase)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if more == 0 {
        return said;
    }
    fill(
        &shared::history_and_more(EN, more as u64),
        &[("summary", &said), ("n", &more.to_string())],
    )
}

/// `text` as it reads inside a sentence: its first letter lowered, unless it is an abbreviation.
pub(super) fn in_sentence(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if chars.clone().next().is_some_and(char::is_uppercase) {
        return text.to_owned();
    }
    first.to_lowercase().chain(chars).collect()
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect::<String>())
        .unwrap_or_default()
        .replace('_', " ")
}

fn titled(b: &mut Build<'_>, id: &str) -> String {
    b.run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|read| read.rows.into_iter().next())
        .map(|meta| meta.title)
        .unwrap_or_default()
}

/// What an item holds, as labels and values in the member's words.
pub(super) fn facts(b: &mut Build<'_>, state: &Value, currency: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let moment = |door: &dyn Door, value: &Value, zoned: bool| {
        let local = if zoned {
            on_the_wall(door, value)
        } else {
            value.as_str().unwrap_or_default().to_owned()
        };
        super::said::wall(EN, door, &local)
    };
    if let Some(row) = state.get("event") {
        let zoned = text_of(row, "timing") == "zoned";
        for (column, label) in [
            ("starts", shared::history_starts(EN)),
            ("ends", shared::history_ends(EN)),
        ] {
            if let Some(value) = row.get(column) {
                out.push((label, moment(b.door, value, zoned)));
            }
        }
        out.push((shared::history_location(EN), raw(row, "location")));
        if let Some(home) = home(state) {
            out.push((shared::history_calendar(EN), titled(b, home)));
        }
    } else if let Some(row) = state.get("task") {
        if let Some(value) = row.get("due") {
            let zoned = text_of(row, "due_timing") == "zoned";
            out.push((shared::history_due(EN), moment(b.door, value, zoned)));
        }
        let priority = row.get("priority").and_then(Value::as_i64).unwrap_or(0);
        if priority != 0 {
            out.push((
                shared::history_priority(EN),
                reminders::priority_label(priority),
            ));
        }
        out.push((shared::history_location(EN), raw(row, "location_name")));
        if let Some(home) = home(state) {
            out.push((shared::history_list(EN), titled(b, home)));
        }
    } else if let Some(row) = state.get("person") {
        for (table, column) in [("contact_point", "value"), ("person_date", "date")] {
            for line in rows_of(state, table) {
                let label = match text_of(line, "label") {
                    "" => text_of(line, "kind"),
                    label => label,
                };
                let value = text_of(line, column);
                let value = if table == "person_date" {
                    civil::yearly(EN, value)
                } else {
                    value.to_owned()
                };
                out.push((capitalised(label), value));
            }
        }
        for (column, label) in [
            ("nickname", shared::history_nickname(EN)),
            ("role", shared::history_role(EN)),
            ("department", shared::history_department(EN)),
            ("org", people::field_org(EN)),
            ("met", shared::history_met(EN)),
            ("notes", shared::history_notes(EN)),
        ] {
            out.push((label, raw(row, column)));
        }
    } else if let Some(row) = state.get("txn") {
        if let Some(amount) = row.get("amount_minor").and_then(Value::as_i64) {
            out.push((
                shared::history_amount(EN),
                super::money::fmt_minor_signed(amount, currency),
            ));
        }
        let posted = text_of(row, "posted_on");
        if !posted.is_empty() {
            out.push((
                shared::history_date(EN),
                civil::short(EN, posted, &b.door.today()),
            ));
        }
        for split in rows_of(state, "txn_split") {
            let name = titled(b, text_of(split, "category_id"));
            out.push((shared::history_category(EN), name));
        }
        out.push((shared::history_note(EN), raw(row, "memo")));
    } else if let Some(row) = state.get("activity") {
        if let Some(metres) = row.get("distance_m").and_then(Value::as_f64) {
            out.push((
                shared::history_distance(EN),
                super::health::distance_words(b.door, metres),
            ));
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "whole seconds of one workout"
        )]
        if let Some(seconds) = row.get("moving_s").and_then(Value::as_f64) {
            out.push((
                shared::history_time(EN),
                crate::kit::quantity::stopwatch(seconds as i64),
            ));
        }
        out.push((shared::history_notes(EN), raw(row, "notes")));
    }
    let dated = state.get("event").or_else(|| state.get("task"));
    if let Some(row) = dated {
        let rule = text_of(row, "rule");
        if !rule.is_empty() {
            out.push((
                shared::history_repeat(EN),
                super::schedule_words::repeat(EN, rule),
            ));
        }
        let day_only = [text_of(row, "due_timing"), text_of(row, "timing")].contains(&"all-day");
        for minutes in
            rows_of(state, "reminder").filter_map(|lead| lead.get("offset_min")?.as_i64())
        {
            let said = if state.get("event").is_some() {
                super::alert_sheet::event_lead(b.door, minutes, day_only)
            } else {
                super::notify_words::task_lead(minutes, day_only, b.door.hour_cycle())
            };
            out.push((shared::history_alert(EN), said));
        }
        for (column, label) in [
            ("url", shared::history_link(EN)),
            ("description", shared::history_notes(EN)),
        ] {
            out.push((label, raw(row, column)));
        }
    }
    let mut whole: Vec<(String, String)> = Vec::new();
    for (label, value) in out {
        if value.trim().is_empty() {
            continue;
        }
        match whole.iter_mut().find(|(known, _)| *known == label) {
            Some((_, values)) => {
                values.push_str(", ");
                values.push_str(&value);
            }
            None => whole.push((label, value)),
        }
    }
    whole
}
