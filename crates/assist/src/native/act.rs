//! The writes `create`, `edit` and `do` (SPEC §4.2): every write through the vault's typed commands, the
//! call-only ambiguity check (§3.3), already-so writes, and `undo`.
//!
//! Two things end a turn here that the model would otherwise have to settle,
//! and the runtime composes both itself (D-1044-10, SPEC §4.6):
//!
//! - THE CAP. A write on more than `ROW_CAP` rows is never run outright,
//!   whatever the trace's `scope` and the call's `more` say: the turn ends in an
//!   ask with the count (`this would delete 734 tasks; delete all of them?`),
//!   and the same write, sent in the turn right after a yes, goes through.
//! - A REFUSAL OF THE VAULT to restore or to delete. A delete it refuses because the row still
//!   holds others (a folder with documents, a notebook with notebooks) ends in an ask
//!   that names what the person can do. Every other refusal (a call the
//!   command's schema rejects, a check this file does not name, any other
//!   verb) stays an `error:` for the model to repair.
//!
//! With `Flags::compose` the same hands-off rule reaches the selector and the refusals the
//! person can lift (`compose.rs`, SPEC §4.8): a selector that fits several rows or none ends in
//! the ask or the decline the runtime writes, a verb that does not apply to the kind and a row
//! in the trash end in a decline, and a cancelled event to move and a clash of time end in an ask
//! over the rows involved. Two things the person's words settle
//! before that: a selector that fits several rows takes every one of them when the message (or
//! the trace) says all, and a name that reached nothing goes to the one near spelling of its
//! kind (`Targets::decided`, said in the reply and the effect by `Session::say_decided`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::native::dates::{self, Stamp};
use crate::native::door::{AtomicPlan, AtomicStep, Call, Ran};
use crate::native::member::{ActionKind, MemberAction};
use crate::native::meta::{self, ActionSpec, Kind, ROW_CAP, Verb, Via};
use crate::native::park::{FieldChange, LinkChange, RowChange};
use crate::native::render;
use crate::native::session::{
    Inverse, Outcome, ResultSet, Selector, Session, arg_bool, arg_str, canonical_json,
};
use crate::native::whr;
use crate::native::world::{Key, Row, SEALED, Val, World};

struct UndoPlan(Vec<AtomicStep>);

impl AtomicPlan for UndoPlan {
    fn next(&mut self, completed: &[Ran]) -> Option<AtomicStep> {
        self.0.get(completed.len()).cloned()
    }
}

fn resolve_event_wall(zone: &str, value: jiff::civil::DateTime) -> Result<String, String> {
    let zone = centraid_vault::time::FireZone::named(zone)
        .map_err(|_| "error: this event's time zone is unavailable.".to_owned())?;
    let wall = format!("{}T{}:00", value.date(), dates::clock(value.time()));
    let wall = centraid_vault::time::zone::parse_wall_iso(&wall)
        .ok_or_else(|| "error: that event time is invalid.".to_owned())?;
    zone.resolve_wall_time(wall)
        .map(|resolved| resolved.instant)
        .ok_or_else(|| "error: that local time does not exist in this time zone.".to_owned())
}

struct EventDayMove {
    starts: String,
    ends: String,
    timing: &'static str,
    zone: Option<String>,
}

fn event_day_reschedule(row: &Row, day: jiff::civil::Date) -> Result<Option<EventDayMove>, String> {
    let timing = row
        .extra
        .get("timing")
        .map(String::as_str)
        .unwrap_or("floating");
    let Some(old) = row.date.filter(|stamp| stamp.time.is_some()) else {
        return Ok(None);
    };
    if timing == "all-day" {
        return Ok(None);
    }
    let start = day.to_datetime(old.time.expect("filtered timed stamp"));
    let mins = match row.field("duration") {
        Some(Val::Num(m)) if *m > 0 => *m,
        _ => 60,
    };
    let end = start
        .checked_add(jiff::Span::new().minutes(mins))
        .map_err(|_| "error: that event time is out of range.".to_owned())?;
    if timing == "zoned" {
        let zone = row
            .extra
            .get("zone")
            .cloned()
            .ok_or_else(|| "error: this event's time zone is unavailable.".to_owned())?;
        let start_instant = resolve_event_wall(&zone, start)?;
        let start_millis = centraid_vault::time::parse_instant_ms(&start_instant)
            .ok_or_else(|| "error: that event time is invalid.".to_owned())?;
        let elapsed = mins.saturating_mul(60_000);
        let end_millis = start_millis
            .checked_add(elapsed)
            .ok_or_else(|| "error: that event time is out of range.".to_owned())?;
        Ok(Some(EventDayMove {
            starts: start_instant,
            ends: centraid_vault::clock::format_iso_ms(end_millis),
            timing: "zoned",
            zone: Some(zone),
        }))
    } else {
        let spell =
            |at: jiff::civil::DateTime| format!("{}T{}", at.date(), dates::clock(at.time()));
        Ok(Some(EventDayMove {
            starts: spell(start),
            ends: spell(end),
            timing: "floating",
            zone: None,
        }))
    }
}

fn task_day_reschedule(
    row: &Row,
    day: jiff::civil::Date,
) -> Result<Option<(String, Option<String>)>, String> {
    let Some(old) = row.date.filter(|stamp| stamp.time.is_some()) else {
        return Ok(None);
    };
    let start = day.to_datetime(old.time.expect("filtered timed stamp"));
    let timing = row
        .extra
        .get("due_timing")
        .map(String::as_str)
        .unwrap_or("floating");
    if timing == "zoned" {
        let zone = row
            .extra
            .get("due_zone")
            .cloned()
            .ok_or_else(|| "error: this task's time zone is unavailable.".to_owned())?;
        Ok(Some((resolve_event_wall(&zone, start)?, Some(zone))))
    } else {
        Ok(Some((
            format!("{}T{}", start.date(), dates::clock(start.time())),
            None,
        )))
    }
}

/// A write over `ROW_CAP` rows that the runtime asked about (`Session::bulk_ask`).
/// The person's yes in the turn right after the ask lets that same write through
/// (`Session::confirmed`): the same verb, the same rows, the same `args`.
#[derive(Debug, Clone)]
pub(crate) struct PendingBulk {
    /// The turn the ask ended.
    pub turn: usize,
    pub verb: Verb,
    pub keys: BTreeSet<Key>,
    /// The call's `args`, as canonical JSON.
    pub args: String,
}

/// Which container a kind goes into with `add_to`.
#[must_use]
pub fn container_of(kind: Kind) -> Option<Kind> {
    match kind {
        Kind::Photo => Some(Kind::Album),
        Kind::Note => Some(Kind::Notebook),
        Kind::Document => Some(Kind::Folder),
        Kind::Task => Some(Kind::List),
        Kind::Person => Some(Kind::List),
        _ => None,
    }
}

/// The refusal for a verb no action serves on a kind.
fn not_applicable(verb: Verb, kind: Kind) -> String {
    format!(
        "error: {} does not apply to {}.",
        verb.spec().name,
        kind.name()
    )
}

fn create_money_minor(raw: Option<&str>, currency: &str) -> Result<i64, String> {
    let raw = raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "error: create transaction needs amount: <finite number>.".to_owned())?;
    parse_minor_units(raw, currency)
        .ok_or_else(|| "error: transaction amount is outside the supported range.".to_owned())
}

/// Parse currency units with the shared strict decimal grammar and without a binary float round
/// trip. The decimal must fit the currency's minor-unit exponent exactly.
fn parse_minor_units(raw: &str, currency: &str) -> Option<i64> {
    let exponent = u32::from(centraid_domain::money::minor_units(currency));
    centraid_domain::money::parse_signed(raw, exponent)
}

fn live_account_id(world: &World, raw: Option<&str>) -> Result<String, String> {
    let account = raw
        .map(str::trim)
        .filter(|account| !account.is_empty())
        .ok_or_else(|| "error: create transaction needs account: <name>.".to_owned())?;
    if let Some(row) = world.rows.get(&(Kind::Account, account.to_owned())) {
        return if row.trashed {
            Err(format!("error: no live account matches {account:?}."))
        } else {
            Ok(row.id.clone())
        };
    }
    let low = account.to_lowercase();
    let matches: Vec<_> = world
        .of_kind(Kind::Account)
        .filter(|row| !row.trashed && row.name.to_lowercase() == low)
        .map(|row| row.id.clone())
        .collect();
    match matches.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err(format!("error: no live account matches {account:?}.")),
        _ => Err(format!(
            "error: more than one live account matches {account:?}; use its exact id."
        )),
    }
}

fn account_currency<'a>(world: &'a World, id: &str) -> Option<&'a str> {
    match world
        .rows
        .get(&(Kind::Account, id.to_owned()))?
        .field("currency")?
    {
        Val::Text(currency) => Some(currency),
        _ => None,
    }
}

fn rule_add_input(row: &Row) -> Option<Value> {
    let pattern: Value = serde_json::from_str(row.extra.get("rule_pattern")?).ok()?;
    let mut input = serde_json::Map::new();
    input.insert("id".to_owned(), json!(row.id));
    input.insert(
        "category_id".to_owned(),
        json!(row.extra.get("rule_category_id")?),
    );
    for field in ["match", "text", "min", "max", "account"] {
        if let Some(value) = pattern.get(field).filter(|value| !value.is_null()) {
            let target = if field == "account" {
                "account_id"
            } else {
                field
            };
            input.insert(target.to_owned(), value.clone());
        }
    }
    if let Some(display_name) = row
        .extra
        .get("rule_display_name")
        .filter(|value| !value.is_empty())
    {
        input.insert("display_name".to_owned(), json!(display_name));
    }
    if let Some(position) = row
        .extra
        .get("rule_position")
        .filter(|value| !value.is_empty())
        .and_then(|value| serde_json::from_str::<Value>(value).ok())
    {
        input.insert("position".to_owned(), position);
    }
    Some(Value::Object(input))
}

fn live_category_id(world: &World, raw: &str) -> Result<String, String> {
    if let Some(row) = world.rows.get(&(Kind::Category, raw.to_owned())) {
        return if row.trashed {
            Err(format!("error: no live money category matches {raw:?}."))
        } else {
            Ok(row.id.clone())
        };
    }
    let lowered = raw.to_lowercase();
    let matches: Vec<_> = world
        .of_kind(Kind::Category)
        .filter(|cat| {
            !cat.trashed
                && (cat.name.to_lowercase() == lowered
                    || cat
                        .field("key")
                        .is_some_and(|v| matches!(v, Val::Text(k) if k.to_lowercase() == lowered)))
        })
        .map(|cat| cat.id.clone())
        .collect();
    match matches.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err(format!("error: no live money category matches {raw:?}.")),
        _ => Err(format!(
            "error: more than one live money category matches {raw:?}; use its exact id or path."
        )),
    }
}

fn live_rule_category(world: &World, raw: Option<&str>) -> Result<String, String> {
    let raw = raw
        .map(str::trim)
        .filter(|category| !category.is_empty())
        .ok_or_else(|| "error: create rule needs category: <name>.".to_owned())?;
    live_category_id(world, raw)
}

fn transaction_categorize_inverse(row: &Row) -> Result<Step, String> {
    let split_count = row
        .extra
        .get("txn_split_count")
        .and_then(|count| count.parse::<usize>().ok())
        .ok_or_else(|| {
            "error: transaction category history is unavailable; nothing was done.".to_owned()
        })?;
    if row.extra.get("txn_splits_complete").map(String::as_str) != Some("true") {
        return Err(
            "error: the transaction's complete split state is outside the bounded World; nothing was done."
                .to_owned(),
        );
    }
    let parts: Vec<Value> = row
        .extra
        .get("txn_splits_json")
        .and_then(|json| serde_json::from_str(json).ok())
        .ok_or_else(|| {
            "error: the transaction's split details are unavailable; nothing was done.".to_owned()
        })?;
    if parts.len() != split_count || split_count > 50 {
        return Err(
            "error: the transaction's split details exceed the safe Undo bound; nothing was done."
                .to_owned(),
        );
    }
    match parts.as_slice() {
        [] => Ok(Step {
            act: Call::bare("txn.categorize"),
            input: json!({"ids":[row.id],"category_id":null}),
        }),
        [part] => {
            let category_id = part
                .get("category_id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    "error: transaction split category identity is unavailable.".to_owned()
                })?;
            Ok(Step {
                act: Call::bare("txn.categorize"),
                input: json!({"ids":[row.id],"category_id":category_id}),
            })
        }
        _ => {
            let parts = parts
                .into_iter()
                .map(|part| {
                    let category_id = part
                        .get("category_id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| {
                            "error: transaction split category identity is unavailable.".to_owned()
                        })?;
                    let amount_minor = part
                        .get("amount_minor")
                        .and_then(Value::as_i64)
                        .ok_or_else(|| {
                            "error: transaction split amount is unavailable.".to_owned()
                        })?;
                    let memo = part.get("memo").cloned().unwrap_or(Value::Null);
                    Ok(json!({
                        "category_id":category_id,
                        "amount_minor":amount_minor,
                        "memo":memo,
                    }))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(Step {
                act: Call::bare("txn.split"),
                input: json!({"id":row.id,"parts":parts}),
            })
        }
    }
}

fn edit_text_value(row: &Row, base: &str, append: bool, value: &Value) -> Result<String, String> {
    if append
        && row.kind == Kind::LockerItem
        && matches!(row.field(base), Some(Val::Text(value)) if value == SEALED)
    {
        return Err("error: a sealed Locker field cannot be appended to.".to_owned());
    }
    let added = text_of(value);
    if !append {
        return Ok(added);
    }
    let existing = match row.field(base) {
        Some(Val::Text(text)) => text.as_str(),
        _ => "",
    };
    if existing.is_empty() {
        Ok(added)
    } else {
        Ok(format!("{existing}\n{added}"))
    }
}

/// `args` as the model writes it: an object, or `field: value` lines whose
/// values are JSON when they parse as JSON and text otherwise.
pub fn act_args(value: Option<&Value>) -> Result<Map<String, Value>, String> {
    match value {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map.clone()),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.starts_with('{')
                && let Ok(Value::Object(map)) = serde_json::from_str(trimmed)
            {
                return Ok(map);
            }
            let mut map = Map::new();
            for (key, raw) in arg_lines(trimmed)? {
                map.insert(key, arg_value(&raw));
            }
            Ok(map)
        }
        Some(other) => Err(format!(
            "error: args are \"field: value\" lines, not {other}."
        )),
    }
}

/// The `(field, value text)` pairs of `field: value` lines, in the order written.
pub(crate) fn arg_lines(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for line in text.lines().flat_map(split_semis) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line.split_once(':').ok_or_else(|| {
            format!(
                "error: could not read the args line \"{line}\"; args are \"field: value\" lines."
            )
        })?;
        out.push((key.trim().to_lowercase(), value.trim().to_owned()));
    }
    Ok(out)
}

/// The value a line's text stands for: JSON when it parses as JSON, else text.
pub(crate) fn arg_value(value: &str) -> Value {
    if value.starts_with(['{', '[', '"']) || value.parse::<f64>().is_ok() {
        serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_owned()))
    } else {
        Value::String(value.to_owned())
    }
}

/// `a: 1; b: 2` on one line reads as two lines, but only where the `;` is
/// followed by another `field:` — a `;` inside a value (`washer; o-ring`) or a
/// JSON value stays in the value.
fn split_semis(line: &str) -> Vec<String> {
    if line.contains('{') {
        return vec![line.to_owned()];
    }
    let starts_field = |rest: &str| {
        let rest = rest.trim_start();
        rest.split_once(':').is_some_and(|(key, _)| {
            let key = key.trim_end();
            !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || c == '_' || c == ' ' || c == '+')
                && key.split_whitespace().count() <= 2
        })
    };
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut pieces = line.split(';').peekable();
    while let Some(piece) = pieces.next() {
        current.push_str(piece);
        match pieces.peek() {
            Some(next) if starts_field(next) => out.push(std::mem::take(&mut current)),
            Some(_) => current.push(';'),
            None => {}
        }
    }
    out.push(current);
    out
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// One planned write.
struct Step {
    act: Call,
    input: Value,
}

impl Step {
    /// A step that runs `action` on `input`.
    fn of(action: &ActionSpec, input: Value) -> Self {
        Self {
            act: action.call(),
            input,
        }
    }
}

/// The input an action takes: the row it acts on under the action's own id property, the values
/// chat stated under the names chat says them (`name` for a `title`), and the properties that can
/// only take one value (`flag`, `rel`) filled in.
fn input_of(action: &ActionSpec, id: &str, stated: &[(&str, Value)]) -> Value {
    let mut input = Map::new();
    input.insert(action.id_param.to_owned(), json!(id));
    for (name, value) in stated {
        let property = action.property_named(name).unwrap_or(name);
        input.insert(property.to_owned(), value.clone());
    }
    for (property, fixed) in action.consts.iter().chain(action.defaults) {
        if let Ok(value) = serde_json::from_str::<Value>(fixed) {
            input.entry((*property).to_owned()).or_insert(value);
        }
    }
    Value::Object(input)
}

/// What one target will do.
enum Plan {
    Already(String),
    /// An owner-completed action offered on a chat card. The model never executes it.
    Offer(MemberAction),
    Run {
        steps: Vec<Step>,
        inverse: Vec<Step>,
    },
}

/// Whether a verb can change a row as it stands (`Session::fits`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    Yes,
    No,
    /// The call cannot be planned (a bad argument): the write says why.
    Unknown,
}

/// What the runtime decided about the rows of a write by selector (SPEC §4.8), for the effect and
/// the reply of the write that follows.
enum Decided {
    /// The selector fits several rows, and the person (or the trace) said all of them (SPEC §4.8).
    EveryFit,
    /// The name reached nothing of the kind, and the one row of another kind it reaches as it is
    /// said (`resolve`, tiers 1 to 3) is the target (SPEC §4.8).
    OtherKind { name: String, kind: Kind, key: Key },
}

/// The rows an act applies to, and what the runtime decided to get there.
struct Targets {
    keys: Vec<Key>,
    decided: Option<Decided>,
    /// A selector (not `rows=`) that reached exactly one row by itself: no narrowing, no near
    /// spelling, no other-kind fallback picked it.
    by_selector: bool,
}

impl Targets {
    fn of(keys: Vec<Key>) -> Self {
        Self {
            keys,
            decided: None,
            by_selector: false,
        }
    }
}

/// Words that are not part of naming a row: articles, prepositions, the
/// commands themselves.
const UNNAMING: [&str; 52] = [
    "the", "a", "an", "to", "on", "in", "at", "for", "of", "and", "my", "with", "from", "by", "is",
    "be", "as", "up", "off", "out", "do", "did", "i", "me", "we", "you", "was", "just", "please",
    "now", "all", "s", "tick", "star", "unstar", "cancel", "delete", "restore", "complete",
    "reopen", "move", "push", "add", "put", "file", "remove", "take", "mark", "log", "settle",
    "reveal", "undo",
];

/// Words by which a person points at a row instead of naming it, or says
/// which of several: the pick is theirs, not a guess.
const PICKED: [&str; 38] = [
    "it", "them", "that", "this", "those", "these", "he", "she", "her", "him", "his", "they",
    "one", "ones", "too", "also", "same", "again", "both", "other", "another", "first", "second",
    "third", "last", "latest", "previous", "next", "earlier", "later", "open", "done", "finished",
    "paid", "old", "new", "oldest", "newest",
];

/// The personal pronouns of `PICKED`: they refer to a row only when one is in focus.
const PRONOUNS: [&str; 8] = ["it", "them", "he", "she", "her", "him", "his", "they"];

/// Nouns that a number follows as part of a name or a rank ("priority one", "level one", "step
/// one", "day one"): the "one" after them is a number, not a row.
const NUMBER_NOUNS: [&str; 20] = [
    "priority", "level", "step", "day", "number", "grade", "chapter", "page", "week", "phase",
    "round", "part", "version", "tier", "stage", "rank", "item", "episode", "season", "class",
];

/// Whether the word at `at` settles which row the person means: a pick word of `PICKED`, except
/// "one" and "ones" after a number noun, where they are a number.
fn picks_by_word(words: &[String], at: usize) -> bool {
    let word = words[at].as_str();
    if !PICKED.contains(&word) {
        return false;
    }
    if matches!(word, "one" | "ones") {
        return !at
            .checked_sub(1)
            .is_some_and(|before| NUMBER_NOUNS.contains(&words[before].as_str()));
    }
    true
}

/// A weekday in the plural ("dress fitting, saturdays"): it names the row by
/// the day it is on, as "saturday's" does.
fn plural_weekday(word: &str) -> bool {
    word.strip_suffix('s')
        .is_some_and(|day| crate::native::ground::weekday_of(day).is_some())
}

/// The verbs `do` runs: every verb but `create` and `edit`, which are tools of their own.
#[must_use]
pub(crate) fn do_verbs() -> Vec<&'static str> {
    meta::VERBS
        .iter()
        .map(|spec| spec.name)
        .filter(|name| !matches!(*name, "create" | "edit"))
        .collect()
}

impl Session {
    /// A write: `create`, `edit` or `do` (#1166). The verb is the tool's own for `create` and
    /// `edit`, the `verb` argument for `do`.
    pub(crate) fn act(&mut self, tool: &str, args: &Map<String, Value>) -> Result<Outcome, String> {
        let mut decided = None;
        let outcome = self.act_run(tool, args, &mut decided)?;
        Ok(self.say_decided(outcome, decided))
    }

