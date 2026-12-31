use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_assist::exec::{ActCall, Handle, SlotValue};
use centraid_domain::apps::{cards, money};
use centraid_domain::read::Args;

use crate::assist::said::Said;

use super::lists::noun;
use super::say::{self, Context};
use super::{Reads, card, facts};
use crate::words::{self, fill};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Add,
    Complete,
    Move,
    Edit,
    Trash,
    Delete,
    Remove,
    Cancel,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    act: Act,
    kind: String,
    to: Option<String>,
}

fn act_of(verb: &str, moves: bool) -> Act {
    match verb {
        "add" | "create" | "propose" | "log" | "record" => Act::Add,
        "complete" => Act::Complete,
        "reschedule" => Act::Move,
        "edit" | "update" if moves => Act::Move,
        "edit" | "update" | "rename" | "retitle" => Act::Edit,
        "trash" => Act::Trash,
        "delete" => Act::Delete,
        "remove" => Act::Remove,
        "cancel" => Act::Cancel,
        _ => Act::Other,
    }
}

const DATES: [&str; 2] = ["due", "starts"];

#[must_use]
pub fn moved(changes: &str) -> Vec<(&str, &str, &str)> {
    let mut pairs = Vec::new();
    let mut rest = changes;
    while let Some(line) = rest.lines().next() {
        let Some((name, _)) = line
            .split_once(": ")
            .filter(|(_, values)| values.contains(" → "))
        else {
            rest = rest.get(line.len() + 1..).unwrap_or_default();
            continue;
        };
        let tail = &rest[name.len() + 2..];
        let end = tail
            .match_indices('\n')
            .find_map(|(pos, _)| {
                tail[pos + 1..]
                    .lines()
                    .next()?
                    .contains(": ")
                    .then_some(pos)
            })
            .unwrap_or(tail.len());
        if let Some((from, to)) = tail[..end].split_once(" → ") {
            pairs.push((name, from, to));
        }
        rest = tail.get(end + 1..).unwrap_or_default();
    }
    pairs
}

impl Step {
    #[must_use]
    pub fn of(step: &wire::AssistPendingStep) -> Self {
        let seen: BTreeSet<&str> = moved(&step.changes)
            .into_iter()
            .map(|(name, ..)| name)
            .filter(|name| !BOOKKEEPING.contains(name) && !UNSAID.contains(name))
            .collect();
        let moves = seen.iter().any(|name| DATES.contains(name))
            && seen
                .iter()
                .all(|name| DATES.contains(name) || matches!(*name, "due timing" | "ends"));
        Self {
            act: act_of(&step.verb, moves),
            kind: step.kind.clone(),
            to: (!step.when.is_empty()).then(|| step.when.clone()),
        }
    }

    pub(in crate::assist) fn made(call: &ActCall, verb: &str, kind: &str) -> Self {
        let to = DATES.iter().find_map(|name| match call.slots.get(*name) {
            Some(SlotValue::Text(day) | SlotValue::Handle(Handle::Date(day))) => Some(day.clone()),
            _ => None,
        });
        let moves = to.is_some()
            && call.slots.keys().all(|name| {
                DATES.contains(&name.as_str())
                    || matches!(name.as_str(), "id" | "due_timing" | "timing" | "ends")
            });
        Self {
            act: act_of(verb, moves),
            kind: kind.to_owned(),
            to,
        }
    }
}

pub const BOOKKEEPING: [&str; 12] = [
    "archived",
    "position",
    "starred",
    "deleted",
    "deleted at",
    "created at",
    "updated at",
    "edit version",
    "rev",
    "revision",
    "sort",
    "order",
];

const UNSAID: [&str; 5] = [
    "due timing",
    "timing",
    "manual value",
    "stated",
    "origin id",
];
const EMPTY: &str = "empty";

/// What one step does to its item, as the card draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub before: String,
    pub after: String,
    pub details: Vec<String>,
}

