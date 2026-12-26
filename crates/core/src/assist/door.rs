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
use centraid_assist::state::{
    EntityHandle, Proposal, ProposalField, ProposalOption, SessionState, WorkingSet,
};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, StarterRead, TurnSource, VaultDoor,
};
use centraid_vault::commands::Registry;
use centraid_vault::{Principal, Vault};
use serde_json::{Map, Value};

use crate::events::{ChangeFeed, EventQueue};

const MAX_ATOMIC_STEPS: usize = 512;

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
        "txn" | "transaction" | "category" | "rule" | "account" | "budget" | "money" => "money",
        "health" | "workout" | "measurement" | "daily_figure" | "health_entry" => "health",
        "asset" | "album" | "photo" | "photos" => "photos",
        _ => "",
    }
}

fn paired_undo(app: &str, command: &str, entity_id: &str) -> wire::AssistUndo {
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

fn proposal_option_to_wire(opt: &ProposalOption) -> wire::AssistProposalOption {
    wire::AssistProposalOption {
        id: opt.id.clone(),
        label: opt.label.clone(),
        value: opt.value.clone(),
    }
}

fn proposal_field_to_wire(field: &ProposalField) -> wire::AssistProposalField {
    wire::AssistProposalField {
        name: field.name.clone(),
        label: field.label.clone(),
        display_value: field.display_value.clone(),
        missing: field.missing,
        ambiguous: field.ambiguous,
        question: field.question.clone(),
        options: field.options.iter().map(proposal_option_to_wire).collect(),
    }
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
    said: Option<&super::said::Said>,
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
    let fields = proposal.fields.iter().map(proposal_field_to_wire).collect();
    let editor_route = proposal.editor_route.clone().unwrap_or_default();

    if let Some(c) = cached.filter(|c| c.pending_id == proposal.id) {
        return wire::AssistPending {
            pending_id: proposal.id.clone(),
            verbs: c.verbs.clone(),
            steps: c.steps.clone(),
            destructive: proposal.destructive,
            more: c.more,
            ready: proposal.ready,
            fields,
            editor_route,
            op,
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
        let raw_when = slot_text(&call.slots, "due")
            .or_else(|| slot_text(&call.slots, "starts"))
            .unwrap_or_default();
        let when = if raw_when.is_empty() {
            raw_when
        } else {
            said.and_then(|s| s.when(&raw_when)).unwrap_or(raw_when)
        };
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
        });
    }

    wire::AssistPending {
        pending_id: proposal.id.clone(),
        verbs,
        steps,
        destructive: proposal.destructive,
        more: 0,
        ready: proposal.ready,
        fields,
        editor_route,
        op,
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
        "budget.set" | "budget.set_carry" => format!("set budget{quoted}"),
        "checkpoint.record" => format!("record balance{quoted}"),
        "account.set_opening" => format!("set opening balance{quoted}"),
        "txn.link_transfer" => format!("mark as a transfer{quoted}"),
        "txn.unlink_transfer" => format!("unmark the transfer{quoted}"),
        _ => format!(
            "{} {}{quoted}",
            verb.replace('_', " "),
            match kind {
                "txn" => "transaction",
                other => other,
            }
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
    /// The phone keeps 12-hour time: the times an answer's cards say read `9:00 AM`.
    twelve: bool,
    seq: AtomicU64,
    source: TurnSource,
    focused: String,
    visible: Vec<String>,
    working_sets: Mutex<Vec<WorkingSet>>,
    pub(super) pending: Mutex<Option<wire::AssistPending>>,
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
            twelve,
            seq: AtomicU64::new(0),
            source: TurnSource::Text,
            focused: String::new(),
            visible: Vec::new(),
            working_sets: Mutex::default(),
            pending: Mutex::default(),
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
            let (app, action_name, command) = resolve_op(&call.op);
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
            } else {
                None
            };
            // Trashing a holder takes what it holds, so a later step for one of those is done.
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
            let mut resolved_call = call.clone();
            if matches!(mode, ExecutionMode::Preview { .. }) {
                for key in ["account_id", "posted_on"] {
                    if !resolved_call.slots.contains_key(key)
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
                    tz,
                    pre_images,
                    observed,
                    resolved_calls,
                    steps,
                    verbs,
                    summary_lines,
                    any_destructive,
                } => {
                    resolved_calls.push(resolved_call);
                    let said = super::said::Said::new(tz, self.twelve, vault.clock().now_ms());
                    let mut row_changes = super::changes::auxiliary_changes(
                        outer.connection(),
                        &out_json,
                        pre_images,
                    );
                    let mut observed_title = String::new();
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
                        if observed_title.is_empty() && title != "Item" {
                            observed_title = title.to_owned();
                        }
                        let is_note_patch = command == "note.edit"
                            && (call.slots.contains_key("append")
                                || call.slots.contains_key("remove_item")
                                || call.slots.contains_key("toggle_item"));
                        if !is_note_patch {
                            let diff =
                                super::changes::describe(writer, &previous, &after, said.as_ref());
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
                    let destructive = is_destructive_op(&command);
                    **any_destructive |= destructive;
                    let is_undo = command == "history.restore_many";
                    let flag_slot = slot_text(&call.slots, "flag");
                    let verb = if is_undo {
                        "undo".to_owned()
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
                    let title = metric
                        .map(super::said::Said::human_metric_title)
                        .or_else(|| {
                            command
                                .starts_with("touch.")
                                .then(|| people_named(outer.connection(), &input_map))
                        })
                        .or_else(|| {
                            input_map
                                .get("title")
                                .or_else(|| input_map.get("name"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                        })
                        .or_else(|| (!observed_title.is_empty()).then_some(observed_title))
                        .or_else(|| pre_entity.as_ref().map(|e| e.title.clone()))
                        .unwrap_or_default();
                    let summary = if is_undo {
                        if title.is_empty() {
                            "Undo last change".to_owned()
                        } else {
                            format!("Undo last change on \"{title}\"")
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
                    steps.push(wire::AssistPendingStep {
                        verb,
                        kind,
                        title,
                        summary,
                        destructive,
                        when,
                        changes: row_changes.join("\n"),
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
            fields: detailed
                .preview
                .proposal
                .fields
                .iter()
                .map(proposal_field_to_wire)
                .collect(),
            editor_route: detailed
                .preview
                .proposal
                .editor_route
                .clone()
                .unwrap_or_default(),
            op: detailed.preview.proposal.op.clone(),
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

    fn answer_from_document(&self, id: &str, query: &str) -> Result<Option<Vec<String>>, String> {
        self.with(|v| {
            let now_ms = v.clock().now_ms();
            let body = v
                .read(|conn| {
                    Ok(super::query::full_record_text(
                        conn,
                        "document",
                        id,
                        "UTC",
                        self.twelve,
                        now_ms,
                    ))
                })
                .map_err(|e| e.to_string())??;
            let Some(text) = body else {
                return Ok(None);
            };
            let ans = super::doc_answer::extract_answer(&text, query);
            Ok(Some(ans.blocks))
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
            match call.slots.get(key).cloned() {
                Some(SlotValue::HandleList(handles)) => {
                    for handle in handles {
                        let mut single = call.clone();
                        single.slots.remove(key);
                        single
                            .slots
                            .insert("id".to_owned(), SlotValue::Handle(handle));
                        out.push(single);
                    }
                    continue;
                }
                Some(SlotValue::Find(inner)) => {
                    let res = super::query::run(conn, &inner, &state, tz, twelve, now_ms)
                        .map_err(CheckError::Other)?;
                    let ids = extract_query_ids(&res);
                    if ids.is_empty() {
                        return Err(CheckError::Other(
                            centraid_assist::turn::NOTHING_FOUND.to_owned(),
                        ));
                    }
                    for id in ids {
                        let mut single = call.clone();
                        single.slots.remove(key);
                        single
                            .slots
                            .insert("id".to_owned(), SlotValue::Handle(Handle::Entity(id)));
                        out.push(single);
                    }
                    continue;
                }
                Some(SlotValue::Handle(Handle::Set(set_handle))) => {
                    let ids = resolve_set_ids(conn, &set_handle, sets, tz, twelve, now_ms)?;
                    if ids.is_empty() {
                        return Err(CheckError::Other(
                            centraid_assist::turn::NOTHING_FOUND.to_owned(),
                        ));
                    }
                    for id in ids {
                        let mut single = call.clone();
                        single.slots.remove(key);
                        single
                            .slots
                            .insert("id".to_owned(), SlotValue::Handle(Handle::Entity(id)));
                        out.push(single);
                    }
                    continue;
                }
                _ => {}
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
    for (key, value) in slots {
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
                let zone = centraid_vault::time::zone::FireZone::named(if tz.is_empty() {
                    "UTC"
                } else {
                    tz
                })
                .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"))
                .map_err(|e| CheckError::Other(e.to_string()))?;
                let iso = centraid_domain::civil::civil_minute(zone.zoned_parts(now_ms));
                let today = iso.get(..10).unwrap_or(&iso).to_owned();
                out.insert("posted_on".to_owned(), Value::String(today));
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
                let zone = centraid_vault::time::zone::FireZone::named(if tz.is_empty() {
                    "UTC"
                } else {
                    tz
                })
                .or_else(|_| centraid_vault::time::zone::FireZone::named("UTC"))
                .map_err(|e| CheckError::Other(e.to_string()))?;
                let iso = centraid_domain::civil::civil_minute(zone.zoned_parts(now_ms));
                let today = iso.get(..10).unwrap_or(&iso).to_owned();
                out.insert("day".to_owned(), Value::String(today));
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
    }
    Ok(out)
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
        let when = &detailed.steps[0].when;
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
        let when = &detailed.steps[0].when;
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
        let when = &detailed.steps[0].when;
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
        assert!(
            detailed_ev.steps[0].when.contains("17:30"),
            "expected preserved 17:30 in when, got: {}",
            detailed_ev.steps[0].when
        );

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
        assert!(
            detailed_task.steps[0].when.contains("09:00"),
            "expected preserved 09:00 in task when, got: {}",
            detailed_task.steps[0].when
        );
        assert!(
            !detailed_task.steps[0].changes.contains("timing"),
            "must not leak internal timing field in diff: {}",
            detailed_task.steps[0].changes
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
        assert!(
            timed_preview.steps[0].when.contains("10:00–11:00"),
            "expected time+duration span in when, got: {}",
            timed_preview.steps[0].when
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
            note_prev.steps[0].changes.contains("sunglasses"),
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
        assert!(
            detailed.steps[0].when.contains("₹450.00"),
            "expected formatted txn amount in step when: {:?}",
            detailed.steps[0].when
        );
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
}