    /// What the runtime decided about the rows of the write is said in its reply and its effect:
    /// `compose` for audit, unless the turn ended in an outcome the runtime composed (a refusal
    /// at the row), which keeps its own. A write that ran on a row the runtime chose says so in a
    /// note: a row of another kind leads the reply, the rows of a write on every row follow the
    /// write's lines (`pending_notes`).
    fn say_decided(&mut self, mut outcome: Outcome, decided: Option<Decided>) -> Outcome {
        // The note only reads true of a write that ran: a refusal composed at the row names the
        // row itself.
        let ran = outcome.effect.contains_key("diff")
            && !outcome.effect.contains_key("error")
            && !outcome.effect.contains_key("refusal");
        let (family, action) = match decided {
            None => return outcome,
            Some(Decided::EveryFit) => ("ambiguous_write", "apply_all"),
            Some(Decided::OtherKind { name, kind, key }) => {
                if ran {
                    let n = self.number(&key);
                    let named = render::named(&self.world, n, &key);
                    outcome.text = format!(
                        "note: no {} called \"{name}\"; applied to {named}\n{}",
                        kind.name(),
                        outcome.text
                    );
                }
                ("unmatched_write", "apply_other_kind")
            }
        };
        if outcome.effect.contains_key("compose") {
            outcome
        } else {
            crate::native::compose::marked(outcome, family, action)
        }
    }