#[must_use]
pub fn row(reads: &mut impl Reads, cx: &Context, step: &wire::AssistPendingStep) -> Row {
    let Step { act, kind, .. } = Step::of(step);
    let title = Some(step.title.clone())
        .filter(|title| !title.is_empty())
        .or_else(|| facts::name_of(reads, &step.id).filter(|title| !title.is_empty()))
        .unwrap_or_else(|| say::opening(noun(&kind, 1)));
    let mut row = Row {
        title: say::opening(&title),
        before: String::new(),
        after: String::new(),
        details: Vec::new(),
    };
    let lines = moved(&step.changes);
    let current = |field: &str| {
        lines
            .iter()
            .find(|(name, ..)| *name == field)
            .map(|(_, _, to)| *to)
    };
    let said = || Said::new(cx.zone.name(), cx.twelve, cx.now_ms);
    if act == Act::Add {
        let mut parts = Vec::new();
        if kind == "transaction" {
            let account = current("account id").unwrap_or_default();
            if let Some(minor) = current("amount minor").and_then(|raw| raw.parse::<i64>().ok())
                && let Some(unit) = reads
                    .rows(
                        &money::CURRENCY_OF,
                        &Args::new().text("account", account).text("id", ""),
                    )
                    .first()
            {
                parts.push(super::super::changes::money_text(minor, &unit.currency));
            }
            parts.extend(current("posted on").and_then(|day| said()?.when(day)));
            if !account.is_empty() {
                parts.extend(facts::name_of(reads, account));
            }
        } else if kind == "reading" {
            if let (Some(metric), Some(value)) = (
                current("metric"),
                current("value").and_then(|v| v.parse().ok()),
            ) {
                parts.push(Said::figure(metric, value));
            }
            parts.extend(said().and_then(|s| s.when(&step.when)));
        } else if kind == "measurement" {
            parts.extend(current(&step.title).map(str::to_owned));
            parts.extend(said().and_then(|s| s.when(&step.when)));
        } else if kind == "event" {
            parts.extend(said().and_then(|s| s.event_span(&step.when, current("ends"))));
        } else if matches!(kind.as_str(), "task" | "workout") {
            parts.extend(said().and_then(|s| s.when(&step.when)));
            parts.extend(current("rule").and_then(Said::human_rule));
            parts.extend(
                current("moving s")
                    .and_then(|n| n.parse().ok())
                    .and_then(Said::human_duration_s),
            );
        }
        if !parts.is_empty() {
            row.details.push(parts.join(" · "));
        }
        return row;
    }
    let first = || {
        step.changes
            .lines()
            .next()
            .filter(|line| *line != step.title)
    };
    match step.verb.as_str() {
        "cancel" | "purge" | "empty_trash" | "trash" => {
            if step.verb == "cancel" {
                if step
                    .changes
                    .lines()
                    .any(|line| line == super::super::door::CANCEL_SERIES)
                {
                    row.details
                        .push(super::super::door::CANCEL_SERIES.to_owned());
                }
            } else if let Some(line) = first().filter(|line| !line.contains(" → ")) {
                row.details.push(line.to_owned());
            }
            return row;
        }
        "split" if kind == "transaction" => {
            row.details.extend(first().map(str::to_owned));
            if let Some(unit) = reads
                .rows(
                    &money::CURRENCY_OF,
                    &Args::new().text("account", "").text("id", &step.id),
                )
                .first()
            {
                for (key, raw, category) in lines {
                    if key == "split"
                        && let Ok(minor) = raw.parse::<i64>()
                    {
                        let amount = super::super::changes::money_text(minor, &unit.currency);
                        row.details.push(fill(
                            words::reply_now(),
                            &[("label", category), ("to", &amount)],
                        ));
                    }
                }
            }
            return row;
        }
        "merge" => {
            row.details
                .extend(step.changes.lines().take(2).map(str::to_owned));
            return row;
        }
        "add_note" | "save_contact_point" | "add_date" => {
            let shown = if step.verb == "add_note" {
                step.changes
                    .lines()
                    .find(|line| line.starts_with("Note: "))
                    .map(str::to_owned)
            } else {
                person_detail(&lines)
            };
            row.details.extend(shown);
            return row;
        }
        "append" | "remove_item" | "toggle_item" if kind == "note" => {
            row.details.extend(step.changes.lines().map(str::to_owned));
            return row;
        }
        "edit" if kind == "note" && lines.is_empty() => {
            row.details.extend(first().map(str::to_owned));
            return row;
        }
        _ => {}
    }
    if !matches!(act, Act::Move | Act::Edit | Act::Other) {
        return row;
    }
    if let Some((_, from, to)) = lines.iter().find(|(name, ..)| DATES.contains(name)) {
        if kind == "event"
            && let Some(said) = said()
        {
            let ends = lines.iter().find(|(key, ..)| *key == "ends");
            row.before = said
                .event_span(from, ends.map(|(_, old, _)| *old))
                .unwrap_or_default();
            row.after = said
                .event_span(to, ends.map(|(_, _, new)| *new))
                .unwrap_or_default();
        } else {
            let (from, to) = (Moment::of(cx, from), Moment::of(cx, to));
            let clock = from.time.is_some() || to.time.is_some();
            row.before = from.said(cx, &to, clock);
            row.after = to.said(cx, &from, clock);
        }
    }
    let dated = !row.after.is_empty() || !row.before.is_empty();
    let fields = centraid_domain::chat::write_fields(&format!("{kind}.{}", step.verb));
    for (name, from, to) in lines {
        if DATES.contains(&name)
            || (dated && name == "ends")
            || UNSAID.contains(&name)
            || BOOKKEEPING.contains(&name)
            || name.ends_with(" at")
        {
            continue;
        }
        let input = name
            .strip_suffix(" minor")
            .unwrap_or(name)
            .replace(' ', "_");
        let field = fields.iter().find(|field| field.name == input);
        let label = card::label(&kind, &input);
        let currency = if field.is_some_and(|field| field.unit == Some("major"))
            && [from, to].iter().any(|raw| raw.parse::<i64>().is_ok())
        {
            reads
                .rows(
                    &money::CURRENCY_OF,
                    &Args::new().text("account", "").text("id", &step.id),
                )
                .into_iter()
                .next()
                .map(|unit| unit.currency)
        } else {
            None
        };
        let mut display = |raw: &str| {
            if let Some(unit) = &currency
                && let Ok(minor) = raw.parse::<i64>()
            {
                return Some(super::super::changes::money_text(minor, unit));
            }
            value(reads, cx, name, raw)
        };
        let (Some(from), Some(to)) = (display(from), display(to)) else {
            continue;
        };
        row.details.push(match (from.as_str(), to.as_str()) {
            ("", to) => fill(words::reply_now(), &[("label", &label), ("to", to)]),
            (from, "") => fill(
                words::reply_was(),
                &[
                    ("label", &label),
                    ("from", from),
                    ("to", words::reply_none()),
                ],
            ),
            (from, to) => fill(
                words::reply_was(),
                &[("label", &label), ("from", from), ("to", to)],
            ),
        });
    }
    row
}

