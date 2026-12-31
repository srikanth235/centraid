//! Core [`VaultDoor`] implementation: SQLite `SAVEPOINT assist_preview` dry-run previewer,
//! pre-image staleness verification, atomic commit + `AssistUndo`, live `@s*` SQLite query /
//! pagination / aggregate runner (a repeating event is read day by day), `@e*` revalidation, and
//! Locker zero-secret enforcement.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::check::CheckError;
use centraid_assist::exec::{ActCall, Handle, ReadPlan, SlotValue};
use centraid_assist::ground::{CeixHit, ScreenFocus};
use centraid_assist::result::{CARD_CAP, Card};
use centraid_assist::state::{EntityHandle, Proposal, SessionState, WorkingSet};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, StarterRead, TurnSource, VaultDoor,
};
use centraid_vault::commands::Registry;
use centraid_vault::rusqlite::OptionalExtension;
use centraid_vault::{Principal, Vault};
use serde_json::{Map, Value};

use crate::events::{ChangeFeed, EventQueue};

const MAX_ATOMIC_STEPS: usize = 512;
pub(super) const CANCEL_SERIES: &str = "Cancels all repeating occurrences of this series";

#[derive(Debug, Clone)]
pub struct DetailedPreview {
    pub preview: SavepointPreview,
    pub verbs: Vec<String>,
    pub steps: Vec<wire::AssistPendingStep>,
    pub more: u32,
}

#[derive(Debug, Clone)]
pub struct DetailedCommit {
    pub outcome: CommitOutcome,
    pub undo: Vec<wire::AssistUndo>,
    pub complete_undo: bool,
}

enum ExecutionMode<'a> {
    Preview {
        tz: &'a str,
        pre_images: &'a mut BTreeMap<String, String>,
        observed: &'a mut BTreeMap<String, Value>,
        resolved_calls: &'a mut Vec<ActCall>,
        steps: &'a mut Vec<wire::AssistPendingStep>,
        verbs: &'a mut Vec<String>,
        summary_lines: &'a mut Vec<String>,
        any_destructive: &'a mut bool,
    },
    Commit {
        proposal_id: &'a str,
        receipts: &'a mut Vec<super::changes::Receipt>,
        committed_entities: &'a mut Vec<EntityHandle>,
    },
}

fn preview_abort() -> centraid_vault::VaultError {
    centraid_vault::VaultError::InvalidInput {
        name: "assist.savepoint.preview_rollback".to_owned(),
        detail: "dry-run savepoint rolled back".to_owned(),
    }
}

fn atomic_abort() -> centraid_vault::VaultError {
    centraid_vault::VaultError::InvalidInput {
        name: "assist.atomic.abort".to_owned(),
        detail: "confirmed turn rolled back".to_owned(),
    }
}

fn is_locker_op(op: &str) -> bool {
    op == "locker" || op.starts_with("locker.") || op.starts_with("locker_")
}

fn is_destructive_op(op: &str) -> bool {
    op.contains("delete")
        || op.contains("remove")
        || op.contains("trash")
        || op.contains("cancel")
        || op.contains("settle")
        || op.contains("purge")
        || op.ends_with(".merge")
}

fn needs_owner_confirmation(command: &str, action_name: &str) -> bool {
    let mut matching = centraid_domain::ACTIONS
        .iter()
        .filter(|action| action.command == command);
    if !action_name.is_empty() {
        return matching
            .filter(|action| action.name() == action_name)
            .any(|action| action.confirm == centraid_domain::action::Confirm::Owner);
    }
    matching.any(|action| action.confirm == centraid_domain::action::Confirm::Owner)
}

fn app_for_prefix(prefix: &str) -> &'static str {
    match prefix {
        "task" | "list" | "reminders" => "reminders",
        "event" | "occurrence" | "calendar" => "calendar",
        "person" | "people" => "people",
        "note" | "notebook" | "notes" => "notes",
        "doc" | "document" | "docs" => "docs",
        "txn" | "transaction" | "category" | "rule" | "account" | "budget" | "checkpoint"
        | "money" => "money",
        "health" | "workout" | "measurement" | "daily_figure" | "health_entry" => "health",
        "asset" | "album" | "photo" | "photos" => "photos",
        _ => "",
    }
}

fn paired_undo(app: &str, command: &str, entity_id: &str) -> wire::AssistUndo {
    if matches!(command, "rule.edit" | "rule.delete") {
        return wire::AssistUndo::default();
    }
    let pair = centraid_domain::ACTIONS
        .iter()
        .find(|a| a.command == command)
        .and_then(|decl| match decl.inverse {
            centraid_domain::action::Inverse::Pair(name) => Some(name),
            _ => None,
        });
    match pair {
        Some(name) if !entity_id.is_empty() => wire::AssistUndo {
            app: app.to_owned(),
            action: name.to_owned(),
            input: std::collections::HashMap::from([(
                "id".to_owned(),
                wire::Value {
                    kind: Some(wire::value::Kind::Text(entity_id.to_owned())),
                },
            )]),
        },
        _ => wire::AssistUndo::default(),
    }
}

pub(super) fn resolve_op(op: &str) -> (&'static str, String, String) {
    let canonical_op = op
        .strip_prefix("transaction.")
        .map(|rest| format!("txn.{rest}"));
    if let Some(decl) = centraid_domain::ACTIONS.iter().find(|a| {
        a.command == op
            || canonical_op.as_deref() == Some(a.command)
            || a.name() == op
            || canonical_op.as_deref() == Some(a.name().as_str())
    }) {
        let app = app_for_prefix(decl.kind);
        return (app, decl.name().to_owned(), decl.command.to_owned());
    }
    let resolved = canonical_op.unwrap_or_else(|| op.to_owned());
    let app = app_for_prefix(resolved.split('.').next().unwrap_or_default());
    (app, String::new(), resolved)
}

fn slot_text(slots: &BTreeMap<String, SlotValue>, key: &str) -> Option<String> {
    match slots.get(key)? {
        SlotValue::Text(s) | SlotValue::Enum(s) => Some(s.clone()),
        SlotValue::Bool(b) => Some(b.to_string()),
        SlotValue::Json(v) => v.as_str().map(str::to_owned),
        SlotValue::Handle(Handle::Date(s) | Handle::Money(s) | Handle::Number(s)) => {
            Some(s.clone())
        }
        _ => None,
    }
}

#[must_use]
pub(super) fn proposal_to_wire(
    proposal: &Proposal,
    cached: Option<&wire::AssistPending>,
) -> wire::AssistPending {
    let op = if proposal.op.is_empty() {
        proposal
            .calls
            .first()
            .map(|c| c.op.clone())
            .unwrap_or_default()
    } else {
        proposal.op.clone()
    };
    let editor_route = proposal.editor_route.clone().unwrap_or_default();

    if let Some(c) = cached.filter(|c| c.pending_id == proposal.id) {
        return wire::AssistPending {
            pending_id: proposal.id.clone(),
            verbs: c.verbs.clone(),
            steps: c.steps.clone(),
            destructive: proposal.destructive,
            more: c.more,
            ready: proposal.ready,
            fields: Vec::new(),
            editor_route,
            op,
            can_leave: super::reply::change::can_leave(&proposal.calls),
        };
    }

    let mut verbs = Vec::with_capacity(proposal.calls.len());
    let mut steps = Vec::with_capacity(proposal.calls.len());
    for call in &proposal.calls {
        let (_, _, command) = resolve_op(&call.op);
        let flag = slot_text(&call.slots, "flag");
        let verb = human_step_verb(&command, flag.as_deref());
        let kind = command.split('.').next().unwrap_or("item").to_owned();
        let title = slot_text(&call.slots, "title")
            .or_else(|| slot_text(&call.slots, "name"))
            .unwrap_or_default();
        let when = slot_text(&call.slots, "due")
            .or_else(|| slot_text(&call.slots, "starts"))
            .unwrap_or_default();
        let named = if kind == "entity" { "item" } else { &kind };
        let summary = step_phrase(&command, &verb, named, &title);
        verbs.push(verb.clone());
        steps.push(wire::AssistPendingStep {
            verb,
            kind,
            title,
            summary,
            destructive: is_destructive_op(&command),
            when,
            changes: String::new(),
            id: slot_text(&call.slots, "id").unwrap_or_default(),
        });
    }

    wire::AssistPending {
        pending_id: proposal.id.clone(),
        verbs,
        steps,
        destructive: proposal.destructive,
        more: 0,
        ready: proposal.ready,
        fields: Vec::new(),
        editor_route,
        op,
        can_leave: super::reply::change::can_leave(&proposal.calls),
    }
}

fn human_step_verb(command: &str, flag: Option<&str>) -> String {
    let raw = command.split('.').nth(1).unwrap_or(command);
    let (base, suffix) = match raw.split_once('/') {
        Some((b, s)) => (b, Some(s)),
        None => (raw, flag),
    };
    match (base, suffix) {
        ("set", Some("archived")) => "archive".to_owned(),
        ("clear", Some("archived")) => "unarchive".to_owned(),
        ("set", Some("starred")) => "star".to_owned(),
        ("clear", Some("starred")) => "unstar".to_owned(),
        _ => base.to_owned(),
    }
}

fn people_named(
    conn: &centraid_vault::rusqlite::Connection,
    input: &serde_json::Map<String, Value>,
) -> String {
    let names: Vec<String> = input
        .get("people")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|id| super::query::trusted_entity(conn, id).ok().flatten())
        .map(|person| person.title)
        .collect();
    names.join(", ")
}

fn touch_people_named(conn: &centraid_vault::rusqlite::Connection, touch_id: &str) -> String {
    let Some(id_bytes) = centraid_vault::id::try_parse_id_bytes(touch_id) else {
        return String::new();
    };
    let q = centraid_domain::chat_query::touch_people_named(id_bytes.to_vec());
    conn.query_row(
        &q.sql,
        centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
        |r| r.get::<_, String>(0),
    )
    .unwrap_or_default()
}

fn human_kind_label(kind: &str) -> String {
    match kind {
        "txn" => "transaction".to_owned(),
        other => other.replace('_', " "),
    }
}

fn non_locker_trash_kinds() -> Vec<String> {
    centraid_vault::model::Kind::ALL
        .iter()
        .copied()
        .filter(|k| k.has_trash() && *k != centraid_vault::model::Kind::LockerItem)
        .map(|k| k.as_str().to_owned())
        .collect()
}

fn map_empty_trash_kind(raw: &str) -> Result<Vec<&'static str>, CheckError> {
    let norm = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    match norm.as_str() {
        "" | "all" | "everything" | "trash" | "bin" | "rubbish" => Ok(Vec::new()),
        "locker" | "locker_item" | "locker_items" => Err(CheckError::Other(
            "Locker changes must be made in Locker.".to_owned(),
        )),
        "note" | "notes" => Ok(vec!["note"]),
        "task" | "tasks" | "reminder" | "reminders" | "todo" | "todos" => Ok(vec!["task"]),
        "document" | "documents" | "doc" | "docs" | "file" | "files" => Ok(vec!["document"]),
        "photo" | "photos" | "picture" | "pictures" => Ok(vec!["photo"]),
        "person" | "people" | "contact" | "contacts" => Ok(vec!["person"]),
        "txn" | "txns" | "transaction" | "transactions" | "payment" | "payments" => Ok(vec!["txn"]),
        "account" | "accounts" => Ok(vec!["account"]),
        "album" | "albums" => Ok(vec!["album"]),
        "folder" | "folders" => Ok(vec!["folder"]),
        "notebook" | "notebooks" => Ok(vec!["notebook"]),
        "list" => Ok(vec!["list"]),
        "lists" => Ok(vec!["list", "task_list"]),
        "task_list" | "task_lists" => Ok(vec!["task_list"]),
        "container" | "containers" => Ok(vec![
            "notebook",
            "folder",
            "album",
            "list",
            "task_list",
            "calendar",
        ]),
        "event" | "events" => Ok(vec!["event"]),
        "place" | "places" => Ok(vec!["place"]),
        "workout" | "workouts" => Ok(vec!["workout"]),
        "touch" | "touches" => Ok(vec!["touch"]),
        "calendar" | "calendars" => Ok(vec!["calendar"]),
        "thread" | "threads" | "chat" | "chats" => Ok(vec!["thread"]),
        "reading" | "readings" => Ok(vec!["reading"]),
        other => match centraid_vault::model::Kind::parse(other) {
            Some(k) if k.has_trash() => Ok(vec![k.as_str()]),
            Some(k) => Err(CheckError::Other(format!(
                "a {} has no trash to empty",
                k.noun()
            ))),
            None => Err(CheckError::Other(format!(
                "`{}` is not a kind of thing in this vault",
                raw.trim()
            ))),
        },
    }
}

fn today_iso(tz: &str, now_ms: i64) -> Result<String, CheckError> {
    let zone = centraid_vault::time::zone::FireZone::named(if tz.is_empty() { "UTC" } else { tz })
        .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"))
        .map_err(|e| CheckError::Other(e.to_string()))?;
    let iso = centraid_domain::civil::civil_minute(zone.zoned_parts(now_ms));
    Ok(iso.get(..10).unwrap_or(&iso).to_owned())
}