    fn act_run(
        &mut self,
        tool: &str,
        args: &Map<String, Value>,
        decided: &mut Option<Decided>,
    ) -> Result<Outcome, String> {
        let verb_text = meta::write_verb(tool, args).unwrap_or_default().to_owned();
        let verb = Verb::parse(&verb_text).ok_or_else(|| {
            format!(
                "error: no verb \"{verb_text}\". verbs: {}.",
                do_verbs().join(", ")
            )
        })?;
        if tool == "do" && matches!(verb, Verb::Create | Verb::Edit) {
            return Err(format!(
                "error: {} is a tool of its own; send {}(…), not do(verb={}).",
                verb.spec().name,
                verb.spec().name,
                verb.spec().name
            ));
        }
        let more = arg_bool(args, "more")?.unwrap_or(false);
        let extra = act_args(args.get("args"))?;
        if tool == "do" && extra.len() > 1 {
            return Err(format!(
                "error: do takes at most one argument; {} got {}: {}.",
                verb.spec().name,
                extra.len(),
                extra.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        let (verb, extra, redirected) = self.redirect_verb(verb, args, extra);
        let mut logged: Vec<Key> = Vec::new();
        let mut outcome = match verb {
            Verb::Undo => {
                if args.contains_key("rows") || Self::has_selector(args) || !extra.is_empty() {
                    return Err("error: undo takes no rows, selector or args; it reverts the previous turn's writes.".to_owned());
                }
                self.undo()?
            }
            Verb::Create => {
                // CREATE'S KIND IS THE TOP-LEVEL `kind`; `args` carry the new
                // row's fields, `name` included. Each refusal names the
                // parameter at fault and where the value belongs.
                if args.get("rows").is_some_and(|value| !value.is_null()) {
                    return Err("error: create takes no rows parameter; a new row has none yet. Give kind=<kind> and args with its fields.".to_owned());
                }
                if let Some(param) = meta::SELECTOR_PARAMS.iter().find(|param| {
                    **param != "kind" && args.get(**param).is_some_and(|value| !value.is_null())
                }) {
                    return Err(format!(
                        "error: create takes no {param} parameter; the new row's fields go in args (name: …, field: …)."
                    ));
                }
                if extra.contains_key("kind") {
                    return Err("error: create takes kind as the top-level kind parameter, not inside args; args carry the fields only (name: …).".to_owned());
                }
                let kind = arg_str(args, "kind");
                self.create(kind.as_deref(), &extra)?
            }
            _ => {
                let (mut targets, how, by_selector) = match self.targets(verb, args, &extra)? {
                    Ok(found) => (found.keys, found.decided, found.by_selector),
                    Err(outcome) => return Ok(outcome),
                };
                if let Some(asked) =
                    self.ambiguous_pick(verb, &mut targets, args, &extra, by_selector)
                {
                    return Ok(asked);
                }
                *decided = how;
                let count = targets.len();
                if verb == Verb::Log {
                    logged.clone_from(&targets);
                }
                let mut written = self.write(verb, &targets, &extra)?;
                // Only a confirmed write reaches here over the cap (`targets`).
                if count > ROW_CAP && !written.effect.contains_key("tool") {
                    written.effect.insert(
                        "bulk".to_owned(),
                        json!({"count": count, "cap": ROW_CAP, "confirmed": true}),
                    );
                }
                written
            }
        };
        // what the redirect used is said when the write it made landed or was already so
        if let Some(note) = redirected
            && (outcome.effect.contains_key("diff") || outcome.effect.contains_key("already"))
        {
            self.pending_notes.push(note);
        }
        outcome
            .effect
            .insert("verb".to_owned(), json!(verb.spec().name));
        // A TURN THE RUNTIME ENDED BY ITSELF (a refusal composed in `execute`) is
        // not paged: `more` does not keep it open.
        if outcome.ends_turn && outcome.effect.contains_key("tool") {
            return Ok(outcome);
        }
        // AN ALREADY-SO WRITE ENDS NOTHING (SPEC §4.2): the vault did not
        // change, and the model answers with the state the runtime reported.
        let wrote = outcome.effect.get("diff").is_some_and(|diff| {
            diff["rows"].as_array().is_some_and(|rows| !rows.is_empty())
                || diff["links"]
                    .as_array()
                    .is_some_and(|links| !links.is_empty())
        }) || verb == Verb::Reveal;
        if !wrote && outcome.effect.contains_key("already") {
            // `undo` looks past a turn that changed nothing (`undo_entry`).
            self.noops.insert(self.turn);
            outcome.ends_turn = false;
            return Ok(outcome);
        }
        let mut outcome = finish(outcome, more);
        // A LOG THAT ENDS THE TURN ALSO ANSWERS THE ROW: the contact is
        // the whole of what was asked, and the person reads the row it was
        // logged on.
        if verb == Verb::Log && outcome.ends_turn && !outcome.effect.contains_key("error") {
            self.answer_logged(&logged, &mut outcome);
        }
        Ok(outcome)
    }

    /// THE VERB A CALL MEANS WHEN IT NAMES ANOTHER (nt12 R4): an `edit` of a date is the
    /// `reschedule` it names (`edit date: …` is `reschedule to: …`); an `edit` of `starred`,
    /// `status` or `completed` is `star` or `unstar`, `cancel`, `complete` or `reopen`; args on a
    /// verb that takes none are dropped. One `note:` line says what was used; a call it cannot
    /// read as one of these stays as it was, for the verb's own refusal.
    fn redirect_verb(
        &mut self,
        verb: Verb,
        args: &Map<String, Value>,
        extra: Map<String, Value>,
    ) -> (Verb, Map<String, Value>, Option<String>) {
        // a best-effort repair of a malformed call: off under `--no-normalize` (the replay of an
        // author's bad steps)
        if !self.flags.normalize {
            return (verb, extra, None);
        }
        if verb == Verb::Edit
            && let [(key, value)] = extra.iter().collect::<Vec<_>>().as_slice()
        {
            let kind = arg_str(args, "kind")
                .and_then(|kind| Kind::parse(kind.trim()))
                .or_else(|| {
                    let rows = self.resolve_rows(args.get("rows")?).ok()?;
                    rows.first().map(|key| key.0)
                });
            let field = if key.as_str() == "date" {
                Some("date")
            } else {
                kind.and_then(|kind| whr::resolve_field(kind, key))
            };
            // a date that is no readable expression keeps the edit's own refusal, which names the
            // reschedule and its `to`
            let field = field
                .filter(|field| *field != "date" || dates::parse(&dates::lenient(value).0).is_ok());
            let said = text_of(value).trim().trim_matches('"').to_lowercase();
            let redirected = match (field, kind) {
                (Some("date"), _) => Some((Verb::Reschedule, {
                    let mut to = Map::new();
                    to.insert("to".to_owned(), (*value).clone());
                    to
                })),
                (Some("starred"), _) => whr::parse_bool(&said)
                    .map(|on| (if on { Verb::Star } else { Verb::Unstar }, Map::new())),
                _ => None,
            };
            if let Some((to, left)) = redirected {
                let note = format!("note: used {} for the edit of {key}", to.spec().name);
                return (to, left, Some(note));
            }
        }
        if !matches!(verb, Verb::Undo | Verb::Create)
            && verb.spec().args.is_empty()
            && !extra.is_empty()
        {
            let dropped: Vec<String> = extra
                .iter()
                .map(|(key, value)| format!("{key}: {}", text_of(value)))
                .collect();
            let note = format!(
                "note: ignored args {} ({} takes none)",
                dropped.join("; "),
                verb.spec().name
            );
            return (verb, Map::new(), Some(note));
        }
        (verb, extra, None)
    }

    /// The logged rows as the answer of the turn: the effect an `answer
    /// rows: [#n]` makes, beside the diff, and the row's readout line under
    /// the change line (`render::row_line`, as `answer` prints it).
    fn answer_logged(&mut self, keys: &[Key], outcome: &mut Outcome) {
        if keys.is_empty() {
            return;
        }
        let mut kinds: Vec<Kind> = Vec::new();
        for key in keys {
            if !kinds.contains(&key.0) {
                kinds.push(key.0);
            }
        }
        self.results.push(ResultSet {
            kinds,
            keys: keys.to_vec(),
            value: None,
        });
        let handle = self.results.len();
        for (position, key) in keys.iter().take(ROW_CAP).enumerate() {
            let number = self.number(key);
            if let Some(row) = self.world.row(key) {
                outcome.text.push('\n');
                outcome.text.push_str(&render::row_line(
                    number,
                    Some(position + 1),
                    row,
                    self.today(),
                ));
            }
        }
        outcome.effect.insert(
            "answer".to_owned(),
            json!({"rows": self.keys_json(keys), "ordered": false, "result": format!("@{handle}")}),
        );
    }

    /// The rows an act applies to, or the observation that stops it.
    fn targets(
        &mut self,
        verb: Verb,
        args: &Map<String, Value>,
        extra: &Map<String, Value>,
    ) -> Result<Result<Targets, Outcome>, String> {
        if let Some(keys) = self.rows_arg(
            args,
            "error: act takes rows or a selector, not both; narrow with within=@n.",
        )? {
            // THE CAP HOLDS (SPEC §4.6). A write on more rows than a result
            // shows is never run outright: not when the slot trace says `scope:
            // all`, not when the message says "all" or "every", not under
            // `more`. The turn ends in the ask the runtime composes
            // (`bulk_ask`), and the same write, sent in the turn after the
            // person's yes, goes through (`confirmed`).
            if keys.len() > ROW_CAP && !self.confirmed(verb, &keys, extra) {
                // the ask the selector that made the handle ends in (nt11 R5)
                let what = args
                    .get("rows")
                    .map(crate::native::session::handle_list)
                    .and_then(|parts| match parts.as_slice() {
                        [only] => only.strip_prefix('@')?.parse::<usize>().ok(),
                        _ => None,
                    })
                    .and_then(|handle| self.result_whats.get(&handle).cloned())
                    .unwrap_or_else(|| "the selector".to_owned());
                return self.settle_rows(verb, keys, args, extra, &what);
            }
            // A WRITE ON THE RESULT OF A FIND BY NAME that holds several rows is the by-name write
            // the one safety check (SPEC §3.3) is for: the eight tools' writes carry no selector, so
            // the check is made where the rows come from
            if !self.lenient()
                && keys.len() > 1
                && let Some(handle) = args
                    .get("rows")
                    .map(crate::native::session::handle_list)
                    .and_then(|parts| match parts.as_slice() {
                        [only] => only.strip_prefix('@')?.parse::<usize>().ok(),
                        _ => None,
                    })
                    .filter(|handle| self.result_named.contains(handle))
            {
                let what = self.result_whats.get(&handle).cloned().unwrap_or_default();
                return self.settle_rows(verb, keys, args, extra, &what);
            }
            return Ok(Ok(Targets::of(keys)));
        }
        if !Self::has_selector(args) {
            return Err("error: act needs rows=#n or a selector (kind, name, …).".to_owned());
        }
        let selector = self.selector(args)?;
        if selector.kinds.len() != 1 {
            return Err(
                "error: act needs exactly one kind; fields and verbs are per kind.".to_owned(),
            );
        }
        if let Some(outcome) = self.no_link(&selector) {
            return Ok(Err(outcome));
        }
        // A NAME IS RESOLVED IN TIERS (`resolve`; nt11 R3, nt12 R6): a write acts when exactly one
        // row reaches any of tiers 1 to 3 (several are the ask over all of them, even when one of
        // them is the name as it is said); a name only a typo reaches (tier 4) acts on the one
        // row of the stated kind it reaches, with `matched "<name>" for "<query>"` (not a delete, a
        // removal, money, a secret or a write on every row: those ask), and asks over several.
        let mut named = self.select_named(&selector);
        // a restore is of the trashed rows, whether or not the call says `trashed`: the trashed
        // rows the name reaches as it is said come before a live row it reaches less well
        if verb == Verb::Restore && !selector.trashed {
            let trashed = self.select_named(&Selector {
                trashed: true,
                ..selector.clone()
            });
            if named.keys.is_empty()
                || trashed.tier.is_some_and(|tier| {
                    tier < named.tier.unwrap_or(crate::native::resolve::Tier::Typo)
                })
            {
                named = trashed;
            }
        }
        let keys = if named.tier == Some(crate::native::resolve::Tier::Typo) {
            // the writes a guess must not make stay the ask: a delete or a removal (destructive),
            // money, a secret (egress), and a write the message says takes every row
            let guess_ok = !matches!(verb, Verb::Delete | Verb::RemoveFrom | Verb::Reveal)
                && self.said_every_row().is_none();
            match named.keys.as_slice() {
                [_] if self.flags.compose && guess_ok => {
                    self.pending_notes.extend(named.typo_line.take());
                    named.keys
                }
                _ => Vec::new(),
            }
        } else {
            named.keys
        };
        // A TEXT LITERAL THAT REACHED NO ROW, read by the tiers, acts when exactly one row
        // results (nt13 R2); several are the ask or the decline it was
        let mut keys = keys;
        if keys.is_empty()
            && let Some((_, found, notes)) = self.text_by_tiers(&selector)
            && found.len() == 1
        {
            self.pending_notes.extend(notes);
            keys = found;
        }
        if keys.is_empty() && self.flags.compose {
            // A NAME THAT REACHED NOTHING and names, as it is said, the one row of another kind is
            // that row (`unmatched_target`); anything else is the ask or the decline the runtime
            // composes.
            let name = selector.name.clone().unwrap_or_default();
            // THE STATED KIND RESTRICTS THE NAME (nt13 B1): a call that says where the row goes
            // is for the rows that container holds
            let into = self.destination_kind(verb, extra);
            if let Some(key) = self.unmatched_target(verb, &selector, into) {
                return Ok(Ok(Targets {
                    keys: vec![key.clone()],
                    decided: Some(Decided::OtherKind {
                        name,
                        kind: selector.kinds[0],
                        key,
                    }),
                    by_selector: false,
                }));
            }
            return Ok(Err(self.compose_unmatched_write(verb, &selector, into)));
        }
        if keys.is_empty() {
            let mut outcome = Outcome::text("");
            self.empty(&selector, &mut outcome);
            if !outcome.text.ends_with("nothing was done.") {
                outcome.text.push_str("\nnothing was done.");
            }
            return Ok(Err(outcome));
        }
        self.settle_rows(verb, keys, args, extra, &selector.what())
    }

    /// The kind of the container a container verb puts its row in or takes it out of (`add_to
    /// to: #n`, `remove_from from: #n`), when the call names one row.
    fn destination_kind(&self, verb: Verb, extra: &Map<String, Value>) -> Option<Kind> {
        let slot = match verb {
            Verb::AddTo => "to",
            Verb::RemoveFrom => "from",
            _ => return None,
        };
        match self.resolve_rows(extra.get(slot)?).ok()?.as_slice() {
            [only] => Some(only.0),
            _ => None,
        }
    }

    /// WHAT A WRITE DOES WITH THE SEVERAL ROWS ITS SELECTOR (OR A RESULT HANDLE OVER THE CAP,
    /// nt11 R5) REACHED: the one row the person's words and the conversation single out
    /// (`narrow`); every row when the person or the trace says all (the cap holding); else the
    /// one safety check, the ask `Which one?` over the candidates (`--no-compose`: the
    /// `ambiguous:` reply). A write over a handle of more than `ROW_CAP` rows ends exactly as the
    /// same write by the selector that made it. `what` names the rows in the note.
    fn settle_rows(
        &mut self,
        verb: Verb,
        keys: Vec<Key>,
        args: &Map<String, Value>,
        extra: &Map<String, Value>,
        what: &str,
    ) -> Result<Result<Targets, Outcome>, String> {
        // A WRITE THE PERSON (OR THE TRACE) SAYS TAKES EVERY ROW is not narrowed to the one in
        // focus: "unstar all my cousins" is every cousin the selector fits (SPEC §3.3).
        let every = if self.flags.compose {
            self.said_every_row()
        } else {
            None
        };
        if keys.len() > 1
            && every.is_none()
            && let Some((key, why)) = self.narrow(verb, &keys, extra, true)
        {
            self.pending_notes.push(why);
            return Ok(Ok(Targets::of(vec![key])));
        }
        if keys.len() > 1 {
            // The cap holds for every row the person said (SPEC §4.6): over it the turn ends in
            // the runtime's ask, and the same write after a plain yes goes through, whatever the
            // words of that yes say about the rows.
            let over = keys.len() > ROW_CAP;
            if self.flags.compose && (every.is_some() || over) {
                let confirmed =
                    over && self.pending_bulk.is_some() && self.confirmed(verb, &keys, extra);
                if confirmed || (every.is_some() && !over) {
                    if let Some(by) = every {
                        self.pending_notes.push(format!(
                            "note: {} rows fit; the {by} says all, so the write took every one of them.",
                            keys.len()
                        ));
                    }
                    return Ok(Ok(Targets {
                        keys,
                        decided: Some(Decided::EveryFit),
                        by_selector: false,
                    }));
                }
                if every.is_some() {
                    return Ok(Err(self.bulk_ask(verb, &keys, args, extra)));
                }
            }
            // THE ONE SAFETY CHECK (SPEC §3.3), on the call alone.
            if self.flags.compose {
                // a `Which one?` over more than the cap remembers the write, as the cap's own ask
                // does: the person's plain yes ("all of them") in the next turn is that write
                if over {
                    self.pending_bulk = Some(PendingBulk {
                        turn: self.turn,
                        verb,
                        keys: keys.iter().cloned().collect(),
                        args: canonical_json(&Value::Object(extra.clone())),
                    });
                }
                return Ok(Err(self.compose_ambiguous_write(
                    verb,
                    what,
                    &keys,
                    extra,
                    |_| crate::native::compose::WHICH_ONE.to_owned(),
                )));
            }
            return Ok(Err(self.ambiguous_block(what, &keys)));
        }
        Ok(Ok(Targets {
            by_selector: true,
            ..Targets::of(keys)
        }))
    }

    /// A ROW PICKED BY NUMBER THAT THE PERSON'S WORDS DO NOT SINGLE OUT
    /// (SPEC §3.3, the pick path of the one safety check). `act rows=#n` names
    /// one row, but the person said "star pedro" and two people are Pedro: the
    /// model chose, and a guess at a write is the worst case. The runtime ends
    /// the turn as an `ask` with the rows the words fit.
    ///
    /// The words that name the row are the message's words (and the previous
    /// message's: a row named there and only pointed at now is still named)
    /// that are also words of its name (exactly, folded of accents, in another
    /// form, one letter off: "aadhar" for "Aadhaar", "9" for "9B"). The rows
    /// they fit are the live rows of that kind that have every one of them. It
    /// asks only when
    ///
    /// - the call is not already narrowed by its own `where`, `when` or
    ///   `linked_to`: the model has stated what singles the row out;
    /// - at least two of those rows are ones the verb applies to (SPEC §14.1:
    ///   a `complete` on a done task, a `star` on a starred row is not a
    ///   candidate). When exactly one is, it is the row meant: a pick of a row
    ///   the verb cannot change goes to it, with a note;
    /// - the picked row's whole name is not what the message states while
    ///   the others only extend it ("tb test" is not "TB test reading");
    /// - nothing in the message settles which: a date phrase or a plural
    ///   weekday for the row ("saturdays"), an ordinal or "one", "it", "the
    ///   other", a state ("open", "done"), or any other pick word of `PICKED`;
    ///   and
    /// - neither the date nor the focus of the previous turn (`narrow`: rows
    ///   acted on, offered by an `ask`, shown in a short list) leaves one, nor
    ///   does a longer list the previous turn showed that holds the picked
    ///   row and no other row the verb changes: there the model's pick is
    ///   borne out by what the person saw; and
    /// - no lookup of this turn that carried a `where`, a `when` or a
    ///   `linked_to` of its own (`Session::narrowed`) left the picked row, a
    ///   row the verb changes, and no other such row: the model has stated
    ///   what singles it out, as a call with a condition of its own does. A
    ///   lookup by the name alone bears out nothing.
    ///
    /// The ask is over the rows the verb can change (`ask_options`).
    fn ambiguous_pick(
        &mut self,
        verb: Verb,
        keys: &mut Vec<Key>,
        args: &Map<String, Value>,
        extra: &Map<String, Value>,
        by_selector: bool,
    ) -> Option<Outcome> {
        let [key] = keys.as_slice() else {
            return None;
        };
        if matches!(verb, Verb::Create | Verb::Undo) {
            return None;
        }
        if ["where", "when", "linked_to"]
            .iter()
            .any(|param| args.get(*param).is_some_and(|value| !value.is_null()))
        {
            return None;
        }
        let said = self.said();
        let message_words = crate::native::session::words(&self.message);
        // A PERSONAL PRONOUN POINTS AT A ROW IN FOCUS: with none of the picked row's kind there,
        // "it" at the end of a sentence ("star the wifi, i keep needing it") settles nothing.
        let referable = self.focus(false, true).iter().any(|number| {
            self.by_number
                .get(number.wrapping_sub(1))
                .is_some_and(|other| other.0 == key.0)
        });
        if message_words.iter().enumerate().any(|(at, word)| {
            (picks_by_word(&message_words, at) && (referable || !PRONOUNS.contains(&word.as_str())))
                || plural_weekday(word)
        }) || !said.settles_nothing()
        {
            return None;
        }
        // A BY-NAME ACT THAT REACHED ONE ROW BY THE PERSON'S OWN WORDS (SPEC §3.3 (c): a by-name
        // act takes none of these steps): every word of the call's `name` is a word the message
        // says, and the selector alone singled the row out. An over-specific name (a word the
        // person did not say) is still the check's case.
        if by_selector && let Some(name) = arg_str(args, "name") {
            let own: Vec<String> = crate::native::session::words(&name)
                .into_iter()
                .filter(|word| !UNNAMING.contains(&word.as_str()))
                .collect();
            if !own.is_empty()
                && own.iter().all(|word| {
                    message_words.iter().any(|said| {
                        crate::native::resolve::word_near(word, &crate::native::search::fold(said))
                    })
                })
            {
                return None;
            }
        }
        let row = self.world.row(key)?;
        let name_words = crate::native::search::spellings_of(&row.name);
        // A word that extends a name word of four letters or more ("renewal" for "Renew") names
        // it too: "put the passport renewal on it" fits "Renew passport" and not "Get passport photos".
        let names_it = |word: &String| {
            !UNNAMING.contains(&word.as_str())
                && name_words.iter().any(|name| {
                    crate::native::resolve::word_near(name, word)
                        || (name.chars().count() >= 4
                            && word.chars().count() > name.chars().count()
                            && word.starts_with(name.as_str()))
                })
        };
        // A message that names no word of the row ("the driver" answering an
        // ask) names nothing; the message before it only adds to a naming one.
        let now: Vec<String> = message_words
            .iter()
            .map(|word| crate::native::search::fold(word))
            .collect();
        if !now.iter().any(&names_it) {
            return None;
        }
        let mut spoken = now;
        for word in crate::native::session::words(&self.prev_message) {
            let word = crate::native::search::fold(&word);
            if !spoken.contains(&word) {
                spoken.push(word);
            }
        }
        let reference: Vec<String> = spoken
            .iter()
            .filter(|word| names_it(word))
            .cloned()
            .collect();
        let fits: Vec<Key> = self
            .world
            .of_kind(key.0)
            .filter(|other| !other.trashed)
            .filter(|other| {
                let have = crate::native::search::spellings_of(&other.name);
                reference.iter().all(|word| {
                    have.iter()
                        .any(|name| crate::native::resolve::word_near(name, word))
                })
            })
            .map(Row::key)
            .collect();
        if fits.len() < 2 || !fits.contains(key) {
            return None;
        }
        // THE WHOLE NAME, STATED: of the rows that fit, only the picked one is
        // named in full by the words ("tb test"; the others only extend it).
        let named_in_full: Vec<&Key> = fits
            .iter()
            .filter(|other| {
                let Some(row) = self.world.row(other) else {
                    return false;
                };
                // THE NAME OR, FOR A PERSON, THE NICKNAME: a message that states a row's whole
                // nickname ("big dan") singles that row out as its whole name does.
                let nickname = match row.field("nickname") {
                    Some(Val::Text(nickname)) => Some(nickname.as_str()),
                    _ => None,
                };
                std::iter::once(row.name.as_str())
                    .chain(nickname)
                    .any(|alias| {
                        // a word of the name spelled with its joiners or without (`Yun-ho`, `yunho`)
                        let words: Vec<_> = crate::native::search::spoken_tokens(alias)
                            .into_iter()
                            .filter(|token| {
                                token.single().is_none_or(|word| !UNNAMING.contains(&word))
                            })
                            .collect();
                        !words.is_empty()
                            && words.iter().all(|token| {
                                token.is_among(true, |name| {
                                    spoken
                                        .iter()
                                        .any(|word| crate::native::resolve::word_near(name, word))
                                })
                            })
                    })
            })
            .collect();
        if named_in_full == [key] {
            return None;
        }
        let changes: Vec<Key> = self
            .fits(verb, &fits, extra)
            .into_iter()
            .filter_map(|(other, fit)| (fit == Fit::Yes).then_some(other))
            .collect();
        if let [only] = changes.as_slice()
            && only != key
            && self.fits(verb, std::slice::from_ref(key), extra)[0].1 == Fit::No
        {
            // EXACTLY ONE CANDIDATE THE VERB APPLIES TO (R4): it is the row
            // meant, whichever the model picked.
            let n = self.number(only);
            let named = render::named(&self.world, n, only);
            self.pending_notes.push(format!(
                "note: {} rows fit; used {named} because it is the only one {} applies to.",
                fits.len(),
                verb.spec().name
            ));
            *keys = vec![only.clone()];
            return None;
        }
        if changes.len() < 2 || self.narrow(verb, &fits, extra, false).is_some() {
            return None;
        }
        // A LOOKUP THE MODEL NARROWED ITSELF: a find of this turn with a `where`, a `when` or a
        // `linked_to` of its own whose result holds the picked row, a row the verb changes, and
        // no other such row. The model has stated what singles the row out, as a call that
        // carries one does; a lookup by the name alone (an over-specific name) bears out nothing.
        let own = changes.contains(key)
            && self.narrowed.iter().any(|(turn, handle)| {
                let result = &self.results[handle - 1].keys;
                *turn == self.turn
                    && result.contains(key)
                    && changes
                        .iter()
                        .all(|other| other == key || !result.contains(other))
            });
        if own {
            return None;
        }
        // A LONGER LIST THE PERSON SAW: the picked row is the one fit in it, of the rows the
        // verb changes.
        let seen = self.focus(false, true);
        let saw = |other: &Key| self.numbers.get(other).is_some_and(|n| seen.contains(n));
        if saw(key) && changes.iter().all(|other| other == key || !saw(other)) {
            return None;
        }
        let what = format!("\"{}\"", reference.join(" "));
        if self.flags.compose {
            return Some(
                self.compose_ambiguous_write(verb, &what, &fits, extra, |options| {
                    format!("which one of the {options} did you mean?")
                }),
            );
        }
        let question = format!("which one of the {} did you mean?", fits.len());
        let mut outcome = self.ambiguous_block(&what, &fits);
        outcome.ends_turn = true;
        outcome.effect.insert(
            "ask".to_owned(),
            json!({"question": question, "options": self.keys_json(&fits)}),
        );
        outcome.effect.insert("tool".to_owned(), json!("ask"));
        self.mark_offered(&fits);
        Some(outcome)
    }

    /// The `ambiguous:` observation: every candidate, nothing done. The reply
    /// lists the first `ROW_CAP` and counts the rest; those are the rows an
    /// `ask` after it offers (`Session::complete_options`), so they are the
    /// rows the person most likely means (`live_first`).
    pub(crate) fn ambiguous_block(&mut self, what: &str, keys: &[Key]) -> Outcome {
        let keys = self.live_first(keys);
        let mut lines = Vec::new();
        let mut names = Vec::new();
        for key in keys.iter().take(ROW_CAP) {
            let n = self.number(key);
            let short = render::named(&self.world, n, key);
            lines.push((vec![n], short.clone()));
            names.push(short);
        }
        let more = keys.len().saturating_sub(ROW_CAP);
        let mut text = format!("ambiguous: {what} fits {}", names.join(", "));
        if more > 0 {
            text.push_str(&format!(" and {more} more"));
        }
        text.push_str("; nothing was done.");
        let mut outcome = Outcome::text("");
        outcome
            .effect
            .insert("ambiguous".to_owned(), self.keys_json(&keys));
        let summary = format!("ambiguous: {what}; nothing was done");
        self.push_obs_with(true, None, summary, text, lines, &mut outcome, true);
        outcome
    }

    /// THE CANDIDATES OF AN AMBIGUITY IN THE ORDER THE REPLY LISTS THEM: the
    /// rows that are not over first (a task not done or cancelled, an event
    /// that has not ended, a row with no date), the nearest to today first, a
    /// row with no date after the dated ones; then the rows that are over, in
    /// the order the selector gave. A long list is cut at `ROW_CAP`, and the
    /// selector's order is oldest first: without this the twelve rows shown
    /// were the oldest completed tasks and the past events, and the row the
    /// person means sat past the cut.
    pub(crate) fn live_first(&self, keys: &[Key]) -> Vec<Key> {
        let today = self.today();
        let mut live: Vec<Key> = keys.to_vec();
        live.sort_by_key(|key| {
            let days = self
                .world
                .row(key)
                .and_then(|row| row.date)
                .map(|stamp| (stamp.date - today).get_days().unsigned_abs());
            (days.is_none(), days)
        });
        live
    }

    /// A name that fits several rows is settled only by what the person's
    /// words and the conversation already fix, each step used only if it
    /// leaves rows:
    ///
    /// 0. APPLICABILITY (SPEC §14.1): rows the verb cannot change as they
    ///    stand drop out (`Session::fits`);
    ///
    /// 1. the one date the message states ("cancel the swim class on
    ///    saturday"), for verbs that act on a row where it stands (a bare
    ///    weekday only for `cancel`, which looks ahead);
    ///
    /// 2. FOCUS: the rows the previous turn and this turn have acted on,
    ///    opened, offered in an `ask`, or answered in a short list
    ///    (`Session::focus`: at most `FOCUS_RESULT_MAX` rows; a longer list
    ///    names a row only because it met a condition); exactly one candidate
    ///    in it is the row the person is still talking about.
    ///
    /// The row is returned only when exactly one candidate is left; two or
    /// more stay `ambiguous:` with the full list (SPEC §3.3).
    fn narrow(
        &mut self,
        verb: Verb,
        keys: &[Key],
        extra: &Map<String, Value>,
        own_turn: bool,
    ) -> Option<(Key, String)> {
        let mut cands: Vec<Key> = keys.to_vec();
        let mut why: Vec<String> = Vec::new();
        // 0. APPLICABILITY FIRST (SPEC §14.1): rows the verb cannot change are
        //    not candidates, so a name that fits one open and one done task is
        //    not ambiguous for "tick off". Used only if it leaves rows; two or
        //    more it leaves go on to the steps below.
        let live: Vec<Key> = self
            .fits(verb, &cands, extra)
            .into_iter()
            .filter_map(|(key, fit)| (fit != Fit::No).then_some(key))
            .collect();
        if !live.is_empty() && live.len() < cands.len() {
            cands = live;
            why.push(format!(
                "only that one is a row {} can change",
                verb.spec().name
            ));
        }
        if cands.len() > 1
            && !matches!(verb, Verb::Reschedule | Verb::Create)
            && let Some((day, text)) = self.said().only_day(verb == Verb::Cancel)
        {
            let on: Vec<Key> = cands
                .iter()
                .filter(|key| {
                    self.world
                        .row(key)
                        .and_then(|row| row.date)
                        .is_some_and(|stamp| stamp.date == day)
                })
                .cloned()
                .collect();
            if !on.is_empty() && on.len() < cands.len() {
                cands = on;
                why.push(format!("only that one is on \"{text}\" ({day})"));
            }
        }
        if cands.len() > 1 {
            let focus = self.focus(own_turn, false);
            let seen: Vec<Key> = cands
                .iter()
                .filter(|key| self.numbers.get(*key).is_some_and(|n| focus.contains(n)))
                .cloned()
                .collect();
            if !seen.is_empty() && seen.len() < cands.len() {
                cands = seen;
                why.push("it is the one this conversation was just on".to_owned());
            }
        }
        if cands.len() == 1 && !why.is_empty() {
            let key = cands.remove(0);
            let n = self.number(&key);
            let named = render::named(&self.world, n, &key);
            let what = format!(
                "note: {} rows fit; used {named} because {}.",
                keys.len(),
                why.join(", then ")
            );
            return Some((key, what));
        }
        None
    }

    /// WHETHER THE VERB CAN CHANGE EACH ROW as it stands (SPEC §14.1): the
    /// verb would leave the row different. `complete` an open task, `restore`
    /// a trashed row, `delete` a live one, `star` an unstarred row, `unstar`
    /// a starred one, and for every other verb the
    /// write's own already-so test: `cancel` an event not cancelled, `add_to`
    /// a row that is not a member, `reopen` a task not open, an `edit` that
    /// changes a field (the pin of a pinned note is no change), `reveal` an item that has the field asked for.
    /// The one exception is `reschedule`: a row already at the time asked is
    /// still a candidate, since the person may be re-confirming it. A call
    /// that cannot be planned at all (a malformed argument) is `Unknown`: the
    /// write reports the error, so such a row is neither kept out nor counted.
    fn fits(&mut self, verb: Verb, keys: &[Key], extra: &Map<String, Value>) -> Vec<(Key, Fit)> {
        let mut out = Vec::new();
        for key in keys {
            let Some(row) = self.world.row(key).cloned() else {
                continue;
            };
            let yes = |applies: bool| if applies { Fit::Yes } else { Fit::No };
            let fit = match verb {
                Verb::Restore => yes(row.trashed),
                Verb::Delete => yes(!row.trashed),
                Verb::Star => yes(!row.starred()),
                Verb::Unstar => yes(row.starred()),
                _ => {
                    // Planning names rows (`named`), which would put them in
                    // the conversation's focus: the filter leaves no trace.
                    let acted = self.acted.clone();
                    let planned = if verb == Verb::Reveal {
                        self.plan_reveal(&row, extra)
                    } else {
                        self.plan(verb, &row, extra)
                    };
                    self.acted = acted;
                    match planned {
                        Ok(Plan::Run { .. }) => Fit::Yes,
                        Ok(Plan::Offer(_)) => Fit::Yes,
                        Ok(Plan::Already(_)) => Fit::No,
                        Err(_) => Fit::Unknown,
                    }
                }
            };
            out.push((key.clone(), fit));
        }
        out
    }

    /// THE ROWS A "WHICH ONE?" OFFERS (SPEC §4.8): of the rows a name fits, the ones the verb can
    /// change as they stand (`fits`), so `unstar` is asked over the starred rows and `complete`
    /// over the open ones, and for `cancel` those that are not over too (an event that has ended
    /// is not what a person calls off). When that leaves none, every row stays and the write
    /// reports what it finds. The count is how many rows it left out.
    pub(crate) fn ask_options(
        &mut self,
        verb: Verb,
        keys: &[Key],
        extra: &Map<String, Value>,
    ) -> (Vec<Key>, usize) {
        let kept: Vec<Key> = self
            .fits(verb, keys, extra)
            .into_iter()
            .filter_map(|(key, fit)| (fit != Fit::No).then_some(key))
            .collect();
        if kept.is_empty() {
            return (keys.to_vec(), 0);
        }
        let left_out = keys.len() - kept.len();
        (kept, left_out)
    }

    fn row_of(&self, key: &Key) -> Result<Row, String> {
        self.world
            .row(key)
            .cloned()
            .ok_or_else(|| "error: that row no longer exists.".to_owned())
    }

    /// `#n "name"` for an observation. A row an observation names is a row
    /// the model may address next (`already:`, `is in the trash`, a refused
    /// write), and one compaction keeps: it joins `acted`.
    fn named(&mut self, key: &Key) -> String {
        let n = self.number(key);
        self.acted.insert(n);
        render::named(&self.world, n, key)
    }

    fn write(
        &mut self,
        verb: Verb,
        targets: &[Key],
        args: &Map<String, Value>,
    ) -> Result<Outcome, String> {
        let mut plans = Vec::new();
        for key in targets {
            let applicable = verb.command(key.0).is_some()
                || (verb == Verb::Reveal && key.0 == Kind::LockerItem)
                || (verb == Verb::Edit && !meta::edit_actions(key.0).is_empty());
            if !applicable {
                let kinds: Vec<&str> = verb.kinds().iter().map(|kind| kind.name()).collect();
                let mut refusal = format!(
                    "error: {} does not apply to {}. {} applies to: {}.",
                    verb.spec().name,
                    key.0.plural(),
                    verb.spec().name,
                    kinds.join(", ")
                );
                // A ROW OF THE RIGHT KIND THE WORDS FIT is a repair, not a decline: the model
                // picked the wrong kind (a document where the verb wants a person)
                let fits = self.did_you_mean(&verb.kinds(), key);
                refusal.push_str(&fits);
                if self.flags.compose && fits.is_empty() {
                    return Ok(self.compose_declined_write(
                        verb,
                        key,
                        &refusal,
                        "does_not_apply",
                        "out_of_scope",
                    ));
                }
                return Err(refusal);
            }
            let row = self.row_of(key)?;
            // A Door-provided occurrence row is not editable here: the current World keeps
            // repeating events as base series rows, and occurrence-level actions are not implemented.
            if row.extra.contains_key("series") {
                let name = self.named(key);
                let refusal = format!(
                    "error: {name} is one occurrence of a repeating event; changing a single occurrence is not possible here. Nothing was done."
                );
                if self.flags.compose {
                    return Ok(self.compose_declined_write(
                        verb,
                        key,
                        &refusal,
                        "occurrence",
                        "out_of_scope",
                    ));
                }
                return Err(refusal);
            }
            if row.trashed && !matches!(verb, Verb::Restore | Verb::Delete) {
                let name = self.named(key);
                let refusal =
                    format!("error: {name} is in the trash; restore it first. Nothing was done.");
                if self.flags.compose {
                    return Ok(self.compose_declined_write(
                        verb,
                        key,
                        &refusal,
                        "trashed_target",
                        "not_found",
                    ));
                }
                return Err(refusal);
            }
            // A SECRET THE PERSON DID NOT ASK FOR (nt15 R1s): after a reveal of this item was
            // refused for a field, no other field of it is revealed in the turn unless the
            // person's words name it
            if verb == Verb::Reveal
                && let Some(guarded) = self.reveal_guard(&row, args)
            {
                return guarded;
            }
            let planned = if verb == Verb::Reveal {
                self.plan_reveal(&row, args)
            } else {
                self.plan(verb, &row, args)
            };
            if verb == Verb::Reveal
                && let Err(refusal) = &planned
            {
                self.note_reveal_refusal(&row, args, refusal);
            }
            let plan = match planned {
                // A ROW FOR A CONTAINER OF ANOTHER KIND (a person into an event): nothing can
                // lift it. The sentence is the runtime's own, `plan_membership`'s.
                Err(refusal)
                    if self.flags.compose
                        && refusal.contains(" goes into a ")
                        && !refusal.contains(" Did you mean ") =>
                {
                    return Ok(self.compose_declined_write(
                        verb,
                        key,
                        &refusal,
                        "wrong_container",
                        "out_of_scope",
                    ));
                }
                other => other?,
            };
            plans.push((key.clone(), plan));
        }
        self.execute(verb, plans, None)
    }

    /// Run planned steps, re-read the world, and echo what changed.
    fn execute(
        &mut self,
        verb: Verb,
        plans: Vec<(Key, Plan)>,
        created: Option<Key>,
    ) -> Result<Outcome, String> {
        let before = self.world.clone();
        let mut already = Vec::new();
        let mut already_keys: Vec<Key> = Vec::new();
        let mut already_lines = Vec::new();
        let mut inverses = Vec::new();
        let not_undoable = Vec::new();
        let notes = Vec::new();
        let mut failure = None;
        let mut touched: Vec<Key> = Vec::new();
        let mut offered: Vec<MemberAction> = Vec::new();
        let mut offered_rows: Vec<Key> = Vec::new();
        for (key, plan) in plans {
            match plan {
                Plan::Already(state) => {
                    let name = self.named(&key);
                    already_lines.push(format!("already: {name} {state}"));
                    already_keys.push(key.clone());
                    already.push(json!({"kind": key.0.name(), "id": key.1, "n": self.numbers.get(&key), "state": state}));
                }
                Plan::Offer(action) => {
                    offered.push(action);
                    offered_rows.push(key);
                }
                Plan::Run { steps, inverse } => {
                    let mut outputs = Vec::new();
                    for step in steps {
                        let ran = self.write_step(&step.act, &step.input)?;
                        if !ran.ok {
                            // NOTHING HAS LANDED YET, so the runtime can end the
                            // turn itself (D-1044-10): an ask when the person can still
                            // act on it (`Session::refusal`).
                            if touched.is_empty()
                                && outputs.is_empty()
                                && let Some(ended) =
                                    self.refusal(verb, &key, (step.act.command, &step.input), &ran)
                            {
                                return Ok(ended);
                            }
                            let name = self.named(&key);
                            let reason = ran.reason.unwrap_or_default();
                            failure = Some(format!(
                                "error: {} {name} was refused: {reason}",
                                verb.spec().name
                            ));
                            break;
                        }
                        outputs.push((step.act.command, ran.output));
                    }
                    if failure.is_some() {
                        break;
                    }
                    touched.push(key.clone());
                    // Some domain actions create a companion row whose ID exists only in the
                    // successful command receipt. Bind that receipt into the one planned
                    // inverse now, in the shared Session path used by Run, Shadow, and Park.
                    // Static planning cannot safely guess a recurring task successor.
                    let mut inverse = inverse;
                    if self.flags.writes != crate::native::park::Writes::Park
                        && let Some((_, output)) = outputs
                            .iter()
                            .find(|(command, _)| *command == "document.edit")
                        && inverse.iter().any(|step| {
                            step.act.command == "document.edit"
                                && step.input.get("body_text").is_some()
                        })
                    {
                        let revision =
                            output.get("rev").and_then(Value::as_i64).ok_or_else(|| {
                                "error: document.edit returned no guarded revision receipt"
                                    .to_owned()
                            })?;
                        let step = inverse
                            .iter_mut()
                            .find(|step| {
                                step.act.command == "document.edit"
                                    && step.input.get("body_text").is_some()
                            })
                            .expect("guarded document inverse was checked");
                        step.input["expected_rev"] = json!(revision);
                    }
                    if let Some((_, output)) = outputs
                        .iter()
                        .find(|(command, _)| *command == "task.complete")
                        && let Some(step) = inverse
                            .iter_mut()
                            .find(|step| step.act.command == "task.reopen")
                        && let Some(next_id) = output.get("next_id").and_then(Value::as_str)
                    {
                        let Some(next_due) = output.get("next_due").and_then(Value::as_str) else {
                            return Err(
                                "error: task.complete returned an incomplete successor receipt"
                                    .to_owned(),
                            );
                        };
                        step.input["next_id"] = json!(next_id);
                        step.input["next_due"] = json!(next_due);
                    }
                    for step in inverse {
                        inverses.push(Inverse {
                            act: step.act,
                            input: step.input,
                            key: key.clone(),
                        });
                    }
                }
            }
        }
        if let Some(created) = &created {
            touched.push(created.clone());
        }
        self.settle()?;
        let diff = self.diff_since(&before);
        let mut lines = Vec::new();
        let mut shown_lines: Vec<(Key, usize, String)> = Vec::new();
        let mut shown_changes: Vec<RowChange> = Vec::new();
        self.mark_acted(&touched);
        self.mark_acted(&already_keys);
        self.mark_acted(&offered_rows);
        for (shown, key) in touched.iter().enumerate() {
            let n = self.number(key);
            self.acted.insert(n);
            if verb != Verb::Reveal && shown < ROW_CAP && !offered_rows.contains(key) {
                let line = self.change_line(verb, &before, key, n);
                shown_lines.push((key.clone(), n, line.clone()));
                shown_changes.extend(self.row_change(verb, &before, key));
                lines.push(line);
            }
        }
        if verb != Verb::Reveal && touched.len() > ROW_CAP {
            // A CONFIRMED BULK WRITE echoes the first `ROW_CAP` rows; the
            // effect lists every one.
            lines.push(format!(
                "… {} more changed (the effect lists every row)",
                touched.len() - ROW_CAP
            ));
        }
        lines.extend(notes.iter().cloned());
        lines.extend(already_lines);
        if let Some(failure) = &failure {
            lines.push(failure.clone());
        }
        if !inverses.is_empty() || !not_undoable.is_empty() {
            self.record(inverses, not_undoable);
        }
        let mut outcome = Outcome::text(lines.join("\n"));
        let diff_json = self.diff_json(&diff);
        outcome.effect.insert("diff".to_owned(), diff_json);
        if !already.is_empty() {
            outcome
                .effect
                .insert("already".to_owned(), Value::Array(already));
        }
        if let Some(failure) = failure {
            outcome.effect.insert("error".to_owned(), json!(failure));
        }
        if let Some(created) = created {
            outcome
                .effect
                .insert("created".to_owned(), self.keys_json(&[created]));
        }
        if !offered.is_empty() {
            // THE TURN ENDS IN THE MEMBER'S CARD (#1135): what was offered, never a value.
            outcome.effect.insert(
                "member_actions".to_owned(),
                Value::Array(
                    offered
                        .iter()
                        .map(crate::native::member::MemberAction::to_json)
                        .collect(),
                ),
            );
            outcome.ends_turn = true;
        }
        let more = if verb == Verb::Reveal {
            0
        } else {
            touched.len().saturating_sub(ROW_CAP)
        };
        self.park_call(verb, shown_lines, shown_changes, more);
        Ok(outcome)
    }

    fn record(&mut self, inverses: Vec<Inverse>, not_undoable: Vec<String>) {
        match self.writes.last_mut() {
            Some((turn, list, notes)) if *turn == self.turn => {
                list.extend(inverses);
                notes.extend(not_undoable);
            }
            _ => self.writes.push((self.turn, inverses, not_undoable)),
        }
    }

    /// What changed since `before`.
    pub(crate) fn diff_since(&self, before: &World) -> Diff {
        diff(before, &self.world)
    }

    /// `created: #31 task "Call plumber" · …` / `completed: #12 … · status open → completed`.
    pub(crate) fn change_line(
        &mut self,
        verb: Verb,
        before: &World,
        key: &Key,
        n: usize,
    ) -> String {
        let after = self.world.row(key).cloned();
        let old = before.row(key).cloned();
        let today = self.today();
        match (&old, &after) {
            (None, Some(row)) => format!("created: {}", render::row_line(n, None, row, today)),
            (Some(row), None) => format!("{}: {} (gone)", verb.spec().done, render::short(n, row)),
            (Some(old), Some(new)) => {
                let mut parts = row_changes(old, new, today)
                    .into_iter()
                    .map(|moved| moved.text)
                    .collect::<Vec<_>>();
                for edge in edge_changes(before, &self.world, key) {
                    let (added, other) = edge;
                    let m = self.number(&other);
                    let name = render::named(&self.world, m, &other);
                    parts.push(if added {
                        format!("now in {name}")
                    } else {
                        format!("no longer in {name}")
                    });
                }
                if let Some(names) = self.sealed_moves.get(&key.1) {
                    for name in names {
                        let line = format!("{name} changed (sealed)");
                        if !parts.contains(&line) {
                            parts.push(line);
                        }
                    }
                }
                // a restore shows the text of the row it brings back (nt15 R2a)
                if verb == Verb::Restore {
                    parts.extend(render::text_facts(new));
                }
                let mut line = format!("{}: {}", verb.spec().done, render::short(n, new));
                if parts.is_empty() {
                    line.push_str(" · no field changed");
                } else {
                    for part in parts {
                        line.push_str(" · ");
                        line.push_str(&part);
                    }
                }
                line
            }
            (None, None) => format!("#{n}"),
        }
    }

    /// The facts behind [`Self::change_line`]: the row's kind and title, the fields that moved
    /// (or its starting values, when the call created it) and the links it gained or lost. What a
    /// confirm card says in words; `None` for a row the world does not hold.
    pub(crate) fn row_change(&self, verb: Verb, before: &World, key: &Key) -> Option<RowChange> {
        let today = self.today();
        let new = self.world.row(key);
        let old = before.row(key);
        // THE ROW AS THE MEMBER KNEW IT: a rename is "Change person \"Ray\": name \"Ray\" → …"
        let (row, created) = match (old, new) {
            (None, Some(row)) => (row, true),
            (Some(row), _) => (row, false),
            (None, None) => return None,
        };
        let date_label = row.kind.spec().date.map_or("date", |date| date.label);
        let fields: Vec<FieldChange> = match (old, new) {
            (Some(old), Some(new)) => row_changes(old, new, today)
                .into_iter()
                .filter(|moved| moved.from.is_some() || moved.to.is_some())
                .map(|moved| FieldChange {
                    field: if moved.field == "date" {
                        date_label.to_owned()
                    } else {
                        moved.field
                    },
                    from: moved.from,
                    to: moved.to,
                })
                .collect(),
            (None, Some(new)) => {
                let mut starting: Vec<FieldChange> = new
                    .date
                    .map(|stamp| FieldChange {
                        field: date_label.to_owned(),
                        from: None,
                        to: Some(render::card_when(stamp, today)),
                    })
                    .into_iter()
                    .collect();
                // a flag that starts off (`starred no`) says nothing the row's being new does not
                starting.extend(new.kind.spec().fields.iter().filter_map(|field| {
                    new.field(field.name)
                        .filter(|value| **value != Val::Bool(false))
                        .map(|value| FieldChange {
                            field: field.name.to_owned(),
                            from: None,
                            to: Some(value.show(Some(field))),
                        })
                }));
                starting
            }
            _ => Vec::new(),
        };
        let links = match (old, new) {
            (Some(_), Some(_)) => edge_changes(before, &self.world, key)
                .into_iter()
                .filter_map(|(added, other)| {
                    let other = self.world.row(&other).or_else(|| before.row(&other))?;
                    Some(LinkChange {
                        added,
                        kind: other.kind.name(),
                        title: other.name.clone(),
                    })
                })
                .collect(),
            _ => Vec::new(),
        };
        Some(RowChange {
            verb: verb.spec().name,
            kind: row.kind.name(),
            title: row.name.clone(),
            created,
            fields,
            links,
            date_label,
        })
    }

    pub(crate) fn diff_json(&mut self, diff: &Diff) -> Value {
        let rows: Vec<Value> = diff
            .rows
            .iter()
            .map(|(key, change, fields)| {
                json!({
                    "kind": key.0.name(),
                    "id": key.1,
                    "n": self.numbers.get(key),
                    "change": change,
                    "fields": fields,
                })
            })
            .collect();
        let links: Vec<Value> = diff
            .links
            .iter()
            .map(|(added, from, to)| {
                json!({
                    "change": if *added { "added" } else { "removed" },
                    "from": {"kind": from.0.name(), "id": from.1},
                    "to": {"kind": to.0.name(), "id": to.1},
                })
            })
            .collect();
        json!({"rows": rows, "links": links})
    }

    /// Plan one verb on one row.
    fn plan(&mut self, verb: Verb, row: &Row, args: &Map<String, Value>) -> Result<Plan, String> {
        if verb == Verb::Reveal {
            return self.plan_reveal(row, args);
        }
        if verb == Verb::Edit {
            return self.plan_edit(row, args);
        }
        let kind = row.kind;
        let id = row.id.clone();
        // THE ONE LOOKUP: the manifest action chat runs for this verb on this kind
        let action = verb
            .action(kind)
            .ok_or_else(|| not_applicable(verb, kind))?;
        let target = || json!({ action.id_param: id.clone() });
        let check_args = |allowed: &[&str]| -> Result<(), String> {
            for key in args.keys() {
                if !allowed.contains(&key.as_str()) {
                    return Err(format!(
                        "error: {} takes {}; not \"{key}\".",
                        verb.spec().name,
                        if allowed.is_empty() {
                            "no args".to_owned()
                        } else {
                            format!("args {}", allowed.join(", "))
                        }
                    ));
                }
            }
            Ok(())
        };
        let run = |steps: Vec<Step>, inverse: Vec<Step>| Plan::Run { steps, inverse };
        Ok(match verb {
            Verb::Complete | Verb::Reopen => {
                check_args(&[])?;
                let old = match row.field("status") {
                    Some(Val::Enum(s)) => *s,
                    _ => "open",
                };
                let want = if verb == Verb::Complete {
                    "completed"
                } else {
                    "open"
                };
                if old == want {
                    let when = row
                        .field("completed")
                        .map(|value| format!(" ({})", value.show(None)))
                        .unwrap_or_default();
                    return Ok(Plan::Already(format!("is {want}{when}")));
                }
                let back_verb = match old {
                    "completed" => Verb::Complete,
                    "cancelled" => Verb::Cancel,
                    _ => Verb::Reopen,
                };
                let back = back_verb.action(Kind::Task).unwrap_or(action);
                run(
                    vec![Step::of(action, target())],
                    vec![Step::of(back, json!({ back.id_param: id }))],
                )
            }
            Verb::Cancel => {
                check_args(&[])?;
                if row.field("status") == Some(&Val::Enum("cancelled")) {
                    return Ok(Plan::Already("is cancelled".to_owned()));
                }
                match kind {
                    Kind::Event => {
                        let old = Kind::Event
                            .spec()
                            .field("status")
                            .and_then(|field| {
                                row.field("status").and_then(|value| match value {
                                    Val::Enum(model) => field.vault_value(model),
                                    _ => None,
                                })
                            })
                            .unwrap_or("confirmed");
                        let edit = Verb::Edit
                            .action(Kind::Event)
                            .ok_or_else(|| not_applicable(Verb::Edit, Kind::Event))?;
                        run(
                            vec![Step::of(action, target())],
                            vec![Step::of(
                                edit,
                                input_of(edit, &id, &[("status", json!(old))]),
                            )],
                        )
                    }
                    Kind::Task => {
                        let old = match row.field("status") {
                            Some(Val::Enum("completed")) => Verb::Complete,
                            _ => Verb::Reopen,
                        };
                        let back = old.action(Kind::Task).unwrap_or(action);
                        run(
                            vec![Step::of(action, target())],
                            vec![Step::of(back, json!({ back.id_param: id }))],
                        )
                    }
                    _ => return Err(not_applicable(verb, kind)),
                }
            }
            Verb::Delete | Verb::Restore => {
                check_args(&[])?;
                if verb == Verb::Delete && row.trashed {
                    return Ok(Plan::Already("is in the trash".to_owned()));
                }
                if verb == Verb::Restore && !row.trashed {
                    return Ok(Plan::Already("is not in the trash".to_owned()));
                }
                let back = action.inverse.ok_or_else(|| not_applicable(verb, kind))?;
                let input = if verb == Verb::Delete && kind == Kind::Rule {
                    rule_add_input(row).ok_or_else(|| {
                        "error: the stored rule cannot be restored from its current projection."
                            .to_owned()
                    })?
                } else {
                    json!({ back.id_param: id })
                };
                run(
                    vec![Step::of(action, target())],
                    vec![Step {
                        act: back.call(),
                        input,
                    }],
                )
            }
            Verb::Star | Verb::Unstar => {
                check_args(&[])?;
                let want = verb == Verb::Star;
                if row.starred() == want {
                    return Ok(Plan::Already(
                        if want { "is starred" } else { "is not starred" }.to_owned(),
                    ));
                }
                let back = action.inverse.ok_or_else(|| not_applicable(verb, kind))?;
                let input = json!({"id": id, "flag": verb.spec().flag.unwrap_or("starred")});
                run(
                    vec![Step::of(action, input.clone())],
                    vec![Step {
                        act: back.call(),
                        input,
                    }],
                )
            }
            Verb::AddTo | Verb::RemoveFrom => self.plan_membership(verb, row, args)?,
            Verb::Tag | Verb::Untag | Verb::Archive | Verb::Unarchive => {
                self.plan_catalog(verb, row, args, action)?
            }
            Verb::Log => {
                if kind == Kind::Person {
                    check_args(&["kind"])?;
                    let raw = args
                        .get("kind")
                        .map(text_of)
                        .unwrap_or_default()
                        .trim()
                        .to_lowercase();
                    if !meta::LOG_KINDS.contains(&raw.as_str()) {
                        return Err(format!(
                            "error: log takes kind: {}.",
                            meta::LOG_KINDS.join(" · ")
                        ));
                    }
                    let touch_kind = match raw.as_str() {
                        "visit" | "coffee" => "met-up",
                        other => other,
                    };
                    let touch_id = self.door.mint_id();
                    let back = action.inverse.ok_or_else(|| not_applicable(verb, kind))?;
                    run(
                        vec![Step::of(
                            action,
                            json!({"id": touch_id, "people": [id], "kind": touch_kind}),
                        )],
                        vec![Step {
                            act: back.call(),
                            input: json!({ back.id_param: touch_id }),
                        }],
                    )
                } else {
                    return Err(not_applicable(verb, kind));
                }
            }
            Verb::Link => {
                check_args(&["to"])?;
                let Some(val) = args.get("to") else {
                    return Err("error: link needs to: #n.".to_owned());
                };
                let targets = self.resolve_rows(val)?;
                let [other] = targets.as_slice() else {
                    return Err("error: to is exactly one #n.".to_owned());
                };
                if other.1 == id {
                    return Err("error: an item cannot link to itself.".to_owned());
                }
                let (a, b) = if id < other.1 {
                    (id.clone(), other.1.clone())
                } else {
                    (other.1.clone(), id.clone())
                };
                let input = json!({"a": a, "b": b});
                let back = action.inverse.ok_or_else(|| not_applicable(verb, kind))?;
                run(
                    vec![Step::of(action, input.clone())],
                    vec![Step {
                        act: back.call(),
                        input,
                    }],
                )
            }
            Verb::Unlink => {
                if kind == Kind::Transaction {
                    check_args(&[])?;
                    let Some(Val::Text(other)) = row.field("transfer") else {
                        return Ok(Plan::Already("is not a transfer".to_owned()));
                    };
                    let other = other.clone();
                    let unlink_act =
                        meta::lookup(Verb::Unlink, Kind::Transaction, Some("transfer"))
                            .unwrap_or(action);
                    run(
                        vec![Step::of(unlink_act, json!({"id": id}))],
                        vec![Step {
                            act: Call::bare("txn.link_transfer"),
                            input: json!({"id": id, "other_id": other}),
                        }],
                    )
                } else {
                    check_args(&["from", "to"])?;
                    let Some(val) = args.get("from").or_else(|| args.get("to")) else {
                        return Err("error: unlink needs from: #n.".to_owned());
                    };
                    let targets = self.resolve_rows(val)?;
                    let [other] = targets.as_slice() else {
                        return Err("error: unlink takes exactly one #n.".to_owned());
                    };
                    let (a, b) = if id < other.1 {
                        (id.clone(), other.1.clone())
                    } else {
                        (other.1.clone(), id.clone())
                    };
                    let input = json!({"a": a, "b": b});
                    let back = action.inverse.ok_or_else(|| not_applicable(verb, kind))?;
                    run(
                        vec![Step::of(action, input.clone())],
                        vec![Step {
                            act: back.call(),
                            input,
                        }],
                    )
                }
            }
            Verb::Categorize => {
                check_args(&["category"])?;
                let raw = args
                    .get("category")
                    .map(text_of)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "error: categorize needs category: <text>.".to_owned())?;
                let cat_id = live_category_id(&self.world, &raw)?;
                let inverse = transaction_categorize_inverse(row)?;
                run(
                    vec![Step::of(
                        action,
                        json!({"ids": [id], "category_id": cat_id}),
                    )],
                    vec![inverse],
                )
            }
            Verb::Respond => {
                check_args(&["answer"])?;
                let raw = args
                    .get("answer")
                    .map(text_of)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| matches!(s.as_str(), "accepted" | "declined" | "tentative"))
                    .ok_or_else(|| {
                        "error: respond takes answer: accepted | declined | tentative.".to_owned()
                    })?;
                run(
                    vec![Step::of(
                        action,
                        json!({"id": id, "person_id": self.world.me, "status": raw}),
                    )],
                    Vec::new(),
                )
            }
            Verb::Reschedule => self.plan_reschedule(row, args)?,
            Verb::Edit => self.plan_edit(row, args)?,
            Verb::Create | Verb::Undo => unreachable!("handled by the caller"),
            Verb::Reveal
            | Verb::Merge
            | Verb::Purge
            | Verb::Import
            | Verb::Duplicate
            | Verb::Attach
            | Verb::Detach
            | Verb::Apply => return Err(not_applicable(verb, kind)),
        })
    }

    /// Offer an existing sealed Locker field to the member. This only carries the item and the
    /// closed column name; it never reads or returns plaintext to the assistant.
    fn plan_reveal(&self, row: &Row, args: &Map<String, Value>) -> Result<Plan, String> {
        if row.kind != Kind::LockerItem {
            return Err("error: reveal applies only to a Locker item.".to_owned());
        }
        for key in args.keys() {
            if key != "field" {
                return Err(format!("error: reveal takes field, not {key:?}."));
            }
        }
        let asked_storage = arg_str(args, "field");
        let asked = asked_storage
            .as_deref()
            .map(str::trim)
            .filter(|field| !field.is_empty())
            .ok_or_else(|| {
                "error: reveal needs field: password | code | card_number | cvv | content."
                    .to_owned()
            })?;
        let is_note = row.field("type") == Some(&Val::Enum("note"));
        let lookup = if is_note && asked.eq_ignore_ascii_case("notes") {
            "content"
        } else {
            meta::reveal_synonym(asked).unwrap_or(asked)
        };
        let held = Self::held_secrets(row);
        let column = meta::REVEAL_FIELDS.iter().find_map(|(name, column)| {
            (*name == lookup && row.extra.contains_key(*column)).then_some(*column)
        });
        let Some(column) = column else {
            let available = held
                .iter()
                .map(|field| {
                    if is_note && *field == "content" {
                        "notes"
                    } else {
                        *field
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("error: reveal takes field: one of {available}."));
        };
        Ok(Plan::Offer(MemberAction {
            kind: ActionKind::Reveal,
            item_id: row.id.clone(),
            column: column.to_owned(),
        }))
    }

    fn plan_membership(
        &mut self,
        verb: Verb,
        row: &Row,
        args: &Map<String, Value>,
    ) -> Result<Plan, String> {
        let slot = if verb == Verb::AddTo { "to" } else { "from" };
        for key in args.keys() {
            if key != slot {
                return Err(format!(
                    "error: {} takes {slot}: #n, not \"{key}\".",
                    verb.spec().name
                ));
            }
        }
        let expected = container_of(row.kind).ok_or_else(|| not_applicable(verb, row.kind))?;
        let containers = match args.get(slot) {
            Some(value) => self.resolve_rows(value)?,
            None if verb == Verb::RemoveFrom && self.flags.normalize => {
                let inside = self
                    .world
                    .neighbours(&row.key())
                    .remove(&expected)
                    .unwrap_or_default();
                let [only] = inside.as_slice() else {
                    return Err(format!("error: {} needs {slot}: #n.", verb.spec().name));
                };
                vec![only.clone()]
            }
            None => return Err(format!("error: {} needs {slot}: #n.", verb.spec().name)),
        };
        let [container] = containers.as_slice() else {
            return Err(format!("error: {slot} is exactly one #n."));
        };
        if container.0 != expected {
            let fits = self.did_you_mean(&[expected], container);
            return Err(format!(
                "error: a {} goes into a {}, and {} is a {}.{fits}",
                row.kind.name(),
                expected.name(),
                self.named(container),
                container.0.name()
            ));
        }
        if row.kind == Kind::Person
            && self
                .world
                .rows
                .get(container)
                .and_then(|list| list.extra.get("container_kind"))
                .is_none_or(|kind| kind != "list")
        {
            return Err(format!(
                "error: {} is not a People list.",
                self.named(container)
            ));
        }
        if row.kind == Kind::Task
            && self
                .world
                .rows
                .get(container)
                .and_then(|list| list.extra.get("container_kind"))
                .is_none_or(|kind| kind != "task_list")
        {
            return Err(format!(
                "error: {} is not a task list.",
                self.named(container)
            ));
        }
        let key = row.key();
        let inside = self.world.linked(&key, container);
        let name = self.named(container);
        let id = row.id.clone();
        if row.kind == Kind::Person {
            if verb != Verb::AddTo {
                return Err(not_applicable(verb, row.kind));
            }
            let parents = self
                .world
                .neighbours(&key)
                .remove(&expected)
                .unwrap_or_default();
            if parents.len() > 1 {
                return Err(format!(
                    "error: {} is linked to more than one People list; refusing an ambiguous move.",
                    row.name
                ));
            }
            if inside {
                return Ok(Plan::Already(format!("is already in {name}")));
            }
            let previous = parents.first().map(|parent| parent.1.clone());
            return Ok(Plan::Run {
                steps: vec![Step {
                    act: Call::bare("person.move"),
                    input: json!({"id": id, "list_id": container.1}),
                }],
                inverse: vec![Step {
                    act: Call::bare("person.move"),
                    input: json!({"id": id, "list_id": previous}),
                }],
            });
        }
        if verb == Verb::AddTo && inside {
            return Ok(Plan::Already(format!("is already in {name}")));
        }
        if verb == Verb::RemoveFrom && !inside {
            return Ok(Plan::Already(format!("is not in {name}")));
        }
        let id = row.id.clone();
        if row.kind == Kind::Photo {
            let add = Verb::AddTo
                .action(Kind::Photo)
                .ok_or_else(|| not_applicable(Verb::AddTo, Kind::Photo))?;
            let rem = Verb::RemoveFrom
                .action(Kind::Photo)
                .ok_or_else(|| not_applicable(Verb::RemoveFrom, Kind::Photo))?;
            let input = json!({"from": container.1, "rel": "contains", "to": id});
            return Ok(if verb == Verb::AddTo {
                Plan::Run {
                    steps: vec![Step::of(add, input.clone())],
                    inverse: vec![Step::of(rem, input)],
                }
            } else {
                Plan::Run {
                    steps: vec![Step::of(rem, input.clone())],
                    inverse: vec![Step::of(add, input)],
                }
            });
        }
        let current = self
            .world
            .neighbours(&key)
            .get(&expected)
            .and_then(|keys| keys.first().cloned());
        let to = if verb == Verb::AddTo {
            Some(container.1.clone())
        } else {
            None
        };
        let move_call = Call::bare("entity.move");
        Ok(Plan::Run {
            steps: vec![Step {
                act: move_call,
                input: json!({"id": id, "parent": to}),
            }],
            inverse: vec![Step {
                act: move_call,
                input: json!({"id": id, "parent": current.map(|c| c.1)}),
            }],
        })
    }

    fn plan_reschedule(&mut self, row: &Row, args: &Map<String, Value>) -> Result<Plan, String> {
        for key in args.keys() {
            if key != "to" {
                return Err(format!(
                    "error: reschedule takes to: <date>, not \"{key}\"."
                ));
            }
        }
        let raw = args
            .get("to")
            .ok_or_else(|| "error: reschedule needs to: <date expression>.".to_owned())?;
        let expr = dates::parse(&dates::lenient(raw).0)?;
        let resolved = dates::evaluate(&expr, self.now, row.date)?;
        if row.kind == Kind::Event
            && row
                .extra
                .get("rrule")
                .is_some_and(|rule| !rule.trim().is_empty())
        {
            return Err(format!(
                "error: {} repeats. Choose its date in Calendar to change timing; nothing was changed.",
                row.name
            ));
        }
        match row.kind {
            Kind::Task => {
                let point = resolved.point().ok_or_else(|| {
                    format!(
                        "error: a task is due at one day or instant; {} is a range.",
                        resolved.echo()
                    )
                })?;
                if row.date == Some(point) {
                    return Ok(Plan::Already(format!("is already due {}", point.show())));
                }
                let action = Verb::Reschedule
                    .action(Kind::Task)
                    .ok_or_else(|| not_applicable(Verb::Reschedule, Kind::Task))?;
                let spell = |s: Stamp| match s.time {
                    Some(t) => format!("{}T{}", s.date, dates::clock(t)),
                    None => s.date.to_string(),
                };
                let (due, zone) = match resolved {
                    dates::Resolved::Days { from, to } if from == to => {
                        task_day_reschedule(row, from)?.unwrap_or((from.to_string(), None))
                    }
                    _ => (spell(point), None),
                };
                let forward = json!({"id": row.id, "due": due, "zone": zone});
                let old_due = row.extra.get("due_raw").cloned();
                let old_zone = row.extra.get("due_zone").cloned();
                Ok(Plan::Run {
                    steps: vec![Step::of(action, forward)],
                    inverse: vec![Step::of(
                        action,
                        json!({"id": row.id, "due": old_due, "zone": old_zone}),
                    )],
                })
            }
            Kind::Event => {
                let edit = Verb::Edit
                    .action(Kind::Event)
                    .ok_or_else(|| not_applicable(Verb::Edit, Kind::Event))?;
                let spell = |at: jiff::civil::DateTime| {
                    format!("{}T{}", at.date(), dates::clock(at.time()))
                };
                let zone = row.extra.get("zone").cloned();
                let old_timing = row.extra.get("timing").map(String::as_str).unwrap_or(
                    if row.date.is_some_and(|stamp| stamp.time.is_some()) {
                        "floating"
                    } else {
                        "all-day"
                    },
                );
                let (starts, ends, timing, update_zone) = match resolved {
                    dates::Resolved::Between { from, to } => {
                        (spell(from), spell(to), "floating", None)
                    }
                    dates::Resolved::At(at) => {
                        let mins = match row.field("duration") {
                            Some(Val::Num(m)) if *m > 0 => *m,
                            _ => 60,
                        };
                        let end = at
                            .checked_add(jiff::Span::new().minutes(mins))
                            .unwrap_or(at);
                        (spell(at), spell(end), "floating", None)
                    }
                    dates::Resolved::Days { from, to } => {
                        if from == to
                            && let Some(moved) = event_day_reschedule(row, from)?
                        {
                            (moved.starts, moved.ends, moved.timing, moved.zone)
                        } else {
                            (from.to_string(), to.to_string(), "all-day", None)
                        }
                    }
                };
                let mut inv = Vec::new();
                if let Some(old_start) = row.date {
                    let (old_s, old_e) = if let (Some(start), Some(end)) =
                        (row.extra.get("starts_raw"), row.extra.get("ends_raw"))
                    {
                        (start.clone(), end.clone())
                    } else if old_timing == "all-day" || old_start.time.is_none() {
                        (old_start.date.to_string(), old_start.date.to_string())
                    } else {
                        let mins = match row.field("duration") {
                            Some(Val::Num(m)) if *m > 0 => *m,
                            _ => 60,
                        };
                        let oe = old_start
                            .at()
                            .checked_add(jiff::Span::new().minutes(mins))
                            .unwrap_or_else(|_| old_start.at());
                        (spell(old_start.at()), spell(oe))
                    };
                    inv.push(Step::of(
                        edit,
                        json!({"id": row.id, "starts": old_s, "ends": old_e, "timing": old_timing, "zone": zone}),
                    ));
                }
                let mut change =
                    json!({"id": row.id, "starts": starts, "ends": ends, "timing": timing});
                if let Some(zone) = update_zone {
                    change["zone"] = json!(zone);
                }
                Ok(Plan::Run {
                    steps: vec![Step::of(edit, change)],
                    inverse: inv,
                })
            }
            other => Err(not_applicable(Verb::Reschedule, other)),
        }
    }

    fn plan_edit(&mut self, row: &Row, args: &Map<String, Value>) -> Result<Plan, String> {
        if args.is_empty() {
            return Err("error: edit needs at least one field: value.".to_owned());
        }
        if row.kind == Kind::Event
            && row
                .extra
                .get("rrule")
                .is_some_and(|rule| !rule.trim().is_empty())
            && Verb::Edit.action(Kind::Event).is_some_and(|action| {
                args.keys().any(|key| {
                    let base = key.strip_suffix('+').unwrap_or(key).trim();
                    action.property_named(base).is_some_and(|property| {
                        matches!(property, "starts" | "ends" | "timing" | "zone")
                    })
                })
            })
        {
            return Err(format!(
                "error: {} repeats. Choose its date in Calendar to change timing; nothing was changed.",
                row.name
            ));
        }
        let kind = row.kind;
        let id = row.id.clone();
        if kind == Kind::Document && args.contains_key("expected_rev") {
            return Err(
                "error: expected_rev is supplied by the document editor, not spoken.".to_owned(),
            );
        }
        let staged_document_body = self
            .park
            .steps
            .iter()
            .rev()
            .find(|step| {
                step.act.command == "document.edit"
                    && step.input.get("id").and_then(Value::as_str) == Some(id.as_str())
                    && step
                        .input
                        .get("body_text")
                        .and_then(Value::as_str)
                        .is_some()
            })
            .and_then(|step| step.input.get("body_text").and_then(Value::as_str))
            .map(str::to_owned);
        let document_detail = if kind == Kind::Document
            && args.keys().any(|key| {
                matches!(
                    key.strip_suffix('+').unwrap_or(key).trim(),
                    "body_text" | "text"
                )
            }) {
            let detail = self
                .door
                .document_detail(&id)?
                .filter(|detail| detail.id == id)
                .ok_or_else(|| {
                    "error: the document detail is unavailable; nothing was changed.".to_owned()
                })?;
            let document_key = (Kind::Document, id.clone());
            let expected_title = self
                .park
                .before
                .as_ref()
                .and_then(|before| before.rows.get(&document_key))
                .map_or(row.name.as_str(), |before| before.name.as_str());
            if detail.title != expected_title {
                return Err(
                    "error: the document title changed since it was shown; nothing was changed."
                        .to_owned(),
                );
            }
            if !centraid_vault::blob::base_media_type(&detail.media_type).starts_with("text/")
                || detail.body_text.as_ref().is_none_or(|body| {
                    centraid_vault::blob::content_digest(body.as_bytes()) != detail.blob
                })
            {
                return Err(
                    "error: this document has no readable text body; nothing was changed."
                        .to_owned(),
                );
            }
            if detail.size < 0
                || usize::try_from(detail.size)
                    .ok()
                    .is_none_or(|size| size > centraid_vault::commands::note::BODY_BUDGET_BYTES)
                || detail.body_text.as_ref().is_some_and(|body| {
                    body.len() > centraid_vault::commands::note::BODY_BUDGET_BYTES
                })
            {
                return Err("error: the existing document body exceeds the safe Undo bound; nothing was changed.".to_owned());
            }
            Some(detail)
        } else {
            None
        };
        let mut steps = Vec::new();
        let mut inverse = Vec::new();
        let mut main_fields: Vec<(&str, Value)> = Vec::new();
        let mut account_opening_minor = None;
        let mut account_opening_on = None;
        for (key, value) in args {
            let (base, append) = match key.strip_suffix('+') {
                Some(b) => (b.trim(), true),
                None => (key.as_str(), false),
            };
            if base == "pinned" && kind == Kind::Note {
                let on = whr::parse_bool(&text_of(value).to_lowercase())
                    .ok_or_else(|| "error: pinned takes yes or no.".to_owned())?;
                let cmd = if on { "flag.set" } else { "flag.clear" };
                let inv = if on { "flag.clear" } else { "flag.set" };
                let input = json!({"id": id, "flag": "pinned"});
                steps.push(Step {
                    act: Call::bare(cmd),
                    input: input.clone(),
                });
                inverse.push(Step {
                    act: Call::bare(inv),
                    input,
                });
                continue;
            }
            let mut text_val = edit_text_value(row, base, append, value)?;
            let document_body = kind == Kind::Document
                && meta::edit_action(kind, base)
                    .is_some_and(|action| action.property_named(base) == Some("body_text"));
            if document_body {
                let detail = document_detail.as_ref().ok_or_else(|| {
                    "error: the document body could not be read safely; nothing was changed."
                        .to_owned()
                })?;
                let old_body = staged_document_body
                    .as_deref()
                    .or(detail.body_text.as_deref());
                if append {
                    let old = old_body.unwrap_or_default();
                    let added = text_val;
                    text_val = if old.is_empty() {
                        added
                    } else {
                        format!("{old}\n{added}")
                    };
                }
                if text_val.len() > centraid_vault::commands::note::BODY_BUDGET_BYTES {
                    return Err(
                        "error: document words are over the in-place text budget.".to_owned()
                    );
                }
                if old_body != Some(text_val.as_str()) {
                    main_fields.push(("body_text", json!(text_val)));
                }
                continue;
            }
            match (kind, base) {
                (Kind::Account, "opening") => {
                    if append {
                        return Err("error: an opening balance cannot be appended.".to_owned());
                    }
                    let currency = match row.field("opening") {
                        Some(Val::Money(_, currency)) => currency,
                        _ => {
                            return Err(
                                "error: account opening currency is unavailable.".to_owned()
                            );
                        }
                    };
                    account_opening_minor =
                        Some(parse_minor_units(&text_val, currency).ok_or_else(|| {
                            "error: opening is a valid amount in this account's currency."
                                .to_owned()
                        })?);
                    // Editing the opening amount without its date clears the date. A nonzero
                    // amount therefore needs the caller to state `opening_on` in the same edit.
                    account_opening_on = Some(None);
                }
                (Kind::Account, "opening_on") => {
                    if append {
                        return Err("error: an opening day cannot be appended.".to_owned());
                    }
                    let day = text_val.trim();
                    if !day.is_empty()
                        && crate::native::dates::Stamp::parse(day)
                            .is_none_or(|stamp| stamp.time.is_some())
                    {
                        return Err("error: opening_on is a civil date.".to_owned());
                    }
                    account_opening_on = Some((!day.is_empty()).then(|| day.to_owned()));
                }
                (_, "name" | "title") => {
                    if let Some(action) = Verb::Edit.action(kind)
                        && action.property_named("name").is_some()
                    {
                        main_fields.push(("name", json!(text_val)));
                    } else {
                        steps.push(Step {
                            act: Call::bare("entity.retitle"),
                            input: json!({"id": id, "title": text_val}),
                        });
                        inverse.push(Step {
                            act: Call::bare("entity.retitle"),
                            input: json!({"id": id, "title": row.name}),
                        });
                    }
                }
                (Kind::Person, "cadence") => {
                    let days: i64 = text_val
                        .trim()
                        .parse()
                        .map_err(|_| "error: cadence is a number of days.".to_owned())?;
                    main_fields.push(("cadence_days", json!(days)));
                }
                (Kind::Task, "priority") => {
                    let prio: i64 = text_val
                        .trim()
                        .parse()
                        .map_err(|_| "error: priority is a number from 0 to 9.".to_owned())?;
                    main_fields.push(("priority", json!(prio.clamp(0, 9))));
                }
                (Kind::Transaction, "amount") => {
                    let currency = match row.field("amount") {
                        Some(Val::Money(_, currency)) => currency,
                        _ => &self.world.currency,
                    };
                    let amount_minor = create_money_minor(Some(&text_val), currency)?;
                    main_fields.push(("amount_minor", json!(amount_minor)));
                }
                (Kind::Transaction, "date") => {
                    let value = Value::String(text_val.clone());
                    let expr = dates::parse(&dates::lenient(&value).0)?;
                    let resolved = dates::evaluate(&expr, self.now, None)?;
                    let Some(day) = resolved.point().map(|point| point.date) else {
                        return Err("error: a transaction date is one day, not a range.".to_owned());
                    };
                    main_fields.push(("posted_on", json!(day.to_string())));
                }
                (Kind::Transaction, "account") => {
                    let account_id = live_account_id(&self.world, Some(&text_val))?;
                    main_fields.push(("account_id", json!(account_id)));
                }
                (Kind::Transaction, "status") => {
                    let status = whr::enum_value(Kind::Transaction, "status", &text_val)?;
                    main_fields.push(("status", json!(status)));
                }
                (Kind::Rule, "category") => {
                    main_fields.push((
                        "category_id",
                        json!(live_rule_category(&self.world, Some(text_val.as_str()))?),
                    ));
                }
                (Kind::Rule, "position") => {
                    let position = text_val
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|position| position.is_finite())
                        .ok_or_else(|| "error: rule position is a finite number.".to_owned())?;
                    main_fields.push(("position", json!(position)));
                }
                (Kind::Person, "role" | "nickname" | "met")
                | (Kind::Task, "description")
                | (Kind::Event, "description")
                | (Kind::Note, "body") => {
                    main_fields.push((base, json!(text_val)));
                }
                (Kind::Event, "duration") => {
                    let mins: i64 = text_val
                        .trim()
                        .parse()
                        .map_err(|_| "error: duration is a number of minutes.".to_owned())?;
                    if let Some(start) = row.date
                        && start.time.is_some()
                    {
                        let end = start
                            .at()
                            .checked_add(jiff::Span::new().minutes(mins.max(1)))
                            .unwrap_or_else(|_| start.at());
                        let end_str = format!("{}T{}", end.date(), dates::clock(end.time()));
                        main_fields.push(("ends", json!(end_str)));
                    }
                }
                (Kind::Workout, "moving" | "distance" | "energy" | "heart_rate" | "climb") => {
                    let num: f64 = text_val
                        .trim()
                        .parse()
                        .map_err(|_| format!("error: {base} is a number."))?;
                    let prop = match base {
                        "moving" => "moving_s",
                        "distance" => "distance_m",
                        "energy" => "energy_kcal",
                        "heart_rate" => "heart_bpm",
                        "climb" => "climb_m",
                        _ => base,
                    };
                    if matches!(prop, "moving_s" | "heart_bpm") {
                        main_fields.push((prop, json!(num.round() as i64)));
                    } else {
                        main_fields.push((prop, json!(num)));
                    }
                }
                (Kind::Budget, "amount" | "carry") => {
                    let (cat_id, month) = id
                        .rsplit_once(':')
                        .ok_or_else(|| "error: budget id has no month.".to_owned())?;
                    let old_minor = match row.field("amount") {
                        Some(Val::Money(m, _)) => *m,
                        _ => 0,
                    };
                    let old_carry = matches!(row.field("carry"), Some(Val::Bool(true)));
                    if base == "amount" {
                        let amount_minor = parse_minor_units(&text_val, &self.world.currency)
                            .ok_or_else(|| {
                                "error: amount is a valid currency amount.".to_owned()
                            })?;
                        let input = json!({
                            "category_id": cat_id,
                            "month": month,
                            "amount_minor": amount_minor,
                            "carry": old_carry,
                        });
                        steps.push(Step {
                            act: Call::bare("budget.set"),
                            input,
                        });
                        inverse.push(Step {
                            act: Call::bare("budget.set"),
                            input: json!({
                                "category_id": cat_id,
                                "month": month,
                                "amount_minor": old_minor,
                                "carry": old_carry,
                            }),
                        });
                    } else {
                        let on = whr::parse_bool(&text_val.to_lowercase())
                            .ok_or_else(|| "error: carry takes yes or no.".to_owned())?;
                        steps.push(Step {
                            act: Call::bare("budget.set_carry"),
                            input: json!({"category_id": cat_id, "month": month, "carry": on}),
                        });
                        inverse.push(Step {
                            act: Call::bare("budget.set_carry"),
                            input: json!({"category_id": cat_id, "month": month, "carry": old_carry}),
                        });
                    }
                }
                (Kind::LockerItem, "username" | "url" | "notes" | "password") => {
                    let item_type = match row.field("type") {
                        Some(Val::Enum(t)) => *t,
                        _ => "login",
                    };
                    let field_key = if base == "password" {
                        "password"
                    } else {
                        meta::locker_column(item_type, base)
                            .ok_or_else(|| format!("error: a {item_type} item keeps no {base}."))?
                    };
                    steps.push(Step {
                        act: Call::bare("locker.edit_item"),
                        input: json!({
                            "item_id": id,
                            "type": item_type,
                            "fields": [{"field_key": field_key, "value": text_val}],
                        }),
                    });
                    if base != "password"
                        && let Some(Val::Text(old_val)) = row.field(base)
                        && old_val != SEALED
                    {
                        inverse.push(Step {
                            act: Call::bare("locker.edit_item"),
                            input: json!({
                                "item_id": id,
                                "type": item_type,
                                "fields": [{"field_key": field_key, "value": old_val}],
                            }),
                        });
                    }
                }
                _ => {
                    let Some(action) = meta::edit_action(kind, base) else {
                        return Err(format!(
                            "error: {} has no editable field \"{base}\".",
                            kind.name()
                        ));
                    };
                    let prop = action.property_named(base).unwrap_or(base);
                    main_fields.push((prop, json!(text_val)));
                }
            }
        }
        if account_opening_minor.is_some() || account_opening_on.is_some() {
            let old_minor = match row.field("opening") {
                Some(Val::Money(minor, _)) => *minor,
                _ => return Err("error: account opening balance is unavailable.".to_owned()),
            };
            let old_on = match row.field("opening_on") {
                Some(Val::Text(day)) => Some(day.clone()),
                _ => None,
            };
            let opening_minor = account_opening_minor.unwrap_or(old_minor);
            let opening_on = account_opening_on.unwrap_or_else(|| {
                if account_opening_minor.is_some() {
                    None
                } else {
                    old_on.clone()
                }
            });
            if opening_minor != 0 && opening_on.is_none() {
                return Err("error: an opening balance needs its day.".to_owned());
            }
            let action = meta::edit_action(kind, "opening")
                .ok_or_else(|| "error: account opening has no typed action.".to_owned())?;
            let input = json!({
                "id": id,
                "opening_minor": opening_minor,
                "opening_on": opening_on,
            });
            steps.push(Step {
                act: Call::bare(action.command),
                input,
            });
            inverse.push(Step {
                act: Call::bare(action.command),
                input: json!({
                    "id": id,
                    "opening_minor": old_minor,
                    "opening_on": old_on,
                }),
            });
        }
        if !main_fields.is_empty() {
            let action = Verb::Edit
                .action(kind)
                .ok_or_else(|| not_applicable(Verb::Edit, kind))?;
            let mut input = input_of(action, &id, &main_fields);
            if let Some(detail) = &document_detail {
                input["expected_rev"] = json!(detail.revision);
            }
            let mut old_fields: Vec<(&str, Value)> = Vec::new();
            for (prop, _) in &main_fields {
                let old = match (*prop, kind) {
                    ("name" | "title", Kind::Document) => Some(
                        document_detail
                            .as_ref()
                            .map_or_else(|| row.name.clone(), |detail| detail.title.clone())
                            .into(),
                    ),
                    ("name" | "title", _) => Some(json!(row.name)),
                    ("cadence_days", Kind::Person) => Some(match row.field("cadence") {
                        Some(Val::Num(n)) => json!(n),
                        _ => Value::Null,
                    }),
                    ("priority", Kind::Task) => Some(match row.field("priority") {
                        Some(Val::Num(n)) => json!(n),
                        _ => json!(0),
                    }),
                    ("amount_minor", Kind::Transaction) => Some(match row.field("amount") {
                        Some(Val::Money(minor, _)) => json!(minor),
                        _ => json!(0),
                    }),
                    ("posted_on", Kind::Transaction) => {
                        row.date.map(|stamp| json!(stamp.date.to_string()))
                    }
                    ("account_id", Kind::Transaction) => row
                        .extra
                        .get("txn_account_id")
                        .map(|account_id| json!(account_id)),
                    ("status", Kind::Transaction) => Some(match row.field("status") {
                        Some(Val::Enum(status)) => json!(status),
                        _ => json!("posted"),
                    }),
                    ("category_id", Kind::Rule) => row
                        .extra
                        .get("rule_category_id")
                        .filter(|value| !value.is_empty())
                        .map(|category_id| json!(category_id)),
                    ("position", Kind::Rule) => row
                        .extra
                        .get("rule_position")
                        .and_then(|position| serde_json::from_str::<Value>(position).ok()),
                    ("body_text", Kind::Document) => document_detail
                        .as_ref()
                        .and_then(|detail| detail.body_text.clone())
                        .map(|body| json!(body)),
                    ("ends", Kind::Event) => row.date.and_then(|start| {
                        start.time?;
                        let mins = match row.field("duration") {
                            Some(Val::Num(m)) if *m > 0 => *m,
                            _ => 60,
                        };
                        let end = start
                            .at()
                            .checked_add(jiff::Span::new().minutes(mins))
                            .ok()?;
                        Some(json!(format!(
                            "{}T{}",
                            end.date(),
                            dates::clock(end.time())
                        )))
                    }),
                    ("moving_s", Kind::Workout) => Some(match row.field("moving") {
                        Some(Val::Num(n)) => json!(n),
                        _ => Value::Null,
                    }),
                    ("distance_m", Kind::Workout) => Some(match row.field("distance") {
                        Some(Val::Num(n)) => json!(n),
                        _ => Value::Null,
                    }),
                    ("energy_kcal", Kind::Workout) => Some(match row.field("energy") {
                        Some(Val::Num(n)) => json!(n),
                        _ => Value::Null,
                    }),
                    ("heart_bpm", Kind::Workout) => Some(match row.field("heart_rate") {
                        Some(Val::Num(n)) => json!(n),
                        _ => Value::Null,
                    }),
                    ("climb_m", Kind::Workout) => Some(match row.field("climb") {
                        Some(Val::Num(n)) => json!(n),
                        _ => Value::Null,
                    }),
                    (field, _) => Some(match row.field(field) {
                        Some(Val::Text(t)) => json!(t),
                        Some(Val::Num(n)) => json!(n),
                        _ => Value::Null,
                    }),
                };
                if let Some(val) = old {
                    old_fields.push((*prop, val));
                }
            }
            steps.push(Step::of(action, input));
            if let Some(detail) = document_detail.as_ref()
                && !old_fields.is_empty()
            {
                old_fields.push(("expected_rev", json!(detail.revision)));
            }
            if !old_fields.is_empty() {
                inverse.push(Step::of(action, input_of(action, &id, &old_fields)));
            }
        }
        if steps.is_empty() {
            return Ok(Plan::Already("is already set".to_owned()));
        }
        Ok(Plan::Run { steps, inverse })
    }

    /// A verb the catalog backs and no bespoke planner owns (`tag`, `archive`): the manifest
    /// action runs with each arg chat stated under a name the action's input says it by (`label`),
    /// the properties that can only take one value filled in, and the manifest's inverse takes it
    /// back with the same input.
    fn plan_catalog(
        &self,
        verb: Verb,
        row: &Row,
        args: &Map<String, Value>,
        action: &'static ActionSpec,
    ) -> Result<Plan, String> {
        let names = action.chat_names();
        let mut stated: Vec<(&str, Value)> = Vec::new();
        for (key, value) in args {
            if action.property_named(key).is_none() {
                return Err(format!(
                    "error: {} takes {}; not \"{key}\".",
                    verb.spec().name,
                    if names.is_empty() {
                        "no args".to_owned()
                    } else {
                        format!("args {}", names.join(", "))
                    }
                ));
            }
            stated.push((key.as_str(), json!(text_of(value).trim())));
        }
        for required in action.required {
            let said = stated
                .iter()
                .any(|(name, _)| action.property_named(name) == Some(*required));
            let filled = *required == action.id_param
                || said
                || (*required == "flag" && verb.spec().flag.is_some())
                || action.minted.contains(required)
                || action
                    .consts
                    .iter()
                    .chain(action.defaults)
                    .any(|(p, _)| p == required);
            if !filled {
                let name = action
                    .aliases
                    .iter()
                    .find(|(property, _)| property == required)
                    .and_then(|(_, names)| names.first().copied())
                    .unwrap_or(required);
                return Err(format!("error: {} needs {name}: <text>.", verb.spec().name));
            }
        }
        let mut input = input_of(action, &row.id, &stated);
        if let (Some(flag), true) = (verb.spec().flag, action.takes("flag")) {
            input["flag"] = json!(flag);
        }
        let back = action
            .inverse
            .ok_or_else(|| not_applicable(verb, row.kind))?;
        Ok(Plan::Run {
            steps: vec![Step::of(action, input.clone())],
            inverse: vec![Step {
                act: back.call(),
                input,
            }],
        })
    }

    /// ` Did you mean #7 task "Lease review"?`: the live rows of `kinds` (the kinds the verb, the
    /// container or the slot wants) that the name of `wrong`, a row of another kind, reaches by
    /// a word, at most three; nothing when none. A refusal for a wrong-kind row ends in it, so
    /// the model can send the right row instead (SPEC §5).
    fn did_you_mean(&mut self, kinds: &[Kind], wrong: &Key) -> String {
        let Some(name) = self.world.row(wrong).map(|row| row.name.clone()) else {
            return String::new();
        };
        let fits: Vec<Key> = crate::native::search::name_reach(self, &name, kinds)
            .into_iter()
            .filter(|key| key != wrong && self.world.row(key).is_some_and(|row| !row.trashed))
            .take(3)
            .collect();
        if fits.is_empty() {
            return String::new();
        }
        let named: Vec<String> = fits
            .iter()
            .map(|key| {
                let n = self.number(key);
                render::named(&self.world, n, key)
            })
            .collect();
        format!(" Did you mean {}?", named.join(" or "))
    }

    /// Whether the person's message names the secret `field` (`password`, `code`, `notes`): by
    /// its own name or one of the other names the runtime reads for it (`meta::reveal_names`).
    pub(crate) fn message_names_secret(&self, field: &str) -> bool {
        let field = if field == "notes" { "content" } else { field };
        let said = format!(
            " {} ",
            crate::native::search::fold_words(&self.message).join(" ")
        );
        meta::reveal_names(field).iter().any(|name| {
            let folded = crate::native::search::fold_words(name).join(" ");
            said.contains(&format!(" {folded} ")) || said.contains(&format!(" {folded}s "))
        })
    }

    /// A reveal refused for a field the item lacks or the runtime does not know is remembered
    /// for the turn (`reveal_guard`).
    fn note_reveal_refusal(&mut self, row: &Row, args: &Map<String, Value>, refusal: &str) {
        let field_refusal = refusal.starts_with("error: reveal takes field: one of")
            || (refusal.contains(" has no ") && refusal.contains(" It holds: "));
        let asked = args
            .get("field")
            .map(text_of)
            .unwrap_or_default()
            .trim()
            .trim_matches('"')
            .to_lowercase();
        if field_refusal && !asked.is_empty() {
            self.reveal_refused.push((self.turn, row.key(), asked));
        }
    }

    /// THE SMALLEST RULE THAT MAKES "ASKED FOR X, REVEALED Y" IMPOSSIBLE (nt15 R1s): once a
    /// reveal of an item was refused in this turn for a field it does not keep (or the runtime
    /// does not know: `2fa` on a login with no code, `pin`) and the person's message asked for
    /// that field (`asked_by_message`), a reveal of a DIFFERENT secret of that item is not made
    /// unless the message names it, by its own name or one the runtime reads for it
    /// (`message_names_secret`). A field the message never named was the model's guess, and the
    /// repair to what the item holds goes through. The turn ends in an ask that lists what the
    /// item holds (`Which one do you want: password or code?`), or, with `--no-compose`, in an
    /// error that names the field asked for first. A reveal the message names, and a repeat of
    /// the field refused, are as they were.
    fn reveal_guard(
        &mut self,
        row: &Row,
        args: &Map<String, Value>,
    ) -> Option<Result<Outcome, String>> {
        let asked = args
            .get("field")
            .map(text_of)?
            .trim()
            .trim_matches('"')
            .to_lowercase();
        let is_note = row.field("type") == Some(&Val::Enum("note"));
        let lookup = if asked == "notes" && is_note {
            "content"
        } else {
            asked.as_str()
        };
        // only a secret the item really keeps can be the one revealed instead
        let (_, column) = meta::REVEAL_FIELDS
            .iter()
            .find(|(name, _)| *name == lookup)?;
        row.extra.get(*column)?;
        let key = row.key();
        let first = self
            .reveal_refused
            .iter()
            .find(|(turn, at, said)| *turn == self.turn && *at == key && *said != asked)?
            .2
            .clone();
        if self.message_names_secret(&asked) || !self.asked_by_message(&first) {
            return None;
        }
        let name = self.named(&key);
        let held = Self::held_secrets(row);
        if !self.flags.compose {
            return Some(Err(format!(
                "error: {first} was asked for first, and {name} does not keep it; {asked} is another secret, so it is not revealed. {name} holds: {}.",
                held.join(", ")
            )));
        }
        let question = match held.as_slice() {
            [only] => format!("Do you want the {only}?"),
            _ => format!("Which one do you want: {}?", held.join(" or ")),
        };
        let lead =
            format!("not revealed: {first} was asked for first, and {name} does not keep it");
        let mut outcome = self.ends_in_ask(
            Some(lead),
            &question,
            std::slice::from_ref(&key),
            "the runtime ended the turn: another secret than the one asked for is not revealed",
        );
        outcome.effect.insert(
            "reveal_guard".to_owned(),
            json!({"asked": first, "not_revealed": asked}),
        );
        Some(Ok(crate::native::compose::marked(
            outcome,
            "reveal_other_field",
            "ask_fields",
        )))
    }

    /// The secrets a locker item holds, by the field names `reveal` takes (`content` is also
    /// read as `notes` on a note item).
    fn held_secrets(row: &Row) -> Vec<&'static str> {
        meta::REVEAL_FIELDS
            .iter()
            .filter(|(_, column)| row.extra.contains_key(column))
            .map(|(name, _)| *name)
            .collect()
    }

    /// Whether the person's message asks for `field` as a secret: it names it by its own name or
    /// a synonym (`message_names_secret`), or says the word the call used (`pin`). A field the
    /// message does not name was the model's guess, and a repair of it is no secret the person
    /// ruled out (`reveal_guard`).
    fn asked_by_message(&self, field: &str) -> bool {
        let field = field.trim().trim_matches('"').to_lowercase();
        let said = format!(
            " {} ",
            crate::native::search::fold_words(&self.message).join(" ")
        );
        let own = crate::native::search::fold_words(&field).join(" ");
        let meant = meta::REVEAL_FIELDS
            .iter()
            .find(|(name, _)| *name == field)
            .map(|(name, _)| *name)
            .or_else(|| meta::reveal_synonym(&field));
        said.contains(&format!(" {own} "))
            || meant.is_some_and(|meant| self.message_names_secret(meant))
    }

    // -----------------------------------------------------------------
    // create
    // -----------------------------------------------------------------

    fn create(&mut self, kind: Option<&str>, args: &Map<String, Value>) -> Result<Outcome, String> {
        let kind_text = kind.unwrap_or_default().trim().to_owned();
        let creatable: Vec<&str> = Verb::Create
            .kinds()
            .iter()
            .map(|kind| kind.name())
            .collect();
        let kind = Kind::parse(&kind_text)
            .filter(|kind| Verb::Create.command(*kind).is_some())
            .ok_or_else(|| {
                format!(
                    "error: create needs the kind parameter set to one of {}.",
                    creatable.join(", ")
                )
            })?;
        // A person note is an explicit qualified route; never infer the About edge.
        let person_note = kind == Kind::Note && args.contains_key("person");
        let action = if person_note {
            meta::lookup(Verb::Create, Kind::Note, Some("person"))
        } else {
            Verb::Create.action(kind)
        }
        .ok_or_else(|| not_applicable(Verb::Create, kind))?;
        let mut allowed = meta::create_args(kind);
        if person_note {
            allowed.extend(["person", "text"]);
        }
        match kind {
            Kind::Rule => {
                for extra in ["name", "category", "match"] {
                    if !allowed.contains(&extra) {
                        allowed.push(extra);
                    }
                }
            }
            Kind::Transaction => {
                for extra in ["name", "account", "amount", "date", "category"] {
                    if !allowed.contains(&extra) {
                        allowed.push(extra);
                    }
                }
            }
            _ => {}
        }
        // an arg under another spelling of a field is that field (`due` is a task's `date`)
        let mut spelled = args.clone();
        for key in args.keys() {
            if let Some(field) = meta::create_arg_canonical(kind, key)
                && !spelled.contains_key(field)
                && let Some(value) = spelled.remove(key)
            {
                spelled.insert(field.to_owned(), value);
            }
        }
        let args = &spelled;
        if person_note
            && args
                .keys()
                .any(|key| !matches!(key.as_str(), "person" | "text" | "name" | "body"))
        {
            return Err("error: a person note takes person, name, body, or text.".to_owned());
        }
        let person_text = if person_note && args.contains_key("text") {
            Some(text_of(&args["text"]))
        } else {
            None
        };
        if person_note
            && person_text.is_some()
            && (args.contains_key("body") || args.contains_key("name"))
        {
            return Err("error: a person note takes either text or a name and body.".to_owned());
        }
        let derived_person_title = person_text.as_ref().map(|text| {
            text.lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or_default()
                .chars()
                .take(60)
                .collect::<String>()
        });
        for key in args.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(format!(
                    "error: create {} args take {}; not \"{key}\".{}",
                    kind.name(),
                    allowed.join(", "),
                    whr::field_fix(kind, key, whr::FieldUse::Create)
                ));
            }
        }
        let name = args
            .get("name")
            .map(text_of)
            .filter(|name| !name.trim().is_empty())
            .or_else(|| derived_person_title.clone())
            .ok_or_else(|| format!("error: create {} needs name: … in args.", kind.name()))?;
        let mint = || self.door.mint_id();
        let text = |field: &str| {
            args.get(field)
                .map(text_of)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        };
        let number = |field: &str| -> Result<Option<i64>, String> {
            let Some(val) = args.get(field) else {
                return Ok(None);
            };
            let parsed = match val {
                Value::Number(n) => n.as_i64(),
                Value::String(s) => s.trim().parse::<i64>().ok(),
                _ => None,
            };
            parsed
                .map(Some)
                .ok_or_else(|| format!("error: {field} is a whole number."))
        };
        let date = match args.get("date").or_else(|| args.get("day")) {
            Some(val) => {
                let expr = dates::parse(&dates::lenient(val).0)?;
                Some(dates::evaluate(&expr, self.now, None)?)
            }
            None => None,
        };
        let one_row =
            |session: &Self, field: &str, expected: Kind| -> Result<Option<Key>, String> {
                let Some(val) = args.get(field) else {
                    return Ok(None);
                };
                let rows = session.resolve_rows(val)?;
                let [only] = rows.as_slice() else {
                    return Err(format!("error: {field} is exactly one #n."));
                };
                if only.0 != expected {
                    return Err(format!(
                        "error: {field} takes a {}, not a {}.",
                        expected.name(),
                        only.0.name()
                    ));
                }
                Ok(Some(only.clone()))
            };
        let input = match kind {
            Kind::Person => {
                let mut input = json!({"id": mint(), "title": name});
                if let Some(cadence) = number("cadence")?.filter(|d| *d > 0) {
                    input["cadence_days"] = json!(cadence);
                }
                for f in ["role", "nickname", "met"] {
                    if let Some(v) = text(f) {
                        input[f] = json!(v);
                    }
                }
                input
            }
            Kind::Event => {
                let resolved = date.ok_or("error: create event needs date: <date expression>.")?;
                let spell = |at: jiff::civil::DateTime| {
                    format!("{}T{}", at.date(), dates::clock(at.time()))
                };
                let (starts, ends, timing) = match resolved {
                    dates::Resolved::Between { from, to } => (spell(from), spell(to), "floating"),
                    dates::Resolved::At(at) => {
                        let minutes = number("duration")?.unwrap_or(60).max(1);
                        let end = at
                            .checked_add(jiff::Span::new().minutes(minutes))
                            .map_err(|_| "error: that duration is out of range.".to_owned())?;
                        (spell(at), spell(end), "floating")
                    }
                    dates::Resolved::Days { from, to } => {
                        (from.to_string(), to.to_string(), "all-day")
                    }
                };
                let mut input = json!({
                    "id": mint(),
                    "title": name,
                    "starts": starts,
                    "ends": ends,
                    "timing": timing,
                    "status": "tentative",
                });
                if let Some(desc) = text("description") {
                    input["description"] = json!(desc);
                }
                input
            }
            Kind::Task => {
                let mut input = json!({"id": mint(), "title": name});
                if let Some(resolved) = date {
                    let point = resolved.point().ok_or_else(|| {
                        format!(
                            "error: a task is due at one day or instant; {} is a range.",
                            resolved.echo()
                        )
                    })?;
                    let due = match point.time {
                        Some(t) => format!("{}T{}", point.date, dates::clock(t)),
                        None => point.date.to_string(),
                    };
                    input["due"] = json!(due);
                }
                if let Some(prio) = number("priority")? {
                    input["priority"] = json!(prio.clamp(0, 9));
                }
                if let Some(desc) = text("description") {
                    input["description"] = json!(desc);
                }
                for field in [
                    "anchor",
                    "done_at",
                    "reminders",
                    "rule",
                    "scheduled_on",
                    "url",
                    "zone",
                ] {
                    if let Some(value) = args.get(field) {
                        input[field] = value.clone();
                    }
                }
                if let Some(position) = args.get("position") {
                    input["position"] = position.clone();
                }
                if let Some(parent) = one_row(self, "parent", Kind::Task)? {
                    input["parent_id"] = json!(parent.1);
                } else if let Some(list) = one_row(self, "list", Kind::List)? {
                    input["parent_id"] = json!(list.1);
                }
                input
            }
            Kind::Note => {
                if person_note {
                    let person_value = args
                        .get("person")
                        .ok_or_else(|| "error: a person note needs person: #n.".to_owned())?;
                    let people = self.resolve_rows(person_value)?;
                    let [person] = people.as_slice() else {
                        return Err("error: person is exactly one #n.".to_owned());
                    };
                    if person.0 != Kind::Person {
                        return Err(format!(
                            "error: person takes a person, not a {}.",
                            person.0.name()
                        ));
                    }
                    let note_id = mint();
                    if let Some(text) = &person_text {
                        json!({"id": person.1, "note_id": note_id, "text": text})
                    } else {
                        let body = text("body").unwrap_or_else(|| name.clone());
                        json!({"id": person.1, "note_id": note_id, "title": name, "body": body})
                    }
                } else {
                    let body = text("body").unwrap_or_else(|| name.clone());
                    let mut input = json!({"id": mint(), "title": name, "body": body});
                    if let Some(nb) = one_row(self, "notebook", Kind::Notebook)? {
                        input["notebook_id"] = json!(nb.1);
                    }
                    input
                }
            }
            Kind::Document => {
                let body = text("text").unwrap_or_else(|| name.clone());
                let mut input = json!({
                    "id": mint(),
                    "title": name,
                    "body_text": body,
                    "media_type": "text/plain",
                });
                if let Some(folder) = one_row(self, "folder", Kind::Folder)? {
                    input["folder_id"] = json!(folder.1);
                }
                input
            }
            Kind::Notebook | Kind::Folder | Kind::Album | Kind::List => {
                json!({
                    "id": mint(),
                    "kind": kind.spec().entity,
                    "title": name,
                })
            }
            Kind::LockerItem => {
                let kind_value = match text("type") {
                    Some(v) => whr::enum_value(Kind::LockerItem, "type", &v)?,
                    None => "login",
                };
                let mut fields: Vec<Value> = Vec::new();
                for f in ["username", "url", "notes"] {
                    if let Some(v) = text(f)
                        && let Some(col) = meta::locker_column(kind_value, f)
                    {
                        fields.push(json!({"field_key": col, "value": v}));
                    }
                }
                for (f, col) in meta::REVEAL_FIELDS {
                    if *f != "content"
                        && let Some(v) = text(f)
                    {
                        fields.push(json!({"field_key": col, "value": v}));
                    }
                }
                let mut input = json!({"item_id": mint(), "type": kind_value, "title": name});
                if !fields.is_empty() {
                    input["fields"] = json!(fields);
                }
                input
            }
            Kind::Account => {
                let Some(kind_value) = text("type") else {
                    return Err(
                        "error: create account needs type: checking | savings | credit card | cash."
                            .to_owned(),
                    );
                };
                let kind_value = whr::enum_value(Kind::Account, "type", &kind_value)?;
                json!({"id": mint(), "title": name, "type": kind_value})
            }
            Kind::Rule => {
                let category = live_rule_category(&self.world, text("category").as_deref())?;
                json!({
                    "id": mint(),
                    "match": text("match").unwrap_or_else(|| "contains".to_owned()),
                    "text": name,
                    "category_id": category,
                })
            }
            Kind::Transaction => {
                let account_id = live_account_id(&self.world, text("account").as_deref())?;
                let currency = account_currency(&self.world, &account_id)
                    .ok_or_else(|| "error: selected account currency is unavailable.".to_owned())?;
                let amount_minor = create_money_minor(text("amount").as_deref(), currency)?;
                let posted_on = date
                    .and_then(|d| d.point())
                    .map(|p| p.date.to_string())
                    .unwrap_or_else(|| self.today().to_string());
                let mut input = json!({
                    "id": mint(),
                    "account_id": account_id,
                    "posted_on": posted_on,
                    "amount_minor": amount_minor,
                    "title": name,
                });
                if let Some(cat) = text("category") {
                    input["category_id"] = json!(live_category_id(&self.world, &cat)?);
                }
                input
            }
            Kind::DailyFigure => {
                let day = match date {
                    Some(dates::Resolved::At(at)) => at.date().to_string(),
                    Some(dates::Resolved::Days { from, to }) if from == to => from.to_string(),
                    Some(_) => {
                        return Err("error: a daily figure needs one calendar day.".to_owned());
                    }
                    None => self.today().to_string(),
                };
                let metric = text("metric").unwrap_or_else(|| name.clone());
                let person_id = text("person_id");
                if person_id
                    .as_deref()
                    .is_some_and(|person_id| person_id != self.world.me)
                {
                    return Err(
                        "error: daily figures can be created only for your own Health record."
                            .to_owned(),
                    );
                }
                // The ordinary Health projection is intentionally bounded to its recent
                // window. A create for an exact older day can still replace an existing
                // measurement, so hydrate that one primary key before capturing the inverse.
                self.world
                    .hydrate_measurement_target(&*self.door, &day, &metric)?;
                if let Some(parked) = self.park.world.as_mut() {
                    parked.hydrate_measurement_target(&*self.door, &day, &metric)?;
                }
                let value = args
                    .get("value")
                    .ok_or_else(|| "error: a daily figure needs value: … in args.".to_owned())?;
                crate::native::act_health_create::daily_figure(
                    &mint(),
                    &metric,
                    &day,
                    value,
                    person_id.as_deref(),
                )?
            }
            Kind::Workout => {
                let starts = match text("starts") {
                    Some(starts) => starts,
                    None => match date {
                        Some(dates::Resolved::At(at)) => resolve_event_wall(&self.world.zone, at)?,
                        Some(_) => {
                            return Err(
                                "error: a workout needs one start time, not a day or range."
                                    .to_owned(),
                            );
                        }
                        None => {
                            return Err(
                                "error: create workout needs starts: <date and time>.".to_owned()
                            );
                        }
                    },
                };
                crate::native::act_health_create::workout(&mint(), &name, &starts, args)?
            }
            _ => input_of(action, &mint(), &[("name", json!(name))]),
        };
        let id_out = if action.command == "person.add_note" {
            "id"
        } else {
            action.id_param
        };
        let before = self.world.clone();
        let ran = self.write_step(&action.call(), &input)?;
        if !ran.ok {
            return Err(format!(
                "error: create {} was refused: {}",
                kind.name(),
                ran.reason.unwrap_or_default()
            ));
        }
        let id = ran
            .output
            .get(id_out)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let key = (kind, id.clone());
        let inverse = if kind == Kind::DailyFigure {
            if ran.output.get("changed") == Some(&Value::Bool(false)) {
                self.world = before;
                return Ok(Outcome::text(
                    "already: that daily figure already has this value.",
                ));
            }
            let receipt = ran
                .output
                .get("measurement_undo")
                .cloned()
                .filter(Value::is_object)
                .ok_or_else(|| {
                    "error: measurement.log returned no guarded Undo receipt.".to_owned()
                })?;
            vec![Inverse {
                act: Call::bare("history.restore_many"),
                input: json!({"measurements":[receipt]}),
                key: key.clone(),
            }]
        } else {
            match Verb::Delete.action(kind) {
                Some(delete) => vec![Inverse {
                    act: delete.call(),
                    input: json!({ delete.id_param: id }),
                    key: key.clone(),
                }],
                None => Vec::new(),
            }
        };
        let not_undoable = if inverse.is_empty() {
            vec![format!(
                "a new {} cannot be deleted by a command",
                kind.name()
            )]
        } else {
            Vec::new()
        };
        self.world = before;
        let outcome = self.execute(Verb::Create, Vec::new(), Some(key.clone()))?;
        self.record(inverse, not_undoable);
        Ok(outcome)
    }

    // -----------------------------------------------------------------
    // undo
    // -----------------------------------------------------------------

    /// THE WRITES `undo` REVERTS (SPEC §4.2), as an index into `writes`: the previous turn's,
    /// when it wrote something, and otherwise those of the last turn that did, looking back only
    /// over turns whose writes were all already-so (`already: …`, nothing changed). Such a turn
    /// neither pushes onto the undo memory nor clears it: `restore`, `restore` again, `undo`
    /// undoes the first restore. A turn that read, asked, declined or undid something between
    /// ends it, as before, and so does a turn already undone.
    fn undo_entry(&self) -> Option<usize> {
        let entry = |turn: usize| self.writes.iter().position(|(at, _, _)| *at == turn);
        let mut turn = self.turn.checked_sub(1)?;
        while turn > 0 && self.noops.contains(&turn) && entry(turn).is_none() {
            turn -= 1;
        }
        entry(turn).filter(|_| turn > 0 && !self.undone.contains(&turn))
    }

    fn undo(&mut self) -> Result<Outcome, String> {
        let Some(index) = self.undo_entry() else {
            return Err("error: nothing to undo".to_owned());
        };
        let previous = self.writes[index].0;
        let (_, inverses, notes) = self.writes[index].clone();
        let before = self.world.clone();
        let mut lines = Vec::new();
        let mut touched: Vec<Key> = Vec::new();

        if self.flags.writes == crate::native::park::Writes::Run {
            let steps = inverses
                .iter()
                .rev()
                .enumerate()
                .map(|(index, inverse)| AtomicStep {
                    key: format!("assist-undo:{}:{index}", self.door.mint_id()),
                    call: inverse.act,
                    input: inverse.input.clone(),
                })
                .collect();
            let mut plan = UndoPlan(steps);
            let committed = self
                .door
                .act_atomic(&mut plan)
                .map_err(|failure| format!("error: undo was refused: {}", failure.reason))?;
            if committed.runs.len() != inverses.len() || committed.runs.iter().any(|run| !run.ok) {
                return Err("error: the vault returned an incomplete atomic Undo result".to_owned());
            }
            // The outer transaction has committed. Record that fact before refreshing the
            // runtime snapshot, so a failed read cannot make a committed inverse repeatable.
            self.undone.insert(previous);
            for inverse in inverses.iter().rev() {
                if !touched.contains(&inverse.key) {
                    touched.push(inverse.key.clone());
                }
            }
            self.settle()?;
        } else {
            for inverse in inverses.iter().rev() {
                let ran = self.write_step(&inverse.act, &inverse.input)?;
                if !ran.ok {
                    let name = self.named(&inverse.key);
                    lines.push(format!(
                        "not undone: {name}: {}",
                        ran.reason.unwrap_or_default()
                    ));
                } else if !touched.contains(&inverse.key) {
                    touched.push(inverse.key.clone());
                }
            }
            self.undone.insert(previous);
            self.settle()?;
        }
        let diff = self.diff_since(&before);
        self.mark_acted(&touched);
        let mut out = Vec::new();
        let mut shown_lines: Vec<(Key, usize, String)> = Vec::new();
        let mut shown_changes: Vec<RowChange> = Vec::new();
        for (shown, key) in touched.iter().enumerate() {
            let n = self.number(key);
            self.acted.insert(n);
            if shown < ROW_CAP {
                let line = self.change_line(Verb::Undo, &before, key, n);
                shown_lines.push((key.clone(), n, line.clone()));
                shown_changes.extend(self.row_change(Verb::Undo, &before, key));
                out.push(line);
            }
        }
        if touched.len() > ROW_CAP {
            // THE UNDO OF A CONFIRMED BULK WRITE echoes its first `ROW_CAP` rows
            // too; the effect lists every one.
            out.push(format!(
                "… {} more changed (the effect lists every row)",
                touched.len() - ROW_CAP
            ));
        }
        out.extend(lines);
        out.extend(notes.iter().map(|note| format!("not undone: {note}")));
        if out.is_empty() {
            out.push("undone: nothing changed".to_owned());
        }
        let mut outcome = Outcome::text(out.join("\n"));
        let diff_json = self.diff_json(&diff);
        outcome.effect.insert("diff".to_owned(), diff_json);
        let more = touched.len().saturating_sub(ROW_CAP);
        self.park_call(Verb::Undo, shown_lines, shown_changes, more);
        Ok(outcome)
    }
}