fn person_detail(lines: &[(&str, &str, &str)]) -> Option<String> {
    let field = |key: &str| {
        lines
            .iter()
            .find(|(name, ..)| *name == key)
            .map(|(_, _, to)| *to)
    };
    let mut label = say::opening(field("detail kind")?);
    if let Some(extra) = field("detail label") {
        label.push_str(&format!(" ({extra})"));
    }
    let value = field("detail value")?;
    let said = if let Some(day) = value.strip_prefix("--") {
        let (month, date) = day.split_once('-')?;
        format!(
            "{} {}",
            date.trim_start_matches('0'),
            words::said_month(month.parse().ok()?)?
        )
    } else {
        Said::human_iso_date(value).unwrap_or_else(|| value.to_owned())
    };
    Some(fill(
        words::reply_now(),
        &[("label", &label), ("to", &said)],
    ))
}

#[cfg(test)]
pub(in crate::assist) fn test_row(
    core: &crate::Handle,
    zone: &str,
    step: &wire::AssistPendingStep,
) -> Row {
    let now = centraid_vault::clock::parse_iso_ms("2026-10-28T05:00:00.000Z").unwrap();
    let cx = Context::new(zone, now, false, false).unwrap();
    core.with_vault(|v| Ok(v.read(|conn| Ok(row(&mut super::On(conn), &cx, step)))?))
        .unwrap()
}

struct Moment {
    day: String,
    time: Option<String>,
}

impl Moment {
    fn of(cx: &Context, at: &str) -> Self {
        let wall = cx.wall(at).unwrap_or_default();
        Self {
            day: wall.get(..10).unwrap_or_default().to_owned(),
            time: cx.clock(&wall),
        }
    }

    fn said(&self, cx: &Context, other: &Self, clock: bool) -> String {
        if self.day.is_empty() {
            return String::new();
        }
        let day = cx.short(&self.day);
        match &self.time {
            Some(time) if clock && self.day == other.day => time.clone(),
            Some(time) if clock => format!("{day} {time}"),
            _ => day,
        }
    }
}