fn trash_preview_line(
    conn: &centraid_vault::rusqlite::Connection,
    input_map: &Map<String, Value>,
    now_ms: i64,
) -> Option<String> {
    let kinds: Vec<String> = input_map
        .get("kinds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_else(non_locker_trash_kinds);
    if kinds.is_empty() {
        return Some("Trash is already empty".to_owned());
    }
    let due_only = input_map.get("due_only").and_then(Value::as_bool) == Some(true);
    let due_before_ms = due_only.then_some(now_ms);
    let count_q = centraid_domain::chat_query::empty_trash_count(&kinds, due_before_ms);
    let count: i64 = conn
        .query_row(
            &count_q.sql,
            centraid_vault::rusqlite::params_from_iter(super::query::values(&count_q.binds)),
            |r| r.get(0),
        )
        .ok()?;
    if count == 0 {
        return Some("Trash is already empty".to_owned());
    }
    let sample_q = centraid_domain::chat_query::empty_trash_sample(&kinds, due_before_ms, 3);
    let mut stmt = conn.prepare(&sample_q.sql).ok()?;
    let titles: Vec<String> = stmt
        .query_map(
            centraid_vault::rusqlite::params_from_iter(super::query::values(&sample_q.binds)),
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .ok()?
        .filter_map(Result::ok)
        .map(|(title, kind)| {
            let trimmed = title.trim();
            if trimmed.is_empty() {
                format!("Untitled {}", human_kind_label(&kind))
            } else {
                trimmed.to_owned()
            }
        })
        .collect();
    let noun = if count == 1 { "item" } else { "items" };
    if count > 3 {
        Some(format!(
            "Permanently deletes {count} {noun} from Trash: {}, and {} more",
            titles.join(", "),
            count - 3
        ))
    } else {
        Some(format!(
            "Permanently deletes {count} {noun} from Trash: {}",
            titles.join(", ")
        ))
    }
}

fn entity_context_line(
    conn: &centraid_vault::rusqlite::Connection,
    kind: &str,
    id: &str,
    said: Option<&super::said::Said>,
) -> Option<String> {
    let id_bytes = centraid_vault::id::try_parse_id_bytes(id)?;
    match kind {
        "transaction" | "txn" => {
            let q = centraid_domain::chat_query::txn_context(id_bytes.to_vec());
            let (minor, currency, posted_on, account_title): (i64, String, String, String) = conn
                .query_row(
                    &q.sql,
                    centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .ok()?;
            let exp = u32::from(centraid_domain::money::minor_units(&currency));
            let amt = centraid_domain::money::Amount::new(minor.saturating_abs(), &currency, exp);
            let amt_text = centraid_domain::money::format(&amt, "en");
            let date_text = super::said::Said::human_iso_date(&posted_on).unwrap_or(posted_on);
            Some(format!("{amt_text} · {date_text} · {account_title}"))
        }
        "event" => {
            let q = centraid_domain::chat_query::event_span(id_bytes.to_vec());
            let (starts, ends): (String, Option<String>) = conn
                .query_row(
                    &q.sql,
                    centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok()?;
            let when = said
                .and_then(|s| s.event_span(&starts, ends.as_deref()))
                .unwrap_or(starts);
            Some(when)
        }
        "task" => {
            let q = centraid_domain::chat_query::task_due(id_bytes.to_vec());
            let due: Option<String> = conn
                .query_row(
                    &q.sql,
                    centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
                    |r| r.get(0),
                )
                .ok()?;
            let due = due?;
            let when = said
                .and_then(|s| s.when(&due))
                .or_else(|| super::said::Said::human_iso_date(&due))
                .unwrap_or(due);
            Some(format!("Due: {when}"))
        }
        _ => None,
    }
}

fn event_rule_row(
    conn: &centraid_vault::rusqlite::Connection,
    id: &str,
) -> Option<(String, String, String, Option<String>)> {
    let id_bytes = centraid_vault::id::try_parse_id_bytes(id)?;
    let q = centraid_domain::chat_query::event_rule(id_bytes.to_vec());
    let (rule, starts, timing, zone): (Option<String>, String, String, Option<String>) = conn
        .query_row(
            &q.sql,
            centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok()?;
    let rule = rule.filter(|r| !r.trim().is_empty())?;
    Some((rule, starts, timing, zone))
}

fn resolve_event_occurrence_start(
    conn: &centraid_vault::rusqlite::Connection,
    id: &str,
    occ_day: &str,
) -> Result<Option<String>, CheckError> {
    let Some((rule, starts, timing, zone_name)) = event_rule_row(conn, id) else {
        return Ok(None);
    };
    let semantics = centraid_vault::time::recurrence::Semantics::from_stored(Some(&timing));
    let Some((from, to)) = centraid_vault::time::occurrence::search_window(occ_day, 2) else {
        return Err(CheckError::Other(format!(
            "Couldn't check occurrences on {occ_day}."
        )));
    };
    let zone = zone_name
        .as_deref()
        .and_then(|name| centraid_vault::time::zone::FireZone::named(name).ok());
    let mut input = centraid_vault::time::recurrence::ExpandInput::new(&rule, &starts, &from, &to)
        .with_semantics(semantics)
        .at_most(16);
    input.zone = zone.as_ref();
    let hit = centraid_vault::time::recurrence::expand(&input)
        .into_iter()
        .find(|occ| occ.wall_start.get(..10) == Some(occ_day));
    let Some(occ) = hit else {
        let label =
            super::said::Said::human_iso_date(occ_day).unwrap_or_else(|| occ_day.to_owned());
        return Err(CheckError::Other(format!(
            "That event doesn't repeat on {label}."
        )));
    };
    let key = match semantics {
        centraid_vault::time::recurrence::Semantics::Zoned => occ.wall_start,
        centraid_vault::time::recurrence::Semantics::Floating => {
            occ.wall_start.chars().take(16).collect()
        }
        centraid_vault::time::recurrence::Semantics::AllDay => {
            occ.wall_start.chars().take(10).collect()
        }
    };
    Ok(Some(key))
}

fn owner_person_of_child(
    conn: &centraid_vault::rusqlite::Connection,
    command: &str,
    slots: &BTreeMap<String, SlotValue>,
) -> Option<EntityHandle> {
    let key = match command {
        "person.edit_date" | "person.remove_date" => "date_id",
        "person.remove_contact_point" | "person.prefer_contact_point" => "point_id",
        _ => return None,
    };
    let child_id = match slots.get(key) {
        Some(SlotValue::Text(s) | SlotValue::Handle(Handle::Entity(s))) => s.as_str(),
        _ => return None,
    };
    let bytes = centraid_vault::id::try_parse_id_bytes(child_id)?.to_vec();
    let q = match command {
        "person.edit_date" | "person.remove_date" => {
            centraid_domain::chat_query::person_date_owner(bytes)
        }
        _ => centraid_domain::chat_query::contact_point_owner(bytes),
    };
    let (raw_pid, title): (Vec<u8>, String) = conn
        .query_row(
            &q.sql,
            centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()?;
    let entity_id = centraid_vault::id::format_id_bytes(&raw_pid).ok()?;
    Some(EntityHandle {
        kind: "person".to_owned(),
        entity_id,
        title,
        handle: String::new(),
        exact: false,
        last_committed: false,
        deleted: false,
    })
}

/// What a step does, in words: never a command's own name.
fn step_phrase(command: &str, verb: &str, kind: &str, title: &str) -> String {
    let quoted = if title.is_empty() {
        String::new()
    } else {
        format!(" \"{title}\"")
    };
    let person = if title.is_empty() {
        "a person".to_owned()
    } else {
        title.to_owned()
    };
    let figure = if title.is_empty() { "a figure" } else { title };
    match command {
        "entity.empty_trash" => "empty Trash".to_owned(),
        "entity.purge" if title.is_empty() => "permanently delete".to_owned(),
        "entity.purge" => format!("permanently delete{quoted}"),
        "entity.trash" if title.is_empty() => "move to Trash".to_owned(),
        "touch.log" if title.is_empty() => "log a catch-up".to_owned(),
        "touch.log" => format!("log a catch-up with {title}"),
        "touch.edit" if title.is_empty() => "edit a catch-up".to_owned(),
        "touch.edit" => format!("edit the catch-up with {title}"),
        "measurement.log" | "reading.add" => format!("log {figure}"),
        "measurement.clear" => format!("clear {figure}"),
        "reading.edit" => format!("edit {figure}"),
        "person.save_contact_point" => format!("save contact details for {person}"),
        "person.remove_contact_point" => format!("remove contact details for {person}"),
        "person.prefer_contact_point" => format!("set preferred contact details for {person}"),
        "person.add_date" => format!("add a date for {person}"),
        "person.edit_date" => format!("change a date for {person}"),
        "person.remove_date" => format!("remove a date for {person}"),
        "person.add_note" => format!("add a note about {person}"),
        "person.add_org" | "person.edit_org" => format!("save work details for {person}"),
        "person.remove_org" => format!("remove work details for {person}"),
        "person.add_relationship" => format!("add a relationship for {person}"),
        "person.set_avatar" => format!("set the picture of {person}"),
        "event.add_guest" => format!("add a guest to event{quoted}"),
        "event.respond" => format!("reply to event{quoted}"),
        "event.edit_occurrence" => format!("edit one day of event{quoted}"),
        "event.split" => format!("edit this and later days of event{quoted}"),
        "budget.set" => format!("set budget{quoted}"),
        "budget.set_carry" => format!("set budget rollover{quoted}"),
        "checkpoint.record" => format!("record balance{quoted}"),
        "account.set_opening" => format!("set opening balance{quoted}"),
        "txn.link_transfer" => format!("mark as a transfer{quoted}"),
        "txn.unlink_transfer" => format!("unmark the transfer{quoted}"),
        _ => format!(
            "{} {}{quoted}",
            verb.replace('_', " "),
            human_kind_label(kind)
        ),
    }
}

pub struct CoreDoor {
    vault: Arc<Mutex<Option<Vault>>>,
    registry: Arc<Registry>,
    locker_session: Arc<Mutex<Option<crate::handle::LockerSession>>>,
    events: Arc<EventQueue>,
    owner: Principal,
    plane: crate::phone::Plane,
    seq: AtomicU64,
    source: TurnSource,
    focused: String,
    visible: Vec<String>,
    working_sets: Mutex<Vec<WorkingSet>>,
    pub(super) pending: Mutex<Option<wire::AssistPending>>,
    twelve: bool,
}

impl CoreDoor {
    pub(crate) fn new(
        vault: Arc<Mutex<Option<Vault>>>,
        registry: Arc<Registry>,
        locker_session: Arc<Mutex<Option<crate::handle::LockerSession>>>,
        events: Arc<EventQueue>,
        owner: Principal,
        plane: crate::phone::Plane,
        twelve: bool,
    ) -> Self {
        Self {
            vault,
            registry,
            locker_session,
            events,
            owner,
            plane,
            seq: AtomicU64::new(0),
            source: TurnSource::Text,
            focused: String::new(),
            visible: Vec::new(),
            working_sets: Mutex::default(),
            pending: Mutex::default(),
            twelve,
        }
    }

    pub(super) fn with_source(mut self, request: &wire::AssistSendRequest) -> Self {
        self.source = if !request.attachments.is_empty() {
            TurnSource::Attachment
        } else if request.starter && !request.regenerate {
            TurnSource::Starter
        } else {
            TurnSource::Text
        };
        self
    }

    pub(super) fn with_focus(mut self, focused: &str, visible: &[String]) -> Self {
        self.focused = focused.to_owned();
        self.visible = visible.iter().take(CARD_CAP).cloned().collect();
        self
    }

    pub(super) fn with_working_sets(self, sets: &[WorkingSet]) -> Self {
        *self
            .working_sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = sets.to_vec();
        self
    }

    fn with<T>(&self, body: impl FnOnce(&Vault) -> Result<T, String>) -> Result<T, String> {
        let held = self.vault.lock().unwrap_or_else(PoisonError::into_inner);
        let vault = held
            .as_ref()
            .ok_or_else(|| "this core holds no vault".to_owned())?;
        body(vault)
    }

    fn next_id(&self, prefix: &str) -> String {
        if let Ok(uuid) = self.with(|vault| Ok(vault.ids().next())) {
            return format!("{prefix}-{uuid}");
        }
        let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        format!("{prefix}-{n}")
    }

    fn execute_steps(
        &self,
        vault: &Vault,
        outer: &centraid_vault::CommitTx<'_>,
        expanded: &[ActCall],
        changes: &ChangeFeed,
        mode: &mut ExecutionMode<'_>,
    ) -> Result<Option<CheckError>, centraid_vault::VaultError> {
        let mut cursor = 0;
        let mut chain_ids: Vec<String> = Vec::new();
        let mut created_in_chain: BTreeSet<String> = BTreeSet::new();
        // What the proposal trashes, named before any step runs.
        let to_trash: BTreeMap<String, EntityHandle> = expanded
            .iter()
            .filter(|call| resolve_op(&call.op).2 == "entity.trash")
            .filter_map(|call| match call.slots.get("id") {
                Some(SlotValue::Text(id) | SlotValue::Handle(Handle::Entity(id))) => {
                    let found = super::query::trusted_entity(outer.connection(), id).ok()??;
                    Some((id.clone(), found))
                }
                _ => None,
            })
            .collect();
        if let ExecutionMode::Preview { pre_images, .. } = mode {
            for id in to_trash.keys() {
                if !pre_images.contains_key(id) {
                    let now = super::changes::snapshot(outer.connection(), id)?;
                    pre_images.insert(id.clone(), super::changes::digest(&now));
                }
            }
        }

        for (idx, call) in expanded.iter().enumerate() {
            if is_locker_op(&call.op) {
                return Ok(Some(CheckError::Other(
                    "Locker changes must be made in Locker.".to_owned(),
                )));
            }
            let (app, mut action_name, mut command) = resolve_op(&call.op);
            if needs_owner_confirmation(&command, &action_name) {
                return Ok(Some(CheckError::Other(
                    "This action requires owner confirmation in its app.".to_owned(),
                )));
            }

            let target_id_hint = match call.slots.get("id") {
                Some(SlotValue::Handle(Handle::Entity(id))) => Some(id.clone()),
                Some(SlotValue::Handle(h)) => resolve_handle(h, &chain_ids)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned)),
                Some(SlotValue::Text(s)) => Some(s.clone()),
                _ => None,
            };
            let pre_entity = if let Some(target_id) = target_id_hint.as_deref()
                && !target_id.is_empty()
                && !created_in_chain.contains(target_id)
            {
                super::query::trusted_entity(outer.connection(), target_id)
                    .ok()
                    .flatten()
                    .or_else(|| {
                        (command == "entity.purge")
                            .then(|| {
                                let bytes = centraid_vault::id::try_parse_id_bytes(target_id)?;
                                let q =
                                    centraid_domain::chat_query::entity_kind_and_title_any_state(
                                        bytes.to_vec(),
                                    );
                                let (raw_kind, title): (String, String) = outer
                                    .connection()
                                    .query_row(
                                        &q.sql,
                                        centraid_vault::rusqlite::params_from_iter(
                                            super::query::values(&q.binds),
                                        ),
                                        |r| Ok((r.get(0)?, r.get(1)?)),
                                    )
                                    .ok()?;
                                let kind = super::query::normalize_entity_kind(&raw_kind).or_else(
                                    || (!raw_kind.starts_with("locker")).then_some(raw_kind),
                                )?;
                                Some(EntityHandle {
                                    kind,
                                    entity_id: target_id.to_owned(),
                                    title,
                                    handle: String::new(),
                                    exact: false,
                                    last_committed: false,
                                    deleted: false,
                                })
                            })
                            .flatten()
                    })
            } else {
                owner_person_of_child(outer.connection(), &command, &call.slots)
            };
            let held = (command == "entity.trash" && pre_entity.is_none())
                .then(|| target_id_hint.as_deref().and_then(|id| to_trash.get(id)))
                .flatten();
            let already_taken = held.is_some();
            let pre_entity = pre_entity.or_else(|| held.cloned());
            let op_kind = call.op.split('.').next().unwrap_or_default();
            if let Some(ent) = &pre_entity
                && !matches!(op_kind, "entity" | "flag" | "tag")
                && !centraid_assist::exec::reference_accepts(op_kind, "id", &ent.kind)
            {
                return Ok(Some(CheckError::TypeMismatch {
                    field: "id".to_owned(),
                    kind: op_kind.to_owned(),
                }));
            }

            let step_tz = match mode {
                ExecutionMode::Preview { tz, .. } => *tz,
                ExecutionMode::Commit { .. } => "UTC",
            };
            let mut input_map = match resolve_slots(
                outer.connection(),
                &action_name,
                &command,
                &call.slots,
                &chain_ids,
                step_tz,
                vault.clock().now_ms(),
            ) {
                Ok(map) => map,
                Err(err) => return Ok(Some(err)),
            };

            let mut occ_rewrite: Option<(&'static str, String)> = None;
            let mut cancels_whole_series = false;
            if matches!(command.as_str(), "event.cancel" | "event.edit") {
                let occ_date = input_map.remove("occurrence_date").and_then(|v| {
                    v.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                });
                let event_id = input_map
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_default();
                let is_recurring =
                    !event_id.is_empty() && event_rule_row(outer.connection(), &event_id).is_some();
                if is_recurring {
                    if let Some(occ_day) = occ_date.as_deref().filter(|d| is_iso_day(d))
                        && (command == "event.cancel" || !input_map.contains_key("rule"))
                    {
                        let orig = match resolve_event_occurrence_start(
                            outer.connection(),
                            &event_id,
                            occ_day,
                        ) {
                            Ok(Some(key)) => key,
                            Ok(None) => String::new(),
                            Err(err) => return Ok(Some(err)),
                        };
                        if !orig.is_empty() {
                            let formatted_day = super::said::Said::human_iso_date(occ_day)
                                .unwrap_or_else(|| occ_day.to_owned());
                            let was_cancel = command == "event.cancel";
                            if was_cancel {
                                command = "event.edit_occurrence".to_owned();
                                action_name = "edit_occurrence".to_owned();
                                let kept_rev = input_map.get("expected_rev").cloned();
                                input_map.clear();
                                input_map.insert("id".to_owned(), Value::String(event_id));
                                input_map.insert("original_start".to_owned(), Value::String(orig));
                                input_map
                                    .insert("action".to_owned(), Value::String("skip".to_owned()));
                                if let Some(rev) = kept_rev {
                                    input_map.insert("expected_rev".to_owned(), rev);
                                }
                                occ_rewrite = Some(("cancel", formatted_day));
                            } else {
                                const ALLOWED: &[&str] = &[
                                    "id",
                                    "title",
                                    "description",
                                    "starts",
                                    "ends",
                                    "timing",
                                    "zone",
                                    "url",
                                    "conference_url",
                                    "location",
                                    "lat",
                                    "lon",
                                    "place_id",
                                    "expected_rev",
                                ];
                                let can_override =
                                    input_map.keys().all(|k| ALLOWED.contains(&k.as_str()));
                                if can_override {
                                    command = "event.edit_occurrence".to_owned();
                                    action_name = "edit_occurrence".to_owned();
                                    input_map
                                        .insert("original_start".to_owned(), Value::String(orig));
                                    input_map.insert(
                                        "action".to_owned(),
                                        Value::String("override".to_owned()),
                                    );
                                    occ_rewrite = Some(("edit", formatted_day));
                                }
                            }
                        }
                    } else if command == "event.cancel" {
                        cancels_whole_series = true;
                    }
                }
            }

            super::changes::protect_measurement(outer.connection(), &command, &input_map)?;

            if let ExecutionMode::Preview { pre_images, .. } = mode
                && let Some(target_id) = input_map.get("id").and_then(Value::as_str)
                && !target_id.is_empty()
                && !created_in_chain.contains(target_id)
                && !pre_images.contains_key(target_id)
            {
                let digest = super::changes::digest(&super::changes::snapshot(
                    outer.connection(),
                    target_id,
                )?);
                pre_images.insert(target_id.to_owned(), digest);
            }

            let is_create = mints_id(&command);
            if is_create && let Some(Value::String(title)) = input_map.get_mut("title") {
                *title = super::reply::opening(title);
            }
            let mut resolved_call = call.clone();
            if matches!(mode, ExecutionMode::Preview { .. }) {
                for key in ["account_id", "posted_on", "opening_on", "day"] {
                    let should_keep = match key {
                        "opening_on" => {
                            matches!(command.as_str(), "account.add" | "account.set_opening")
                        }
                        "day" => command == "checkpoint.record",
                        _ => true,
                    };
                    if should_keep
                        && !resolved_call.slots.contains_key(key)
                        && let Some(val) = input_map.get(key).and_then(Value::as_str)
                        && !val.is_empty()
                    {
                        let slot_val = if key == "account_id" {
                            SlotValue::Handle(Handle::Entity(val.to_owned()))
                        } else {
                            SlotValue::Text(val.to_owned())
                        };
                        resolved_call.slots.insert(key.to_owned(), slot_val);
                    }
                }
            }
            if is_create && !input_map.contains_key("id") {
                let minted = vault.ids().next();
                if matches!(mode, ExecutionMode::Preview { .. }) {
                    resolved_call
                        .slots
                        .insert("id".into(), SlotValue::Text(minted.clone()));
                    created_in_chain.insert(minted.clone());
                }
                input_map.insert("id".to_owned(), Value::String(minted));
            }

            let preview_said = match mode {
                ExecutionMode::Preview { tz, .. } => {
                    super::said::Said::new(tz, self.twelve, vault.clock().now_ms())
                }
                ExecutionMode::Commit { .. } => None,
            };
            let rule_before = matches!(mode, ExecutionMode::Preview { .. })
                .then(|| {
                    matches!(command.as_str(), "rule.edit" | "rule.delete")
                        .then(|| {
                            let id = input_map.get("id").and_then(Value::as_str)?;
                            centraid_domain::read::door::run_on(
                                outer.connection(),
                                &centraid_domain::apps::money::RULE_BY_ID,
                                &centraid_domain::read::Args::new().text("id", id),
                            )
                            .ok()?
                            .rows
                            .into_iter()
                            .next()
                        })
                        .flatten()
                })
                .flatten();
            let merge_names = matches!(mode, ExecutionMode::Preview { .. })
                .then(|| {
                    matches!(
                        command.as_str(),
                        "person.merge" | "place.merge" | "concept.merge"
                    )
                    .then(|| {
                        let from_id = input_map.get("from").and_then(Value::as_str)?;
                        let into_id = input_map.get("into").and_then(Value::as_str)?;
                        let from_title = super::query::trusted_entity(outer.connection(), from_id)
                            .ok()??
                            .title;
                        let into_title = super::query::trusted_entity(outer.connection(), into_id)
                            .ok()??
                            .title;
                        Some((from_title, into_title))
                    })
                    .flatten()
                })
                .flatten();
            let trash_preview = matches!(mode, ExecutionMode::Preview { .. })
                .then(|| {
                    (command == "entity.empty_trash")
                        .then(|| {
                            trash_preview_line(
                                outer.connection(),
                                &input_map,
                                vault.clock().now_ms(),
                            )
                        })
                        .flatten()
                })
                .flatten();
            let context_line = matches!(mode, ExecutionMode::Preview { .. })
                .then(|| {
                    let target_id = input_map
                        .get("id")
                        .and_then(Value::as_str)
                        .or(target_id_hint.as_deref())?;
                    if command == "txn.split" {
                        entity_context_line(
                            outer.connection(),
                            "txn",
                            target_id,
                            preview_said.as_ref(),
                        )
                    } else if command == "entity.trash"
                        && let Some(ent) = &pre_entity
                        && matches!(ent.kind.as_str(), "transaction" | "txn" | "event" | "task")
                    {
                        entity_context_line(
                            outer.connection(),
                            &ent.kind,
                            target_id,
                            preview_said.as_ref(),
                        )
                    } else {
                        None
                    }
                })
                .flatten();
            let touch_people_fallback = matches!(mode, ExecutionMode::Preview { .. })
                .then(|| {
                    (command == "touch.edit")
                        .then(|| {
                            let id = input_map
                                .get("id")
                                .and_then(Value::as_str)
                                .or(target_id_hint.as_deref())?;
                            let named = touch_people_named(outer.connection(), id);
                            (!named.is_empty()).then_some(named)
                        })
                        .flatten()
                })
                .flatten();
            let empty_trash_single_kind = (command == "entity.empty_trash")
                .then(|| {
                    let arr = input_map.get("kinds")?.as_array()?;
                    if arr.len() == 1 {
                        arr[0].as_str().map(str::to_owned)
                    } else {
                        None
                    }
                })
                .flatten();
            if command == "entity.empty_trash" && matches!(mode, ExecutionMode::Preview { .. }) {
                input_map.insert("defer_collect".to_owned(), Value::Bool(true));
            }

            let invoke_key = match mode {
                ExecutionMode::Preview { .. } => {
                    format!("assist.preview:{}:{}", vault.ids().next(), idx)
                }
                ExecutionMode::Commit { proposal_id, .. } => {
                    format!("assist.confirm:{proposal_id}:{idx}")
                }
            };

            let input_val = Value::Object(input_map.clone());
            let ctx = crate::act::Ctx {
                vault,
                registry: &self.registry,
                owner: &self.owner,
                changes,
                plane: &self.plane,
                actor: Some("assist"),
            };

            let answer = if already_taken {
                Ok(wire::ActResponse {
                    status: wire::ActStatus::Executed as i32,
                    ..Default::default()
                })
            } else if action_name.is_empty() || crate::catalog::app(app).is_none() {
                crate::act::command_keyed(&ctx, &command, &invoke_key, &input_val)
            } else {
                let req = wire::ActRequest {
                    app: app.to_owned(),
                    action: action_name.clone(),
                    input: crate::act::input_to_wire(&input_map),
                    invoke_key: invoke_key.clone(),
                    autosave: false,
                };
                crate::act::act(&ctx, &req)
            };

            let answer = match answer {
                Ok(ans) => ans,
                Err(err) => {
                    return Ok(Some(CheckError::Other(match mode {
                        ExecutionMode::Preview { .. } => format!("{command}: {err}"),
                        ExecutionMode::Commit { .. } => err.sentence(),
                    })));
                }
            };
            if answer.status != wire::ActStatus::Executed as i32 {
                let reason = if answer.reason.is_empty() {
                    centraid_vault::error::COULD_NOT_SAVE.to_owned()
                } else {
                    answer.reason
                };
                return Ok(Some(CheckError::Other(reason)));
            }

            let out_json: Value = serde_json::from_slice(&answer.output).unwrap_or(Value::Null);
            let step_id = out_json
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| input_map.get("id").and_then(Value::as_str))
                .unwrap_or_default()
                .to_owned();
            if is_create && !step_id.is_empty() {
                created_in_chain.insert(step_id.clone());
            }
            chain_ids.push(step_id.clone());

            match mode {
                ExecutionMode::Preview {
                    tz: _,
                    pre_images,
                    observed,
                    resolved_calls,
                    steps,
                    verbs,
                    summary_lines,
                    any_destructive,
                } => {
                    resolved_calls.push(resolved_call);
                    let said = preview_said;
                    let mut row_changes = super::changes::auxiliary_changes(
                        outer.connection(),
                        &out_json,
                        pre_images,
                    );
                    let mut observed_title = String::new();
                    let is_hard_delete_op = command == "entity.empty_trash"
                        || command == "entity.purge"
                        || merge_names.is_some();
                    outer.observe_changes(vault, &mut cursor, |id, committed, writer| {
                        let before = super::changes::snapshot(committed, id)?;
                        let after = super::changes::snapshot(writer, id)?;
                        pre_images
                            .entry(id.to_owned())
                            .or_insert_with(|| super::changes::digest(&before));
                        let previous = observed
                            .insert(id.to_owned(), after.clone())
                            .unwrap_or(before);
                        let title = after["title"]
                            .as_str()
                            .or(after["entity"]["title"].as_str())
                            .or(previous["title"].as_str())
                            .or(previous["entity"]["title"].as_str())
                            .unwrap_or("Item");
                        let is_primary_target = !is_hard_delete_op
                            && ((!step_id.is_empty() && id == step_id)
                                || (step_id.is_empty() && pre_entity.is_none()));
                        if is_primary_target && observed_title.is_empty() && title != "Item" {
                            observed_title = title.to_owned();
                        }
                        let is_note_patch = command == "note.edit"
                            && (call.slots.contains_key("append")
                                || call.slots.contains_key("remove_item")
                                || call.slots.contains_key("toggle_item"));
                        let skip_removed_dump = is_hard_delete_op && after.is_null();
                        if !is_note_patch && !skip_removed_dump {
                            let diff = super::changes::describe(&previous, &after);
                            if !diff.is_empty() {
                                row_changes.push(format!("{title}\n{diff}"));
                            }
                        }
                        Ok(())
                    })?;
                    if command == "note.edit" {
                        if let Some(SlotValue::Text(item)) = call.slots.get("append") {
                            row_changes.push(format!("Adds to note: \"{}\"", item.trim()));
                        }
                        if let Some(SlotValue::Text(item)) = call.slots.get("remove_item") {
                            row_changes.push(format!("Removes from note: \"{}\"", item.trim()));
                        }
                        if let Some(SlotValue::Text(item)) = call.slots.get("toggle_item") {
                            row_changes.push(format!("Toggles on note: \"{}\"", item.trim()));
                        }
                    }
                    if matches!(
                        command.as_str(),
                        "person.save_contact_point" | "person.add_date"
                    ) {
                        for (name, field) in [
                            ("kind", "kind"),
                            ("label", "label"),
                            ("value", "value"),
                            ("value", "date"),
                        ] {
                            if let Some(value) = input_map
                                .get(field)
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                row_changes.push(format!("detail {name}: empty → {value}"));
                            }
                        }
                    }
                    if command == "person.add_note"
                        && let Some(body) = input_map
                            .get("body")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    {
                        let preview: String = if body.chars().count() > 120 {
                            let mut s: String = body.chars().take(119).collect();
                            s.push('…');
                            s
                        } else {
                            body.to_owned()
                        };
                        row_changes.push(format!("Note: \"{preview}\""));
                    }
                    if command == "person.add_relationship"
                        && row_changes.is_empty()
                        && let Some(name) = input_map
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    {
                        let rel_kind = input_map
                            .get("kind")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("related");
                        row_changes.push(format!("Relationship: {name} ({rel_kind})"));
                    }
                    if cancels_whole_series {
                        row_changes.push(CANCEL_SERIES.to_owned());
                    }
                    if let Some(line) = trash_preview {
                        row_changes.insert(0, line);
                    }
                    if command == "entity.purge" {
                        row_changes.insert(
                            0,
                            "Permanently deletes from Trash (cannot be undone)".to_owned(),
                        );
                    }
                    if command == "checkpoint.record"
                        && let Some(day) = input_map.get("day").and_then(Value::as_str)
                    {
                        let label = said
                            .as_ref()
                            .and_then(|s| s.when(day))
                            .or_else(|| super::said::Said::human_iso_date(day))
                            .unwrap_or_else(|| day.to_owned());
                        row_changes.push(format!("Date: {label}"));
                    }
                    if matches!(command.as_str(), "rule.add" | "rule.edit" | "rule.delete") {
                        let title_of = |id: &str| {
                            super::query::trusted_entity(outer.connection(), id)
                                .ok()
                                .flatten()
                                .map(|e| e.title)
                                .filter(|s| !s.is_empty())
                        };
                        match command.as_str() {
                            "rule.add" => {
                                let mode = input_map
                                    .get("match_mode")
                                    .and_then(Value::as_str)
                                    .unwrap_or("contains");
                                let text = input_map
                                    .get("match_text")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .trim();
                                row_changes.push(format!("Matches ({mode}): \"{text}\""));
                                if let Some(cid) =
                                    input_map.get("category_id").and_then(Value::as_str)
                                    && let Some(cat) = title_of(cid)
                                {
                                    row_changes.push(format!("Category: {cat}"));
                                }
                                if let Some(dn) = input_map
                                    .get("display_name")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                {
                                    row_changes.push(format!("Display name: {dn}"));
                                }
                                if let Some(aid) =
                                    input_map.get("account_id").and_then(Value::as_str)
                                    && let Some(acct) = title_of(aid)
                                {
                                    row_changes.push(format!("Account: {acct}"));
                                }
                            }
                            "rule.edit" => {
                                if let Some(before) = &rule_before {
                                    if let Some(after_m) = input_map
                                        .get("match_mode")
                                        .and_then(Value::as_str)
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty() && *s != before.match_mode)
                                    {
                                        row_changes.push(format!(
                                            "Match: {} → {after_m}",
                                            before.match_mode
                                        ));
                                    }
                                    if let Some(after_t) = input_map
                                        .get("match_text")
                                        .and_then(Value::as_str)
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty() && *s != before.match_text)
                                    {
                                        row_changes.push(format!(
                                            "Text: \"{}\" → \"{after_t}\"",
                                            before.match_text
                                        ));
                                    }
                                    if input_map.contains_key("category_id") {
                                        let after_cid = input_map
                                            .get("category_id")
                                            .and_then(Value::as_str)
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty());
                                        if before.category_id.as_deref() != after_cid {
                                            let from = before
                                                .category_title
                                                .as_deref()
                                                .filter(|s| !s.is_empty())
                                                .unwrap_or("none");
                                            let to = after_cid
                                                .and_then(title_of)
                                                .unwrap_or_else(|| "none".to_owned());
                                            row_changes.push(format!("Category: {from} → {to}"));
                                        }
                                    }
                                    if input_map.contains_key("account_id") {
                                        let after_aid = input_map
                                            .get("account_id")
                                            .and_then(Value::as_str)
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty());
                                        if before.account_id.as_deref() != after_aid {
                                            let from = before
                                                .account_id
                                                .as_deref()
                                                .and_then(title_of)
                                                .unwrap_or_else(|| "any account".to_owned());
                                            let to = after_aid
                                                .and_then(title_of)
                                                .unwrap_or_else(|| "any account".to_owned());
                                            row_changes.push(format!("Account: {from} → {to}"));
                                        }
                                    }
                                    if input_map.contains_key("display_name") {
                                        let after_dn = input_map
                                            .get("display_name")
                                            .and_then(Value::as_str)
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty());
                                        if before.display_name.as_deref() != after_dn {
                                            let from =
                                                before.display_name.as_deref().unwrap_or("none");
                                            let to = after_dn.unwrap_or("none");
                                            row_changes
                                                .push(format!("Display name: {from} → {to}"));
                                        }
                                    }
                                    if let Some(after_en) =
                                        input_map.get("enabled").and_then(Value::as_bool)
                                        && before.enabled != after_en
                                    {
                                        row_changes.push(format!(
                                            "Enabled: {} → {}",
                                            if before.enabled { "on" } else { "off" },
                                            if after_en { "on" } else { "off" }
                                        ));
                                    }
                                }
                            }
                            "rule.delete" => {
                                if let Some(before) = &rule_before {
                                    row_changes.push(format!(
                                        "Removes rule ({}): \"{}\"",
                                        before.match_mode, before.match_text
                                    ));
                                    if let Some(cat) =
                                        before.category_title.as_deref().filter(|s| !s.is_empty())
                                    {
                                        row_changes.push(format!("Category: {cat}"));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some((from_title, into_title)) = &merge_names {
                        row_changes.insert(
                            0,
                            format!("Keeps: {into_title}\nMerges and removes: {from_title}"),
                        );
                    }
                    if let Some(line) = context_line {
                        row_changes.insert(0, line);
                    }
                    let destructive = is_destructive_op(&command)
                        || occ_rewrite.as_ref().is_some_and(|(k, _)| *k == "cancel");
                    **any_destructive |= destructive;
                    let is_undo = command == "history.restore_many";
                    let flag_slot = slot_text(&call.slots, "flag");
                    let verb = if is_undo {
                        "undo".to_owned()
                    } else if let Some((rewritten_verb, _)) = &occ_rewrite {
                        (*rewritten_verb).to_owned()
                    } else {
                        human_step_verb(
                            &command,
                            input_map
                                .get("flag")
                                .and_then(Value::as_str)
                                .or(flag_slot.as_deref()),
                        )
                    };
                    let raw_kind = command.split('.').next().unwrap_or("item");
                    let kind = if is_undo {
                        pre_entity
                            .as_ref()
                            .map_or_else(|| "change".to_owned(), |e| e.kind.clone())
                    } else if matches!(raw_kind, "entity" | "flag" | "tag")
                        && command != "entity.empty_trash"
                        && let Some(ent) = &pre_entity
                    {
                        ent.kind.clone()
                    } else if command == "entity.restore"
                        && pre_entity.is_none()
                        && !step_id.is_empty()
                        && let Some(ent) =
                            super::query::trusted_entity(outer.connection(), &step_id)
                                .ok()
                                .flatten()
                    {
                        ent.kind
                    } else {
                        raw_kind.to_owned()
                    };
                    let metric = (command.starts_with("measurement.")
                        || command.starts_with("reading."))
                    .then(|| input_map.get("metric").and_then(Value::as_str))
                    .flatten();
                    let prioritize_pre_entity = occ_rewrite.is_some()
                        || matches!(
                            command.as_str(),
                            "person.add_note"
                                | "person.add_date"
                                | "person.edit_date"
                                | "person.save_contact_point"
                                | "person.add_relationship"
                                | "person.add_org"
                                | "person.edit_org"
                                | "category.delete"
                                | "entity.trash"
                                | "entity.purge"
                                | "entity.restore"
                                | "entity.move"
                                | "flag.set"
                                | "flag.clear"
                                | "tag.add"
                                | "tag.remove"
                        );
                    let input_title = input_map
                        .get("title")
                        .or_else(|| input_map.get("name"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let pre_title = pre_entity
                        .as_ref()
                        .map(|e| e.title.clone())
                        .filter(|s| !s.is_empty());
                    let title = metric
                        .map(super::said::Said::human_metric_title)
                        .or_else(|| merge_names.as_ref().map(|(_, into)| into.clone()))
                        .or_else(|| {
                            matches!(command.as_str(), "budget.set" | "budget.set_carry")
                                .then(|| input_map.get("category_id").and_then(Value::as_str))
                                .flatten()
                                .and_then(|id| {
                                    super::query::trusted_entity(outer.connection(), id)
                                        .ok()
                                        .flatten()
                                })
                                .map(|e| e.title)
                                .filter(|s| !s.is_empty())
                        })
                        .or_else(|| {
                            (command == "checkpoint.record")
                                .then(|| input_map.get("account_id").and_then(Value::as_str))
                                .flatten()
                                .and_then(|id| {
                                    super::query::trusted_entity(outer.connection(), id)
                                        .ok()
                                        .flatten()
                                })
                                .map(|e| e.title)
                                .filter(|s| !s.is_empty())
                        })
                        .or_else(|| match command.as_str() {
                            "rule.add" => input_map
                                .get("match_text")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned),
                            "rule.edit" => input_map
                                .get("match_text")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .or_else(|| rule_before.as_ref().map(|r| r.match_text.clone())),
                            "rule.delete" => rule_before.as_ref().map(|r| r.match_text.clone()),
                            _ => None,
                        })
                        .or_else(|| {
                            command.starts_with("touch.").then(|| {
                                let named = people_named(outer.connection(), &input_map);
                                if !named.is_empty() {
                                    named
                                } else {
                                    touch_people_fallback.unwrap_or_default()
                                }
                            })
                        })
                        .or_else(|| {
                            if prioritize_pre_entity {
                                pre_title
                                    .clone()
                                    .or_else(|| input_title.clone())
                                    .or_else(|| {
                                        (!observed_title.is_empty())
                                            .then_some(observed_title.clone())
                                    })
                            } else {
                                input_title
                                    .clone()
                                    .or_else(|| {
                                        (!observed_title.is_empty())
                                            .then_some(observed_title.clone())
                                    })
                                    .or_else(|| pre_title.clone())
                            }
                        })
                        .unwrap_or_default();
                    let summary = if is_undo {
                        if title.is_empty() {
                            "Undo last change".to_owned()
                        } else {
                            format!("Undo last change on \"{title}\"")
                        }
                    } else if let Some((rewritten_verb, formatted_day)) = &occ_rewrite {
                        if title.is_empty() {
                            format!("{rewritten_verb} {formatted_day} occurrence")
                        } else {
                            format!("{rewritten_verb} {formatted_day} occurrence of \"{title}\"")
                        }
                    } else if let Some((from_title, into_title)) = &merge_names {
                        format!("merge \"{from_title}\" into \"{into_title}\" (keeps {into_title})")
                    } else if command == "tag.add" {
                        let tag = input_map
                            .get("label")
                            .or_else(|| input_map.get("tag"))
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let hk = human_kind_label(&kind);
                        if title.is_empty() {
                            format!("add tag \"{tag}\" to {hk}")
                        } else {
                            format!("add tag \"{tag}\" to {hk} \"{title}\"")
                        }
                    } else if command == "tag.remove" {
                        let tag = input_map
                            .get("label")
                            .or_else(|| input_map.get("tag"))
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let hk = human_kind_label(&kind);
                        if title.is_empty() {
                            format!("remove tag \"{tag}\" from {hk}")
                        } else {
                            format!("remove tag \"{tag}\" from {hk} \"{title}\"")
                        }
                    } else if command == "entity.empty_trash" {
                        if let Some(single) = &empty_trash_single_kind {
                            format!("empty {} Trash", human_kind_label(single))
                        } else {
                            "empty Trash".to_owned()
                        }
                    } else if command == "note.edit"
                        && let Some(SlotValue::Text(item)) = call.slots.get("append")
                    {
                        if title.is_empty() {
                            format!("add \"{}\"", item.trim())
                        } else {
                            format!("add \"{}\" to \"{title}\"", item.trim())
                        }
                    } else if command == "note.edit"
                        && let Some(SlotValue::Text(item)) = call.slots.get("remove_item")
                    {
                        if title.is_empty() {
                            format!("remove \"{}\"", item.trim())
                        } else {
                            format!("remove \"{}\" from \"{title}\"", item.trim())
                        }
                    } else {
                        step_phrase(&command, &verb, &kind, &title)
                    };
                    if is_undo && row_changes.is_empty() {
                        if input_map.contains_key("trash_items") {
                            row_changes.push("Moves the newly created item to Trash.".to_owned());
                        } else {
                            row_changes.push("Restores the previous state.".to_owned());
                        }
                    }
                    let mut when_parts = Vec::new();
                    if command.starts_with("event.") {
                        if let Some(starts) = input_map.get("starts").and_then(Value::as_str) {
                            let ends = input_map.get("ends").and_then(Value::as_str);
                            let formatted = said
                                .as_ref()
                                .and_then(|s| s.event_span(starts, ends))
                                .unwrap_or_else(|| starts.to_owned());
                            when_parts.push(formatted);
                        }
                    } else if command.starts_with("txn.") {
                        if let Some(minor) = input_map.get("amount_minor").and_then(Value::as_i64) {
                            let code = input_map
                                .get("currency")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .or_else(|| {
                                    let acc = input_map
                                        .get("account_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default();
                                    let id = input_map
                                        .get("id")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default();
                                    centraid_domain::read::door::run_on(
                                        outer.connection(),
                                        &centraid_domain::apps::money::CURRENCY_OF,
                                        &centraid_domain::read::Args::new()
                                            .text("account", acc)
                                            .text("id", id),
                                    )
                                    .ok()
                                    .and_then(|r| r.rows.into_iter().next())
                                    .map(|row| row.currency)
                                })
                                .filter(|c| !c.is_empty());
                            if let Some(code) = code {
                                let exp = u32::from(centraid_domain::money::minor_units(&code));
                                let amt = centraid_domain::money::Amount::new(
                                    minor.saturating_abs(),
                                    &code,
                                    exp,
                                );
                                when_parts.push(centraid_domain::money::format(&amt, "en"));
                            }
                        }
                        if let Some(posted) = input_map.get("posted_on").and_then(Value::as_str) {
                            let formatted = said
                                .as_ref()
                                .and_then(|s| s.when(posted))
                                .unwrap_or_else(|| posted.to_owned());
                            when_parts.push(formatted);
                        }
                        if command == "txn.add"
                            && let Some(account) =
                                input_map.get("account_id").and_then(Value::as_str)
                        {
                            when_parts.extend(
                                super::query::trusted_entity(outer.connection(), account)
                                    .ok()
                                    .flatten()
                                    .map(|found| found.title),
                            );
                        }
                    } else if let Some(metric) = metric {
                        if let Some(value) = input_map.get("value").and_then(Value::as_f64) {
                            when_parts.push(super::said::Said::figure(metric, value));
                        }
                        if let Some(day) = input_map
                            .get("day")
                            .or_else(|| input_map.get("at"))
                            .and_then(Value::as_str)
                        {
                            when_parts.extend(said.as_ref().and_then(|s| s.when(day)));
                        }
                    } else if let Some(raw_when) = input_map
                        .get("due")
                        .or_else(|| input_map.get("starts"))
                        .and_then(Value::as_str)
                    {
                        let formatted = said
                            .as_ref()
                            .and_then(|s| s.when(raw_when))
                            .unwrap_or_else(|| raw_when.to_owned());
                        when_parts.push(formatted);
                    }
                    if let Some(rule) = input_map
                        .get("rrule")
                        .or_else(|| input_map.get("rule"))
                        .and_then(Value::as_str)
                    {
                        when_parts.extend(super::said::Said::human_rule(rule));
                    }
                    if let Some(secs) = input_map.get("moving_s").and_then(Value::as_i64) {
                        when_parts.extend(super::said::Said::human_duration_s(secs));
                    }
                    let when = when_parts.join(" · ");
                    verbs.push(verb.clone());
                    let summary_line = if when.is_empty() {
                        summary.clone()
                    } else {
                        format!("{summary} · {when}")
                    };
                    summary_lines.push(summary_line);
                    let raw_when = input_map
                        .get("due")
                        .or_else(|| input_map.get("starts"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    steps.push(wire::AssistPendingStep {
                        verb,
                        kind,
                        title,
                        summary,
                        destructive,
                        when: raw_when,
                        changes: row_changes.join("\n"),
                        id: step_id,
                    });
                }
                ExecutionMode::Commit {
                    receipts,
                    committed_entities,
                    ..
                } => {
                    let mut touched = BTreeSet::new();
                    outer.observe_changes(vault, &mut cursor, |id, _, _| {
                        touched.insert(id.to_owned());
                        Ok(())
                    })?;
                    if !already_taken {
                        let fallback = paired_undo(app, &command, &step_id);
                        receipts.push(super::changes::Receipt {
                            touched,
                            fallback,
                            output: out_json,
                        });
                    }
                    if !step_id.is_empty() {
                        let kind = command.split('.').next().unwrap_or("item").to_owned();
                        let title = input_map
                            .get("title")
                            .or_else(|| input_map.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        committed_entities.push(EntityHandle {
                            handle: format!("@e{}", idx + 1),
                            kind,
                            entity_id: step_id,
                            title,
                            exact: true,
                            last_committed: true,
                            deleted: false,
                        });
                    }
                }
            }
        }

        Ok(None)
    }

    /// Runs `calls` through real domain command handlers inside `SAVEPOINT assist_preview`,
    /// capturing real validation errors, pre-image digests, and [`wire::AssistPendingStep`]
    /// summaries, then immediately rolls back so zero rows are committed.
    ///
    /// # Errors
    /// Returns a human-readable validation or domain refusal message.
    pub fn dry_run_savepoint_detailed(
        &self,
        calls: &[ActCall],
        tz: &str,
    ) -> Result<DetailedPreview, CheckError> {
        if calls.is_empty() {
            return Err(CheckError::Other("no actions to preview".to_owned()));
        }

        let _locker_guard = self
            .locker_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let sets = self
            .working_sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();

        let mut pre_images: BTreeMap<String, String> = BTreeMap::new();
        let mut steps_out: Vec<wire::AssistPendingStep> = Vec::new();
        let mut verbs: Vec<String> = Vec::new();
        let mut summary_lines: Vec<String> = Vec::new();
        let mut any_destructive = false;
        let mut dry_run_error: Option<CheckError> = None;
        let mut resolved_calls = Vec::new();
        let mut observed = BTreeMap::new();

        self.with(|vault| {
            // Use a disconnected change feed during dry-run so nothing is published.
            let silent_events = Arc::new(EventQueue::new());
            let silent_changes = ChangeFeed::new(silent_events);
            let now_ms = vault.clock().now_ms();

            let result = vault.commit(|outer| {
                outer
                    .connection()
                    .execute_batch("SAVEPOINT assist_preview")
                    .map_err(|e| {
                        centraid_vault::VaultError::from_sqlite("opening assist_preview", e)
                    })?;

                match expand_bulk_calls(outer.connection(), calls, &sets, tz, self.twelve, now_ms) {
                    Ok(expanded) => {
                        let mut mode = ExecutionMode::Preview {
                            tz,
                            pre_images: &mut pre_images,
                            observed: &mut observed,
                            resolved_calls: &mut resolved_calls,
                            steps: &mut steps_out,
                            verbs: &mut verbs,
                            summary_lines: &mut summary_lines,
                            any_destructive: &mut any_destructive,
                        };
                        dry_run_error = self.execute_steps(
                            vault,
                            outer,
                            &expanded,
                            &silent_changes,
                            &mut mode,
                        )?;
                    }
                    Err(err) => {
                        dry_run_error = Some(err);
                    }
                }

                // Always rollback SAVEPOINT assist_preview and abort outer commit: zero rows written!
                outer.connection().execute_batch(
                    "ROLLBACK TO SAVEPOINT assist_preview; RELEASE SAVEPOINT assist_preview",
                )?;
                Err::<(), _>(preview_abort())
            });
            match result {
                Err(centraid_vault::VaultError::InvalidInput { name, .. })
                    if name == "assist.savepoint.preview_rollback" =>
                {
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
                Ok(_) => Err("The preview did not roll back".into()),
            }
        })
        .map_err(CheckError::Other)?;

        if let Some(err) = dry_run_error {
            return Err(err);
        }

        let total = steps_out.len();
        let shown = total.min(12);
        let more = u32::try_from(total.saturating_sub(shown)).unwrap_or(u32::MAX);
        steps_out.truncate(shown);

        let op = resolved_calls
            .first()
            .map(|c| c.op.clone())
            .unwrap_or_default();
        let proposal = Proposal {
            id: self.next_id("pending"),
            op,
            calls: resolved_calls,
            ready: true,
            destructive: any_destructive,
            fields: Vec::new(),
            missing_slots: Vec::new(),
            editor_route: None,
            summary_lines: summary_lines.clone(),
            pre_images,
        };

        Ok(DetailedPreview {
            preview: SavepointPreview {
                proposal,
                summary_lines,
            },
            verbs,
            steps: steps_out,
            more,
        })
    }

    /// Re-verifies every pre-image row digest and commits `proposal` atomically, returning
    /// [`DetailedCommit`] with [`wire::AssistUndo`] entries.
    ///
    /// # Errors
    /// Returns an error on vault I/O failure.
    pub fn commit_pending_detailed(
        &self,
        proposal: &Proposal,
        tz: &str,
    ) -> Result<DetailedCommit, String> {
        if proposal.calls.is_empty() {
            return Ok(DetailedCommit {
                outcome: CommitOutcome::Refused {
                    line: "Nothing to apply.".to_owned(),
                },
                undo: Vec::new(),
                complete_undo: false,
            });
        }

        let _locker_guard = self
            .locker_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let sets = self
            .working_sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();

        let mut stale = false;
        let mut refused_reason: Option<String> = None;
        let commit_result = self.with(|vault| {
            let changes = ChangeFeed::new(Arc::clone(&self.events));
            let now_ms = vault.clock().now_ms();
            let res = vault.commit(|outer| {
                for (id, expected) in &proposal.pre_images {
                    let current =
                        super::changes::digest(&super::changes::snapshot(outer.connection(), id)?);
                    if &current != expected {
                        stale = true;
                        return Err(atomic_abort());
                    }
                }
                outer.instant(|| vault.clock().now_text());

                let expanded = match expand_bulk_calls(
                    outer.connection(),
                    &proposal.calls,
                    &sets,
                    tz,
                    self.twelve,
                    now_ms,
                ) {
                    Ok(expanded) => expanded,
                    Err(err) => {
                        refused_reason = Some(err.member_message());
                        return Err(atomic_abort());
                    }
                };
                if expanded.is_empty() {
                    refused_reason = Some("Nothing to apply.".to_owned());
                    return Err(atomic_abort());
                }

                let mut receipts = Vec::new();
                let mut committed_entities: Vec<EntityHandle> = Vec::new();
                let mut mode = ExecutionMode::Commit {
                    proposal_id: &proposal.id,
                    receipts: &mut receipts,
                    committed_entities: &mut committed_entities,
                };
                if let Some(reason) =
                    self.execute_steps(vault, outer, &expanded, &changes, &mut mode)?
                {
                    refused_reason = Some(reason.member_message());
                    return Err(atomic_abort());
                }

                outer.set_producer("assist.confirm");
                outer.set_actor(centraid_vault::history::Actor::Assistant);
                Ok((committed_entities, receipts))
            });

            match res {
                Ok(committed) => {
                    changes.committed(&committed.tables);
                    let (entities, receipts) = committed.value;
                    let (undo, complete) =
                        super::changes::undo(receipts, &committed.settled_entities);
                    Ok(Some((entities, undo, complete)))
                }
                Err(centraid_vault::VaultError::InvalidInput { name, .. })
                    if name == "assist.atomic.abort" && (stale || refused_reason.is_some()) =>
                {
                    Ok(None)
                }
                Err(err) => Err(err.to_string()),
            }
        })?;

        if stale {
            return Ok(DetailedCommit {
                outcome: CommitOutcome::Stale {
                    line: "That changed since. Ask again.".into(),
                },
                undo: Vec::new(),
                complete_undo: false,
            });
        }
        if let Some(reason) = refused_reason {
            return Ok(DetailedCommit {
                outcome: CommitOutcome::Refused {
                    line: centraid_vault::error::member_sentence(&reason)
                        .unwrap_or(centraid_vault::error::COULD_NOT_SAVE)
                        .to_owned(),
                },
                undo: Vec::new(),
                complete_undo: false,
            });
        }

        let (committed_entities, undo, complete_undo) =
            commit_result.ok_or("The transaction did not settle.")?;
        Ok(DetailedCommit {
            outcome: CommitOutcome::Applied {
                line: "Done.".to_owned(),
                committed_entities,
            },
            undo,
            complete_undo,
        })
    }
}

impl VaultDoor for CoreDoor {
    fn turn_source(&self) -> TurnSource {
        self.source
    }

    fn starter_read(&self, question: &str, tz: &str) -> Result<StarterRead, String> {
        self.with(|vault| {
            let now = vault.clock().now_ms();
            vault
                .read(|conn| {
                    Ok(super::starters::resolve(
                        conn,
                        now,
                        tz,
                        self.twelve,
                        question,
                    ))
                })
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "This suggestion is no longer available.".to_owned())
        })
    }

    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        tz: &str,
    ) -> Result<SavepointPreview, CheckError> {
        let detailed = self.dry_run_savepoint_detailed(calls, tz)?;
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(wire::AssistPending {
            pending_id: detailed.preview.proposal.id.clone(),
            verbs: detailed.verbs,
            steps: detailed.steps,
            destructive: detailed.preview.proposal.destructive,
            more: detailed.more,
            ready: detailed.preview.proposal.ready,
            fields: Vec::new(),
            editor_route: detailed
                .preview
                .proposal
                .editor_route
                .clone()
                .unwrap_or_default(),
            op: detailed.preview.proposal.op.clone(),
            can_leave: false,
        });
        Ok(detailed.preview)
    }

    fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String> {
        Ok(self.commit_pending_detailed(proposal, tz)?.outcome)
    }

    fn execute_query(&self, query: &ReadPlan, tz: &str) -> Result<QueryResult, String> {
        self.execute_scoped_query(query, &SessionState::default(), tz)
    }

    fn execute_scoped_query(
        &self,
        query: &ReadPlan,
        state: &SessionState,
        tz: &str,
    ) -> Result<QueryResult, String> {
        self.with(|v| {
            v.read(|conn| {
                Ok(super::query::run(
                    conn,
                    query,
                    state,
                    tz,
                    self.twelve,
                    v.clock().now_ms(),
                ))
            })
            .map_err(|e| e.to_string())?
        })
    }

    fn peek_scoped_query(
        &self,
        query: &ReadPlan,
        state: &SessionState,
        tz: &str,
    ) -> Result<Option<QueryResult>, String> {
        self.execute_scoped_query(query, state, tz).map(Some)
    }

    fn eval_binding(
        &self,
        query: &ReadPlan,
        select_col: Option<&str>,
        state: &SessionState,
        tz: &str,
    ) -> Result<Option<(centraid_assist::math::Quantity, String)>, String> {
        self.with(|v| {
            v.read(|conn| {
                Ok(super::query::eval_binding(
                    conn,
                    query,
                    select_col,
                    state,
                    tz,
                    v.clock().now_ms(),
                ))
            })
            .map_err(|e| e.to_string())?
        })
    }

    fn screen_focus(&self, state: &SessionState) -> Option<ScreenFocus> {
        self.with(|v| {
            v.read(|conn| {
                Ok(super::query::screen_focus(
                    conn,
                    state,
                    &self.focused,
                    &self.visible,
                ))
            })
            .map_err(|e| e.to_string())?
        })
        .ok()
        .flatten()
    }

    fn resolve_mention(
        &self,
        surface: &str,
        allowed_kinds: &[&str],
        state: &SessionState,
    ) -> Vec<CeixHit> {
        self.with(|v| {
            v.read(|conn| {
                Ok(super::query::resolve_mentions(
                    conn,
                    v,
                    surface,
                    allowed_kinds,
                    state,
                ))
            })
            .map_err(|e| e.to_string())?
        })
        .unwrap_or_default()
    }

    fn resolve_trashed_mention(&self, surface: &str, allowed_kinds: &[&str]) -> Vec<CeixHit> {
        self.with(|v| {
            v.read(|conn| {
                Ok(super::query::resolve_trashed_mentions(
                    conn,
                    surface,
                    allowed_kinds,
                ))
            })
            .map_err(|e| e.to_string())?
        })
        .unwrap_or_default()
    }

    fn ground_matches(
        &self,
        user_text: &str,
        state: &SessionState,
        tz: &str,
    ) -> Vec<centraid_assist::ground::VaultMatch> {
        self.with(|v| {
            v.read(|conn| Ok(super::query::ground_matches(conn, v, user_text, state, tz)))
                .map_err(|e| e.to_string())?
        })
        .unwrap_or_default()
    }

    fn note_body(&self, id: &str) -> Option<String> {
        self.with(|v| {
            v.read(|conn| Ok(super::query::note_body(conn, id)))
                .map_err(|e| e.to_string())?
        })
        .ok()
        .flatten()
    }

    fn full_record_text(&self, kind: &str, id: &str) -> Option<String> {
        self.with(|v| {
            let now_ms = v.clock().now_ms();
            v.read(|conn| {
                Ok(super::query::full_record_text(
                    conn,
                    kind,
                    id,
                    "UTC",
                    self.twelve,
                    now_ms,
                ))
            })
            .map_err(|e| e.to_string())?
        })
        .ok()
        .flatten()
    }

    fn account_currencies(&self) -> Vec<(String, String, bool)> {
        self.with(|v| {
            v.read(|conn| {
                Ok(centraid_domain::read::door::run_on(
                    conn,
                    &centraid_domain::apps::money::ACCOUNTS,
                    &centraid_domain::read::Args::new(),
                )
                .map(|page| {
                    page.rows
                        .into_iter()
                        .map(|a| {
                            let is_cash = a.account_type.eq_ignore_ascii_case("cash")
                                || a.title.to_ascii_lowercase().contains("cash");
                            (a.id, a.currency, is_cash)
                        })
                        .collect()
                })
                .map_err(|e| e.to_string()))
            })
            .map_err(|e| e.to_string())?
        })
        .unwrap_or_default()
    }

    fn trashed_match(&self, kind: &str, query: &str) -> Option<String> {
        self.with(|v| {
            v.read(|conn| Ok(super::query::trashed_match(conn, kind, query)))
                .map_err(|e| e.to_string())?
        })
        .ok()
        .flatten()
    }

    fn grounded_cards(
        &self,
        context: &Handle,
        state: &SessionState,
        tz: &str,
    ) -> Result<Vec<Card>, String> {
        self.with(|v| {
            v.read(|conn| {
                Ok(super::query::grounded_cards(
                    conn,
                    context,
                    state,
                    tz,
                    self.twelve,
                    v.clock().now_ms(),
                ))
            })
            .map_err(|e| e.to_string())?
        })
    }
    fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
        if entities.is_empty() {
            return;
        }
        let _ = self.with(|vault| {
            vault
                .read(|conn| {
                    for entity in entities.iter_mut() {
                        if entity.entity_id.is_empty() {
                            entity.deleted = true;
                            continue;
                        }
                        match super::query::trusted_entity(conn, &entity.entity_id) {
                            Ok(Some(live)) => {
                                entity.kind = live.kind;
                                entity.title = live.title;
                                entity.deleted = false;
                            }
                            Ok(None) | Err(_) => {
                                entity.deleted = true;
                                entity.title.clear();
                            }
                        }
                    }
                    Ok(())
                })
                .map_err(|e| e.to_string())
        });
    }

    fn vault_now_iso(&self, tz: &str) -> Option<String> {
        self.with(|v| {
            let zone =
                centraid_vault::time::zone::FireZone::named(if tz.is_empty() { "UTC" } else { tz })
                    .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"))
                    .map_err(|e| e.to_string())?;
            Ok(Some(centraid_domain::civil::civil_minute(
                zone.zoned_parts(v.clock().now_ms()),
            )))
        })
        .ok()
        .flatten()
    }

    fn read_scalar_time(&self, kind: &str, id: &str) -> Option<String> {
        self.with(|v| {
            v.read(|conn| Ok(super::query::read_scalar_time(conn, kind, id)))
                .map_err(|e| e.to_string())?
        })
        .ok()
        .flatten()
    }
}

fn extract_query_ids(result: &QueryResult) -> Vec<String> {
    if !result.working_set.entity_ids.is_empty() {
        return result
            .working_set
            .entity_ids
            .iter()
            .filter_map(|bytes| centraid_vault::id::format_id_bytes(bytes).ok())
            .collect();
    }
    result.cards.iter().map(|c| c.id.clone()).collect()
}

fn resolve_set_ids(
    conn: &centraid_vault::rusqlite::Connection,
    set_handle: &str,
    sets: &[WorkingSet],
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<Vec<String>, CheckError> {
    let Some(set) = sets.iter().find(|s| s.handle == set_handle) else {
        return Err(CheckError::Other("That result set has expired.".to_owned()));
    };
    if !set.entity_ids.is_empty() {
        let ids: Vec<String> = set
            .entity_ids
            .iter()
            .filter_map(|bytes| centraid_vault::id::format_id_bytes(bytes).ok())
            .collect();
        if !ids.is_empty() {
            return Ok(ids);
        }
    }
    let state = SessionState {
        working_sets: sets.to_vec(),
        ..SessionState::default()
    };
    let query = ReadPlan {
        kind: set.kind.clone(),
        within: Some(Handle::Set(set_handle.to_owned())),
        exclude: Vec::new(),
        filters: BTreeMap::new(),
        aggregate: None,
        page: None,
        ..Default::default()
    };
    let res =
        super::query::run(conn, &query, &state, tz, twelve, now_ms).map_err(CheckError::Other)?;
    Ok(extract_query_ids(&res))
}

fn entities(ids: Vec<String>) -> Result<Vec<Handle>, CheckError> {
    if ids.is_empty() {
        return Err(CheckError::Other(
            centraid_assist::turn::NOTHING_FOUND.to_owned(),
        ));
    }
    Ok(ids.into_iter().map(Handle::Entity).collect())
}

fn as_listed(
    conn: &centraid_vault::rusqlite::Connection,
    kind: &str,
    found: Vec<Handle>,
    tz: &str,
    now_ms: i64,
) -> Vec<Handle> {
    let ids: Option<Vec<String>> = found
        .iter()
        .map(|handle| match handle {
            Handle::Entity(id) => Some(id.clone()),
            _ => None,
        })
        .collect();
    match ids {
        Some(ids) => super::reply::plan::as_listed(conn, kind, ids, tz, now_ms)
            .into_iter()
            .map(Handle::Entity)
            .collect(),
        None => found,
    }
}

fn expand_bulk_calls(
    conn: &centraid_vault::rusqlite::Connection,
    calls: &[ActCall],
    sets: &[WorkingSet],
    tz: &str,
    twelve: bool,
    now_ms: i64,
) -> Result<Vec<ActCall>, CheckError> {
    let state = SessionState {
        working_sets: sets.to_vec(),
        ..SessionState::default()
    };
    let mut out = Vec::new();
    for call in calls {
        let mut call = call.clone();
        let non_id_finds: Vec<(String, ReadPlan)> = call
            .slots
            .iter()
            .filter(|(k, _)| k.as_str() != "id" && k.as_str() != "ids")
            .filter_map(|(k, v)| match v {
                SlotValue::Find(inner) => Some((k.clone(), (**inner).clone())),
                _ => None,
            })
            .collect();
        for (key, query) in non_id_finds {
            let res = super::query::run(conn, &query, &state, tz, twelve, now_ms)
                .map_err(CheckError::Other)?;
            let ids = extract_query_ids(&res);
            if ids.is_empty() {
                return Err(CheckError::Other(
                    centraid_assist::turn::NOTHING_FOUND.to_owned(),
                ));
            }
            let bound = if ids.len() == 1 {
                SlotValue::Handle(Handle::Entity(ids[0].clone()))
            } else {
                SlotValue::HandleList(ids.into_iter().map(Handle::Entity).collect())
            };
            call.slots.insert(key, bound);
        }

        let target_key = if call.slots.contains_key("id") {
            Some("id")
        } else if call.slots.contains_key("ids") {
            Some("ids")
        } else {
            None
        };

        if let Some(key) = target_key {
            let keep_as_ids = resolve_op(&call.op).2 == "txn.categorize" && key == "ids";
            let found = match call.slots.get(key) {
                Some(SlotValue::HandleList(handles)) => Some(handles.clone()),
                Some(SlotValue::Find(inner)) => {
                    let res = super::query::run(conn, inner, &state, tz, twelve, now_ms)
                        .map_err(CheckError::Other)?;
                    Some(entities(extract_query_ids(&res))?)
                }
                Some(SlotValue::Handle(Handle::Set(set))) => Some(entities(resolve_set_ids(
                    conn, set, sets, tz, twelve, now_ms,
                )?)?),
                _ => None,
            };
            if let Some(found) = found {
                if keep_as_ids {
                    call.slots
                        .insert("ids".to_owned(), SlotValue::HandleList(found));
                    out.push(call);
                    continue;
                }
                let kind = call.op.split('.').next().unwrap_or_default();
                for handle in as_listed(conn, kind, found, tz, now_ms) {
                    let mut single = call.clone();
                    single.slots.remove(key);
                    single
                        .slots
                        .insert("id".to_owned(), SlotValue::Handle(handle));
                    out.push(single);
                }
                continue;
            }
        }
        out.push(call);
    }
    if out.len() > MAX_ATOMIC_STEPS {
        return Err(CheckError::Other(
            "action chain exceeds maximum step limit".to_owned(),
        ));
    }
    Ok(out)
}

fn mints_id(command: &str) -> bool {
    command.ends_with(".add")
        || command.ends_with(".create")
        || centraid_domain::ACTIONS
            .iter()
            .filter(|a| a.command == command)
            .any(|a| a.input.iter().any(|f| f.name == "id" && f.minted))
}

fn resolve_slots(
    conn: &centraid_vault::rusqlite::Connection,
    action_name: &str,
    command: &str,
    slots: &BTreeMap<String, SlotValue>,
    chain_ids: &[String],
    tz: &str,
    now_ms: i64,
) -> Result<Map<String, Value>, CheckError> {
    let mut out = Map::new();
    let fields = centraid_domain::ACTIONS
        .iter()
        .find(|decl| decl.command == command && decl.name() == action_name)
        .map_or(&[][..], |decl| decl.input);
    for (key, value) in slots {
        if fields.iter().any(|field| field.screen && field.name == key) {
            return Err(CheckError::Other(
                centraid_vault::error::COULD_NOT_SAVE.to_owned(),
            ));
        }
        let resolved = match value {
            SlotValue::Text(s) | SlotValue::Enum(s) => Value::String(s.clone()),
            SlotValue::Bool(b) => Value::Bool(*b),
            SlotValue::Json(json) => json.clone(),
            SlotValue::Handle(h) => resolve_handle(h, chain_ids).map_err(CheckError::Other)?,
            SlotValue::HandleList(list) => {
                let mut arr = Vec::with_capacity(list.len());
                for h in list {
                    arr.push(resolve_handle(h, chain_ids).map_err(CheckError::Other)?);
                }
                Value::Array(arr)
            }
            SlotValue::Find(_) => {
                return Err(CheckError::Other(
                    "Nested find must be expanded before execution.".to_owned(),
                ));
            }
        };
        out.insert(key.clone(), resolved);
    }
    if let Some(action) = centraid_domain::ACTIONS
        .iter()
        .find(|a| !action_name.is_empty() && a.name() == action_name)
        .or_else(|| {
            centraid_domain::ACTIONS
                .iter()
                .find(|a| a.command == command)
        })
    {
        for &(fixed_key, fixed_json) in action.chat_fixed {
            if let Ok(parsed) = serde_json::from_str::<Value>(fixed_json) {
                out.insert(fixed_key.to_owned(), parsed);
            }
        }
        if matches!(command, "event.propose" | "event.edit")
            && let Some(raw_guests) = out.remove("guests")
        {
            let guest_obj = |s: &str| -> Value {
                let trimmed = s.trim();
                if centraid_vault::id::parse_uuid_bytes(trimmed).is_some() {
                    serde_json::json!({ "person_id": trimmed })
                } else if trimmed.contains('@') {
                    serde_json::json!({ "address": trimmed })
                } else {
                    serde_json::json!({ "name": trimmed })
                }
            };
            let normalized: Vec<Value> = match raw_guests {
                Value::String(s) if !s.trim().is_empty() => vec![guest_obj(&s)],
                Value::Array(items) => items
                    .into_iter()
                    .filter_map(|item| match item {
                        obj @ Value::Object(_) => Some(obj),
                        Value::String(s) if !s.trim().is_empty() => Some(guest_obj(&s)),
                        _ => None,
                    })
                    .collect(),
                obj @ Value::Object(_) => vec![obj],
                _ => Vec::new(),
            };
            if !normalized.is_empty() {
                out.insert("guests".to_owned(), Value::Array(normalized));
            }
        }
        let args = |id: &str| centraid_domain::read::Args::new().text("id", id);
        let existing_wall = |id: &str| -> Option<String> {
            use centraid_domain::read::door::run_on;
            match command {
                "event.edit" => run_on(
                    conn,
                    &centraid_domain::apps::calendar::EVENT_START,
                    &args(id),
                )
                .ok()?
                .rows
                .into_iter()
                .next(),
                "task.edit" => run_on(conn, &centraid_domain::apps::reminders::TASK_DUE, &args(id))
                    .ok()?
                    .rows
                    .into_iter()
                    .next()
                    .flatten(),
                _ => None,
            }
        };
        for field in ["starts", "due", "ends"] {
            if let Some(raw) = out.get(field).and_then(Value::as_str)
                && let Some((lo, hi)) = raw.split_once("..")
                && lo.len() == 16
                && hi.len() == 16
                && lo.as_bytes()[10] == b'T'
            {
                let hm = match (&lo[11..16], &hi[11..16]) {
                    ("06:00", "12:00") => "T09:00",
                    ("12:00", "17:00") => "T14:00",
                    ("17:00", "21:00") => "T18:00",
                    ("20:00", "23:59") => "T20:00",
                    _ => &lo[10..16],
                };
                out.insert(
                    field.to_owned(),
                    Value::String(format!("{}{hm}", &lo[..10])),
                );
            }
        }
        let date_field = match command {
            "event.edit" => Some("starts"),
            "task.edit" => Some("due"),
            _ => None,
        };
        if let Some(field) = date_field
            && let Some(new_day) = out
                .get(field)
                .and_then(Value::as_str)
                .filter(|s| s.len() == 10 && !s.contains('T'))
                .map(str::to_owned)
            && let Some(id) = out.get("id").and_then(Value::as_str)
            && let Some(existing) = existing_wall(id)
            && let Some(time_part) = existing.get(10..16).filter(|t| t.starts_with('T'))
        {
            out.insert(
                field.to_owned(),
                Value::String(format!("{new_day}{time_part}")),
            );
        }
        if matches!(command, "event.propose" | "event.edit")
            && let Some(raw_dur) = out.remove("duration_min")
        {
            let resolved_start = out
                .get("starts")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    (command == "event.edit")
                        .then(|| {
                            out.get("id")
                                .and_then(Value::as_str)
                                .and_then(existing_wall)
                        })
                        .flatten()
                });
            if resolved_start.as_deref().is_none_or(|s| !s.contains('T')) {
                return Err(CheckError::NeedsTime);
            }
            let mins = raw_dur
                .as_f64()
                .or_else(|| raw_dur.as_str().and_then(parse_duration_min));
            if let Some(m) = mins.filter(|m| m.is_finite() && *m > 0.0 && *m <= 1440.0)
                && !out.contains_key("ends")
                && let Some(starts_str) = resolved_start.as_deref()
                && let Some(ends_str) = add_minutes_iso(starts_str, m.round() as i64)
            {
                out.insert("ends".to_owned(), Value::String(ends_str));
            }
        }
        if matches!(command, "document.edit" | "document.create")
            && let Some(exp) = out.get("expires_on").and_then(Value::as_str)
            && !is_iso_day(exp)
        {
            return Err(CheckError::NeedsDate {
                field: "expires_on".to_owned(),
            });
        }
        if matches!(command, "event.propose" | "event.edit") {
            let timing = out.get("timing").and_then(Value::as_str);
            for field in ["starts", "ends"] {
                if let Some(val) = out.get(field).and_then(Value::as_str) {
                    if timing == Some("all_day") && val.contains('T') {
                        return Err(CheckError::NeedsDate {
                            field: field.to_owned(),
                        });
                    }
                    if timing == Some("floating") && !val.contains('T') {
                        return Err(CheckError::NeedsTime);
                    }
                }
            }
        }
        if command == "note.edit" {
            let raw_append = out.remove("append");
            let raw_remove = out.remove("remove_item");
            let raw_toggle = out.remove("toggle_item");
            let has_patch = raw_append.is_some() || raw_remove.is_some() || raw_toggle.is_some();
            if out.contains_key("body") && !has_patch {
                return Err(CheckError::WholeNoteReplace);
            }
            if has_patch && let Some(id) = out.get("id").and_then(Value::as_str) {
                let mut current = super::query::note_body(conn, id)
                    .map_err(CheckError::Other)?
                    .unwrap_or_default();
                let strip_marker = |line: &str| -> String {
                    line.trim()
                        .trim_start_matches("- [ ] ")
                        .trim_start_matches("- [x] ")
                        .trim_start_matches("- [X] ")
                        .trim_start_matches("- ")
                        .trim_start_matches("* ")
                        .trim()
                        .to_lowercase()
                };
                if let Some(item) = raw_append
                    .as_ref()
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let item_lower = item.to_lowercase();
                    if current.lines().any(|line| strip_marker(line) == item_lower) {
                        return Err(CheckError::DuplicateItem {
                            item: item.to_owned(),
                        });
                    }
                    let is_checklist = current.contains("- [ ] ")
                        || current.contains("- [x] ")
                        || current.contains("- [X] ");
                    let line = if is_checklist {
                        format!("- [ ] {item}")
                    } else {
                        item.to_owned()
                    };
                    current = if current.trim().is_empty() {
                        line
                    } else if current.ends_with('\n') {
                        format!("{current}{line}")
                    } else {
                        format!("{current}\n{line}")
                    };
                }
                if let Some(item) = raw_remove
                    .as_ref()
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let item_lower = item.to_lowercase();
                    let mut removed = false;
                    let kept: Vec<&str> = current
                        .lines()
                        .filter(|line| {
                            if !removed && strip_marker(line) == item_lower {
                                removed = true;
                                false
                            } else {
                                true
                            }
                        })
                        .collect();
                    if !removed {
                        return Err(CheckError::MissingItem {
                            item: item.to_owned(),
                        });
                    }
                    current = kept.join("\n");
                }
                if let Some(item) = raw_toggle
                    .as_ref()
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let item_lower = item.to_lowercase();
                    let mut toggled = false;
                    let lines: Vec<String> = current
                        .lines()
                        .map(|line| {
                            if !toggled && strip_marker(line) == item_lower {
                                toggled = true;
                                let trimmed = line.trim_start();
                                let indent = &line[..line.len() - trimmed.len()];
                                if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
                                    format!("{indent}- [x] {rest}")
                                } else if let Some(rest) = trimmed
                                    .strip_prefix("- [x] ")
                                    .or_else(|| trimmed.strip_prefix("- [X] "))
                                {
                                    format!("{indent}- [ ] {rest}")
                                } else if let Some(rest) = trimmed
                                    .strip_prefix("- ")
                                    .or_else(|| trimmed.strip_prefix("* "))
                                {
                                    format!("{indent}- [x] {rest}")
                                } else {
                                    format!("{indent}- [x] {trimmed}")
                                }
                            } else {
                                line.to_owned()
                            }
                        })
                        .collect();
                    if !toggled {
                        return Err(CheckError::MissingItem {
                            item: item.to_owned(),
                        });
                    }
                    current = lines.join("\n");
                }
                out.insert("body".to_owned(), Value::String(current));
            }
        }
        if matches!(command, "workout.log" | "workout.edit")
            && let Some(raw_with) = out.remove("with")
        {
            let ids: Vec<Value> = match raw_with {
                Value::String(s) if !s.trim().is_empty() => vec![Value::String(s)],
                Value::Array(arr) => arr
                    .into_iter()
                    .filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                    .collect(),
                _ => Vec::new(),
            };
            if !ids.is_empty() {
                out.insert("with".to_owned(), Value::Array(ids));
            }
        }
        if matches!(command, "touch.log" | "touch.edit")
            && let Some(raw_people) = out.remove("people")
        {
            let ids: Vec<Value> = match raw_people {
                Value::String(s) if !s.trim().is_empty() => vec![Value::String(s)],
                Value::Array(arr) => arr
                    .into_iter()
                    .filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                    .collect(),
                _ => Vec::new(),
            };
            if !ids.is_empty() {
                out.insert("people".to_owned(), Value::Array(ids));
            }
        }
        if command == "touch.edit"
            && let Some(raw_append) = out.remove("append_notes")
            && let Some(item) = raw_append.as_str().map(str::trim).filter(|s| !s.is_empty())
            && let Some(id) = out.get("id").and_then(Value::as_str)
            && let Some(id_bytes) = centraid_vault::id::try_parse_id_bytes(id)
        {
            let q = centraid_domain::chat_query::touch_notes(id_bytes.to_vec());
            let existing: String = conn
                .query_row(
                    &q.sql,
                    centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| CheckError::Other(e.to_string()))?
                .unwrap_or_default();
            let merged = if existing.trim().is_empty() {
                item.to_owned()
            } else {
                format!("{}\n{item}", existing.trim_end())
            };
            out.insert("notes".to_owned(), Value::String(merged));
        }
        if command == "event.add_guest"
            && !out.contains_key("person_id")
            && !out.contains_key("address")
            && let Some(raw_name) = out
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        {
            let mut filters = BTreeMap::new();
            filters.insert("query".to_owned(), SlotValue::Text(raw_name.clone()));
            let person_query = ReadPlan {
                kind: "person".to_owned(),
                within: None,
                exclude: Vec::new(),
                filters,
                aggregate: None,
                page: Some(0),
                ..Default::default()
            };
            let matches = super::query::run(
                conn,
                &person_query,
                &SessionState::default(),
                "UTC",
                false,
                0,
            )
            .map(|res| res.cards)
            .unwrap_or_default();
            if matches.len() == 1 {
                out.insert("person_id".to_owned(), Value::String(matches[0].id.clone()));
            } else if matches.is_empty() {
                return Err(CheckError::Other(format!(
                    "I couldn't find a person named \"{raw_name}\" in People. Give their email address or add them to People first."
                )));
            } else {
                let names: Vec<&str> = matches.iter().take(4).map(|c| c.title.as_str()).collect();
                return Err(CheckError::Other(format!(
                    "Multiple people match \"{raw_name}\" ({}). Which one should I add?",
                    names.join(", ")
                )));
            }
        }
        if command == "event.respond" {
            let missing_person = out
                .get("person_id")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty());
            let missing_address = out
                .get("address")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty());
            if missing_person && missing_address {
                out.remove("person_id");
                out.remove("address");
                let self_id = centraid_domain::read::door::run_on(
                    conn,
                    &centraid_domain::apps::entity::VAULT_INFO,
                    &centraid_domain::read::Args::new(),
                )
                .map_err(|e| CheckError::Other(e.to_string()))?
                .rows
                .into_iter()
                .next()
                .map(|info| info.self_id)
                .filter(|s| !s.is_empty());
                if let Some(self_id) = self_id {
                    let matched_addr = out
                        .get("id")
                        .and_then(Value::as_str)
                        .and_then(centraid_vault::id::try_parse_id_bytes)
                        .zip(centraid_vault::id::try_parse_id_bytes(&self_id))
                        .and_then(|(eid, pid)| {
                            let q_person = centraid_domain::chat_query::event_has_guest_person(
                                eid.to_vec(),
                                pid.to_vec(),
                            );
                            let has_person: bool = conn
                                .query_row(
                                    &q_person.sql,
                                    centraid_vault::rusqlite::params_from_iter(
                                        super::query::values(&q_person.binds),
                                    ),
                                    |r| r.get(0),
                                )
                                .unwrap_or(false);
                            if has_person {
                                return Some(None);
                            }
                            let q_addr =
                                centraid_domain::chat_query::event_guest_address_for_person(
                                    eid.to_vec(),
                                    pid.to_vec(),
                                );
                            conn.query_row(
                                &q_addr.sql,
                                centraid_vault::rusqlite::params_from_iter(super::query::values(
                                    &q_addr.binds,
                                )),
                                |r| r.get::<_, String>(0),
                            )
                            .optional()
                            .ok()
                            .flatten()
                            .map(Some)
                        });
                    match matched_addr {
                        Some(Some(addr)) => {
                            out.insert("address".to_owned(), Value::String(addr));
                        }
                        _ => {
                            out.insert("person_id".to_owned(), Value::String(self_id));
                        }
                    }
                }
            }
        }
        if matches!(command, "account.add" | "account.set_opening") {
            if let Some(day) = out
                .get("opening_on")
                .and_then(Value::as_str)
                .and_then(|s| s.get(..10))
                .map(str::to_owned)
            {
                out.insert("opening_on".to_owned(), Value::String(day));
            } else {
                let has_nonzero = out
                    .get("opening_minor")
                    .and_then(|v| {
                        v.as_i64()
                            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                    })
                    .is_some_and(|n| n != 0);
                let missing_on = out
                    .get("opening_on")
                    .is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()));
                if has_nonzero && missing_on {
                    out.insert(
                        "opening_on".to_owned(),
                        Value::String(today_iso(tz, now_ms)?),
                    );
                }
            }
        }
        if command == "checkpoint.record" {
            if let Some(day) = out
                .get("day")
                .and_then(Value::as_str)
                .and_then(|s| s.get(..10))
                .map(str::to_owned)
            {
                out.insert("day".to_owned(), Value::String(day));
            } else if out
                .get("day")
                .is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()))
            {
                out.insert("day".to_owned(), Value::String(today_iso(tz, now_ms)?));
            }
        }
        if command == "txn.add" {
            let needs_account = out
                .get("account_id")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty());
            if needs_account {
                let accounts = centraid_domain::read::door::run_on(
                    conn,
                    &centraid_domain::apps::money::ACCOUNTS,
                    &centraid_domain::read::Args::new(),
                )
                .map_err(|e| CheckError::Other(e.to_string()))?
                .rows;
                let picked = accounts
                    .iter()
                    .find(|a| {
                        !a.account_type.eq_ignore_ascii_case("cash")
                            && !a.title.to_ascii_lowercase().contains("cash")
                    })
                    .or_else(|| accounts.first())
                    .map(|a| a.id.clone());
                let Some(acct_id) = picked else {
                    return Err(CheckError::Other(
                        "Create an account in Money first so I can log transactions.".to_owned(),
                    ));
                };
                out.insert("account_id".to_owned(), Value::String(acct_id));
            }
            if let Some(day) = out
                .get("posted_on")
                .and_then(Value::as_str)
                .and_then(|s| s.get(..10))
                .map(str::to_owned)
            {
                out.insert("posted_on".to_owned(), Value::String(day));
            } else {
                out.insert(
                    "posted_on".to_owned(),
                    Value::String(today_iso(tz, now_ms)?),
                );
            }
        }
        if matches!(command, "measurement.log" | "measurement.clear") {
            if let Some(day) = out
                .get("day")
                .and_then(Value::as_str)
                .and_then(|s| s.get(..10))
                .map(str::to_owned)
            {
                out.insert("day".to_owned(), Value::String(day));
            } else if !out.contains_key("id") {
                out.insert("day".to_owned(), Value::String(today_iso(tz, now_ms)?));
            }
        }
        if command == "txn.categorize" {
            if !out.contains_key("ids")
                && let Some(id) = out.remove("id")
            {
                out.insert("ids".to_owned(), Value::Array(vec![id]));
            } else if let Some(Value::String(s)) = out.get("ids").cloned() {
                out.insert("ids".to_owned(), Value::Array(vec![Value::String(s)]));
            }
        }
        if command == "txn.split"
            && let Some(Value::String(raw_parts)) = out.get("splits").cloned()
        {
            let txn_id = out
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CheckError::Other("Choose which transaction to split.".to_owned())
                })?;
            let id_bytes = centraid_vault::id::try_parse_id_bytes(txn_id).ok_or_else(|| {
                CheckError::Other("I couldn't find that transaction to split.".to_owned())
            })?;
            let existing_minor = {
                let q = centraid_domain::chat_query::txn_amount_minor(id_bytes.to_vec());
                conn.query_row(
                    &q.sql,
                    centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
                    |r| r.get::<_, i64>(0),
                )
                .optional()
                .map_err(|e| CheckError::Other(e.to_string()))?
                .ok_or_else(|| {
                    CheckError::Other("I couldn't find that transaction to split.".to_owned())
                })?
            };
            let currency = centraid_domain::read::door::run_on(
                conn,
                &centraid_domain::apps::money::CURRENCY_OF,
                &centraid_domain::read::Args::new()
                    .text("account", "")
                    .text("id", txn_id),
            )
            .map_err(|e| CheckError::Other(e.to_string()))?
            .rows
            .into_iter()
            .next()
            .map(|row| row.currency)
            .unwrap_or_default();
            let parsed = parse_txn_split_parts(conn, &raw_parts, existing_minor, &currency)?;
            out.insert("splits".to_owned(), Value::Array(parsed));
        }
        let txn_edit_explicit_plus = command == "txn.edit"
            && out
                .get("amount_minor")
                .and_then(Value::as_str)
                .is_some_and(|s| s.trim_start().starts_with('+'));
        if command == "entity.empty_trash" {
            let mut resolved_kinds = BTreeSet::new();
            let mut all_non_locker = false;
            if let Some(raw_kinds) = out.remove("kinds") {
                let Some(arr) = raw_kinds.as_array() else {
                    return Err(CheckError::Other(
                        "`kinds` must be a list of kinds.".to_owned(),
                    ));
                };
                out.remove("kind");
                out.remove("with_kind");
                for item in arr {
                    let Some(s) = item.as_str() else {
                        return Err(CheckError::Other(
                            "Each kind in `kinds` must be a string.".to_owned(),
                        ));
                    };
                    let mapped = map_empty_trash_kind(s)?;
                    if mapped.is_empty() {
                        all_non_locker = true;
                    } else {
                        for k in mapped {
                            resolved_kinds.insert(k.to_owned());
                        }
                    }
                }
            } else {
                let kind_val = out.remove("kind");
                let with_kind_val = out.remove("with_kind");
                if kind_val.is_none() && with_kind_val.is_none() {
                    all_non_locker = true;
                } else {
                    for val in [kind_val, with_kind_val].into_iter().flatten() {
                        if let Some(s) = val.as_str() {
                            let mapped = map_empty_trash_kind(s)?;
                            if mapped.is_empty() {
                                all_non_locker = true;
                            } else {
                                for k in mapped {
                                    resolved_kinds.insert(k.to_owned());
                                }
                            }
                        }
                    }
                }
            }
            let kinds_vec: Vec<Value> = if all_non_locker || resolved_kinds.is_empty() {
                non_locker_trash_kinds()
                    .into_iter()
                    .map(Value::String)
                    .collect()
            } else {
                resolved_kinds.into_iter().map(Value::String).collect()
            };
            out.insert("kinds".to_owned(), Value::Array(kinds_vec));
        }
        if matches!(command, "person.add_date" | "person.edit_date")
            && let Some(raw_kind) = out.get("kind").and_then(Value::as_str).map(str::to_owned)
        {
            let trimmed = raw_kind.trim();
            let lower = trimmed.to_ascii_lowercase();
            let (canon, default_label) = match lower.as_str() {
                "birthday" => ("birthday", None),
                "anniversary" => ("anniversary", None),
                "other" => ("other", None),
                "married" | "wedding" => ("anniversary", Some("Wedding")),
                "work anniversary" | "work_anniversary" => {
                    ("anniversary", Some("Work anniversary"))
                }
                _ if !trimmed.is_empty() => ("other", Some(trimmed)),
                _ => ("other", None),
            };
            out.insert("kind".to_owned(), Value::String(canon.to_owned()));
            if let Some(lbl) = default_label {
                let needs_label = out
                    .get("label")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty());
                if needs_label {
                    out.insert("label".to_owned(), Value::String(lbl.to_owned()));
                }
            }
        }
        if command == "person.save_contact_point"
            && let Some(raw_kind) = out.get("kind").and_then(Value::as_str).map(str::to_owned)
        {
            let (mapped, default_label) = match raw_kind.trim().to_ascii_lowercase().as_str() {
                "mobile" | "cell" | "cellphone" => (Some("phone"), Some("mobile")),
                "landline" => (Some("phone"), Some("landline")),
                "telephone" | "tel" | "number" => (Some("phone"), None),
                "mail" | "e-mail" => (Some("email"), None),
                "website" | "site" | "web" => (Some("url"), None),
                _ => (None, None),
            };
            if let Some(canon) = mapped {
                out.insert("kind".to_owned(), Value::String(canon.to_owned()));
            }
            if let Some(lbl) = default_label {
                let needs_label = out
                    .get("label")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty());
                if needs_label {
                    out.insert("label".to_owned(), Value::String(lbl.to_owned()));
                }
            }
        }
        if command == "person.add_note" {
            out.remove("note_id");
            let needs_body = out
                .get("body")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty());
            if needs_body
                && let Some(title) = out
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            {
                out.insert("body".to_owned(), Value::String(title));
            }
        }
        for field in action.input {
            let Some(text) = out.get(field.name).and_then(Value::as_str) else {
                continue;
            };
            use centraid_domain::action::Ty;
            let typed = match field.ty {
                Ty::Int if field.name.ends_with("_minor") && text.contains(' ') => {
                    let (amount, code) = text
                        .split_once(' ')
                        .ok_or_else(|| CheckError::Other("Use one currency per amount.".into()))?;
                    let named = |key: &str| {
                        out.get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    let actual = if let Some(currency) = out.get("currency").and_then(Value::as_str)
                    {
                        currency.to_owned()
                    } else {
                        centraid_domain::read::door::run_on(
                            conn,
                            &centraid_domain::apps::money::CURRENCY_OF,
                            &centraid_domain::read::Args::new()
                                .text("account", named("account_id"))
                                .text("id", named("id")),
                        )
                        .map_err(|e| CheckError::Other(e.to_string()))?
                        .rows
                        .into_iter()
                        .next()
                        .map(|row| row.currency)
                        .unwrap_or_default()
                    };
                    if actual != code {
                        return Err(CheckError::Other(format!(
                            "The amount is in {code}, but this record uses {actual}."
                        )));
                    }
                    Value::from(
                        super::query::minor_value(
                            amount,
                            centraid_domain::money::minor_units(code),
                        )
                        .map_err(CheckError::Other)?,
                    )
                }
                Ty::Int if action.kind == "task" && field.name == "priority" => {
                    Value::from(match text.trim().to_ascii_lowercase().as_str() {
                        "high" | "urgent" | "important" => 1i64,
                        "medium" | "normal" => 5i64,
                        "low" => 7i64,
                        "none" => 0i64,
                        other => other.parse::<i64>().map_err(|_| CheckError::TypeMismatch {
                            field: field.name.to_owned(),
                            kind: action.kind.to_owned(),
                        })?,
                    })
                }
                Ty::Int if field.name == "moving_s" => {
                    Value::from(parse_duration_s(text, field.name).map_err(CheckError::Other)?)
                }
                Ty::Num if field.name == "distance_m" => Value::Number(
                    serde_json::Number::from_f64(
                        parse_distance_m(text, field.name).map_err(CheckError::Other)?,
                    )
                    .ok_or_else(|| CheckError::Other("The number must be finite.".into()))?,
                ),
                Ty::Int => {
                    Value::from(text.parse::<i64>().map_err(|_| CheckError::TypeMismatch {
                        field: field.name.to_owned(),
                        kind: action.kind.to_owned(),
                    })?)
                }
                Ty::Num => Value::Number(
                    serde_json::Number::from_f64(text.parse().map_err(|_| {
                        CheckError::TypeMismatch {
                            field: field.name.to_owned(),
                            kind: action.kind.to_owned(),
                        }
                    })?)
                    .ok_or_else(|| CheckError::Other("The number must be finite.".into()))?,
                ),
                Ty::Bool => Value::Bool(text.parse().map_err(|_| CheckError::TypeMismatch {
                    field: field.name.to_owned(),
                    kind: action.kind.to_owned(),
                })?),
                _ => continue,
            };
            out.insert(field.name.into(), typed);
        }
        if command == "txn.edit"
            && !txn_edit_explicit_plus
            && let Some(id) = out.get("id").and_then(Value::as_str).map(str::to_owned)
            && let Some(parsed) = out.get("amount_minor").and_then(Value::as_i64)
            && parsed > 0
            && let Some(id_bytes) = centraid_vault::id::try_parse_id_bytes(&id)
            && let Ok(Some(existing_minor)) = {
                let q = centraid_domain::chat_query::txn_amount_minor(id_bytes.to_vec());
                conn.query_row(
                    &q.sql,
                    centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
                    |r| r.get::<_, i64>(0),
                )
                .optional()
            }
            && existing_minor < 0
        {
            out.insert("amount_minor".to_owned(), Value::from(-parsed));
        }
    }
    Ok(out)
}