// ---------------------------------------------------------------------
// The turns the runtime ends itself: the cap and the vault's refusals
// ---------------------------------------------------------------------

/// A verb as a question names it: `delete`, `complete`, `change`.
fn verb_phrase(verb: Verb) -> &'static str {
    match verb {
        Verb::Edit => "change",
        Verb::AddTo => "add",
        Verb::RemoveFrom => "remove",
        Verb::Log => "log a contact with",
        other => other.spec().name,
    }
}

/// Words that answer the runtime's yes-or-no question with a yes ("all of
/// them" answers `delete all of them?` too).
const YES: [&str; 38] = [
    "yes",
    "yeah",
    "yea",
    "yep",
    "yup",
    "ya",
    "yah",
    "sure",
    "ok",
    "okay",
    "k",
    "y",
    "confirm",
    "confirmed",
    "proceed",
    "go",
    "ahead",
    "do",
    "please",
    "absolutely",
    "definitely",
    "certainly",
    "agreed",
    "alright",
    "fine",
    "correct",
    "right",
    "affirmative",
    "si",
    "sim",
    "oui",
    "ja",
    "all",
    "every",
    "everything",
    "each",
    "whole",
    "entire",
];

/// Words that hold a yes back: a no, a narrowing ("just the done ones"), an
/// addition ("and the events too"). A message that has one is not a plain yes.
const WITHHOLD: [&str; 31] = [
    "no", "nope", "nah", "not", "never", "dont", "cant", "wont", "stop", "wait", "hold", "cancel",
    "abort", "undo", "only", "just", "except", "but", "instead", "rather", "keep", "leave",
    "unless", "without", "also", "plus", "too", "nothing", "none", "skip", "rest",
];