fn is_id(raw: &str) -> bool {
    raw.len() == 36
        && raw.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn value(reads: &mut impl Reads, cx: &Context, name: &str, raw: &str) -> Option<String> {
    if raw == EMPTY {
        return Some(String::new());
    }
    if raw.starts_with(['{', '[']) || (name.ends_with(" minor") && raw.parse::<i64>().is_ok()) {
        return None;
    }
    if is_id(raw) {
        return facts::name_of(reads, raw).filter(|title| !title.is_empty());
    }
    if cx.wall(raw).is_some() {
        return Some(say::opening(&day_of(cx, raw)));
    }
    Some(raw.to_owned())
}

fn shared(steps: &[Step]) -> (Act, &str, Option<&str>) {
    let Some(first) = steps.first() else {
        return (Act::Other, "", None);
    };
    let act = if steps.iter().all(|step| step.act == first.act) {
        first.act
    } else {
        Act::Other
    };
    let kind = if steps.iter().all(|step| step.kind == first.kind) {
        first.kind.as_str()
    } else {
        ""
    };
    let to = first
        .to
        .as_deref()
        .filter(|to| steps.iter().all(|step| step.to.as_deref() == Some(to)));
    match (act, to) {
        (Act::Move, None) => (Act::Edit, kind, None),
        _ => (act, kind, to),
    }
}

pub(in crate::assist) fn adds(op: &str) -> bool {
    act_of(op.rsplit('.').next().unwrap_or_default(), false) == Act::Add
}

pub(in crate::assist) struct Settled {
    pub said: String,
    /// Read again on any later day, and after its item is gone.
    pub kept: String,
}

impl Settled {
    pub(in crate::assist) fn plain(line: String) -> Self {
        Self {
            said: line.clone(),
            kept: line,
        }
    }
}

pub(in crate::assist) fn day_of(cx: &Context, at: &str) -> String {
    at_time(cx, at, |day| cx.near_or_weekday(day))
}

fn at_time(cx: &Context, at: &str, named: impl Fn(&str) -> String) -> String {
    let wall = cx.wall(at).unwrap_or_else(|| at.to_owned());
    let named = named(wall.get(..10).unwrap_or(&wall));
    match cx.clock(&wall) {
        Some(time) => fill(words::reply_at_time(), &[("day", &named), ("time", &time)]),
        None => named,
    }
}

#[must_use]
pub fn asks(cx: &Context, steps: &[Step], total: usize, can_leave: bool) -> String {
    let (act, kind, to) = shared(steps);
    let to = to.map(|to| day_of(cx, to)).unwrap_or_default();
    if total == 1 {
        let template = match act {
            Act::Add => words::reply_ask_add(),
            Act::Complete => words::reply_ask_complete(),
            Act::Move => words::reply_ask_move(),
            Act::Edit => words::reply_ask_edit(),
            Act::Trash => words::reply_ask_trash(),
            Act::Delete => words::reply_ask_delete(),
            Act::Remove => words::reply_ask_remove(),
            Act::Cancel => words::reply_ask_cancel(),
            Act::Other => words::reply_ask_other(),
        };
        return fill(template, &[("thing", noun(kind, 1)), ("day", &to)]);
    }
    let template = match act {
        Act::Add => words::reply_these_add(),
        Act::Complete => words::reply_these_complete(),
        Act::Move => words::reply_these_move(),
        Act::Trash => words::reply_these_trash(),
        Act::Delete => words::reply_these_delete(),
        Act::Remove => words::reply_these_remove(),
        Act::Cancel => words::reply_these_cancel(),
        Act::Edit | Act::Other => words::reply_these_edit(),
    };
    let said = fill(template, &[("n", &say::count(total as u64)), ("day", &to)]);
    if can_leave {
        format!("{said} {}", words::reply_untick())
    } else {
        said
    }
}

#[must_use]
pub fn button(steps: &[Step], total: usize) -> String {
    let (act, kind, _) = shared(steps);
    let (one, many) = match act {
        Act::Add => (words::reply_do_add(), words::reply_do_add_n()),
        Act::Complete => (words::reply_do_complete(), words::reply_do_complete_n()),
        Act::Move => (words::reply_do_move(), words::reply_do_move_n()),
        Act::Trash => (words::reply_do_trash(), words::reply_do_trash_n()),
        Act::Delete => (words::reply_do_delete(), words::reply_do_delete_n()),
        Act::Remove => (words::reply_do_remove(), words::reply_do_remove_n()),
        Act::Cancel => (words::reply_do_cancel(), words::reply_do_cancel_n()),
        Act::Edit | Act::Other => (words::reply_do_edit(), words::reply_do_edit_n()),
    };
    fill(
        if steps.len() > 1 { many } else { one },
        &[("n", &total.to_string()), ("thing", noun(kind, 1))],
    )
}

pub(in crate::assist) fn did(
    reads: &mut impl Reads,
    cx: &Context,
    steps: &[Step],
    first: Option<&str>,
) -> Settled {
    let to = shared(steps).2;
    let list = first
        .filter(|_| steps.len() == 1)
        .and_then(|id| {
            reads
                .rows(&cards::TASKS, &cards::args(&[id.to_owned()]))
                .into_iter()
                .next()
        })
        .and_then(|card| card.row.parent_id)
        .and_then(|list| facts::name_of(reads, &list));
    Settled {
        said: done(steps, list.as_deref(), to.map(|to| day_of(cx, to))),
        kept: done(
            steps,
            None,
            to.map(|to| at_time(cx, to, |day| cx.dated(day))),
        ),
    }
}

fn done(steps: &[Step], list: Option<&str>, to: Option<String>) -> String {
    let (act, kind, _) = shared(steps);
    let day = to.clone().unwrap_or_default();
    let n = say::count(steps.len() as u64);
    if steps.len() != 1 {
        let template = match act {
            Act::Add => words::reply_did_add_n(),
            Act::Complete => words::reply_did_complete_n(),
            Act::Move => words::reply_did_move_n(),
            Act::Edit => words::reply_did_edit_n(),
            Act::Trash => words::reply_did_trash_n(),
            Act::Delete => words::reply_did_delete_n(),
            Act::Remove => words::reply_did_remove_n(),
            Act::Cancel => words::reply_did_cancel_n(),
            Act::Other => words::reply_did_n(),
        };
        return fill(
            template,
            &[
                ("n", &n),
                ("things", noun(kind, steps.len() as u64)),
                ("day", &day),
            ],
        );
    }
    if act == Act::Add && kind == "task" {
        return match (list, to) {
            (Some(list), Some(_)) => fill(
                words::reply_did_add_to_for(),
                &[("list", list), ("day", &day)],
            ),
            (Some(list), None) => fill(words::reply_did_add_to(), &[("list", list)]),
            (None, Some(_)) => fill(words::reply_did_add_for(), &[("day", &day)]),
            (None, None) => fill(
                words::reply_did_add(),
                &[("thing", &say::opening(noun(kind, 1)))],
            ),
        };
    }
    let template = match act {
        Act::Add => words::reply_did_add(),
        Act::Complete => words::reply_did_complete(),
        Act::Move => words::reply_did_move(),
        Act::Edit => words::reply_did_edit(),
        Act::Trash => words::reply_did_trash(),
        Act::Delete => words::reply_did_delete(),
        Act::Remove => words::reply_did_remove(),
        Act::Cancel => words::reply_did_cancel(),
        Act::Other => words::reply_did_other(),
    };
    fill(
        template,
        &[("thing", &say::opening(noun(kind, 1))), ("day", &day)],
    )
}

pub(in crate::assist) fn stale(reads: &mut impl Reads, calls: &[ActCall]) -> Settled {
    let title = match calls {
        [only] => target(only).and_then(|id| facts::name_of(reads, id)),
        _ => None,
    };
    Settled {
        said: title.map_or_else(
            || words::reply_stale_n().to_owned(),
            |title| fill(words::reply_stale(), &[("title", &title)]),
        ),
        kept: words::reply_stale_n().to_owned(),
    }
}

pub(in crate::assist) fn without(
    proposal: &mut centraid_assist::state::Proposal,
    left_out: &[u32],
) -> bool {
    if left_out.is_empty() {
        return true;
    }
    if !can_leave(&proposal.calls) {
        return false;
    }
    let left: BTreeSet<usize> = left_out
        .iter()
        .filter_map(|at| usize::try_from(*at).ok())
        .collect();
    let mut at = 0;
    let mut gone = BTreeSet::new();
    proposal.calls.retain(|call| {
        let keep = !left.contains(&at);
        at += 1;
        if !keep && let Some(id) = target(call) {
            gone.insert(id.to_owned());
        }
        keep
    });
    proposal.pre_images.retain(|id, _| !gone.contains(id));
    !proposal.calls.is_empty()
}

fn target(call: &ActCall) -> Option<&str> {
    match call.slots.get("id")? {
        SlotValue::Text(id) | SlotValue::Handle(Handle::Entity(id)) => Some(id),
        SlotValue::Json(serde_json::Value::String(id)) => Some(id),
        _ => None,
    }
}

pub(in crate::assist) fn can_leave(calls: &[ActCall]) -> bool {
    let targets: BTreeSet<&str> = calls.iter().filter_map(target).collect();
    calls.len() > 1
        && targets.len() == calls.len()
        && !calls
            .iter()
            .flat_map(|call| call.slots.values())
            .any(|slot| {
                matches!(slot, SlotValue::Handle(Handle::ChainRef(_)))
                    || matches!(slot, SlotValue::HandleList(list)
                    if list.iter().any(|one| matches!(one, Handle::ChainRef(_))))
            })
}