fn parse_txn_split_parts(
    conn: &centraid_vault::rusqlite::Connection,
    raw: &str,
    existing_minor: i64,
    currency: &str,
) -> Result<Vec<Value>, CheckError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CheckError::Other(
            "Give each category and amount for the split.".to_owned(),
        ));
    }
    let exponent = centraid_domain::money::minor_units(currency);
    let q = centraid_domain::chat_query::live_categories(500);
    let mut stmt = conn
        .prepare_cached(&q.sql)
        .map_err(|e| CheckError::Other(e.to_string()))?;
    let categories: Vec<(String, String)> = stmt
        .query_map(
            centraid_vault::rusqlite::params_from_iter(super::query::values(&q.binds)),
            |r| {
                let raw_id: Vec<u8> = r.get(0)?;
                let title: String = r.get(1)?;
                Ok((raw_id, title))
            },
        )
        .map_err(|e| CheckError::Other(e.to_string()))?
        .map(|row| {
            let (raw_id, title) = row.map_err(|e| CheckError::Other(e.to_string()))?;
            let id = centraid_vault::id::format_id_bytes(&raw_id)
                .map_err(|e| CheckError::Other(e.to_string()))?;
            Ok((id, title))
        })
        .collect::<Result<Vec<_>, CheckError>>()?;

    let resolve_cat = |name: &str| -> Result<String, CheckError> {
        let cat_trim = name.trim();
        if cat_trim.is_empty() {
            return Err(CheckError::Other(
                "Each split part needs a category.".to_owned(),
            ));
        }
        if let Some((id, _)) = categories.iter().find(|(id, _)| id == cat_trim) {
            return Ok(id.clone());
        }
        let target = centraid_ontology::text::fold_like_index(cat_trim);
        if let Some((id, _)) = categories
            .iter()
            .find(|(_, title)| centraid_ontology::text::fold_like_index(title) == target)
        {
            return Ok(id.clone());
        }
        let partial: Vec<&(String, String)> = categories
            .iter()
            .filter(|(_, title)| {
                let f = centraid_ontology::text::fold_like_index(title);
                !target.is_empty() && (f.contains(&target) || target.contains(&f))
            })
            .collect();
        match partial.as_slice() {
            [(id, _)] => Ok(id.clone()),
            [] => Err(CheckError::Other(format!(
                "I couldn't find a category named \"{cat_trim}\"."
            ))),
            many => {
                let names: Vec<&str> = many.iter().take(4).map(|(_, t)| t.as_str()).collect();
                Err(CheckError::Other(format!(
                    "Multiple categories match \"{cat_trim}\" ({}).",
                    names.join(", ")
                )))
            }
        }
    };

    if trimmed.starts_with('[') {
        let items: Vec<Value> = serde_json::from_str(trimmed).map_err(|_| {
            CheckError::Other(
                "Use parts like 'Groceries: 400, Dining out: 200' to split a payment.".to_owned(),
            )
        })?;
        if items.is_empty() {
            return Err(CheckError::Other(
                "Give at least one category and amount for the split.".to_owned(),
            ));
        }
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let obj = item.as_object().ok_or_else(|| {
                CheckError::Other("Each split part must specify a category and amount.".to_owned())
            })?;
            let raw_cat = obj
                .get("category_id")
                .or_else(|| obj.get("category"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let category_id = resolve_cat(raw_cat)?;
            let amount_minor = if let Some(m) = obj.get("amount_minor").and_then(Value::as_i64) {
                if existing_minor < 0 && m > 0 { -m } else { m }
            } else if let Some(a) = obj.get("amount").and_then(Value::as_str) {
                let (m, signed) = parse_split_amount(a, exponent, currency)?;
                if existing_minor < 0 && !signed && m > 0 {
                    -m
                } else {
                    m
                }
            } else if let Some(n) = obj.get("amount").and_then(Value::as_f64) {
                let (m, signed) = parse_split_amount(&n.to_string(), exponent, currency)?;
                if existing_minor < 0 && !signed && m > 0 {
                    -m
                } else {
                    m
                }
            } else {
                return Err(CheckError::Other(
                    "Each split part needs an amount.".to_owned(),
                ));
            };
            let mut part = serde_json::Map::new();
            part.insert("category_id".to_owned(), Value::String(category_id));
            part.insert("amount_minor".to_owned(), Value::from(amount_minor));
            if let Some(memo) = obj.get("memo").and_then(Value::as_str) {
                part.insert("memo".to_owned(), Value::String(memo.to_owned()));
            }
            out.push(Value::Object(part));
        }
        return Ok(out);
    }

    let segments = split_txn_part_segments(trimmed);
    if segments.is_empty() {
        return Err(CheckError::Other(
            "Give each category and amount for the split.".to_owned(),
        ));
    }
    let mut out = Vec::with_capacity(segments.len());
    for (idx, seg) in segments.into_iter().enumerate() {
        let mut s = seg.trim();
        if idx > 0 {
            let lower = s.to_ascii_lowercase();
            if lower.starts_with("and ") {
                s = s[4..].trim();
            }
        }
        let (cat_name, amount_str) = parse_split_segment(s, exponent, currency)?;
        let category_id = resolve_cat(cat_name)?;
        let (raw_minor, signed) = parse_split_amount(amount_str, exponent, currency)?;
        let amount_minor = if existing_minor < 0 && !signed && raw_minor > 0 {
            -raw_minor
        } else {
            raw_minor
        };
        out.push(serde_json::json!({
            "category_id": category_id,
            "amount_minor": amount_minor
        }));
    }
    Ok(out)
}