/// The longest message that counts as a plain yes, in words.
const YES_WORDS: usize = 10;

/// Whether the message answers an ask with a plain yes: short, with a word of
/// `YES`, and without a contraction of "not" or a word of `WITHHOLD`. The
/// person's yes is what lets a write over the cap through, so the runtime
/// reads it, and reads it narrowly: a message it does not take for a yes only
/// gets the question asked again.
fn says_yes(message: &str) -> bool {
    let lower = message.to_lowercase();
    if lower.contains("n't") || lower.contains("n\u{2019}t") {
        return false;
    }
    let words = crate::native::session::words(message);
    !words.is_empty()
        && words.len() <= YES_WORDS
        && words.iter().any(|word| YES.contains(&word.as_str()))
        && !words.iter().any(|word| WITHHOLD.contains(&word.as_str()))
}

impl Session {
    /// WHETHER THIS WRITE IS THE ONE THE RUNTIME ASKED ABOUT and the person
    /// answered with a yes: the ask of `bulk_ask` ended the previous turn, the
    /// call has the same verb, the same rows and the same `args`, and the
    /// message is a plain yes (`says_yes`). A confirmation is used once.
    pub(crate) fn confirmed(
        &mut self,
        verb: Verb,
        keys: &[Key],
        extra: &Map<String, Value>,
    ) -> bool {
        let Some(pending) = &self.pending_bulk else {
            return false;
        };
        let same = pending.turn + 1 == self.turn
            && pending.verb == verb
            && pending.keys == keys.iter().cloned().collect::<BTreeSet<Key>>()
            && pending.args == canonical_json(&Value::Object(extra.clone()));
        if !same || !says_yes(&self.message) {
            return false;
        }
        self.pending_bulk = None;
        self.pending_notes.push(format!(
            "note: confirmed, the {} rows the runtime asked about.",
            keys.len()
        ));
        true
    }