fn split_txn_part_segments(raw: &str) -> Vec<&str> {
    let bytes = raw.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        let is_sep = match b {
            b';' | b'+' => true,
            b',' => {
                let prev_digit = i > 0 && bytes[i - 1].is_ascii_digit();
                let next_3_digits = bytes
                    .get(i + 1..i + 4)
                    .is_some_and(|sl| sl.iter().all(u8::is_ascii_digit))
                    && bytes.get(i + 4).is_none_or(|c| !c.is_ascii_digit());
                !(prev_digit && next_3_digits)
            }
            _ => false,
        };
        if is_sep {
            let seg = raw[start..i].trim();
            if !seg.is_empty() {
                parts.push(seg);
            }
            start = i + 1;
        }
        i += 1;
    }
    let tail = raw[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn parse_split_amount(raw: &str, exponent: u8, currency: &str) -> Result<(i64, bool), CheckError> {
    let mut s = raw.trim().to_owned();
    for sym in ["₹", "$", "€", "£"] {
        s = s.replace(sym, "");
    }
    s = s.replace(',', "").trim().to_owned();
    if !currency.is_empty() {
        let upper = s.to_ascii_uppercase();
        if let Some(rest) = upper.strip_prefix(&currency.to_ascii_uppercase()) {
            s = s[s.len() - rest.len()..].trim().to_owned();
        } else if let Some(rest) = upper.strip_suffix(&currency.to_ascii_uppercase()) {
            s = s[..rest.len()].trim().to_owned();
        }
    }
    let signed = s.starts_with('-') || s.starts_with('+');
    let minor = super::query::minor_value(&s, exponent).map_err(CheckError::Other)?;
    Ok((minor, signed))
}

fn parse_split_segment<'a>(
    seg: &'a str,
    exponent: u8,
    currency: &str,
) -> Result<(&'a str, &'a str), CheckError> {
    if let Some((lhs, rhs)) = seg.split_once(':').or_else(|| seg.split_once('=')) {
        let l = lhs.trim();
        let r = rhs.trim();
        if parse_split_amount(r, exponent, currency).is_ok() && !l.is_empty() {
            return Ok((l, r));
        }
        if parse_split_amount(l, exponent, currency).is_ok() && !r.is_empty() {
            return Ok((r, l));
        }
    }
    let mut tokens: Vec<(usize, usize, &str)> = Vec::new();
    let mut in_tok = false;
    let mut tok_start = 0usize;
    for (idx, ch) in seg.char_indices() {
        if ch.is_whitespace() {
            if in_tok {
                tokens.push((tok_start, idx, &seg[tok_start..idx]));
                in_tok = false;
            }
        } else if !in_tok {
            tok_start = idx;
            in_tok = true;
        }
    }
    if in_tok {
        tokens.push((tok_start, seg.len(), &seg[tok_start..]));
    }
    if tokens.len() >= 2 {
        let first = tokens[0];
        if parse_split_amount(first.2, exponent, currency).is_ok() {
            let mut rest = seg[first.1..].trim();
            let lower = rest.to_ascii_lowercase();
            for prep in ["for ", "on ", "under ", "to ", "in "] {
                if lower.starts_with(prep) {
                    rest = rest[prep.len()..].trim();
                    break;
                }
            }
            if !rest.is_empty() {
                return Ok((rest, first.2));
            }
        }
        let last = tokens[tokens.len() - 1];
        if parse_split_amount(last.2, exponent, currency).is_ok() {
            let rest = seg[..last.0].trim();
            if !rest.is_empty() {
                return Ok((rest, last.2));
            }
        }
    }
    Err(CheckError::Other(format!(
        "Couldn't read split part \"{seg}\". Use 'Category: amount'."
    )))
}