    /// THE CAP HOLDS (SPEC §4.6): the turn ends in the ask the runtime composes
    /// for a write on more than `ROW_CAP` rows, with the count and the rows the
    /// call named in its effect. Nothing is written. The write is remembered
    /// (`PendingBulk`) so that the same call, sent in the turn after the
    /// person's yes, goes through (`confirmed`).
    pub(crate) fn bulk_ask(
        &mut self,
        verb: Verb,
        keys: &[Key],
        args: &Map<String, Value>,
        extra: &Map<String, Value>,
    ) -> Outcome {
        let rows: Vec<&Row> = keys.iter().filter_map(|key| self.world.row(key)).collect();
        let mut kinds: Vec<Kind> = Vec::new();
        for key in keys {
            if !kinds.contains(&key.0) {
                kinds.push(key.0);
            }
        }
        let what = render::count_phrase(&kinds, &rows);
        let phrase = verb_phrase(verb);
        let destination = self.destination(verb, extra);
        let question = format!("this would {phrase} {what}{destination}; {phrase} all of them?");
        let selector = args
            .get("rows")
            .map(|value| crate::native::session::handle_list(value).join(", "))
            .unwrap_or_default();
        let kind_names = kinds
            .iter()
            .map(|kind| kind.name())
            .collect::<Vec<_>>()
            .join(",");
        self.pending_bulk = Some(PendingBulk {
            turn: self.turn,
            verb,
            keys: keys.iter().cloned().collect(),
            args: canonical_json(&Value::Object(extra.clone())),
        });
        let note = format!(
            "the runtime ended the turn: {} rows is over the cap of {ROW_CAP} and nothing was done; after a yes, send the same write again",
            keys.len()
        );
        let mut outcome = self.ends_in_ask(None, &question, &[], &note);
        if let Some(Value::Object(ask)) = outcome.effect.get_mut("ask") {
            ask.insert("count".to_owned(), json!(keys.len()));
            ask.insert("verb".to_owned(), json!(verb.spec().name));
            ask.insert("kind".to_owned(), json!(kind_names));
            ask.insert("selector".to_owned(), json!(selector));
        }
        outcome.effect.insert(
            "bulk".to_owned(),
            json!({
                "count": keys.len(),
                "cap": ROW_CAP,
                "verb": verb.spec().name,
                "kind": kind_names,
                "rows": selector,
                "confirmed": false,
            }),
        );
        outcome
            .effect
            .insert("verb".to_owned(), json!(verb.spec().name));
        outcome
    }