fn split_qty_unit(raw: &str) -> Option<(f64, String)> {
    let trimmed = raw.trim();
    let end_num = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(trimmed.len());
    if end_num == 0 {
        return None;
    }
    let val: f64 = trimmed[..end_num].parse().ok()?;
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    let unit = trimmed[end_num..].trim().to_ascii_lowercase();
    Some((val, unit))
}

fn add_minutes_iso(starts: &str, add_mins: i64) -> Option<String> {
    let mut wall = centraid_vault::time::zone::parse_wall_iso(starts)?;
    if starts.len() < 16 {
        return None;
    }
    let total_mins = wall.hour * 60 + wall.minute + add_mins;
    let day_delta = total_mins.div_euclid(1440);
    let rem_mins = total_mins.rem_euclid(1440);
    if day_delta != 0 {
        wall = centraid_vault::time::zone::add_wall_days(wall, day_delta);
    }
    wall.hour = rem_mins / 60;
    wall.minute = rem_mins % 60;
    Some(centraid_domain::civil::civil_minute(wall))
}

fn is_iso_day(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && text[0..4].parse::<i32>().is_ok()
        && matches!(text[5..7].parse::<u32>(), Ok(1..=12))
        && matches!(text[8..10].parse::<u32>(), Ok(1..=31))
}

fn parse_duration_min(raw: &str) -> Option<f64> {
    let (val, unit) = split_qty_unit(raw)?;
    let mult = match unit.as_str() {
        "" | "m" | "min" | "mins" | "minute" | "minutes" => 1.0,
        "h" | "hr" | "hrs" | "hour" | "hours" => 60.0,
        "s" | "sec" | "secs" | "second" | "seconds" => 1.0 / 60.0,
        _ => return None,
    };
    Some(val * mult)
}

fn parse_duration_s(raw: &str, field_name: &str) -> Result<i64, String> {
    let (val, unit) =
        split_qty_unit(raw).ok_or_else(|| format!("{field_name} needs a valid duration."))?;
    let mult = match unit.as_str() {
        "" | "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
        _ => return Err(format!("{field_name} needs a valid duration unit.")),
    };
    Ok((val * mult).round() as i64)
}

fn parse_distance_m(raw: &str, field_name: &str) -> Result<f64, String> {
    let (val, unit) =
        split_qty_unit(raw).ok_or_else(|| format!("{field_name} needs a valid distance."))?;
    let mult = match unit.as_str() {
        "" | "m" | "meter" | "meters" | "metre" | "metres" => 1.0,
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => 1000.0,
        "mi" | "mile" | "miles" => 1609.344,
        _ => return Err(format!("{field_name} needs a valid distance unit.")),
    };
    Ok(val * mult)
}