    /// ` to the Summer album` for an `add_to`, ` from the …` for a `remove_from`:
    /// where the rows of a bulk write go.
    fn destination(&self, verb: Verb, extra: &Map<String, Value>) -> String {
        let slot = match verb {
            Verb::AddTo => "to",
            Verb::RemoveFrom => "from",
            _ => return String::new(),
        };
        let Some(value) = extra.get(slot) else {
            return String::new();
        };
        match self.resolve_rows(value).as_deref() {
            Ok([key]) => self.world.row(key).map_or_else(String::new, |row| {
                format!(" {slot} the {} {}", row.name, key.0.name())
            }),
            _ => String::new(),
        }
    }

    /// WHAT THE RUNTIME DOES WITH A REFUSAL OF THE VAULT (D-1044-10), told by
    /// the id of the check that failed and by what the person can still do,
    /// never by the vault's sentence. It reads the refusals of a `restore` and of
    /// a `delete`, and only when the refused step is the first that landed
    /// anything, so the turn can end without a half-made write.
    ///
    /// - A `delete` the vault refuses because the row still holds others (a
    ///   folder with documents, a notebook with notebooks) ends in an ask that names what the person can do
    ///   (`refusal_question`).
    ///
    /// With `Flags::compose` the refusals a confirmation or a choice can lift end in an ask
    /// over the rows involved (`refusal_question`): a cancelled event to reschedule
    /// (`event_exists_not_cancelled`). A new event that clashes in time is `create`'s
    /// (`Session::compose_busy_conflict`).
    ///
    /// `None` leaves the refusal an `error:` for the model: an input the
    /// command's schema rejects, a caller it does not allow, a check this
    /// file does not name, any other verb.
    fn refusal(
        &mut self,
        verb: Verb,
        key: &Key,
        (command, _): (&str, &Value),
        ran: &Ran,
    ) -> Option<Outcome> {
        let predicate = ran.predicate.as_deref().unwrap_or_default();
        let lifted = self.flags.compose
            && matches!(
                (verb, predicate),
                (Verb::RemoveFrom, "member_off_ledger")
                    | (Verb::Reschedule, "event_exists_not_cancelled")
            );
        if !(matches!(verb, Verb::Restore | Verb::Delete) || lifted)
            || matches!(predicate, "" | "schema" | "authority")
        {
            return None;
        }
        let (question, options) = self.refusal_question(key, command, predicate)?;
        let reason = ran.reason.clone().unwrap_or_default();
        let said = reason.trim_end_matches('.').to_owned();
        let name = self.named(key);
        let facts = json!({
            "verb": verb.spec().name,
            "kind": key.0.name(),
            "id": key.1,
            "n": self.numbers.get(key),
            "command": command,
            "predicate": predicate,
            "reason": reason,
        });
        let mut outcome = {
            let lead = format!("refused: {} {name}: {said}.", verb.spec().name);
            let mut asked = self.ends_in_ask(
                Some(lead),
                &question,
                &options,
                "the runtime ended the turn and nothing was done",
            );
            if verb == Verb::Reschedule && predicate == "event_exists_not_cancelled" {
                self.plan_offer = Some((self.turn, key.clone()));
            }
            asked
                .effect
                .insert("refusal".to_owned(), with_outcome(facts, "ask"));
            crate::native::compose::marked(asked, "refused_write", "ask_options")
        };
        outcome
            .effect
            .insert("verb".to_owned(), json!(verb.spec().name));
        Some(outcome)
    }

    /// The question a `delete` the vault refused becomes, and the rows it is
    /// about (at most `ROW_CAP`), by the command and the check that refused.
    fn refusal_question(
        &mut self,
        key: &Key,
        command: &str,
        predicate: &str,
    ) -> Option<(String, Vec<Key>)> {
        let row_name = self
            .world
            .row(key)
            .map(|row| row.name.clone())
            .unwrap_or_default();
        Some(match (command, predicate) {
            ("event.edit", "event_exists_not_cancelled") => (
                format!(
                    "the {row_name} event was cancelled, so it cannot be moved; plan a new one instead?"
                ),
                vec![key.clone()],
            ),
            _ => return None,
        })
    }
}

/// `facts` with the outcome the runtime gave the refusal.
fn with_outcome(mut facts: Value, outcome: &str) -> Value {
    facts["outcome"] = json!(outcome);
    facts
}

fn finish(mut outcome: Outcome, more: bool) -> Outcome {
    let failed = outcome.effect.contains_key("error") && outcome.text.starts_with("error");
    outcome.ends_turn = !more && !failed;
    outcome
}

/// `have` with `added` at its end, joined as `have` is written (nt15 R2b): a body of lines gets
/// a new line (with the bullet its lines carry, `- `, `* ` or `• `); a body that ends a sentence
/// gets a space; one with `; ` and no `, ` keeps `; `; any other (a list, a phrase) gets `, `. A
/// text that is empty is just the new text.
#[must_use]
pub fn appended(have: &str, added: &str) -> String {
    let added = added.trim();
    let have = have.trim_end().trim_end_matches([',', ';']).trim_end();
    if have.is_empty() {
        return added.to_owned();
    }
    if have.contains('\n') {
        let lines: Vec<&str> = have
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let bullet = ["- ", "* ", "• "].into_iter().find(|bullet| {
            lines
                .iter()
                .all(|line| line.trim_start().starts_with(bullet))
        });
        return match bullet {
            Some(bullet) if !added.starts_with(bullet) => format!("{have}\n{bullet}{added}"),
            _ => format!("{have}\n{added}"),
        };
    }
    let separator = if have.ends_with(['.', '!', '?']) {
        " "
    } else if have.contains("; ") && !have.contains(", ") {
        "; "
    } else {
        ", "
    };
    format!("{have}{separator}{added}")
}

/// What changed between two reads of the world.
pub(crate) struct Diff {
    /// `(row, change, {field: [before, after]})`.
    pub rows: Vec<(Key, &'static str, Value)>,
    /// `(added, from, to)`.
    pub links: Vec<(bool, Key, Key)>,
}

pub(crate) fn snapshot(row: &Row) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    out.insert("name".to_owned(), json!(row.name));
    out.insert(
        "date".to_owned(),
        row.date.map_or(Value::Null, |stamp| json!(stamp.vault())),
    );
    for (name, value) in &row.fields {
        out.insert((*name).to_owned(), value.json());
    }
    out.insert("trashed".to_owned(), json!(row.trashed));
    out
}

/// A locker row's sealed cells by the name the model uses (a note's
/// `content` is its `notes`), with their ciphertext. A diff reports a sealed
/// cell as `"sealed"` and a change to it as a changed ciphertext, never the
/// value.
fn sealed_cells(row: &Row) -> BTreeMap<&'static str, &String> {
    let is_note = row.field("type") == Some(&Val::Enum("note"));
    meta::REVEAL_FIELDS
        .iter()
        .filter_map(|(name, column)| {
            let name = if *column == "content" && is_note {
                "notes"
            } else {
                name
            };
            row.extra.get(column).map(|sealed| (name, sealed))
        })
        .collect()
}

pub(crate) fn diff(before: &World, after: &World) -> Diff {
    let mut rows = Vec::new();
    let keys: BTreeSet<&Key> = before.rows.keys().chain(after.rows.keys()).collect();
    for key in keys {
        match (before.row(key), after.row(key)) {
            (None, Some(row)) => {
                let mut fields: Map<String, Value> = snapshot(row)
                    .into_iter()
                    .map(|(name, value)| (name, json!([Value::Null, value])))
                    .collect();
                for name in sealed_cells(row).keys() {
                    fields.insert((*name).to_owned(), json!([Value::Null, SEALED]));
                }
                rows.push((key.clone(), "created", Value::Object(fields)));
            }
            (Some(row), None) => {
                let fields: Map<String, Value> = snapshot(row)
                    .into_iter()
                    .map(|(name, value)| (name, json!([value, Value::Null])))
                    .collect();
                rows.push((key.clone(), "removed", Value::Object(fields)));
            }
            (Some(old), Some(new)) => {
                let (a, b) = (snapshot(old), snapshot(new));
                let names: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
                let mut fields = Map::new();
                for name in names {
                    let x = a.get(name).cloned().unwrap_or(Value::Null);
                    let y = b.get(name).cloned().unwrap_or(Value::Null);
                    if x != y {
                        fields.insert(name.clone(), json!([x, y]));
                    }
                }
                let (was, now) = (sealed_cells(old), sealed_cells(new));
                let names: BTreeSet<&&str> = was.keys().chain(now.keys()).collect();
                for name in names {
                    if was.get(*name) != now.get(*name) {
                        let show =
                            |cell: Option<&&String>| cell.map_or(Value::Null, |_| json!(SEALED));
                        fields.insert(
                            (*name).to_owned(),
                            json!([show(was.get(*name)), show(now.get(*name))]),
                        );
                    }
                }
                if !fields.is_empty() {
                    let change = match (old.trashed, new.trashed) {
                        (false, true) => "trashed",
                        (true, false) => "restored",
                        _ => "updated",
                    };
                    rows.push((key.clone(), change, Value::Object(fields)));
                }
            }
            (None, None) => {}
        }
    }
    let edge_set = |world: &World| -> BTreeSet<(Key, Key, Via)> {
        world
            .edges
            .iter()
            .map(|edge| (edge.from.clone(), edge.to.clone(), edge.via))
            .collect()
    };
    let (a, b) = (edge_set(before), edge_set(after));
    let mut links = Vec::new();
    for (from, to, _) in b.difference(&a) {
        links.push((true, from.clone(), to.clone()));
    }
    for (from, to, _) in a.difference(&b) {
        links.push((false, from.clone(), to.clone()));
    }
    Diff { rows, links }
}

/// A field a write moved, as the model's change line spells it and as the facts it is made of.
pub(crate) struct FieldMove {
    pub field: String,
    /// The value before and after, spelled for display (`"text"` quoted, a date in the person's
    /// words); `None` when the row had none. Both `None` for a change that is not a value (a
    /// sealed cell, the trash).
    pub from: Option<String>,
    pub to: Option<String>,
    /// The model's change line for it: `name "a" → "b"`, `status open → done`.
    pub text: String,
}

/// `field old → new` for one row.
fn row_changes(old: &Row, new: &Row, today: jiff::civil::Date) -> Vec<FieldMove> {
    let mut out = Vec::new();
    if old.name != new.name {
        out.push(FieldMove {
            field: "name".to_owned(),
            from: Some(format!("\"{}\"", old.name)),
            to: Some(format!("\"{}\"", new.name)),
            text: format!("name \"{}\" → \"{}\"", old.name, new.name),
        });
    }
    if old.date != new.date {
        let show = |stamp: Option<Stamp>| {
            stamp.map_or_else(|| "none".to_owned(), |stamp| render::when(stamp, today))
        };
        out.push(FieldMove {
            field: "date".to_owned(),
            from: old.date.map(|stamp| render::card_when(stamp, today)),
            to: new.date.map(|stamp| render::card_when(stamp, today)),
            text: format!("{} → {}", show(old.date), show(new.date)),
        });
    }
    let spec = new.kind.spec();
    for field in spec.fields {
        let (a, b) = (old.field(field.name), new.field(field.name));
        if a == b {
            continue;
        }
        let show = |value: Option<&Val>| {
            value.map_or_else(|| "none".to_owned(), |value| value.show(Some(field)))
        };
        out.push(FieldMove {
            field: field.name.to_owned(),
            from: a.map(|value| value.show(Some(field))),
            to: b.map(|value| value.show(Some(field))),
            text: format!("{} {} → {}", field.name, show(a), show(b)),
        });
    }
    let (was, now) = (sealed_cells(old), sealed_cells(new));
    for (name, sealed) in &now {
        if was.get(name) != Some(sealed) {
            out.retain(|moved| moved.field != *name);
            out.push(FieldMove {
                field: (*name).to_owned(),
                from: None,
                to: None,
                text: format!("{name} changed (sealed)"),
            });
        }
    }
    if old.trashed != new.trashed {
        out.push(FieldMove {
            field: "trashed".to_owned(),
            from: None,
            to: None,
            text: if new.trashed {
                "moved to the trash"
            } else {
                "back from the trash"
            }
            .to_owned(),
        });
    }
    out
}

/// Links of `key` gained (`true`) or lost (`false`).
fn edge_changes(before: &World, after: &World, key: &Key) -> Vec<(bool, Key)> {
    let others = |world: &World| -> BTreeSet<Key> {
        world
            .edges
            .iter()
            .filter_map(|edge| {
                if edge.to == *key && edge.via != Via::About {
                    Some(edge.from.clone())
                } else {
                    None
                }
            })
            .collect()
    };
    let (a, b) = (others(before), others(after));
    let mut out: Vec<(bool, Key)> = b.difference(&a).map(|key| (true, key.clone())).collect();
    out.extend(a.difference(&b).map(|key| (false, key.clone())));
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::{
        create_money_minor, edit_text_value, event_day_reschedule, live_account_id,
        live_category_id, live_rule_category, says_yes, task_day_reschedule,
        transaction_categorize_inverse,
    };
    use crate::native::door::{
        AtomicDone, AtomicFailure, AtomicPlan, Call, Door, Ran, Window, WindowQuery,
    };
    use crate::native::meta::Kind;
    use crate::native::session::{Flags, Inverse as SessionInverse, Session};
    use crate::native::world::{Row, SEALED, Val};
    use centraid_domain::row::{Cell, Row as DoorRow};
    use serde_json::Value;

    fn row(kind: Kind, id: &str, name: &str, trashed: bool) -> Row {
        Row {
            kind,
            id: id.to_owned(),
            name: name.to_owned(),
            date: None,
            fields: BTreeMap::new(),
            trashed,
            created: String::new(),
            updated: String::new(),
            extra: BTreeMap::new(),
        }
    }

    struct RetryUndoDoor {
        fail_once: AtomicBool,
        batches: AtomicUsize,
    }

    impl Door for RetryUndoDoor {
        fn table(&self, table: &str, _: &str, _: &str, _: &str) -> Result<Vec<DoorRow>, String> {
            if table == "vault" {
                return Ok(vec![BTreeMap::from([
                    ("id".to_owned(), Cell::Text("vault".to_owned())),
                    ("self_id".to_owned(), Cell::Text("member".to_owned())),
                    ("currency".to_owned(), Cell::Text("USD".to_owned())),
                ])]);
            }
            Ok(Vec::new())
        }

        fn table_where(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &[String],
        ) -> Result<Vec<DoorRow>, String> {
            Ok(Vec::new())
        }

        fn window(&self, _: &WindowQuery<'_>) -> Result<Window, String> {
            Ok(Window::default())
        }

        fn search(
            &self,
            _: &str,
            _: &str,
            _: usize,
        ) -> Result<Vec<centraid_search::Target>, String> {
            Ok(Vec::new())
        }

        fn act(&self, _: &Call, _: Value) -> Result<Ran, String> {
            Err("undo must use the atomic path".to_owned())
        }

        fn act_atomic(&self, plan: &mut dyn AtomicPlan) -> Result<AtomicDone, AtomicFailure> {
            self.batches.fetch_add(1, Ordering::SeqCst);
            let fail = self.fail_once.swap(false, Ordering::SeqCst);
            let mut ran = Vec::new();
            while let Some(step) = plan.next(&ran) {
                if fail && ran.len() == 1 {
                    return Err(AtomicFailure {
                        step: 1,
                        ran: None,
                        reason: format!("{} refused", step.call.command),
                        locked: false,
                    });
                }
                ran.push(Ran {
                    ok: true,
                    output: Value::Null,
                    reason: None,
                    predicate: None,
                    inverse: None,
                });
            }
            Ok(AtomicDone {
                runs: ran,
                ..AtomicDone::default()
            })
        }

        fn advance(&self) {}

        fn now_ms(&self) -> i64 {
            0
        }

        fn mint_id(&self) -> String {
            format!("undo-key-{}", self.batches.load(Ordering::SeqCst))
        }
    }

    #[test]
    fn a_refused_multi_step_undo_keeps_its_eligibility_for_retry() {
        let door = RetryUndoDoor {
            fail_once: AtomicBool::new(true),
            batches: AtomicUsize::new(0),
        };
        let mut session = Session::with_door(
            Box::new(door),
            "2026-11-28T12:00".parse().expect("valid time"),
            "",
            Flags::default(),
        )
        .expect("session loads");
        session.turn = 2;
        session.writes.push((
            1,
            vec![
                SessionInverse {
                    act: Call::bare("entity.restore"),
                    input: serde_json::json!({"id":"first"}),
                    key: (Kind::Task, "first".to_owned()),
                },
                SessionInverse {
                    act: Call::bare("entity.restore"),
                    input: serde_json::json!({"id":"second"}),
                    key: (Kind::Task, "second".to_owned()),
                },
            ],
            Vec::new(),
        ));

        let refusal = session
            .undo()
            .expect_err("second inverse refuses atomically");
        assert!(refusal.contains("entity.restore refused"), "{refusal}");
        assert!(
            !session.undone.contains(&1),
            "a refused Undo remains eligible"
        );
        session.undo().expect("the same Undo can be retried");
        assert!(
            session.undone.contains(&1),
            "successful retry is remembered"
        );
        assert_eq!(session.door.mint_id(), "undo-key-2");
    }

    #[test]
    fn a_day_only_move_keeps_a_zoned_event_clock_duration_and_dst_reading() {
        let mut event = row(Kind::Event, "e1", "Morning", false);
        event.date = Some(crate::native::dates::Stamp::parse("2026-03-07T09:00").unwrap());
        event.fields.insert("duration", Val::Num(60));
        event.extra.insert("timing", "zoned".to_owned());
        event.extra.insert("zone", "America/Los_Angeles".to_owned());
        event
            .extra
            .insert("starts_raw", "2026-03-07T17:00:00Z".to_owned());
        event
            .extra
            .insert("ends_raw", "2026-03-07T18:00:00Z".to_owned());
        let moved = event_day_reschedule(&event, "2026-03-08".parse().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(moved.starts, "2026-03-08T16:00:00.000Z");
        assert_eq!(moved.ends, "2026-03-08T17:00:00.000Z");
        assert_eq!(moved.timing, "zoned");
        assert_eq!(moved.zone.as_deref(), Some("America/Los_Angeles"));
    }

    #[test]
    fn money_inputs_are_exact_minor_units_with_checked_bounds() {
        assert_eq!(
            create_money_minor(Some("90071992547409.93"), "USD"),
            Ok(9_007_199_254_740_993)
        );
        assert_eq!(create_money_minor(Some("100"), "JPY"), Ok(100));
        assert_eq!(create_money_minor(Some("1.234"), "KWD"), Ok(1_234));
        assert_eq!(create_money_minor(Some("1.00"), "USD"), Ok(100));
        assert_eq!(create_money_minor(Some("-1.00"), "USD"), Ok(-100));
        assert_eq!(
            create_money_minor(Some("-92233720368547758.08"), "USD"),
            Ok(i64::MIN)
        );
        assert!(create_money_minor(Some("1.005"), "USD").is_err());
        assert_eq!(create_money_minor(Some("1,234.56"), "USD"), Ok(123_456));
        for invalid in ["NaN", "inf", "-inf", "92233720368547758.08", "1e40"] {
            assert!(
                create_money_minor(Some(invalid), "USD").is_err(),
                "{invalid}"
            );
        }
        assert!(create_money_minor(Some("-92233720368547758.09"), "USD").is_err());
    }

    #[test]
    fn a_day_only_zoned_move_refuses_a_dst_gap_and_uses_the_earlier_overlap() {
        let mut event = row(Kind::Event, "e1", "Clock", false);
        event.date = Some(crate::native::dates::Stamp::parse("2026-03-07T02:30").unwrap());
        event.fields.insert("duration", Val::Num(60));
        event.extra.insert("timing", "zoned".to_owned());
        event.extra.insert("zone", "America/Los_Angeles".to_owned());
        assert!(event_day_reschedule(&event, "2026-03-08".parse().unwrap()).is_err());

        event.date = Some(crate::native::dates::Stamp::parse("2026-10-31T01:30").unwrap());
        let moved = event_day_reschedule(&event, "2026-11-01".parse().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(moved.starts, "2026-11-01T08:30:00.000Z");
        assert_eq!(moved.ends, "2026-11-01T09:30:00.000Z");
    }

    #[test]
    fn a_task_day_only_move_keeps_its_floating_or_zoned_clock() {
        let mut task = row(Kind::Task, "t1", "Call", false);
        task.date = Some(crate::native::dates::Stamp::parse("2026-03-07T09:00").unwrap());
        task.extra.insert("due_timing", "floating".to_owned());
        assert_eq!(
            task_day_reschedule(&task, "2026-03-08".parse().unwrap())
                .unwrap()
                .unwrap(),
            ("2026-03-08T09:00".to_owned(), None)
        );

        task.extra.insert("due_timing", "zoned".to_owned());
        task.extra
            .insert("due_zone", "America/Los_Angeles".to_owned());
        assert_eq!(
            task_day_reschedule(&task, "2026-03-08".parse().unwrap())
                .unwrap()
                .unwrap(),
            (
                "2026-03-08T16:00:00.000Z".to_owned(),
                Some("America/Los_Angeles".to_owned())
            )
        );
    }

    fn locker_row_with_sealed_notes() -> Row {
        Row {
            kind: Kind::LockerItem,
            id: "locker-item".to_owned(),
            name: "Account".to_owned(),
            date: None,
            fields: BTreeMap::from([("notes", Val::Text(SEALED.to_owned()))]),
            trashed: false,
            created: String::new(),
            updated: String::new(),
            extra: BTreeMap::new(),
        }
    }

    #[test]
    fn appending_to_a_sealed_locker_field_is_refused_without_using_the_presence_marker() {
        let row = locker_row_with_sealed_notes();
        assert_eq!(
            edit_text_value(&row, "notes", true, &serde_json::json!("new")),
            Err("error: a sealed Locker field cannot be appended to.".to_owned())
        );
        assert_eq!(
            edit_text_value(&row, "notes", false, &serde_json::json!("replacement")),
            Ok("replacement".to_owned())
        );
    }

    #[test]
    fn a_plain_yes_is_a_yes() {
        for message in [
            "yes",
            "Yes.",
            "yes please",
            "yeah go ahead",
            "ok do it",
            "okay",
            "sure",
            "yep!",
            "all of them",
            "yes, delete them all",
            "go ahead",
            "confirmed",
            "Sí, adelante todo",
        ] {
            assert!(says_yes(message), "{message}");
        }
    }

    #[test]
    fn a_no_a_narrowing_or_an_addition_is_not_a_yes() {
        for message in [
            "",
            "no",
            "nope, wait",
            "yes but only the done ones",
            "fine just the ones i already finished, keep the open",
            "yes keep the open ones",
            "yes and the events too",
            "yes, also the notes",
            "don't",
            "no don\u{2019}t do it",
            "do not delete them",
            "never mind",
            "stop",
            "cancel that",
            "what is left on the list",
            "delete them",
            "yes it is fine to delete them all but first tell me what is on the list again please",
        ] {
            assert!(!says_yes(message), "{message}");
        }
    }

    #[test]
    fn money_create_requires_a_finite_in_range_amount() {
        for amount in [
            None,
            Some(""),
            Some("$12.50"),
            Some("twelve"),
            Some("NaN"),
            Some("inf"),
            Some("1e308"),
        ] {
            assert!(
                create_money_minor(amount, "USD").is_err(),
                "unexpectedly accepted amount {amount:?}"
            );
        }
        assert_eq!(create_money_minor(Some("12.50"), "USD"), Ok(1_250));
        assert_eq!(
            create_money_minor(Some("-92233720368547758.08"), "USD"),
            Ok(i64::MIN)
        );
        assert!(create_money_minor(Some("92233720368547758.08"), "USD").is_err());
    }

    #[test]
    fn money_create_requires_the_named_live_account_and_rule_category() {
        let mut world = crate::native::world::World::default();
        world.rows.insert(
            (Kind::Account, "checking-1".to_owned()),
            row(Kind::Account, "checking-1", "Checking", false),
        );
        world.rows.insert(
            (Kind::Category, "category:food.dining".to_owned()),
            row(Kind::Category, "category:food.dining", "Dining out", false),
        );
        world.rows.insert(
            (Kind::Category, "category:retired".to_owned()),
            row(Kind::Category, "category:retired", "Old", true),
        );

        assert!(live_account_id(&world, None).is_err());
        assert!(live_account_id(&world, Some("misspelled account")).is_err());
        assert_eq!(
            live_account_id(&world, Some("Checking")),
            Ok("checking-1".to_owned())
        );
        assert!(live_rule_category(&world, None).is_err());
        assert!(live_rule_category(&world, Some("misspelled category")).is_err());
        assert!(live_category_id(&world, "Old").is_err());
        assert_eq!(
            live_rule_category(&world, Some("Dining out")),
            Ok("category:food.dining".to_owned())
        );
    }

    #[test]
    fn duplicate_account_and_category_titles_require_an_exact_identity() {
        let mut world = crate::native::world::World::default();
        for (id, title, currency) in [("account-a", "Cash", "USD"), ("account-b", "Cash", "JPY")] {
            let mut account = row(Kind::Account, id, title, false);
            account
                .fields
                .insert("currency", Val::Text(currency.to_owned()));
            world.rows.insert((Kind::Account, id.to_owned()), account);
        }
        for (id, title, key) in [
            ("category-a", "Other", "income.other"),
            ("category-b", "Other", "shopping.other"),
        ] {
            let mut category = row(Kind::Category, id, title, false);
            category.fields.insert("key", Val::Text(key.to_owned()));
            world.rows.insert((Kind::Category, id.to_owned()), category);
        }

        assert!(live_account_id(&world, Some("Cash")).is_err());
        assert_eq!(
            live_account_id(&world, Some("account-b")),
            Ok("account-b".to_owned())
        );
        assert!(live_category_id(&world, "Other").is_err());
        assert_eq!(
            live_category_id(&world, "shopping.other"),
            Ok("category-b".to_owned())
        );
        assert_eq!(
            live_category_id(&world, "category-a"),
            Ok("category-a".to_owned())
        );
    }

    #[test]
    fn transaction_categorize_undo_uses_exact_bounded_split_projection() {
        let mut txn = row(Kind::Transaction, "txn-1", "Dinner", false);
        txn.extra.insert("txn_category_id", "category-b".to_owned());
        txn.extra.insert("txn_split_count", "1".to_owned());
        txn.extra.insert("txn_splits_complete", "true".to_owned());
        txn.extra.insert(
            "txn_splits_json",
            r#"[{"category_id":"category-b","amount_minor":-1250,"memo":"lunch"}]"#.to_owned(),
        );
        let one = transaction_categorize_inverse(&txn).expect("single split inverse");
        assert_eq!(one.act.command, "txn.categorize");
        assert_eq!(one.input["category_id"], "category-b");

        txn.extra.insert("txn_split_count", "2".to_owned());
        txn.extra.insert(
            "txn_splits_json",
            r#"[{"category_id":"category-b","amount_minor":-700,"memo":"food"},{"category_id":"category-a","amount_minor":-550,"memo":null}]"#
                .to_owned(),
        );
        let multi = transaction_categorize_inverse(&txn).expect("multi split inverse");
        assert_eq!(multi.act.command, "txn.split");
        assert_eq!(multi.input["parts"][0]["category_id"], "category-b");
        assert_eq!(multi.input["parts"][0]["amount_minor"], -700);
        assert_eq!(multi.input["parts"][0]["memo"], "food");
        assert_eq!(multi.input["parts"][1]["category_id"], "category-a");
        assert_eq!(multi.input["parts"][1]["amount_minor"], -550);
        assert!(multi.input["parts"][1]["memo"].is_null());

        txn.extra.insert("txn_split_count", "0".to_owned());
        txn.extra.insert("txn_category_id", String::new());
        txn.extra.insert("txn_splits_json", "[]".to_owned());
        let uncat = transaction_categorize_inverse(&txn).expect("uncategorized inverse");
        assert_eq!(uncat.act.command, "txn.categorize");
        assert!(uncat.input["category_id"].is_null());

        txn.extra.insert("txn_splits_complete", "false".to_owned());
        assert!(transaction_categorize_inverse(&txn).is_err());
    }
}