fn resolve_handle(handle: &Handle, chain_ids: &[String]) -> Result<Value, String> {
    match handle {
        Handle::ChainRef(n) => {
            let idx = usize::from(*n)
                .checked_sub(1)
                .ok_or_else(|| "invalid $0 chain reference".to_owned())?;
            let id = chain_ids
                .get(idx)
                .ok_or_else(|| format!("chain reference ${n} has no prior step output"))?;
            Ok(Value::String(id.clone()))
        }
        Handle::Number(n) => {
            if let Ok(i) = n.parse::<i64>() {
                Ok(Value::Number(i.into()))
            } else if let Ok(f) = n.parse::<f64>()
                && let Some(num) = serde_json::Number::from_f64(f)
            {
                Ok(Value::Number(num))
            } else {
                Ok(Value::String(n.clone()))
            }
        }
        Handle::Date(s)
        | Handle::Money(s)
        | Handle::Phone(s)
        | Handle::Email(s)
        | Handle::Entity(s)
        | Handle::Ambiguous(s)
        | Handle::Set(s)
        | Handle::Reply(s) => Ok(Value::String(s.clone())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assist::reply::change::test_row;

    fn open_test_core() -> (tempfile::TempDir, crate::Handle) {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault founded");
        (dir, handle)
    }

    #[test]
    fn savepoint_dry_run_writes_zero_rows_and_surfaces_real_domain_refusal() {
        let (dir, handle) = open_test_core();
        let door = handle.assist_door();

        // 1. Valid create + chained edit via $1 inside SAVEPOINT assist_preview.
        let calls = vec![
            ActCall {
                op: "task.add".to_owned(),
                slots: BTreeMap::from([(
                    "title".to_owned(),
                    SlotValue::Text("Buy milk".to_owned()),
                )]),
            },
            ActCall {
                op: "task.edit".to_owned(),
                slots: BTreeMap::from([
                    ("id".to_owned(), SlotValue::Handle(Handle::ChainRef(1))),
                    (
                        "title".to_owned(),
                        SlotValue::Text("Buy oat milk".to_owned()),
                    ),
                ]),
            },
        ];
        let preview = door
            .dry_run_savepoint_detailed(&calls, "UTC")
            .expect("savepoint preview succeeds");
        assert_eq!(preview.steps.len(), 2);

        // Verify ZERO rows were committed to SQLite before confirm!
        let query = ReadPlan {
            kind: "task".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: None,
            ..Default::default()
        };
        let before = door.execute_query(&query, "UTC").expect("query works");
        assert_eq!(before.working_set.total_count, 0, "0 rows before confirm");
        assert_eq!(door.events.depth(), 0, "0 events published during dry-run");

        // 2. Real domain refusal (missing required title on task.add) is surfaced directly.
        let bad = vec![ActCall {
            op: "task.add".to_owned(),
            slots: BTreeMap::new(),
        }];
        assert!(
            door.dry_run_savepoint_detailed(&bad, "UTC").is_err(),
            "missing required field is refused by real domain handler"
        );

        // 3. Locker write is always blocked.
        let locker = vec![ActCall {
            op: "locker.add_item".to_owned(),
            slots: BTreeMap::from([("title".to_owned(), SlotValue::Text("Secret".to_owned()))]),
        }];
        assert!(door.dry_run_savepoint_detailed(&locker, "UTC").is_err());

        // 4. Confirm commits atomically and returns AssistUndo entries.
        let committed = door
            .commit_pending_detailed(&preview.preview.proposal, "UTC")
            .expect("commit succeeds");
        assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));
        assert_eq!(committed.undo.len(), 2);

        let after = door.execute_query(&query, "UTC").expect("query after");
        assert_eq!(after.working_set.total_count, 1);
        assert_eq!(after.cards[0].title, "Buy oat milk");
        drop(dir);
    }

    #[test]
    fn prebuilt_task_edits_refuse_editor_only_fields_at_preview_and_confirmation() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        let task = handle
            .command("task.add", &serde_json::json!({"title": "Milk"}), "milk")
            .expect("add task");
        let id = task.output["id"].as_str().expect("task id");
        let starred = handle
            .command(
                "task.edit",
                &serde_json::json!({"id":id, "starred":true}),
                "star",
            )
            .expect("star");
        let at = centraid_vault::clock::format_iso_ms(
            starred.output["task_star_undo"]["expected_starred_at"]
                .as_i64()
                .expect("timestamp"),
        );
        let edit = ActCall {
            op: "task.edit".into(),
            slots: BTreeMap::from([
                (
                    "id".into(),
                    SlotValue::Handle(Handle::Entity(id.to_owned())),
                ),
                ("title".into(), SlotValue::Text("Oat milk".into())),
            ]),
        };
        let preview = door
            .dry_run_savepoint(&[edit], "UTC")
            .expect("ordinary edit");
        for (op, key, value) in [
            ("task.edit", "starred", SlotValue::Bool(true)),
            ("task.edit", "expected_starred_at", SlotValue::Text(at)),
            (
                "task.edit/reschedule",
                "parent_id",
                SlotValue::Json(Value::Null),
            ),
        ] {
            let mut proposal = preview.proposal.clone();
            proposal.calls[0].op = op.into();
            proposal.calls[0].slots.insert(key.into(), value);
            assert!(door.dry_run_savepoint(&proposal.calls, "UTC").is_err());
            assert!(matches!(
                door.commit_pending(&proposal, "UTC").expect("refusal"),
                CommitOutcome::Refused { .. }
            ));
        }
        assert!(matches!(
            door.commit_pending(&preview.proposal, "UTC").expect("save"),
            CommitOutcome::Applied { .. }
        ));
    }

    #[test]
    fn stale_row_detection_aborts_confirm_when_row_moved_out_of_band() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let task_id = "01900000-0000-7000-8000-000000000101";
        let add = vec![ActCall {
            op: "task.add".to_owned(),
            slots: BTreeMap::from([
                ("id".to_owned(), SlotValue::Text(task_id.to_owned())),
                ("title".to_owned(), SlotValue::Text("Initial".to_owned())),
            ]),
        }];
        let p0 = door.dry_run_savepoint(&add, "UTC").expect("preview add");
        door.commit_pending(&p0.proposal, "UTC")
            .expect("commit add");

        // Preview an edit to task_id.
        let edit = vec![ActCall {
            op: "task.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(task_id.to_owned())),
                ),
                (
                    "title".to_owned(),
                    SlotValue::Text("Assistant edit".to_owned()),
                ),
            ]),
        }];
        let preview = door.dry_run_savepoint(&edit, "UTC").expect("preview edit");
        assert!(preview.proposal.pre_images.contains_key(task_id));

        // Out-of-band edit moves the row before Confirm!
        let oob = vec![ActCall {
            op: "task.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(task_id.to_owned())),
                ),
                (
                    "title".to_owned(),
                    SlotValue::Text("User edited elsewhere".to_owned()),
                ),
            ]),
        }];
        let p_oob = door.dry_run_savepoint(&oob, "UTC").expect("preview oob");
        door.commit_pending(&p_oob.proposal, "UTC")
            .expect("commit oob");

        // Now confirming the earlier proposal must detect STALE and write nothing!
        let settled = door
            .commit_pending(&preview.proposal, "UTC")
            .expect("confirm returns stale");
        assert!(matches!(settled, CommitOutcome::Stale { .. }));

        let query = ReadPlan {
            kind: "task".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: None,
            ..Default::default()
        };
        let rows = door.execute_query(&query, "UTC").expect("query");
        assert_eq!(rows.cards[0].title, "User edited elsewhere");
    }

    #[test]
    fn grounding_finds_a_single_character_surname() {
        let (_dir, handle) = open_test_core();
        let id = "01900000-0000-7000-8000-000000009998";
        handle
            .command(
                "person.add",
                &serde_json::json!({"id": id, "title": "王"}),
                "add-surname",
            )
            .expect("person added");
        let hits =
            handle
                .assist_door()
                .resolve_mention("王", &["person"], &SessionState::default());
        assert!(hits.iter().any(|hit| hit.entity_id == id && hit.exact));
    }

    #[test]
    fn locker_queries_are_refused_and_deleted_entities_are_revalidated() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let locker_q = ReadPlan {
            kind: "locker".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: None,
            ..Default::default()
        };
        assert!(door.execute_query(&locker_q, "UTC").is_err());

        let mut ring = vec![EntityHandle {
            handle: "@e1".to_owned(),
            kind: "task".to_owned(),
            entity_id: "01900000-0000-7000-8000-000000009999".to_owned(),
            title: "Gone".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        }];
        door.revalidate_entities(&mut ring);
        assert!(ring[0].deleted, "missing entity is marked deleted");
    }

    #[test]
    fn bulk_find_and_set_handle_expand_atomically_through_savepoint_and_commit() {
        let (_dir, handle) = open_test_core();
        for i in 1..=7 {
            handle
                .command(
                    "task.add",
                    &serde_json::json!({"title": format!("Overdue {i}"), "due": "2026-01-01"}),
                    &format!("seed-bulk-{i}"),
                )
                .expect("task seeded");
        }

        let door = handle.assist_door();
        let find_open = ReadPlan {
            kind: "task".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::from([("status".to_owned(), SlotValue::Enum("open".to_owned()))]),
            aggregate: None,
            page: None,
            ..Default::default()
        };
        let bulk_find_call = vec![ActCall {
            op: "task.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Find(Box::new(find_open.clone())),
                ),
                ("due".to_owned(), SlotValue::Text("2026-12-08".to_owned())),
            ]),
        }];
        let preview = door
            .dry_run_savepoint_detailed(&bulk_find_call, "UTC")
            .expect("bulk find preview succeeds");
        assert_eq!(preview.steps.len(), 7);
        assert_eq!(preview.preview.proposal.calls.len(), 7);
        assert!(preview.steps.iter().all(|s| !s.title.is_empty()));

        let committed = door
            .commit_pending_detailed(&preview.preview.proposal, "UTC")
            .expect("bulk commit succeeds");
        assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));

        let mut set = door
            .execute_query(&find_open, "UTC")
            .expect("query open")
            .working_set;
        set.handle = "@s1".to_owned();
        let door_with_set = handle.assist_door().with_working_sets(&[set]);
        let bulk_set_call = vec![ActCall {
            op: "task.complete".to_owned(),
            slots: BTreeMap::from([(
                "id".to_owned(),
                SlotValue::Handle(Handle::Set("@s1".to_owned())),
            )]),
        }];
        let preview_set = door_with_set
            .dry_run_savepoint_detailed(&bulk_set_call, "UTC")
            .expect("bulk @s1 preview succeeds");
        assert_eq!(preview_set.steps.len(), 7);
        let settled = door_with_set
            .commit_pending_detailed(&preview_set.preview.proposal, "UTC")
            .expect("bulk @s1 commit succeeds");
        assert!(matches!(settled.outcome, CommitOutcome::Applied { .. }));

        let remaining = door
            .execute_query(&find_open, "UTC")
            .expect("query after complete");
        assert_eq!(remaining.working_set.total_count, 0);
    }

    #[test]
    fn injects_chat_fixed_fields_and_maps_task_priority_enum() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        let note_preview = door
            .dry_run_savepoint(
                &[ActCall {
                    op: "note.create".to_owned(),
                    slots: BTreeMap::from([(
                        "title".to_owned(),
                        SlotValue::Text("Garden ideas".to_owned()),
                    )]),
                }],
                "UTC",
            )
            .unwrap();
        let CommitOutcome::Applied {
            committed_entities: note_entities,
            ..
        } = door.commit_pending(&note_preview.proposal, "UTC").unwrap()
        else {
            panic!("expected note commit");
        };
        let note_id = note_entities[0].entity_id.clone();

        let archive_call = vec![ActCall {
            op: "flag.set/archived".to_owned(),
            slots: BTreeMap::from([(
                "id".to_owned(),
                SlotValue::Handle(Handle::Entity(note_id.clone())),
            )]),
        }];
        let preview = door.dry_run_savepoint(&archive_call, "UTC").unwrap();
        let committed = door.commit_pending(&preview.proposal, "UTC").unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));

        let is_archived = handle
            .with_vault(|vault| {
                Ok(vault.read(|conn| {
                    let ans = centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::entity::MARKS,
                        &centraid_domain::read::Args::new().text("id", &note_id),
                    )
                    .unwrap();
                    Ok(ans.rows.first().is_some_and(|r| r.archived))
                })?)
            })
            .unwrap();
        assert!(
            is_archived,
            "flag.set/archived must archive without flag= slot"
        );

        let task_call = vec![ActCall {
            op: "task.add".to_owned(),
            slots: BTreeMap::from([
                ("title".to_owned(), SlotValue::Text("Call vet".to_owned())),
                ("priority".to_owned(), SlotValue::Enum("high".to_owned())),
            ]),
        }];
        let t_preview = door.dry_run_savepoint(&task_call, "UTC").unwrap();
        let CommitOutcome::Applied {
            committed_entities, ..
        } = door.commit_pending(&t_preview.proposal, "UTC").unwrap()
        else {
            panic!("expected task commit");
        };
        let task_id = &committed_entities[0].entity_id;
        let prio = handle
            .with_vault(|vault| {
                Ok(vault.read(|conn| {
                    let ans = centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::reminders::BY_ID,
                        &centraid_domain::read::Args::new().text("id", task_id),
                    )
                    .unwrap();
                    Ok(ans.rows.first().map(|r| r.priority))
                })?)
            })
            .unwrap();
        assert_eq!(prio, Some(1));
    }

    #[test]
    fn event_propose_normalizes_guests_handle_into_guest_objects() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        let add_person = vec![ActCall {
            op: "person.add".to_owned(),
            slots: BTreeMap::from([("title".to_owned(), SlotValue::Text("Ana Diaz".to_owned()))]),
        }];
        let p_preview = door.dry_run_savepoint(&add_person, "Asia/Kolkata").unwrap();
        let CommitOutcome::Applied {
            committed_entities, ..
        } = door
            .commit_pending(&p_preview.proposal, "Asia/Kolkata")
            .unwrap()
        else {
            panic!("expected person commit");
        };
        let ana_id = committed_entities[0].entity_id.clone();

        let event_call = vec![ActCall {
            op: "event.propose".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Coffee with Ana".to_owned()),
                ),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-18T15:00".to_owned()),
                ),
                (
                    "ends".to_owned(),
                    SlotValue::Text("2026-12-18T16:00".to_owned()),
                ),
                (
                    "guests".to_owned(),
                    SlotValue::Handle(Handle::Entity(ana_id)),
                ),
            ]),
        }];
        let preview = door.dry_run_savepoint(&event_call, "Asia/Kolkata").unwrap();
        assert!(preview.proposal.ready);
        let committed = door
            .commit_pending(&preview.proposal, "Asia/Kolkata")
            .unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));
    }

    #[test]
    fn preview_formats_human_task_when_and_repeat_rule() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        let calls = vec![ActCall {
            op: "task.add".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Send report".to_owned()),
                ),
                (
                    "due".to_owned(),
                    SlotValue::Text("2026-12-21T09:00".to_owned()),
                ),
                (
                    "rule".to_owned(),
                    SlotValue::Text("FREQ=WEEKLY;BYDAY=MO".to_owned()),
                ),
            ]),
        }];
        let detailed = door
            .dry_run_savepoint_detailed(&calls, "Asia/Kolkata")
            .unwrap();
        assert!(detailed.preview.proposal.ready);
        let when = test_row(&handle, "Asia/Kolkata", &detailed.steps[0])
            .details
            .join(" ");
        assert!(when.contains("at 09:00"), "unexpected when: {when}");
        assert!(
            when.contains("Repeats weekly on Mon"),
            "unexpected when: {when}"
        );
    }

    #[test]
    fn workout_log_normalizes_duration_and_distance_and_formats_when() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        let calls = vec![ActCall {
            op: "workout.log".to_owned(),
            slots: BTreeMap::from([
                ("title".to_owned(), SlotValue::Text("Walk".to_owned())),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-15T09:00".to_owned()),
                ),
                (
                    "moving_s".to_owned(),
                    SlotValue::Text("30 minute".to_owned()),
                ),
                ("distance_m".to_owned(), SlotValue::Text("5 km".to_owned())),
            ]),
        }];
        let detailed = door
            .dry_run_savepoint_detailed(&calls, "Asia/Kolkata")
            .unwrap();
        assert!(detailed.preview.proposal.ready);
        let when = test_row(&handle, "Asia/Kolkata", &detailed.steps[0])
            .details
            .join(" ");
        assert!(when.contains("09:00"), "unexpected when: {when}");
        assert!(when.contains("30 min"), "unexpected when: {when}");

        let CommitOutcome::Applied {
            committed_entities, ..
        } = door
            .commit_pending(&detailed.preview.proposal, "Asia/Kolkata")
            .unwrap()
        else {
            panic!("expected workout commit");
        };
        let workout_id = &committed_entities[0].entity_id;
        let (moving_s, distance_m): (i64, f64) = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let ans = centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::health::WORKOUT_BY_ID,
                        &centraid_domain::read::Args::new().text("id", workout_id),
                    )
                    .unwrap();
                    let row = ans.rows.first().unwrap();
                    Ok((row.moving_s.unwrap(), row.distance_m.unwrap()))
                })?)
            })
            .unwrap();
        assert_eq!(moving_s, 1800);
        assert!((distance_m - 5000.0).abs() < 1e-6);
    }

    #[test]
    fn event_propose_preview_formats_same_day_event_span() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();
        let calls = vec![ActCall {
            op: "event.propose".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Coffee with Ana".to_owned()),
                ),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-18T15:00".to_owned()),
                ),
                (
                    "ends".to_owned(),
                    SlotValue::Text("2026-12-18T16:00".to_owned()),
                ),
            ]),
        }];
        let detailed = door
            .dry_run_savepoint_detailed(&calls, "Asia/Kolkata")
            .unwrap();
        assert!(detailed.preview.proposal.ready);
        let when = test_row(&handle, "Asia/Kolkata", &detailed.steps[0])
            .details
            .join(" ");
        assert!(when.contains("15:00–16:00"), "unexpected when: {when}");
        assert!(!when.contains('T'), "raw ISO leaked in when: {when}");
    }

    #[test]
    fn note_edit_append_preserves_checklist_and_event_edit_preserves_wall_time() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let create_note = vec![ActCall {
            op: "note.create".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Camping kit".to_owned()),
                ),
                (
                    "body".to_owned(),
                    SlotValue::Text("- [x] Tent\n- [ ] Headlamp".to_owned()),
                ),
            ]),
        }];
        let p0 = door
            .dry_run_savepoint(&create_note, "Asia/Kolkata")
            .unwrap();
        let CommitOutcome::Applied {
            committed_entities, ..
        } = door.commit_pending(&p0.proposal, "Asia/Kolkata").unwrap()
        else {
            panic!("expected note create commit");
        };
        let note_id = committed_entities[0].entity_id.clone();

        let append_call = vec![ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(note_id.clone())),
                ),
                ("append".to_owned(), SlotValue::Text("Compass".to_owned())),
            ]),
        }];
        let detailed = door
            .dry_run_savepoint_detailed(&append_call, "Asia/Kolkata")
            .unwrap();
        assert!(detailed.preview.proposal.ready);
        door.commit_pending(&detailed.preview.proposal, "Asia/Kolkata")
            .unwrap();

        let read_body = || {
            handle
                .with_vault(|v| {
                    Ok(v.read(|conn| {
                        Ok(crate::assist::query::note_body(conn, &note_id)
                            .unwrap()
                            .unwrap_or_default())
                    })?)
                })
                .unwrap()
        };
        let body = read_body();
        assert!(body.contains("- [x] Tent"), "lost existing item: {body}");
        assert!(
            body.contains("- [ ] Headlamp"),
            "lost existing item: {body}"
        );
        assert!(
            body.contains("- [ ] Compass"),
            "missing appended item: {body}"
        );

        let dup_call = vec![ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(note_id.clone())),
                ),
                ("append".to_owned(), SlotValue::Text("headlamp".to_owned())),
            ]),
        }];
        let err = door
            .dry_run_savepoint(&dup_call, "Asia/Kolkata")
            .unwrap_err();
        assert!(
            matches!(err, CheckError::DuplicateItem { ref item } if item.eq_ignore_ascii_case("headlamp")),
            "unexpected err: {err:?}"
        );

        let replace_call = vec![ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(note_id.clone())),
                ),
                ("body".to_owned(), SlotValue::Text("wiped".to_owned())),
            ]),
        }];
        let err = door
            .dry_run_savepoint(&replace_call, "Asia/Kolkata")
            .unwrap_err();
        assert_eq!(err, CheckError::WholeNoteReplace);

        let toggle_call = vec![ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(note_id.clone())),
                ),
                (
                    "toggle_item".to_owned(),
                    SlotValue::Text("headlamp".to_owned()),
                ),
            ]),
        }];
        let pt = door
            .dry_run_savepoint(&toggle_call, "Asia/Kolkata")
            .unwrap();
        door.commit_pending(&pt.proposal, "Asia/Kolkata").unwrap();
        let body = read_body();
        assert!(
            body.contains("- [x] Headlamp"),
            "expected ticked item: {body}"
        );

        let remove_call = vec![ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(note_id.clone())),
                ),
                (
                    "remove_item".to_owned(),
                    SlotValue::Text("compass".to_owned()),
                ),
            ]),
        }];
        let pr = door
            .dry_run_savepoint(&remove_call, "Asia/Kolkata")
            .unwrap();
        door.commit_pending(&pr.proposal, "Asia/Kolkata").unwrap();
        let body = read_body();
        assert!(!body.contains("Compass"), "expected removed item: {body}");
        assert!(
            body.contains("- [x] Tent"),
            "lost other items on remove: {body}"
        );

        let create_ev = vec![ActCall {
            op: "event.propose".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Clinic visit".to_owned()),
                ),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-17T17:30".to_owned()),
                ),
                (
                    "ends".to_owned(),
                    SlotValue::Text("2026-12-17T18:15".to_owned()),
                ),
            ]),
        }];
        let pe0 = door.dry_run_savepoint(&create_ev, "Asia/Kolkata").unwrap();
        let CommitOutcome::Applied {
            committed_entities: ev_ents,
            ..
        } = door.commit_pending(&pe0.proposal, "Asia/Kolkata").unwrap()
        else {
            panic!("expected event create commit");
        };
        let ev_id = ev_ents[0].entity_id.clone();

        let move_ev = vec![ActCall {
            op: "event.edit".to_owned(),
            slots: BTreeMap::from([
                ("id".to_owned(), SlotValue::Handle(Handle::Entity(ev_id))),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-18".to_owned()),
                ),
            ]),
        }];
        let detailed_ev = door
            .dry_run_savepoint_detailed(&move_ev, "Asia/Kolkata")
            .unwrap();
        assert!(detailed_ev.preview.proposal.ready);
        let event_row = test_row(&handle, "Asia/Kolkata", &detailed_ev.steps[0]);
        assert!(event_row.after.contains("17:30"), "{event_row:?}");

        let create_task = vec![ActCall {
            op: "task.add".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Electricity bill".to_owned()),
                ),
                (
                    "due".to_owned(),
                    SlotValue::Text("2026-12-17T09:00".to_owned()),
                ),
            ]),
        }];
        let pt0 = door
            .dry_run_savepoint(&create_task, "Asia/Kolkata")
            .unwrap();
        let CommitOutcome::Applied {
            committed_entities: task_ents,
            ..
        } = door.commit_pending(&pt0.proposal, "Asia/Kolkata").unwrap()
        else {
            panic!("expected task commit");
        };
        let task_id = task_ents[0].entity_id.clone();

        let move_task = vec![ActCall {
            op: "task.edit".to_owned(),
            slots: BTreeMap::from([
                ("id".to_owned(), SlotValue::Handle(Handle::Entity(task_id))),
                ("due".to_owned(), SlotValue::Text("2026-12-21".to_owned())),
            ]),
        }];
        let detailed_task = door
            .dry_run_savepoint_detailed(&move_task, "Asia/Kolkata")
            .unwrap();
        let task_row = test_row(&handle, "Asia/Kolkata", &detailed_task.steps[0]);
        assert!(task_row.after.contains("09:00"), "{task_row:?}");
        assert!(
            !task_row.details.join(" ").contains("timing"),
            "{task_row:?}"
        );

        let dateless_dur = vec![ActCall {
            op: "event.propose".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Coffee with Leo".to_owned()),
                ),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-19".to_owned()),
                ),
                (
                    "duration_min".to_owned(),
                    SlotValue::Text("60 min".to_owned()),
                ),
            ]),
        }];
        let err = door
            .dry_run_savepoint_detailed(&dateless_dur, "Asia/Kolkata")
            .unwrap_err();
        assert_eq!(err, CheckError::NeedsTime);

        let bad_doc_expiry = vec![ActCall {
            op: "document.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Text("01900000-0000-7000-8000-000000000202".to_owned()),
                ),
                (
                    "expires_on".to_owned(),
                    SlotValue::Text("2026-12-17T08:00".to_owned()),
                ),
            ]),
        }];
        let err = door
            .dry_run_savepoint_detailed(&bad_doc_expiry, "Asia/Kolkata")
            .unwrap_err();
        assert_eq!(
            err,
            CheckError::NeedsDate {
                field: "expires_on".to_owned(),
            }
        );
        assert!(err.member_message().contains("expiry date"));

        let wrong_kind = vec![ActCall {
            op: "document.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(note_id.clone())),
                ),
                (
                    "expires_on".to_owned(),
                    SlotValue::Text("2026-12-19".to_owned()),
                ),
            ]),
        }];
        let err = door
            .dry_run_savepoint_detailed(&wrong_kind, "Asia/Kolkata")
            .unwrap_err();
        assert_eq!(
            err,
            CheckError::TypeMismatch {
                field: "id".to_owned(),
                kind: "document".to_owned(),
            }
        );

        let timed_dur = vec![ActCall {
            op: "event.propose".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Coffee with Leo".to_owned()),
                ),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-19T10:00".to_owned()),
                ),
                (
                    "duration_min".to_owned(),
                    SlotValue::Text("60 min".to_owned()),
                ),
            ]),
        }];
        let timed_preview = door
            .dry_run_savepoint_detailed(&timed_dur, "Asia/Kolkata")
            .unwrap();
        let timed_row = test_row(&handle, "Asia/Kolkata", &timed_preview.steps[0]);
        assert!(
            timed_row.details.join(" ").contains("10:00–11:00"),
            "{timed_row:?}"
        );
        assert!(
            timed_preview.preview.summary_lines[0].contains("10:00–11:00"),
            "expected time+duration in summary_lines, got: {}",
            timed_preview.preview.summary_lines[0]
        );

        let note_edit = vec![ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(note_id.clone())),
                ),
                (
                    "append".to_owned(),
                    SlotValue::Text("sunglasses".to_owned()),
                ),
            ]),
        }];
        let note_prev = door
            .dry_run_savepoint_detailed(&note_edit, "Asia/Kolkata")
            .unwrap();
        assert!(
            note_prev.preview.summary_lines[0].contains("sunglasses"),
            "expected appended item on note card summary: {}",
            note_prev.preview.summary_lines[0]
        );
        assert!(
            test_row(&handle, "Asia/Kolkata", &note_prev.steps[0])
                .details
                .join(" ")
                .contains("sunglasses"),
            "expected appended item in step changes: {}",
            note_prev.steps[0].changes
        );

        let fresh_task = vec![ActCall {
            op: "task.add".to_owned(),
            slots: BTreeMap::from([("title".to_owned(), SlotValue::Text("Buy stamps".to_owned()))]),
        }];
        let fresh_prev = door.dry_run_savepoint(&fresh_task, "Asia/Kolkata").unwrap();
        let fresh_commit = door
            .commit_pending_detailed(&fresh_prev.proposal, "Asia/Kolkata")
            .unwrap();
        let undo_calls = super::super::inverse_calls(&fresh_commit.undo);
        assert!(!undo_calls.is_empty(), "expected real inverse calls");
        let undo_prev = door
            .dry_run_savepoint_detailed(&undo_calls, "Asia/Kolkata")
            .unwrap();
        assert!(
            !undo_prev.preview.summary_lines[0].contains("restore_many")
                && undo_prev.preview.summary_lines[0].contains("Undo"),
            "undo card must never leak restore_many: {:?}",
            undo_prev.preview.summary_lines
        );
        assert!(
            !undo_prev.steps[0].changes.is_empty(),
            "undo card must explain what changes"
        );
    }

    #[test]
    fn transaction_add_defaults_account_and_date_through_savepoint() {
        let (_dir, handle) = open_test_core();
        let acc = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC Bank", "type": "checking", "currency": "INR" }),
                "acc-hdfc",
            )
            .unwrap();
        assert!(acc.output["id"].is_string(), "{acc:?}");
        let door = handle.assist_door();
        let calls = vec![ActCall {
            op: "transaction.add".to_owned(),
            slots: BTreeMap::from([
                ("title".to_owned(), SlotValue::Text("Lunch".to_owned())),
                (
                    "amount_minor".to_owned(),
                    SlotValue::Text("-45000".to_owned()),
                ),
            ]),
        }];
        let preview = door.dry_run_savepoint(&calls, "Asia/Kolkata").unwrap();
        assert!(
            preview.proposal.ready,
            "transaction.add should default account_id and posted_on: {:?}",
            preview.summary_lines
        );
        assert!(
            preview.summary_lines[0].contains("₹450.00"),
            "expected formatted txn amount in summary: {:?}",
            preview.summary_lines
        );
        assert!(
            preview.proposal.missing_slots.is_empty(),
            "expected no missing slots after syncing defaults: {:?}",
            preview.proposal.missing_slots
        );
        let detailed = door
            .dry_run_savepoint_detailed(&calls, "Asia/Kolkata")
            .unwrap();
        let row = test_row(&handle, "Asia/Kolkata", &detailed.steps[0]);
        assert!(row.details.join(" ").contains("₹450.00"), "{row:?}");
        assert!(row.details.join(" ").contains("HDFC Bank"), "{row:?}");
        let committed = door
            .commit_pending(&preview.proposal, "Asia/Kolkata")
            .unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));
    }

    #[test]
    fn touch_log_accepts_scalar_person_id_and_flag_set_humanizes_archive() {
        let (_dir, handle) = open_test_core();
        let person = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Ana Díaz" }),
                "seed-ana",
            )
            .unwrap();
        let person_id = person.output["id"].as_str().unwrap().to_owned();
        let note = handle
            .command(
                "note.create",
                &serde_json::json!({ "title": "Lisbon trip", "body": "Tickets" }),
                "seed-lisbon-note",
            )
            .unwrap();
        let note_id = note.output["id"].as_str().unwrap().to_owned();

        let door = handle.assist_door();
        let touch_calls = vec![ActCall {
            op: "touch.log".to_owned(),
            slots: BTreeMap::from([
                (
                    "people".to_owned(),
                    SlotValue::Handle(Handle::Entity(person_id)),
                ),
                ("kind".to_owned(), SlotValue::Text("call".to_owned())),
            ]),
        }];
        let touch_preview = door
            .dry_run_savepoint_detailed(&touch_calls, "Asia/Kolkata")
            .unwrap();
        assert!(touch_preview.preview.proposal.ready);

        let flag_calls = vec![ActCall {
            op: "flag.set/archived".to_owned(),
            slots: BTreeMap::from([("id".to_owned(), SlotValue::Handle(Handle::Entity(note_id)))]),
        }];
        let flag_preview = door
            .dry_run_savepoint_detailed(&flag_calls, "Asia/Kolkata")
            .unwrap();
        assert_eq!(flag_preview.steps[0].verb, "archive");
        assert_eq!(flag_preview.steps[0].kind, "note");
    }

    struct ScriptedTurnModel(String);

    impl centraid_assist::model::Model for ScriptedTurnModel {
        fn has_vision(&self) -> bool {
            false
        }

        fn has_adapter(&self) -> bool {
            true
        }

        fn generate(
            &self,
            req: &centraid_assist::model::GenerateRequest,
            _: &mut dyn FnMut(&str),
        ) -> std::result::Result<
            centraid_assist::model::GenerateOutput,
            centraid_assist::model::ModelError,
        > {
            let text = if req.gbnf_grammar.is_some() {
                self.0.clone()
            } else {
                "Pesto chicken sandwich costs ₹420.".to_owned()
            };
            Ok(centraid_assist::model::GenerateOutput {
                text,
                decision_prob: Some(0.95),
                tokens_generated: 4,
            })
        }
    }

    fn run_scripted_turn(
        door: &CoreDoor,
        state: &mut SessionState,
        user_text: &str,
        ir: &str,
        tz: &str,
    ) -> centraid_assist::turn::TurnOutcome {
        let model = ScriptedTurnModel(ir.to_owned());
        centraid_assist::turn::TurnEngine::compiled()
            .run_turn(
                &model,
                door,
                state,
                user_text,
                &[],
                None,
                tz,
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .expect("turn succeeds")
    }

    fn prev_weekday_before(today: jiff::civil::Date, target_monday_zero: i8) -> jiff::civil::Date {
        let wd = today.weekday().to_monday_zero_offset();
        let delta = if wd > target_monday_zero {
            i64::from(wd - target_monday_zero)
        } else {
            i64::from(wd + 7 - target_monday_zero)
        };
        today
            .checked_sub(jiff::Span::new().days(delta))
            .expect("valid date")
    }

    #[test]
    fn phase1_b1_repeats_and_exclusions() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let annual = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "add a reminder to book my annual checkup for friday",
            "do(task.add(title='Book my annual checkup', due=at('friday')))",
            "UTC",
        );
        match annual {
            centraid_assist::turn::TurnOutcome::Answered {
                text,
                pending: Some(p),
                ..
            } => {
                assert_eq!(p.calls[0].slots.get("rule"), None);
                assert!(!text.to_ascii_lowercase().contains("one-off"), "{text}");
            }
            other => panic!("{other:?}"),
        }

        let weekly = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "remind me to email the weekly summary tomorrow at 9",
            "do(task.add(title='Email the weekly summary', due=at('tomorrow 09:00')))",
            "UTC",
        );
        match weekly {
            centraid_assist::turn::TurnOutcome::Answered {
                text,
                pending: Some(p),
                ..
            } => {
                assert_eq!(p.calls[0].slots.get("rule"), None);
                assert!(!text.to_ascii_lowercase().contains("one-off"), "{text}");
            }
            other => panic!("{other:?}"),
        }

        let excluded = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "remind me every day except sundays to stretch",
            "do(task.add(title='Stretch', rule='FREQ=DAILY'))",
            "UTC",
        );
        match excluded {
            centraid_assist::turn::TurnOutcome::Answered { text, pending, .. } => {
                assert!(pending.is_none(), "{text}");
                assert!(text.to_ascii_lowercase().contains("except"), "{text}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn phase1_b2_budget_carry_over_rollover() {
        let (_dir, handle) = open_test_core();
        let today = jiff::Zoned::now().date();
        let curr_ym = today.strftime("%Y-%m").to_string();
        let (py, pm) =
            centraid_domain::money::shift_ym(i32::from(today.year()), today.month() as u32, -1);
        let prev_ym = format!("{py:04}-{pm:02}");
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC Bank", "type": "checking", "currency": "INR" }),
                "b2-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let cat_id = handle
            .command(
                "category.add",
                &serde_json::json!({ "title": "Groceries" }),
                "b2-cat",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        for (ym, key) in [(&prev_ym, "b2-prev"), (&curr_ym, "b2-curr")] {
            handle
                .command(
                    "budget.set",
                    &serde_json::json!({
                        "category_id": cat_id,
                        "month": ym,
                        "currency": "INR",
                        "amount_minor": 2_000_000,
                        "carry": true
                    }),
                    key,
                )
                .unwrap();
        }
        for (day, minor, key) in [
            (format!("{prev_ym}-10"), -1_086_000i64, "b2-tx-prev"),
            (format!("{curr_ym}-05"), -447_000i64, "b2-tx-curr"),
        ] {
            handle
                .command(
                    "txn.add",
                    &serde_json::json!({
                        "account_id": acct_id,
                        "title": "Market",
                        "amount_minor": minor,
                        "posted_on": day,
                        "splits": [{ "category_id": cat_id, "amount_minor": minor }]
                    }),
                    key,
                )
                .unwrap();
        }
        let door = handle.assist_door();
        let ir = centraid_domain::chat_dialect::select_where(
            "*",
            "budgets",
            "category = 'Groceries' AND during('this month')",
        );
        let out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "how much groceries budget is left this month",
            &ir,
            "UTC",
        );
        match out {
            centraid_assist::turn::TurnOutcome::Answered { text, cards, .. } => {
                let joined = format!(
                    "{text}\n{}",
                    cards
                        .iter()
                        .map(|c| c.said.as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                );
                assert!(joined.contains("24,670"), "{joined}");
                assert!(joined.contains("9,140"), "{joined}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn phase1_b3_payment_edit_disambiguation_and_categorize() {
        let (_dir, handle) = open_test_core();
        let today = jiff::Zoned::now().date();
        let yday = today.checked_sub(jiff::Span::new().days(1)).unwrap();
        let older = today.checked_sub(jiff::Span::new().days(3)).unwrap();
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC Bank", "type": "checking", "currency": "INR" }),
                "b3-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let transport_id = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let ans = centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::money::CATEGORIES,
                        &centraid_domain::read::Args::new(),
                    )
                    .unwrap();
                    Ok(ans
                        .rows
                        .into_iter()
                        .find(|c| c.title.eq_ignore_ascii_case("Transport"))
                        .expect("default Transport category")
                        .id)
                })?)
            })
            .unwrap();
        let yday_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "Uber",
                    "amount_minor": -31_000,
                    "posted_on": yday.to_string()
                }),
                "b3-tx-1",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let older_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "Uber",
                    "amount_minor": -22_000,
                    "posted_on": older.to_string()
                }),
                "b3-tx-2",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let door = handle.assist_door();

        let ambig = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "change uber to 400",
            "do(transaction.edit(id=ref('Uber'), amount=400))",
            "UTC",
        );
        match ambig {
            centraid_assist::turn::TurnOutcome::Answered {
                text,
                chips,
                pending,
                ..
            } => {
                assert!(
                    matches!(pending, Some(ref p) if !p.ready),
                    "{text:?} / {chips:?} / {pending:?}"
                );
                assert!(chips.len() >= 2, "{text:?} / {chips:?}");
                assert_ne!(chips[0].label, chips[1].label, "{chips:?}");
                assert!(
                    chips.iter().any(|c| c.label.contains("310"))
                        && chips.iter().any(|c| c.label.contains("220")),
                    "{chips:?}"
                );
            }
            other => panic!("{other:?}"),
        }

        let edit_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "yesterday's uber was 350, not 310",
            "do(transaction.edit(id=ref('Uber'), amount=350))",
            "UTC",
        );
        let edit_prop = match edit_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } if p.ready => p,
            other => panic!("{other:?}"),
        };
        let committed = door.commit_pending(&edit_prop, "UTC").unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));

        let read_amount = |id: &str| -> i64 {
            let id_bytes = centraid_vault::id::try_parse_id_bytes(id).unwrap();
            let q = centraid_domain::chat_query::txn_amount_minor(id_bytes.to_vec());
            handle
                .with_vault(|v| {
                    Ok(v.read(|conn| {
                        Ok(conn.query_row(
                            &q.sql,
                            centraid_vault::rusqlite::params_from_iter(
                                super::super::query::values(&q.binds),
                            ),
                            |r| r.get::<_, i64>(0),
                        )?)
                    })?)
                })
                .unwrap()
        };
        assert_eq!(read_amount(&yday_id), -35_000);
        assert_eq!(read_amount(&older_id), -22_000);

        let cat_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "put the last uber under transport",
            "do(transaction.categorize(ids=ref('Uber'), category_id=ref('Transport')))",
            "UTC",
        );
        let cat_prop = match cat_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } if p.ready => p,
            other => panic!("{other:?}"),
        };
        let cat_commit = door.commit_pending(&cat_prop, "UTC").unwrap();
        assert!(matches!(cat_commit, CommitOutcome::Applied { .. }));

        let yday_cat_id: Option<String> = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let ans = centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::money::TXN_SPLITS,
                        &centraid_domain::read::Args::new().text("txn", &yday_id),
                    )
                    .unwrap();
                    Ok(ans.rows.first().map(|r| r.category_id.clone()))
                })?)
            })
            .unwrap();
        assert_eq!(yday_cat_id.as_deref(), Some(transport_id.as_str()));
    }

    #[test]
    fn phase1_b4_birthdays_most_spent_and_past_weekday_diary() {
        let (_dir, handle) = open_test_core();
        let today = jiff::Zoned::now().date();
        let prev_fri = prev_weekday_before(today, 4);
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC Bank", "type": "checking", "currency": "INR" }),
                "b4-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "person.save",
                &serde_json::json!({
                    "create": true,
                    "title": "June Person",
                    "contacts": [],
                    "dates": [{ "kind": "birthday", "date": "1990-06-15" }]
                }),
                "b4-p-june",
            )
            .unwrap();
        handle
            .command(
                "person.save",
                &serde_json::json!({
                    "create": true,
                    "title": "Jan Person",
                    "contacts": [],
                    "dates": [{ "kind": "birthday", "date": "1992-01-10" }]
                }),
                "b4-p-jan",
            )
            .unwrap();
        for idx in 0..3 {
            handle
                .command(
                    "txn.add",
                    &serde_json::json!({
                        "account_id": acct_id,
                        "title": "Small Cafe",
                        "amount_minor": -10_000,
                        "posted_on": today.to_string()
                    }),
                    &format!("b4-small-{idx}"),
                )
                .unwrap();
        }
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "Big Store",
                    "amount_minor": -100_000,
                    "posted_on": today.to_string()
                }),
                "b4-big",
            )
            .unwrap();
        handle
            .command(
                "note.create",
                &serde_json::json!({
                    "title": "Friday reflections",
                    "body": "Quiet evening walk",
                    "journal_on": prev_fri.to_string()
                }),
                "b4-diary",
            )
            .unwrap();

        let door = handle.assist_door();

        let bday_ir = centraid_domain::chat_dialect::select_where("*", "people", "during('june')");
        let bday_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "whose birthday falls in june",
            &bday_ir,
            "UTC",
        );
        match bday_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1, "{cards:?}");
                assert_eq!(cards[0].title, "June Person");
            }
            other => panic!("{other:?}"),
        }

        let spent_ir = centraid_domain::chat_dialect::select_where(
            "title, sum(amount)",
            "transactions",
            "flow = 'spending' GROUP BY title ORDER BY amount DESC LIMIT 1",
        );
        let spent_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "which place did i spend the most at",
            &spent_ir,
            "UTC",
        );
        match spent_out {
            centraid_assist::turn::TurnOutcome::Answered { text, cards, .. } => {
                assert!(
                    text.contains("Big Store") || cards.iter().any(|c| c.title == "Big Store"),
                    "{text} / {cards:?}"
                );
            }
            other => panic!("{other:?}"),
        }

        let diary_ir =
            centraid_domain::chat_dialect::select_where("*", "notes", "journal_on = at('friday')");
        let diary_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "what went in my diary on friday",
            &diary_ir,
            "UTC",
        );
        match diary_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1, "{cards:?}");
                assert_eq!(cards[0].title, "Friday reflections");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn phase1_guards_contact_point_kind_and_locker_cvv() {
        let (_dir, handle) = open_test_core();
        let tomorrow = jiff::Zoned::now()
            .date()
            .checked_add(jiff::Span::new().days(1))
            .unwrap();
        let door = handle.assist_door();

        let ev_prev = door
            .dry_run_savepoint(
                &[ActCall {
                    op: "event.propose".to_owned(),
                    slots: BTreeMap::from([
                        (
                            "title".to_owned(),
                            SlotValue::Text("Coffee with Leo".to_owned()),
                        ),
                        (
                            "starts".to_owned(),
                            SlotValue::Text(format!("{tomorrow}T15:00")),
                        ),
                        (
                            "ends".to_owned(),
                            SlotValue::Text(format!("{tomorrow}T16:00")),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        door.commit_pending(&ev_prev.proposal, "UTC").unwrap();

        handle
            .command(
                "note.create",
                &serde_json::json!({
                    "title": "Groceries",
                    "body": "- [ ] Rice\n- [ ] Milk"
                }),
                "g-note",
            )
            .unwrap();
        let leo_id = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Leo" }),
                "g-leo",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let rohan_id = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Rohan" }),
                "g-rohan",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();

        for (said, ir) in [
            (
                "leo and i aren't doing coffee any more, get it off my calendar",
                "do(event.cancel(id=ref('Coffee with Leo')))",
            ),
            (
                "wednesdays and sundays at 6pm i need a nudge to feed the fish",
                "do(task.add(title='Feed the fish', due=at('wednesday 18:00'), rule='FREQ=WEEKLY;BYDAY=WE,SU'))",
            ),
            (
                "tomatoes and curd need to go on the groceries list",
                "do(note.append(id=ref('Groceries'), items=['Tomatoes']))",
            ),
            (
                "cross rice off the groceries note",
                "do(note.remove_item(id=ref('Groceries'), items=['rice']))",
            ),
        ] {
            let out = run_scripted_turn(&door, &mut SessionState::default(), said, ir, "UTC");
            match out {
                centraid_assist::turn::TurnOutcome::Answered {
                    pending: Some(p), ..
                } if p.ready => {}
                other => panic!("{said}: {other:?}"),
            }
        }

        let email_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "leo's work email is leo@example.com",
            "do(person.save_contact_point(id=ref('Leo'), kind='email', value='leo@example.com', label='work'))",
            "UTC",
        );
        let email_prop = match email_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } if p.ready => p,
            other => panic!("{other:?}"),
        };
        assert!(matches!(
            door.commit_pending(&email_prop, "UTC").unwrap(),
            CommitOutcome::Applied { .. }
        ));

        let mobile_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "rohan's mobile is 98450 11122",
            "do(person.save_contact_point(id=ref('Rohan'), kind='mobile', value='98450 11122'))",
            "UTC",
        );
        let mobile_prop = match mobile_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } if p.ready => p,
            other => panic!("{other:?}"),
        };
        assert!(matches!(
            door.commit_pending(&mobile_prop, "UTC").unwrap(),
            CommitOutcome::Applied { .. }
        ));

        let read_points = |pid: &str| {
            handle
                .with_vault(|v| {
                    Ok(v.read(|conn| {
                        let ans = centraid_domain::read::door::run_on(
                            conn,
                            &centraid_domain::apps::people::CONTACT_POINTS,
                            &centraid_domain::read::Args::new().text("person", pid),
                        )
                        .unwrap();
                        Ok(ans.rows)
                    })?)
                })
                .unwrap()
        };
        let leo_pts = read_points(&leo_id);
        assert!(
            leo_pts
                .iter()
                .any(|p| p.kind == "email" && p.value == "leo@example.com")
        );
        let rohan_pts = read_points(&rohan_id);
        assert!(
            rohan_pts.iter().any(|p| p.kind == "phone"
                && p.label.as_deref() == Some("mobile")
                && p.value == "98450 11122"),
            "{rohan_pts:?}"
        );

        let cvv_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "what's the three digit code on the back of my debit card",
            "CHAT()",
            "UTC",
        );
        match cvv_out {
            centraid_assist::turn::TurnOutcome::Answered { guide, chips, .. } => {
                assert!(
                    guide.is_some()
                        || chips
                            .iter()
                            .any(|c| c.label.to_ascii_lowercase().contains("locker")),
                    "{guide:?} / {chips:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn phase1_since_free_gaps_pending_override_and_exclusive_doc_body() {
        let (dir, handle) = open_test_core();
        handle
            .open_own_bytes(dir.path().join("vault.bytes"))
            .expect("byte store");
        let today = jiff::Zoned::now().date();
        let tomorrow = today.checked_add(jiff::Span::new().days(1)).unwrap();
        let (py, pm) =
            centraid_domain::money::shift_ym(i32::from(today.year()), today.month() as u32, -1);
        let prev_ym = format!("{py:04}-{pm:02}");
        let prev_month_num: usize = pm as usize;
        let prev_month_name = crate::words::said_month(prev_month_num)
            .unwrap()
            .to_ascii_lowercase();

        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC Bank", "type": "checking", "currency": "INR" }),
                "p1-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        for (title, minor, day, key) in [
            ("Prev spend", -10_000i64, format!("{prev_ym}-15"), "p1-tx-1"),
            ("Curr spend", -25_000i64, today.to_string(), "p1-tx-2"),
            ("Cafe Lume", -25_000i64, today.to_string(), "p1-tx-cafe"),
        ] {
            handle
                .command(
                    "txn.add",
                    &serde_json::json!({
                        "account_id": acct_id,
                        "title": title,
                        "amount_minor": minor,
                        "posted_on": day
                    }),
                    key,
                )
                .unwrap();
        }
        let doc_res = handle
            .command(
                "document.create_text",
                &serde_json::json!({
                    "title": "Cafe Lume menu",
                    "body_text": "Pesto chicken sandwich — ₹420"
                }),
                "p1-doc-menu",
            )
            .unwrap();
        assert_eq!(
            doc_res.status,
            crate::CommandStatus::Executed,
            "{doc_res:?}"
        );

        let door = handle.assist_door();

        let ev_prev = door
            .dry_run_savepoint(
                &[ActCall {
                    op: "event.propose".to_owned(),
                    slots: BTreeMap::from([
                        ("title".to_owned(), SlotValue::Text("Team sync".to_owned())),
                        (
                            "starts".to_owned(),
                            SlotValue::Text(format!("{tomorrow}T14:00")),
                        ),
                        (
                            "ends".to_owned(),
                            SlotValue::Text(format!("{tomorrow}T15:00")),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        door.commit_pending(&ev_prev.proposal, "UTC").unwrap();

        let since_ir = centraid_domain::chat_dialect::select_where(
            "sum(amount)",
            "transactions",
            &format!("flow = 'spending' AND during('{prev_month_name}')"),
        );
        let since_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            &format!("total spent since {prev_month_name}"),
            &since_ir,
            "UTC",
        );
        match since_out {
            centraid_assist::turn::TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("600"), "{text}");
            }
            other => panic!("{other:?}"),
        }

        let gaps_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "am i free tomorrow afternoon",
            &centraid_domain::chat_dialect::select_scalar("free_at('tomorrow afternoon')"),
            "UTC",
        );
        match gaps_out {
            centraid_assist::turn::TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("Partially free"), "{text}");
                assert!(text.contains("12:00–14:00"), "{text}");
                assert!(text.contains("15:00–17:00"), "{text}");
            }
            other => panic!("{other:?}"),
        }

        let busy_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "am i free tomorrow at 2:30pm",
            &centraid_domain::chat_dialect::select_scalar("free_at('tomorrow 14:30')"),
            "UTC",
        );
        match busy_out {
            centraid_assist::turn::TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("No, you're busy then"), "{text}");
            }
            other => panic!("{other:?}"),
        }

        let mut pending_state = SessionState::default();
        let initial_out = run_scripted_turn(
            &door,
            &mut pending_state,
            "remind me to call plumber tomorrow at 5pm",
            "do(task.add(title='Call plumber', due=at('tomorrow 17:00')))",
            "UTC",
        );
        assert!(matches!(
            initial_out,
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(_),
                ..
            }
        ));
        let corrected_out = run_scripted_turn(
            &door,
            &mut pending_state,
            "sorry, i meant 6pm",
            "do(task.add(title='Call plumber', due=at('tomorrow 17:00')))",
            "UTC",
        );
        match corrected_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } => {
                assert_eq!(
                    p.calls[0].slots.get("due"),
                    Some(&SlotValue::Text(format!("{tomorrow}T18:00")))
                );
            }
            other => panic!("{other:?}"),
        }

        let doc_ir =
            centraid_domain::chat_dialect::select_where("*", "transactions", "about('Cafe Lume')");
        let doc_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "what would the pesto chicken set me back at cafe lume",
            &doc_ir,
            "UTC",
        );
        match doc_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, text, .. } => {
                assert!(
                    cards
                        .iter()
                        .any(|c| c.entity == "document" && c.title == "Cafe Lume menu"),
                    "{text} / {cards:?}"
                );
            }
            other => panic!("{other:?}"),
        }

        handle
            .command(
                "task.add",
                &serde_json::json!({ "title": "Renew passport", "priority": 1 }),
                "p1-task-urgent",
            )
            .unwrap();
        let lunch_doc = handle
            .command(
                "document.create_text",
                &serde_json::json!({
                    "title": "Lunch menu",
                    "body_text": "Small plates — Turkish eggs"
                }),
                "p1-doc-lunch",
            )
            .unwrap();
        assert_eq!(
            lunch_doc.status,
            crate::CommandStatus::Executed,
            "{lunch_doc:?}"
        );
        let urgent_ir = centraid_domain::chat_dialect::select_where(
            "*",
            "tasks",
            "status = 'open' ORDER BY priority DESC LIMIT 1",
        );
        let urgent_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "what's the most urgent thing on my plate",
            &urgent_ir,
            "UTC",
        );
        match urgent_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, text, .. } => {
                assert!(
                    cards
                        .iter()
                        .any(|c| c.entity == "task" && c.title == "Renew passport"),
                    "{text} / {cards:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    struct MarginScriptedModel {
        primary_ir: String,
        primary_prob: f32,
        alt_ir: Option<String>,
        alt_prob: Option<f32>,
    }

    impl centraid_assist::model::Model for MarginScriptedModel {
        fn has_vision(&self) -> bool {
            false
        }

        fn has_adapter(&self) -> bool {
            true
        }

        fn generate(
            &self,
            _req: &centraid_assist::model::GenerateRequest,
            _: &mut dyn FnMut(&str),
        ) -> std::result::Result<
            centraid_assist::model::GenerateOutput,
            centraid_assist::model::ModelError,
        > {
            Ok(centraid_assist::model::GenerateOutput {
                text: self.primary_ir.clone(),
                decision_prob: Some(self.primary_prob),
                tokens_generated: 4,
            })
        }

        fn alternate(
            &self,
            _req: &centraid_assist::model::GenerateRequest,
        ) -> std::result::Result<
            Option<centraid_assist::model::GenerateOutput>,
            centraid_assist::model::ModelError,
        > {
            Ok(self
                .alt_ir
                .as_ref()
                .map(|ir| centraid_assist::model::GenerateOutput {
                    text: ir.clone(),
                    decision_prob: self.alt_prob,
                    tokens_generated: 4,
                }))
        }
    }

    #[test]
    fn track_a_list_about_match_dedup_and_workout_km_total() {
        let (_dir, handle) = open_test_core();
        let list = handle
            .command(
                "container.create",
                &serde_json::json!({ "kind": "task_list", "title": "Errands" }),
                "ta-list-errands",
            )
            .unwrap();
        let list_id = list.output["id"].as_str().unwrap().to_owned();
        handle
            .command(
                "task.add",
                &serde_json::json!({ "title": "Dry cleaning", "parent_id": list_id }),
                "ta-task-dc",
            )
            .unwrap();
        let door = handle.assist_door();
        let wk_calls = vec![ActCall {
            op: "workout.log".to_owned(),
            slots: BTreeMap::from([
                (
                    "title".to_owned(),
                    SlotValue::Text("Morning run".to_owned()),
                ),
                (
                    "starts".to_owned(),
                    SlotValue::Text("2026-12-26T07:00".to_owned()),
                ),
                (
                    "moving_s".to_owned(),
                    SlotValue::Text("30 minute".to_owned()),
                ),
                (
                    "distance_m".to_owned(),
                    SlotValue::Text("5327 m".to_owned()),
                ),
            ]),
        }];
        let wk_preview = door.dry_run_savepoint_detailed(&wk_calls, "UTC").unwrap();
        assert!(wk_preview.preview.proposal.ready);
        let CommitOutcome::Applied { .. } = door
            .commit_pending(&wk_preview.preview.proposal, "UTC")
            .unwrap()
        else {
            panic!("expected workout commit");
        };

        let matches =
            door.ground_matches("what's left on errands", &SessionState::default(), "UTC");
        let errands_matches: Vec<_> = matches.iter().filter(|m| m.title == "Errands").collect();
        assert_eq!(errands_matches.len(), 1, "{matches:?}");
        let idx = matches.iter().position(|m| m.title == "Errands").unwrap() + 1;
        let list_ir = centraid_domain::chat_dialect::select_where(
            "*",
            "tasks",
            &format!("status = 'open' AND about(@m{idx})"),
        );
        let list_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "what's left on errands",
            &list_ir,
            "UTC",
        );
        match list_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, text, .. } => {
                assert!(
                    cards
                        .iter()
                        .any(|c| c.entity == "task" && c.title == "Dry cleaning"),
                    "{text} / {cards:?}"
                );
            }
            other => panic!("{other:?}"),
        }

        let km_ir = centraid_domain::chat_dialect::select_cols("sum(distance)", "workouts");
        let km_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "total running distance",
            &km_ir,
            "UTC",
        );
        match km_out {
            centraid_assist::turn::TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("5.33 km"), "{text}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn track_a_low_margin_result_equivalence_and_dominance() {
        let (_dir, handle) = open_test_core();
        handle
            .command(
                "task.add",
                &serde_json::json!({ "title": "Renew passport", "priority": 1 }),
                "ta-m-task",
            )
            .unwrap();
        let door = handle.assist_door();
        let engine = centraid_assist::turn::TurnEngine::compiled();

        let eq_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "status = 'open'",
            ),
            primary_prob: 0.72,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "priority = 1",
            )),
            alt_prob: Some(0.25),
        };
        let mut eq_state = SessionState::default();
        let eq_out = engine
            .run_turn(
                &eq_model,
                &door,
                &mut eq_state,
                "open tasks",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            eq_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("margin_result_agreed"),
            "{:?}",
            eq_state.last_trace
        );
        match eq_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].title, "Renew passport");
            }
            other => panic!("{other:?}"),
        }

        let dom_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "status = 'open'",
            ),
            primary_prob: 0.75,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "notes",
                "about('passport')",
            )),
            alt_prob: Some(0.10),
        };
        let mut dom_state = SessionState::default();
        let dom_out = engine
            .run_turn(
                &dom_model,
                &door,
                &mut dom_state,
                "passport task",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            dom_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("margin_dominant"),
            "{:?}",
            dom_state.last_trace
        );
        match dom_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].title, "Renew passport");
            }
            other => panic!("{other:?}"),
        }

        let neg_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_cols("*", "tasks"),
            primary_prob: 0.75,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "notes",
                "about('passport')",
            )),
            alt_prob: Some(0.10),
        };
        let mut neg_state = SessionState::default();
        let _ = engine
            .run_turn(
                &neg_model,
                &door,
                &mut neg_state,
                "passport",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            neg_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("low_margin_read"),
            "{:?}",
            neg_state.last_trace
        );
    }

    #[test]
    fn v29_polish_place_entity_id_unlocks_writes_and_at_place_read() {
        let (_dir, handle) = open_test_core();
        let place_res = handle
            .command(
                "place.add",
                &serde_json::json!({ "title": "Baga Beach" }),
                "vp-place-1",
            )
            .unwrap();
        let place_id = place_res.output["id"].as_str().unwrap().to_owned();
        handle
            .command(
                "place.locate",
                &serde_json::json!({ "id": place_id, "locality": "Goa" }),
                "vp-place-loc",
            )
            .unwrap();
        let jpg_hash = "c".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({ "hash": jpg_hash, "size": 14 }),
                "vp-blob",
            )
            .unwrap();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Sunset pier",
                    "blob": jpg_hash,
                    "media_type": "image/jpeg",
                    "place_id": place_id
                }),
                "vp-photo-1",
            )
            .unwrap();
        let door = handle.assist_door();

        let matches = door.ground_matches(
            "rename baga beach to north baga",
            &SessionState::default(),
            "UTC",
        );
        let baga = matches
            .iter()
            .find(|m| m.kind == "place" && m.title == "Baga Beach")
            .expect("baga place match");
        assert_eq!(baga.entity_id, place_id);
        let baga_idx = matches
            .iter()
            .position(|m| m.entity_id == place_id)
            .unwrap()
            + 1;

        let loc_matches = door.ground_matches("photos in goa", &SessionState::default(), "UTC");
        let goa = loc_matches
            .iter()
            .find(|m| m.kind == "place" && m.title == "Goa")
            .expect("goa locality match");
        assert!(goa.entity_id.is_empty());

        let edit_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "rename baga beach to north baga",
            &format!("do(place.edit(id=ref(@m{baga_idx}), title='North Baga'))"),
            "UTC",
        );
        match edit_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } => {
                assert!(p.ready, "{p:?}");
                assert_eq!(p.calls[0].op, "place.edit");
            }
            other => panic!("{other:?}"),
        }

        let sp_matches = door.ground_matches(
            "set place of sunset pier to baga beach",
            &SessionState::default(),
            "UTC",
        );
        let ph_idx = sp_matches
            .iter()
            .position(|m| m.kind == "photo" && m.title == "Sunset pier")
            .unwrap()
            + 1;
        let pl_idx = sp_matches
            .iter()
            .position(|m| m.kind == "place" && m.entity_id == place_id)
            .unwrap()
            + 1;
        let sp_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "set place of sunset pier to baga beach",
            &format!("do(photo.set_place(id=ref(@m{ph_idx}), place_id=ref(@m{pl_idx})))"),
            "UTC",
        );
        match sp_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } => {
                assert!(p.ready, "{p:?}");
                assert_eq!(p.calls[0].op, "photo.set_place");
            }
            other => panic!("{other:?}"),
        }

        let read_matches =
            door.ground_matches("show photos at baga beach", &SessionState::default(), "UTC");
        let r_idx = read_matches
            .iter()
            .position(|m| m.kind == "place" && m.entity_id == place_id)
            .unwrap()
            + 1;
        let read_ir = centraid_domain::chat_dialect::select_where(
            "*",
            "photos",
            &format!("at_place = ref(@m{r_idx})"),
        );
        let read_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            "show photos at baga beach",
            &read_ir,
            "UTC",
        );
        match read_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, text, .. } => {
                assert!(
                    cards
                        .iter()
                        .any(|c| c.entity == "photo" && c.title == "Sunset pier"),
                    "{text} / {cards:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn step2_touch_edit_full_path() {
        let (_dir, handle) = open_test_core();
        let person_id = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Rohan Mehta" }),
                "st2-rohan",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let touch_id = handle
            .command(
                "touch.log",
                &serde_json::json!({
                    "people": [person_id],
                    "kind": "call",
                    "notes": "Initial catch-up"
                }),
                "st2-touch",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let door = handle.assist_door();
        let prompt = "update my call with rohan to say discussed Q1";
        let matches = door.ground_matches(prompt, &SessionState::default(), "UTC");
        let touch_idx = matches
            .iter()
            .position(|m| m.kind == "touch" && m.entity_id == touch_id)
            .expect("grounded touch hit")
            + 1;
        let out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            prompt,
            &format!("do(touch.edit(id=ref(@m{touch_idx}), notes='discussed Q1'))"),
            "UTC",
        );
        let prop = match out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } if p.ready => p,
            other => panic!("{other:?}"),
        };
        assert_eq!(prop.calls[0].op, "touch.edit");
        let committed = door.commit_pending(&prop, "UTC").unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));
        let saved_notes: String = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let id_bytes = centraid_vault::id::try_parse_id_bytes(&touch_id).unwrap();
                    let q = centraid_domain::chat_query::recent_touches(10);
                    let mut stmt = conn.prepare_cached(&q.sql)?;
                    let mut rows = stmt.query_map(
                        centraid_vault::rusqlite::params_from_iter(super::super::query::values(
                            &q.binds,
                        )),
                        |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(2)?)),
                    )?;
                    let found = rows
                        .find_map(|r| {
                            let (id, notes) = r.ok()?;
                            (id == id_bytes.as_slice()).then_some(notes)
                        })
                        .unwrap_or_default();
                    Ok(found)
                })?)
            })
            .unwrap();
        assert_eq!(saved_notes, "discussed Q1");
    }

    #[test]
    fn step2_txn_split_full_path() {
        let (_dir, handle) = open_test_core();
        let today = jiff::Zoned::now().date();
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC Bank", "type": "checking", "currency": "INR" }),
                "st2-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let eating_id = handle
            .command(
                "category.add",
                &serde_json::json!({ "title": "Eating out" }),
                "st2-cat-eat",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let groceries_id = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let ans = centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::money::CATEGORIES,
                        &centraid_domain::read::Args::new(),
                    )
                    .unwrap();
                    Ok(ans
                        .rows
                        .iter()
                        .find(|c| c.title.eq_ignore_ascii_case("Groceries"))
                        .expect("missing default category Groceries")
                        .id
                        .clone())
                })?)
            })
            .unwrap();
        let txn_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "BigBasket",
                    "amount_minor": -60_000,
                    "posted_on": today.to_string()
                }),
                "st2-txn",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let door = handle.assist_door();
        let prompt = "split bigbasket 400 groceries and 200 eating out";
        let matches = door.ground_matches(prompt, &SessionState::default(), "UTC");
        let txn_idx = matches
            .iter()
            .position(|m| m.kind == "transaction" && m.title.eq_ignore_ascii_case("BigBasket"))
            .expect("grounded txn hit")
            + 1;
        let out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            prompt,
            &format!(
                "do(transaction.split(id=ref(@m{txn_idx}), parts='Groceries: 400, Eating out: 200'))"
            ),
            "UTC",
        );
        let prop = match out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } if p.ready => p,
            other => panic!("{other:?}"),
        };
        assert_eq!(prop.calls[0].op, "transaction.split");
        let committed = door.commit_pending(&prop, "UTC").unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));
        let splits: Vec<(String, i64)> = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let ans = centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::money::TXN_SPLITS,
                        &centraid_domain::read::Args::new().text("txn", &txn_id),
                    )
                    .unwrap();
                    Ok(ans
                        .rows
                        .into_iter()
                        .map(|r| (r.category_id, r.amount_minor))
                        .collect())
                })?)
            })
            .unwrap();
        assert_eq!(splits, vec![(groceries_id, -40_000), (eating_id, -20_000)]);
    }

    #[test]
    fn empty_trash_skips_locker_normalizes_aliases_and_summarizes() {
        let (_dir, handle) = open_test_core();
        let note_id = handle
            .command(
                "note.create",
                &serde_json::json!({ "title": "Draft memo", "body": "throw away" }),
                "et-note",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "entity.trash",
                &serde_json::json!({ "id": note_id }),
                "et-trash-note",
            )
            .unwrap();
        let locker_id = handle.with_vault(|v| Ok(v.ids().next())).unwrap();
        handle
            .command(
                "locker.add_item",
                &serde_json::json!({
                    "id": locker_id,
                    "title": "Secret Card",
                    "type": "login"
                }),
                "et-locker",
            )
            .unwrap();
        handle
            .command(
                "entity.trash",
                &serde_json::json!({ "id": locker_id }),
                "et-trash-locker",
            )
            .unwrap();

        let door = handle.assist_door();
        let refused = door.dry_run_savepoint_detailed(
            &[ActCall {
                op: "entity.empty_trash".to_owned(),
                slots: BTreeMap::from([("kind".to_owned(), SlotValue::Text("locker".to_owned()))]),
            }],
            "UTC",
        );
        assert!(refused.is_err());

        let preview_all = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "entity.empty_trash".to_owned(),
                    slots: BTreeMap::new(),
                }],
                "UTC",
            )
            .expect("empty_trash without kind excludes locker");
        assert!(
            preview_all.steps[0]
                .changes
                .contains("Permanently deletes 1 item from Trash: Draft memo"),
            "{:?}",
            preview_all.steps[0]
        );
        assert!(
            preview_all.steps[0].summary == "empty Trash",
            "{:?}",
            preview_all.steps[0]
        );
        assert!(
            door.dry_run_savepoint_detailed(
                &[ActCall {
                    op: "entity.empty_trash".to_owned(),
                    slots: BTreeMap::from([("kind".to_owned(), SlotValue::Text("all".to_owned()))]),
                }],
                "UTC",
            )
            .is_ok()
        );
        assert!(
            door.dry_run_savepoint_detailed(
                &[ActCall {
                    op: "entity.empty_trash".to_owned(),
                    slots: BTreeMap::from([(
                        "kind".to_owned(),
                        SlotValue::Text("notes".to_owned()),
                    )]),
                }],
                "UTC",
            )
            .is_ok()
        );

        let committed = door
            .commit_pending(&preview_all.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));
        let (note_exists, locker_still_trashed): (bool, bool) = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let nb = centraid_vault::id::parse_id_bytes(&note_id)?;
                    let lb = centraid_vault::id::parse_id_bytes(&locker_id)?;
                    let qn = centraid_domain::chat_query::entity_exists(nb.to_vec());
                    let n: bool = conn.query_row(
                        &qn.sql,
                        centraid_vault::rusqlite::params_from_iter(super::super::query::values(
                            &qn.binds,
                        )),
                        |r| r.get(0),
                    )?;
                    let ql = centraid_domain::chat_query::entity_is_trashed(lb.to_vec());
                    let l: bool = conn.query_row(
                        &ql.sql,
                        centraid_vault::rusqlite::params_from_iter(super::super::query::values(
                            &ql.binds,
                        )),
                        |r| r.get(0),
                    )?;
                    Ok((n, l))
                })?)
            })
            .unwrap();
        assert!(!note_exists);
        assert!(locker_still_trashed);

        let empty_preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "entity.empty_trash".to_owned(),
                    slots: BTreeMap::new(),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            empty_preview.steps[0]
                .changes
                .contains("Trash is already empty"),
            "{:?}",
            empty_preview.steps[0]
        );
    }

    #[test]
    fn confirmation_cards_preserve_target_titles_child_diffs_defaults_and_occurrences() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let from_id = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Hana Old" }),
                "cc-from",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let into_id = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Hana Sato" }),
                "cc-into",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let merge_preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "person.merge".to_owned(),
                    slots: BTreeMap::from([
                        ("from".to_owned(), SlotValue::Text(from_id)),
                        ("into".to_owned(), SlotValue::Text(into_id.clone())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(merge_preview.steps[0].title, "Hana Sato");
        assert_eq!(
            merge_preview.steps[0].summary,
            "merge \"Hana Old\" into \"Hana Sato\" (keeps Hana Sato)"
        );
        assert!(
            test_row(&handle, "UTC", &merge_preview.steps[0])
                .details
                .join("\n")
                .starts_with("Keeps: Hana Sato\nMerges and removes: Hana Old"),
            "{:?}",
            merge_preview.steps[0]
        );

        let note_preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "person.add_note".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(into_id.clone())),
                        (
                            "title".to_owned(),
                            SlotValue::Text("Tea preference".to_owned()),
                        ),
                        (
                            "body".to_owned(),
                            SlotValue::Text("Prefers sencha".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(note_preview.steps[0].title, "Hana Sato");
        assert!(
            test_row(&handle, "UTC", &note_preview.steps[0])
                .details
                .join("\n")
                .contains("Note: \"Prefers sencha\""),
            "{:?}",
            note_preview.steps[0]
        );

        let cp_preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "person.save_contact_point".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(into_id.clone())),
                        ("kind".to_owned(), SlotValue::Text("mobile".to_owned())),
                        (
                            "value".to_owned(),
                            SlotValue::Text("99450 77812".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            test_row(&handle, "UTC", &cp_preview.steps[0])
                .details
                .join("\n")
                .contains("Phone (mobile): 99450 77812"),
            "{:?}",
            cp_preview.steps[0]
        );

        let date_preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "person.add_date".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(into_id.clone())),
                        ("kind".to_owned(), SlotValue::Text("married".to_owned())),
                        ("date".to_owned(), SlotValue::Text("--02-14".to_owned())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            test_row(&handle, "UTC", &date_preview.steps[0])
                .details
                .join("\n")
                .contains("Anniversary (Wedding): 14 Feb"),
            "{:?}",
            date_preview.steps[0]
        );

        let touch_id = handle
            .command(
                "touch.log",
                &serde_json::json!({
                    "people": [into_id],
                    "kind": "call",
                    "notes": "First call"
                }),
                "cc-touch",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let touch_preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "touch.edit".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(touch_id)),
                        (
                            "append_notes".to_owned(),
                            SlotValue::Text("Follow-up sent".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(
            touch_preview.steps[0].summary,
            "edit the catch-up with Hana Sato"
        );
        assert!(
            test_row(&handle, "UTC", &touch_preview.steps[0])
                .details
                .join("\n")
                .contains("Notes: First call → First call\nFollow-up sent"),
            "{:?}",
            touch_preview.steps[0]
        );

        let acct_preview = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "account.add".to_owned(),
                    slots: BTreeMap::from([
                        (
                            "title".to_owned(),
                            SlotValue::Text("HDFC Savings".to_owned()),
                        ),
                        ("type".to_owned(), SlotValue::Text("checking".to_owned())),
                        ("currency".to_owned(), SlotValue::Text("INR".to_owned())),
                        (
                            "opening_minor".to_owned(),
                            SlotValue::Text("100000".to_owned()),
                        ),
                    ]),
                }],
                "Asia/Kolkata",
            )
            .unwrap();
        assert!(acct_preview.preview.proposal.ready);
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({ "title": "HDFC Bank", "type": "checking", "currency": "INR" }),
                "cc-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let txn_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "Store",
                    "amount_minor": -289_900,
                    "posted_on": "2026-11-13"
                }),
                "cc-txn",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let trash_txn = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "entity.trash".to_owned(),
                    slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(txn_id))]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            test_row(&handle, "UTC", &trash_txn.steps[0])
                .details
                .join("\n")
                .contains("13 Nov 2026 · HDFC Bank"),
            "{:?}",
            trash_txn.steps[0]
        );

        let bh = "d".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({ "hash": bh, "size": 12 }),
                "cc-blob",
            )
            .unwrap();
        let doc_id = handle
            .command(
                "document.add",
                &serde_json::json!({
                    "title": "Lease",
                    "blob": bh,
                    "media_type": "application/pdf"
                }),
                "cc-doc",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let tag_add = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "tag.add".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(doc_id.clone())),
                        ("label".to_owned(), SlotValue::Text("home".to_owned())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(
            tag_add.steps[0].summary,
            "add tag \"home\" to document \"Lease\""
        );
        door.commit_pending(&tag_add.preview.proposal, "UTC")
            .unwrap();
        let tag_rm = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "tag.remove".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(doc_id)),
                        ("label".to_owned(), SlotValue::Text("home".to_owned())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(
            tag_rm.steps[0].summary,
            "remove tag \"home\" from document \"Lease\""
        );

        let ev_id = handle
            .command(
                "event.propose",
                &serde_json::json!({
                    "title": "Standup",
                    "starts": "2026-12-28T09:00",
                    "ends": "2026-12-28T09:30",
                    "timing": "floating",
                    "rule": "FREQ=DAILY",
                    "calendar_id": "calendar:default"
                }),
                "cc-ev",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let cancel_one = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "event.cancel".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(ev_id.clone())),
                        (
                            "occurrence_date".to_owned(),
                            SlotValue::Text("2026-12-30".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(
            cancel_one.steps[0].summary,
            "cancel 30 Dec 2026 occurrence of \"Standup\""
        );
        let cancel_all = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "event.cancel".to_owned(),
                    slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(ev_id))]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            test_row(&handle, "UTC", &cancel_all.steps[0])
                .details
                .join("\n")
                .contains("Cancels all repeating occurrences of this series"),
            "{:?}",
            cancel_all.steps[0]
        );
    }

    #[test]
    fn phase1b_live_vault_low_margin_resolution() {
        let (_dir, handle) = open_test_core();
        let today = jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date();
        let tomorrow = today.checked_add(jiff::Span::new().days(1)).unwrap();
        let today_s = today.to_string();
        let tomorrow_s = tomorrow.to_string();

        handle
            .command(
                "task.add",
                &serde_json::json!({
                    "title": "Alpha errand",
                    "priority": 1,
                    "due": today_s
                }),
                "p1b-t1",
            )
            .unwrap();
        handle
            .command(
                "task.add",
                &serde_json::json!({
                    "title": "Beta errand",
                    "due": tomorrow_s
                }),
                "p1b-t2",
            )
            .unwrap();
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({
                    "title": "HDFC Bank",
                    "type": "checking",
                    "currency": "INR"
                }),
                "p1b-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let uber_txn_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "Uber",
                    "amount_minor": -25_000,
                    "posted_on": today_s
                }),
                "p1b-txn",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "event.propose",
                &serde_json::json!({
                    "title": "Dentist",
                    "starts": format!("{tomorrow_s}T10:00"),
                    "ends": format!("{tomorrow_s}T11:00"),
                    "timing": "floating",
                    "calendar_id": "calendar:default"
                }),
                "p1b-ev",
            )
            .unwrap();

        let door = handle.assist_door();
        assert_eq!(
            door.read_scalar_time("transaction", &uber_txn_id)
                .as_deref(),
            Some(today_s.as_str())
        );
        let engine = centraid_assist::turn::TurnEngine::compiled();

        let reorder_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "status = 'open' ORDER BY due ASC",
            ),
            primary_prob: 0.50,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "about('errand') ORDER BY due DESC",
            )),
            alt_prob: Some(0.30),
        };
        let mut reorder_state = SessionState::default();
        let reorder_out = engine
            .run_turn(
                &reorder_model,
                &door,
                &mut reorder_state,
                "open errand tasks",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            reorder_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("margin_result_agreed"),
            "{:?}",
            reorder_state.last_trace
        );
        match reorder_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 2, "{cards:?}");
            }
            other => panic!("{other:?}"),
        }

        let refine_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "status = 'open' AND priority = 1",
            ),
            primary_prob: 0.68,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "status = 'open'",
            )),
            alt_prob: Some(0.25),
        };
        let mut refine_state = SessionState::default();
        let refine_out = engine
            .run_turn(
                &refine_model,
                &door,
                &mut refine_state,
                "high priority open tasks",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            refine_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("margin_dominant"),
            "{:?}",
            refine_state.last_trace
        );
        match refine_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1, "{cards:?}");
                assert_eq!(cards[0].title, "Alpha errand");
            }
            other => panic!("{other:?}"),
        }

        let cat_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_where(
                "*",
                "transactions",
                "about('uber')",
            ),
            primary_prob: 0.68,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "transactions",
                "category = 'Uber'",
            )),
            alt_prob: Some(0.25),
        };
        let mut cat_state = SessionState::default();
        let cat_out = engine
            .run_turn(
                &cat_model,
                &door,
                &mut cat_state,
                "uber payments",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            cat_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("margin_result_agreed"),
            "{:?}",
            cat_state.last_trace
        );
        match cat_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1, "{cards:?}");
                assert_eq!(cards[0].title, "Uber");
            }
            other => panic!("{other:?}"),
        }

        let empty_alt_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "status = 'open'",
            ),
            primary_prob: 0.68,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "tasks",
                "about('groceries')",
            )),
            alt_prob: Some(0.25),
        };
        let mut empty_alt_state = SessionState::default();
        let empty_alt_out = engine
            .run_turn(
                &empty_alt_model,
                &door,
                &mut empty_alt_state,
                "my errands",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            empty_alt_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("margin_dominant"),
            "{:?}",
            empty_alt_state.last_trace
        );
        match empty_alt_out {
            centraid_assist::turn::TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 2, "{cards:?}");
            }
            other => panic!("{other:?}"),
        }

        let conflict_model = MarginScriptedModel {
            primary_ir: centraid_domain::chat_dialect::select_where(
                "*",
                "events",
                "during('tomorrow')",
            ),
            primary_prob: 0.75,
            alt_ir: Some(centraid_domain::chat_dialect::select_where(
                "*",
                "events",
                "during('today')",
            )),
            alt_prob: Some(0.20),
        };
        let mut conflict_state = SessionState::default();
        let _ = engine
            .run_turn(
                &conflict_model,
                &door,
                &mut conflict_state,
                "events tomorrow",
                &[],
                None,
                "UTC",
                centraid_assist::model::CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            conflict_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("low_margin_read"),
            "{:?}",
            conflict_state.last_trace
        );
    }

    #[test]
    fn phase1c_duplicate_photo_date_narrowing_and_chips() {
        let (_dir, handle) = open_test_core();
        for (ch, key) in [
            ('1', "p1c-b1"),
            ('2', "p1c-b2"),
            ('3', "p1c-b3"),
            ('4', "p1c-b4"),
        ] {
            handle
                .command(
                    "blob.stage",
                    &serde_json::json!({ "hash": ch.to_string().repeat(64), "size": 16 }),
                    key,
                )
                .unwrap();
        }
        let goa_id = handle
            .command(
                "place.add",
                &serde_json::json!({ "title": "Goa" }),
                "p1c-goa",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let _hampi_id = handle
            .command(
                "place.add",
                &serde_json::json!({ "title": "Hampi" }),
                "p1c-hampi",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let metro_xmas_id = handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Metro at dusk",
                    "blob": "1".repeat(64),
                    "media_type": "image/jpeg",
                    "taken_at": "2026-12-24T20:00:00Z",
                    "offset_min": 330
                }),
                "p1c-m-xmas",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let metro_nov_id = handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Metro at dusk",
                    "blob": "2".repeat(64),
                    "media_type": "image/jpeg",
                    "taken_at": "2026-11-14T12:00:00Z",
                    "offset_min": 0
                }),
                "p1c-m-nov",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Studio window",
                    "blob": "3".repeat(64),
                    "media_type": "image/jpeg",
                    "taken_at": "2025-05-10T10:00:00Z",
                    "offset_min": 0
                }),
                "p1c-s-2025",
            )
            .unwrap();
        handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Studio window",
                    "blob": "4".repeat(64),
                    "media_type": "image/jpeg",
                    "taken_at": "2026-05-10T10:00:00Z",
                    "offset_min": 0
                }),
                "p1c-s-2026",
            )
            .unwrap();

        let door = handle.assist_door();
        assert_eq!(
            door.read_scalar_time("photo", &metro_xmas_id).as_deref(),
            Some("2026-12-25")
        );

        let xmas_prompt = "the metro at dusk photo from christmas day was taken in goa";
        let xmas_matches = door.ground_matches(xmas_prompt, &SessionState::default(), "UTC");
        assert!(
            xmas_matches
                .iter()
                .any(|m| m.entity_id == metro_xmas_id && m.title.contains("25 Dec")),
            "{xmas_matches:?}"
        );
        let metro_idx = xmas_matches
            .iter()
            .position(|m| m.kind == "photo" && m.entity_id == metro_nov_id)
            .expect("metro photo match")
            + 1;
        let goa_idx = xmas_matches
            .iter()
            .position(|m| m.kind == "place" && m.entity_id == goa_id)
            .expect("goa place match")
            + 1;
        let xmas_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            xmas_prompt,
            &format!("do(photo.set_place(id=ref(@m{metro_idx}), place_id=ref(@m{goa_idx})))"),
            "UTC",
        );
        match xmas_out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } => {
                assert!(p.ready, "{p:?}");
                assert_eq!(p.calls[0].op, "photo.set_place");
                assert_eq!(
                    p.calls[0].slots.get("id"),
                    Some(&SlotValue::Handle(Handle::Entity(metro_xmas_id)))
                );
            }
            other => panic!("{other:?}"),
        }

        let studio_prompt = "studio window was shot in hampi";
        let studio_matches = door.ground_matches(studio_prompt, &SessionState::default(), "UTC");
        assert!(
            studio_matches
                .iter()
                .any(|m| m.kind == "photo" && m.title.contains("10 May 2025"))
                && studio_matches
                    .iter()
                    .any(|m| m.kind == "photo" && m.title.contains("10 May 2026")),
            "{studio_matches:?}"
        );
        let studio_idx = studio_matches
            .iter()
            .position(|m| m.kind == "photo" && m.title.contains("Studio window"))
            .expect("studio photo match")
            + 1;
        let hampi_idx = studio_matches
            .iter()
            .position(|m| m.kind == "place" && m.title == "Hampi")
            .expect("hampi place match")
            + 1;
        let studio_out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            studio_prompt,
            &format!("do(photo.set_place(id=ref(@m{studio_idx}), place_id=ref(@m{hampi_idx})))"),
            "UTC",
        );
        match studio_out {
            centraid_assist::turn::TurnOutcome::Answered {
                text,
                chips,
                pending,
                ..
            } => {
                assert!(
                    pending.as_ref().is_none_or(|p| !p.ready),
                    "{text:?} / {chips:?} / {pending:?}"
                );
                assert!(chips.len() >= 2, "{text:?} / {chips:?}");
                assert!(
                    chips.iter().any(|c| c.label.contains("10 May 2025"))
                        && chips.iter().any(|c| c.label.contains("10 May 2026")),
                    "{chips:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn phase1c_touch_edit_appends_notes_when_asked() {
        let (_dir, handle) = open_test_core();
        let person_id = handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Meera Nair" }),
                "p1c-meera",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let touch_id = handle
            .command(
                "touch.log",
                &serde_json::json!({
                    "people": [person_id],
                    "kind": "call",
                    "notes": "Caught up over tea"
                }),
                "p1c-touch",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let door = handle.assist_door();
        let prompt = "add to my last chat with meera that we talked about the wedding";
        let matches = door.ground_matches(prompt, &SessionState::default(), "UTC");
        let touch_idx = matches
            .iter()
            .position(|m| m.kind == "touch" && m.entity_id == touch_id)
            .expect("grounded touch hit")
            + 1;
        let out = run_scripted_turn(
            &door,
            &mut SessionState::default(),
            prompt,
            &format!("do(touch.edit(id=ref(@m{touch_idx}), notes='we talked about the wedding'))"),
            "UTC",
        );
        let prop = match out {
            centraid_assist::turn::TurnOutcome::Answered {
                pending: Some(p), ..
            } if p.ready => p,
            other => panic!("{other:?}"),
        };
        assert_eq!(prop.calls[0].op, "touch.edit");
        let preview = door.dry_run_savepoint_detailed(&prop.calls, "UTC").unwrap();
        assert!(
            test_row(&handle, "UTC", &preview.steps[0])
                .details
                .join("\n")
                .contains(
                    "Notes: Caught up over tea → Caught up over tea\nwe talked about the wedding"
                ),
            "{:?}",
            preview.steps[0]
        );
        let committed = door.commit_pending(&prop, "UTC").unwrap();
        assert!(matches!(committed, CommitOutcome::Applied { .. }));
        let saved_notes: String = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let id_bytes = centraid_vault::id::try_parse_id_bytes(&touch_id).unwrap();
                    let q = centraid_domain::chat_query::touch_notes(id_bytes.to_vec());
                    Ok(conn
                        .query_row(
                            &q.sql,
                            centraid_vault::rusqlite::params_from_iter(
                                super::super::query::values(&q.binds),
                            ),
                            |r| r.get(0),
                        )
                        .unwrap_or_default())
                })?)
            })
            .unwrap();
        assert_eq!(
            saved_notes,
            "Caught up over tea\nwe talked about the wedding"
        );
    }

    #[test]
    fn phase1c_budget_sum_spent_includes_limit_and_remaining() {
        let (_dir, handle) = open_test_core();
        let today = jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date();
        let ym = format!("{:04}-{:02}", today.year(), today.month());
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({
                    "title": "HDFC Bank",
                    "type": "checking",
                    "currency": "INR"
                }),
                "p1c-b-acct",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let cat_id = handle
            .command(
                "category.add",
                &serde_json::json!({ "title": "Dining out" }),
                "p1c-b-cat",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "budget.set",
                &serde_json::json!({
                    "category_id": cat_id,
                    "month": ym,
                    "currency": "INR",
                    "amount_minor": 1_400_000
                }),
                "p1c-b-set",
            )
            .unwrap();
        handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "Bistro",
                    "amount_minor": -308_000,
                    "posted_on": today.to_string(),
                    "splits": [{ "category_id": cat_id, "amount_minor": -308_000 }]
                }),
                "p1c-b-txn",
            )
            .unwrap();

        let door = handle.assist_door();
        let res = door
            .execute_query(
                &ReadPlan {
                    kind: "budget".to_owned(),
                    filters: BTreeMap::from([
                        (
                            "category".to_owned(),
                            SlotValue::Text("Dining out".to_owned()),
                        ),
                        ("month".to_owned(), SlotValue::Text(ym)),
                    ]),
                    aggregate: Some("sum".to_owned()),
                    agg_field: Some("spent".to_owned()),
                    ..Default::default()
                },
                "UTC",
            )
            .unwrap();
        let summary = res.summary.expect("budget sum summary");
        assert!(summary.contains("3,080.00 spent of"), "{summary:?}");
        assert!(summary.contains("14,000.00"), "{summary:?}");
        assert!(summary.contains("10,920.00 left"), "{summary:?}");
        let pos_spent = summary.find("3,080.00").unwrap();
        let pos_limit = summary.find("14,000.00").unwrap();
        assert!(pos_spent < pos_limit && pos_spent <= 4, "{summary:?}");

        let ir = centraid_domain::chat_dialect::select_where(
            "sum(spent)",
            "budgets",
            "category = 'Dining out' AND during('this month')",
        );
        let mut state = SessionState::default();
        let out = run_scripted_turn(
            &door,
            &mut state,
            "how much have I spent on dining out this month",
            &ir,
            "UTC",
        );
        match out {
            centraid_assist::turn::TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("3,080.00 spent of"), "{text:?}");
                assert!(text.contains("14,000.00"), "{text:?}");
                assert!(text.contains("10,920.00 left"), "{text:?}");
            }
            other => panic!("{other:?}"),
        }
        assert!(state.last_scalar.is_some(), "{:?}", state.last_scalar);
    }

    #[test]
    fn curated_twelve_money_and_rule_actions_preview_and_commit() {
        let (_dir, handle) = open_test_core();
        let today = jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date();
        let ym = format!("{:04}-{:02}", today.year(), today.month());
        let acct_id = handle
            .command(
                "account.add",
                &serde_json::json!({
                    "title": "Main Checking",
                    "type": "checking",
                    "currency": "USD"
                }),
                "c12-acct-1",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let acct2_id = handle
            .command(
                "account.add",
                &serde_json::json!({
                    "title": "Savings",
                    "type": "savings",
                    "currency": "USD"
                }),
                "c12-acct-2",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let cat_id = handle
            .command(
                "category.add",
                &serde_json::json!({ "title": "Dining Out" }),
                "c12-cat",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "budget.set",
                &serde_json::json!({
                    "category_id": cat_id,
                    "month": ym,
                    "currency": "USD",
                    "amount_minor": 50_000,
                    "carry": false
                }),
                "c12-budget",
            )
            .unwrap();
        let txn1_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "title": "Transfer out",
                    "amount_minor": -10_000,
                    "posted_on": today.to_string()
                }),
                "c12-t1",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let txn2_id = handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct2_id,
                    "title": "Transfer in",
                    "amount_minor": 10_000,
                    "posted_on": today.to_string()
                }),
                "c12-t2",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "txn.link_transfer",
                &serde_json::json!({ "id": txn1_id, "other_id": txn2_id }),
                "c12-link",
            )
            .unwrap();

        let door = handle.assist_door();

        let open_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "account.set_opening".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(acct_id.clone())),
                        (
                            "opening_minor".to_owned(),
                            SlotValue::Json(serde_json::json!(250_000)),
                        ),
                    ]),
                }],
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(
            open_prev.steps[0].summary,
            "set opening balance \"Main Checking\""
        );
        let open_commit = door
            .commit_pending_detailed(&open_prev.preview.proposal, "Asia/Kolkata")
            .unwrap();
        assert!(matches!(open_commit.outcome, CommitOutcome::Applied { .. }));

        let open_trunc = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "account.set_opening".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(acct_id.clone())),
                        (
                            "opening_minor".to_owned(),
                            SlotValue::Json(serde_json::json!(300_000)),
                        ),
                        (
                            "opening_on".to_owned(),
                            SlotValue::Text("2026-11-15T10:30:00Z".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(open_trunc.preview.proposal.ready);
        let open_trunc_commit = door
            .commit_pending_detailed(&open_trunc.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            open_trunc_commit.outcome,
            CommitOutcome::Applied { .. }
        ));

        let carry_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "budget.set_carry".to_owned(),
                    slots: BTreeMap::from([
                        ("category_id".to_owned(), SlotValue::Text(cat_id.clone())),
                        ("month".to_owned(), SlotValue::Text(ym)),
                        ("currency".to_owned(), SlotValue::Text("USD".to_owned())),
                        ("carry".to_owned(), SlotValue::Bool(true)),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(
            carry_prev.steps[0].summary,
            "set budget rollover \"Dining Out\""
        );
        assert!(
            carry_prev.steps[0].changes.contains("Rollover: off → on"),
            "{:?}",
            carry_prev.steps[0]
        );
        let carry_commit = door
            .commit_pending_detailed(&carry_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            carry_commit.outcome,
            CommitOutcome::Applied { .. }
        ));
        assert_eq!(carry_commit.undo[0].action, "history.restore_many");
        assert!(carry_commit.complete_undo);

        let cp_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "checkpoint.record".to_owned(),
                    slots: BTreeMap::from([
                        ("account_id".to_owned(), SlotValue::Text(acct_id.clone())),
                        (
                            "balance_minor".to_owned(),
                            SlotValue::Json(serde_json::json!(310_000)),
                        ),
                    ]),
                }],
                "Asia/Kolkata",
            )
            .unwrap();
        assert_eq!(cp_prev.steps[0].summary, "record balance \"Main Checking\"");
        assert!(
            cp_prev.steps[0].changes.contains("Balance:"),
            "{:?}",
            cp_prev.steps[0]
        );
        assert!(
            cp_prev.steps[0].changes.contains("Date:"),
            "{:?}",
            cp_prev.steps[0]
        );
        let cp_commit = door
            .commit_pending_detailed(&cp_prev.preview.proposal, "Asia/Kolkata")
            .unwrap();
        assert!(matches!(cp_commit.outcome, CommitOutcome::Applied { .. }));
        assert_eq!(cp_commit.undo[0].action, "history.restore_many");
        assert!(cp_commit.complete_undo);

        let cp_trunc = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "checkpoint.record".to_owned(),
                    slots: BTreeMap::from([
                        ("account_id".to_owned(), SlotValue::Text(acct_id)),
                        (
                            "day".to_owned(),
                            SlotValue::Text("2026-12-20T09:00:00Z".to_owned()),
                        ),
                        (
                            "balance_minor".to_owned(),
                            SlotValue::Json(serde_json::json!(320_000)),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        let cp_trunc_commit = door
            .commit_pending_detailed(&cp_trunc.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            cp_trunc_commit.outcome,
            CommitOutcome::Applied { .. }
        ));

        let rule_add_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "rule.add".to_owned(),
                    slots: BTreeMap::from([
                        (
                            "match_mode".to_owned(),
                            SlotValue::Text("contains".to_owned()),
                        ),
                        (
                            "match_text".to_owned(),
                            SlotValue::Text("SWIGGY".to_owned()),
                        ),
                        ("category_id".to_owned(), SlotValue::Text(cat_id)),
                        (
                            "display_name".to_owned(),
                            SlotValue::Text("Swiggy".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            rule_add_prev.steps[0].summary.contains("SWIGGY"),
            "{:?}",
            rule_add_prev.steps[0]
        );
        assert!(
            rule_add_prev.steps[0]
                .changes
                .contains("Matches (contains): \"SWIGGY\""),
            "{:?}",
            rule_add_prev.steps[0]
        );
        assert!(
            rule_add_prev.steps[0]
                .changes
                .contains("Category: Dining Out"),
            "{:?}",
            rule_add_prev.steps[0]
        );
        assert!(
            rule_add_prev.steps[0]
                .changes
                .contains("Display name: Swiggy"),
            "{:?}",
            rule_add_prev.steps[0]
        );
        let rule_add_commit = door
            .commit_pending_detailed(&rule_add_prev.preview.proposal, "UTC")
            .unwrap();
        let rule_id = match rule_add_commit.outcome {
            CommitOutcome::Applied {
                committed_entities, ..
            } => committed_entities[0].entity_id.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(rule_add_commit.undo[0].action, "rule.delete");

        let grounded_rules =
            door.ground_matches("pause my swiggy rule", &SessionState::default(), "UTC");
        assert!(
            grounded_rules
                .iter()
                .any(|m| m.kind == "rule" && m.entity_id == rule_id),
            "{grounded_rules:?}"
        );
        let mention_hits = door
            .with(|vault| {
                vault
                    .read(|conn| {
                        super::super::query::resolve_mentions(
                            conn,
                            vault,
                            "swiggy",
                            &["rule"],
                            &SessionState::default(),
                        )
                        .map_err(|detail| {
                            centraid_vault::VaultError::InvalidInput {
                                name: "test".to_owned(),
                                detail,
                            }
                        })
                    })
                    .map_err(|e| e.to_string())
            })
            .unwrap();
        assert!(
            mention_hits
                .iter()
                .any(|h| h.kind == "rule" && h.entity_id == rule_id),
            "{mention_hits:?}"
        );

        let rule_edit_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "rule.edit".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(rule_id.clone())),
                        ("enabled".to_owned(), SlotValue::Bool(false)),
                        (
                            "display_name".to_owned(),
                            SlotValue::Text("Swiggy Food".to_owned()),
                        ),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            rule_edit_prev.steps[0].summary.contains("SWIGGY"),
            "{:?}",
            rule_edit_prev.steps[0]
        );
        assert!(
            rule_edit_prev.steps[0]
                .changes
                .contains("Display name: Swiggy → Swiggy Food"),
            "{:?}",
            rule_edit_prev.steps[0]
        );
        assert!(
            rule_edit_prev.steps[0]
                .changes
                .contains("Enabled: on → off"),
            "{:?}",
            rule_edit_prev.steps[0]
        );
        let rule_edit_commit = door
            .commit_pending_detailed(&rule_edit_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            rule_edit_commit.outcome,
            CommitOutcome::Applied { .. }
        ));
        assert!(rule_edit_commit.undo[0].action.is_empty());
        assert!(!rule_edit_commit.complete_undo);

        let rule_del_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "rule.delete".to_owned(),
                    slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(rule_id))]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(rule_del_prev.preview.proposal.destructive);
        assert!(
            rule_del_prev.steps[0].summary.contains("SWIGGY"),
            "{:?}",
            rule_del_prev.steps[0]
        );
        assert!(
            rule_del_prev.steps[0]
                .changes
                .contains("Removes rule (contains): \"SWIGGY\""),
            "{:?}",
            rule_del_prev.steps[0]
        );
        let rule_del_commit = door
            .commit_pending_detailed(&rule_del_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            rule_del_commit.outcome,
            CommitOutcome::Applied { .. }
        ));
        assert!(rule_del_commit.undo[0].action.is_empty());
        assert!(!rule_del_commit.complete_undo);

        let unlink_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "transaction.unlink_transfer".to_owned(),
                    slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(txn1_id))]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(
            unlink_prev.steps[0].summary.contains("unmark the transfer"),
            "{:?}",
            unlink_prev.steps[0]
        );
        let unlink_commit = door
            .commit_pending_detailed(&unlink_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            unlink_commit.outcome,
            CommitOutcome::Applied { .. }
        ));
    }

    #[test]
    fn curated_twelve_media_purge_event_place_and_health_actions_preview_and_commit() {
        let (_dir, handle) = open_test_core();
        let album_id = handle
            .command(
                "container.create",
                &serde_json::json!({ "kind": "album", "title": "Goa Trip" }),
                "c12-album",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let jpg_hash = "d".repeat(64);
        handle
            .command(
                "blob.stage",
                &serde_json::json!({ "hash": jpg_hash, "size": 14 }),
                "c12-blob",
            )
            .unwrap();
        let photo_id = handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "title": "Beach",
                    "blob": jpg_hash,
                    "media_type": "image/jpeg"
                }),
                "c12-photo",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "edge.add",
                &serde_json::json!({ "from": album_id, "rel": "contains", "to": photo_id }),
                "c12-edge",
            )
            .unwrap();

        let note_id = handle
            .command(
                "note.create",
                &serde_json::json!({ "title": "Old Draft" }),
                "c12-note",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "entity.trash",
                &serde_json::json!({ "id": note_id }),
                "c12-trash-note",
            )
            .unwrap();

        let self_id = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    centraid_domain::read::door::run_on(
                        conn,
                        &centraid_domain::apps::entity::VAULT_INFO,
                        &centraid_domain::read::Args::new(),
                    )
                    .map(|res| res.rows[0].self_id.clone())
                    .map_err(|e| centraid_vault::VaultError::InvalidInput {
                        name: "test".to_owned(),
                        detail: e.to_string(),
                    })
                })?)
            })
            .unwrap();
        let ev1_id = handle
            .command(
                "event.propose",
                &serde_json::json!({
                    "title": "Team Lunch",
                    "starts": "2026-12-28T12:00",
                    "ends": "2026-12-28T13:00",
                    "timing": "floating",
                    "calendar_id": "calendar:default"
                }),
                "c12-ev1",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "event.add_guest",
                &serde_json::json!({
                    "id": ev1_id,
                    "person_id": self_id,
                    "status": "needs-action"
                }),
                "c12-ev1-guest",
            )
            .unwrap();

        handle
            .command(
                "person.save_contact_point",
                &serde_json::json!({
                    "id": self_id,
                    "kind": "email",
                    "value": "owner@example.com"
                }),
                "c12-owner-email",
            )
            .unwrap();
        let ev2_id = handle
            .command(
                "event.propose",
                &serde_json::json!({
                    "title": "Board Sync",
                    "starts": "2026-12-29T15:00",
                    "ends": "2026-12-29T16:00",
                    "timing": "floating",
                    "calendar_id": "calendar:default"
                }),
                "c12-ev2",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        handle
            .command(
                "event.add_guest",
                &serde_json::json!({
                    "id": ev2_id,
                    "address": "owner@example.com",
                    "status": "needs-action"
                }),
                "c12-ev2-guest",
            )
            .unwrap();
        let ev3_id = handle
            .command(
                "event.propose",
                &serde_json::json!({
                    "title": "Uninvited",
                    "starts": "2026-12-30T15:00",
                    "ends": "2026-12-30T16:00",
                    "timing": "floating",
                    "calendar_id": "calendar:default"
                }),
                "c12-ev3",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let p1_id = handle
            .command(
                "place.add",
                &serde_json::json!({ "title": "Blue Tokai" }),
                "c12-p1",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let p2_id = handle
            .command(
                "place.add",
                &serde_json::json!({ "title": "Blue Tokai Cafe" }),
                "c12-p2",
            )
            .unwrap()
            .output["id"]
            .as_str()
            .unwrap()
            .to_owned();

        handle
            .command(
                "measurement.log",
                &serde_json::json!({ "day": "2026-12-20", "metric": "steps", "value": 9000.0 }),
                "c12-steps",
            )
            .unwrap();

        let door = handle.assist_door();

        let cover_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "album.set_cover".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(album_id)),
                        ("photo_id".to_owned(), SlotValue::Text(photo_id)),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        let cover_commit = door
            .commit_pending_detailed(&cover_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            cover_commit.outcome,
            CommitOutcome::Applied { .. }
        ));

        let trashed_matches = door.ground_matches(
            "permanently erase old draft",
            &SessionState::default(),
            "UTC",
        );
        assert!(
            trashed_matches
                .iter()
                .any(|m| m.entity_id == note_id && m.detail == "in Trash"),
            "{trashed_matches:?}"
        );
        let purge_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "entity.purge".to_owned(),
                    slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(note_id.clone()))]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(purge_prev.preview.proposal.destructive);
        assert_eq!(
            purge_prev.steps[0].summary,
            "permanently delete \"Old Draft\""
        );
        assert_eq!(purge_prev.steps[0].kind, "note");
        assert!(
            purge_prev.steps[0]
                .changes
                .contains("Permanently deletes from Trash (cannot be undone)"),
            "{:?}",
            purge_prev.steps[0]
        );
        let purge_commit = door
            .commit_pending_detailed(&purge_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            purge_commit.outcome,
            CommitOutcome::Applied { .. }
        ));
        let note_exists: bool = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let nb = centraid_vault::id::parse_id_bytes(&note_id)?;
                    let qn = centraid_domain::chat_query::entity_exists(nb.to_vec());
                    conn.query_row(
                        &qn.sql,
                        centraid_vault::rusqlite::params_from_iter(super::super::query::values(
                            &qn.binds,
                        )),
                        |r| r.get(0),
                    )
                    .map_err(centraid_vault::VaultError::from)
                })?)
            })
            .unwrap();
        assert!(!note_exists);

        let ev1_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "event.respond".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(ev1_id)),
                        ("status".to_owned(), SlotValue::Text("accepted".to_owned())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(ev1_prev.steps[0].summary, "reply to event \"Team Lunch\"");
        let ev1_commit = door
            .commit_pending_detailed(&ev1_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(ev1_commit.outcome, CommitOutcome::Applied { .. }));

        let ev2_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "event.respond".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(ev2_id)),
                        ("status".to_owned(), SlotValue::Text("declined".to_owned())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        let ev2_commit = door
            .commit_pending_detailed(&ev2_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(ev2_commit.outcome, CommitOutcome::Applied { .. }));

        let ev3_err = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "event.respond".to_owned(),
                    slots: BTreeMap::from([
                        ("id".to_owned(), SlotValue::Text(ev3_id)),
                        ("status".to_owned(), SlotValue::Text("accepted".to_owned())),
                    ]),
                }],
                "UTC",
            )
            .unwrap_err();
        assert!(ev3_err.member_message().contains("invited"), "{ev3_err:?}");

        let place_matches =
            door.ground_matches("merge blue tokai", &SessionState::default(), "UTC");
        assert!(
            place_matches.iter().any(|m| m.entity_id == p1_id)
                && place_matches.iter().any(|m| m.entity_id == p2_id),
            "{place_matches:?}"
        );
        let merge_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "place.merge".to_owned(),
                    slots: BTreeMap::from([
                        ("from".to_owned(), SlotValue::Text(p1_id.clone())),
                        ("into".to_owned(), SlotValue::Text(p2_id.clone())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert!(merge_prev.preview.proposal.destructive);
        assert_eq!(
            merge_prev.steps[0].summary,
            "merge \"Blue Tokai\" into \"Blue Tokai Cafe\" (keeps Blue Tokai Cafe)"
        );
        assert!(
            merge_prev.steps[0]
                .changes
                .contains("Keeps: Blue Tokai Cafe"),
            "{:?}",
            merge_prev.steps[0]
        );
        let merge_commit = door
            .commit_pending_detailed(&merge_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            merge_commit.outcome,
            CommitOutcome::Applied { .. }
        ));
        let (p1_exists, p2_exists): (bool, bool) = handle
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    let b1 = centraid_vault::id::parse_id_bytes(&p1_id)?;
                    let b2 = centraid_vault::id::parse_id_bytes(&p2_id)?;
                    let q1 = centraid_domain::chat_query::entity_exists(b1.to_vec());
                    let q2 = centraid_domain::chat_query::entity_exists(b2.to_vec());
                    let e1: bool = conn.query_row(
                        &q1.sql,
                        centraid_vault::rusqlite::params_from_iter(super::super::query::values(
                            &q1.binds,
                        )),
                        |r| r.get(0),
                    )?;
                    let e2: bool = conn.query_row(
                        &q2.sql,
                        centraid_vault::rusqlite::params_from_iter(super::super::query::values(
                            &q2.binds,
                        )),
                        |r| r.get(0),
                    )?;
                    Ok((e1, e2))
                })?)
            })
            .unwrap();
        assert!(!p1_exists && p2_exists);

        let clear_prev = door
            .dry_run_savepoint_detailed(
                &[ActCall {
                    op: "measurement.clear".to_owned(),
                    slots: BTreeMap::from([
                        ("metric".to_owned(), SlotValue::Text("steps".to_owned())),
                        ("day".to_owned(), SlotValue::Text("2026-12-20".to_owned())),
                    ]),
                }],
                "UTC",
            )
            .unwrap();
        assert_eq!(clear_prev.steps[0].summary, "clear Steps");
        let clear_commit = door
            .commit_pending_detailed(&clear_prev.preview.proposal, "UTC")
            .unwrap();
        assert!(matches!(
            clear_commit.outcome,
            CommitOutcome::Applied { .. }
        ));
        assert_eq!(clear_commit.undo[0].action, "history.restore_many");
    }
}
