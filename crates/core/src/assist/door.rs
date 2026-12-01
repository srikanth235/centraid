//! Core [`VaultDoor`] implementation: SQLite `SAVEPOINT assist_preview` dry-run previewer,
//! pre-image staleness verification, atomic commit + `AssistUndo`, live `@s*` SQLite query /
//! pagination / aggregate runner (with recurring-event Calendar guard), `@e*` revalidation, and
//! Locker zero-secret enforcement.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::ground::{CeixHit, ScreenFocus};
use centraid_assist::ir::{ActCall, Handle, QueryCall, SlotValue};
use centraid_assist::result::{CARD_CAP, Card};
use centraid_assist::state::{EntityHandle, PendingProposal, SessionState};
use centraid_assist::turn::{CommitOutcome, QueryResult, SavepointPreview, VaultDoor};
use centraid_vault::commands::Registry;
use centraid_vault::{Principal, Vault};
use serde_json::{Map, Value};

use crate::events::{ChangeFeed, EventQueue};

const MAX_ATOMIC_STEPS: usize = 512;

/// Rich preview returned by [`CoreDoor::dry_run_savepoint_detailed`], carrying wire-ready
/// [`wire::AssistPendingStep`] summaries alongside [`SavepointPreview`].
#[derive(Debug, Clone)]
pub struct DetailedPreview {
    pub preview: SavepointPreview,
    pub verbs: Vec<String>,
    pub steps: Vec<wire::AssistPendingStep>,
    pub more: u32,
}

/// Rich commit outcome carrying [`wire::AssistUndo`] entries for the wire response.
#[derive(Debug, Clone)]
pub struct DetailedCommit {
    pub outcome: CommitOutcome,
    pub undo: Vec<wire::AssistUndo>,
    pub complete_undo: bool,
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

/// The catalogue's paired inverse over the row a write touched (a reminder Chat added goes to the
/// trash). Empty when the action pairs with none: Undo is then not offered.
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

/// Resolves an `ActCall.op` to `(app, action_name, command_name)`.
fn resolve_op(op: &str) -> (&'static str, String, String) {
    if let Some(decl) = centraid_domain::ACTIONS
        .iter()
        .find(|a| a.command == op || a.name() == op)
    {
        let app = app_for_prefix(decl.kind);
        return (app, decl.name().to_owned(), decl.command.to_owned());
    }
    let app = app_for_prefix(op.split('.').next().unwrap_or_default());
    (app, String::new(), op.to_owned())
}

/// Core vault door bridging `centraid-assist` to the open [`Vault`] without opening a second
/// connection.
pub struct CoreDoor {
    vault: Arc<Mutex<Option<Vault>>>,
    registry: Arc<Registry>,
    locker_session: Arc<Mutex<Option<crate::handle::LockerSession>>>,
    events: Arc<EventQueue>,
    owner: Principal,
    plane: crate::phone::Plane,
    seq: AtomicU64,
    focused: String,
    visible: Vec<String>,
    pub(super) pending: Mutex<Option<wire::AssistPending>>,
    allow_health: Arc<AtomicBool>,
}

impl CoreDoor {
    pub(crate) fn new(
        vault: Arc<Mutex<Option<Vault>>>,
        registry: Arc<Registry>,
        locker_session: Arc<Mutex<Option<crate::handle::LockerSession>>>,
        events: Arc<EventQueue>,
        owner: Principal,
        plane: crate::phone::Plane,
    ) -> Self {
        Self {
            vault,
            registry,
            locker_session,
            events,
            owner,
            plane,
            seq: AtomicU64::new(0),
            focused: String::new(),
            visible: Vec::new(),
            pending: Mutex::default(),
            allow_health: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn with_focus(mut self, focused: &str, visible: &[String]) -> Self {
        self.focused = focused.to_owned();
        self.visible = visible.iter().take(CARD_CAP).cloned().collect();
        self
    }

    pub(super) fn for_session(mut self, slot: &super::Slot) -> Self {
        self.allow_health = Arc::clone(&slot.allow_health);
        self
    }

    fn health(&self) -> bool {
        self.allow_health.load(Ordering::SeqCst)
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

    /// Runs `calls` through real domain command handlers inside `SAVEPOINT assist_preview`,
    /// capturing real validation errors, pre-image digests, and [`wire::AssistPendingStep`]
    /// summaries, then immediately rolls back so zero rows are committed.
    ///
    /// # Errors
    /// Returns a human-readable validation or domain refusal message.
    pub fn dry_run_savepoint_detailed(
        &self,
        calls: &[ActCall],
        _tz: &str,
    ) -> Result<DetailedPreview, String> {
        if calls.is_empty() {
            return Err("no actions to preview".to_owned());
        }
        let expanded = expand_bulk_calls(calls);
        if expanded.len() > MAX_ATOMIC_STEPS {
            return Err("action chain exceeds maximum step limit".to_owned());
        }

        let _locker_guard = self
            .locker_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        let mut pre_images: BTreeMap<String, String> = BTreeMap::new();
        let mut steps_out: Vec<wire::AssistPendingStep> = Vec::new();
        let mut verbs: Vec<String> = Vec::new();
        let mut summary_lines: Vec<String> = Vec::new();
        let mut any_destructive = false;
        let mut dry_run_error: Option<String> = None;
        let mut resolved_calls = Vec::new();
        let mut observed = BTreeMap::new();

        self.with(|vault| {
            // Use a disconnected change feed during dry-run so nothing is published.
            let silent_events = Arc::new(EventQueue::new());
            let silent_changes = ChangeFeed::new(silent_events);

            let result = vault.commit(|outer| {
                let mut cursor = 0;
                outer
                    .connection()
                    .execute_batch("SAVEPOINT assist_preview")
                    .map_err(|e| {
                        centraid_vault::VaultError::from_sqlite("opening assist_preview", e)
                    })?;

                let mut chain_ids: Vec<String> = Vec::new();
                let mut created_in_chain: BTreeSet<String> = BTreeSet::new();

                for (idx, call) in expanded.iter().enumerate() {
                    if is_locker_op(&call.op) {
                        dry_run_error = Some("Locker changes must be made in Locker.".to_owned());
                        break;
                    }
                    let (app, action_name, command) = resolve_op(&call.op);
                    if app == "health" && !self.health() {
                        dry_run_error =
                            Some("Open Health to change a private health record.".into());
                        break;
                    }
                    if needs_owner_confirmation(&command, &action_name) {
                        dry_run_error =
                            Some("This action requires owner confirmation in its app.".to_owned());
                        break;
                    }

                    let mut input_map = match resolve_slots(
                        outer.connection(),
                        &command,
                        &call.slots,
                        &chain_ids,
                    ) {
                        Ok(map) => map,
                        Err(err) => {
                            dry_run_error = Some(err);
                            break;
                        }
                    };

                    super::changes::protect_measurement(
                        outer.connection(),
                        &command,
                        &input_map,
                        self.health(),
                    )?;
                    if let Some(target_id) = input_map.get("id").and_then(Value::as_str)
                        && !target_id.is_empty()
                        && !created_in_chain.contains(target_id)
                        && !pre_images.contains_key(target_id)
                    {
                        let digest = super::changes::digest(&super::changes::snapshot(
                            outer.connection(),
                            target_id,
                            self.health(),
                        )?);
                        pre_images.insert(target_id.to_owned(), digest);
                    }

                    let is_create = mints_id(&command);
                    let mut resolved_call = call.clone();
                    if is_create && !input_map.contains_key("id") {
                        let minted = vault.ids().next();
                        resolved_call
                            .slots
                            .insert("id".into(), SlotValue::Text(minted.clone()));
                        created_in_chain.insert(minted.clone());
                        input_map.insert("id".to_owned(), Value::String(minted));
                    }

                    resolved_calls.push(resolved_call);
                    let invoke_key = format!("assist.preview:{}:{}", vault.ids().next(), idx);
                    let input_val = Value::Object(input_map.clone());
                    let ctx = crate::act::Ctx {
                        vault,
                        registry: &self.registry,
                        owner: &self.owner,
                        changes: &silent_changes,
                        plane: &self.plane,
                        actor: Some("assist"),
                    };

                    let answer = if action_name.is_empty() || crate::catalog::app(app).is_none() {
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
                            dry_run_error = Some(format!("{command}: {err}"));
                            break;
                        }
                    };

                    if answer.status != wire::ActStatus::Executed as i32 {
                        let reason = if answer.reason.is_empty() {
                            format!("{command} was refused")
                        } else {
                            answer.reason
                        };
                        dry_run_error = Some(reason);
                        break;
                    }

                    let out_json: Value =
                        serde_json::from_slice(&answer.output).unwrap_or(Value::Null);
                    let step_id = out_json
                        .get("id")
                        .and_then(Value::as_str)
                        .or_else(|| input_map.get("id").and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_owned();
                    if is_create && !step_id.is_empty() {
                        created_in_chain.insert(step_id.clone());
                    }
                    chain_ids.push(step_id);

                    let mut row_changes =
                        super::changes::auxiliary_changes(&out_json, &mut pre_images);
                    outer.observe_changes(vault, &mut cursor, |id, committed, writer| {
                        let before = super::changes::snapshot(committed, id, self.health())?;
                        let after = super::changes::snapshot(writer, id, self.health())?;
                        pre_images
                            .entry(id.to_owned())
                            .or_insert_with(|| super::changes::digest(&before));
                        let previous = observed
                            .insert(id.to_owned(), after.clone())
                            .unwrap_or(before);
                        let diff = super::changes::describe(&previous, &after);
                        if !diff.is_empty() {
                            let title = after["entity"]["title"]
                                .as_str()
                                .or(previous["entity"]["title"].as_str())
                                .unwrap_or("Item");
                            row_changes.push(format!("{title}\n{diff}"));
                        }
                        Ok(())
                    })?;
                    let destructive = is_destructive_op(&command);
                    any_destructive |= destructive;
                    let verb = command.split('.').nth(1).unwrap_or(&command).to_owned();
                    let kind = command.split('.').next().unwrap_or("item").to_owned();
                    let title = input_map
                        .get("title")
                        .or_else(|| input_map.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let summary = if title.is_empty() {
                        format!("{verb} {kind}")
                    } else {
                        format!("{verb} {kind} \"{title}\"")
                    };
                    verbs.push(verb.clone());
                    summary_lines.push(summary.clone());
                    steps_out.push(wire::AssistPendingStep {
                        verb,
                        kind,
                        title,
                        summary,
                        destructive,
                        when: input_map
                            .get("due")
                            .or_else(|| input_map.get("starts"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        changes: row_changes.join("\n"),
                    });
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
        })?;

        if let Some(err) = dry_run_error {
            return Err(err);
        }

        let total = steps_out.len();
        let shown = total.min(12);
        let more = u32::try_from(total.saturating_sub(shown)).unwrap_or(u32::MAX);
        steps_out.truncate(shown);

        let proposal = PendingProposal {
            pending_id: self.next_id("pending"),
            calls: resolved_calls,
            destructive: any_destructive,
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
        proposal: &PendingProposal,
        _tz: &str,
    ) -> Result<DetailedCommit, String> {
        let expanded = expand_bulk_calls(&proposal.calls);
        if expanded.is_empty() {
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

        let mut stale = false;
        let mut refused_reason: Option<String> = None;
        let commit_result = self.with(|vault| {
            let changes = ChangeFeed::new(Arc::clone(&self.events));
            let res = vault.commit(|outer| {
                for (id, expected) in &proposal.pre_images {
                    let current = super::changes::digest(&super::changes::snapshot(
                        outer.connection(),
                        id,
                        self.health(),
                    )?);
                    if &current != expected {
                        stale = true;
                        return Err(atomic_abort());
                    }
                }
                outer.instant(|| vault.clock().now_text());
                let mut chain_ids: Vec<String> = Vec::new();
                let mut cursor = 0;
                let mut receipts = Vec::new();
                let mut committed_entities: Vec<EntityHandle> = Vec::new();

                for (idx, call) in expanded.iter().enumerate() {
                    if is_locker_op(&call.op) {
                        refused_reason = Some("Locker changes must be made in Locker.".to_owned());
                        return Err(atomic_abort());
                    }
                    let (app, action_name, command) = resolve_op(&call.op);
                    if app == "health" && !self.health() {
                        refused_reason =
                            Some("Open Health to change a private health record.".into());
                        return Err(atomic_abort());
                    }
                    if needs_owner_confirmation(&command, &action_name) {
                        refused_reason =
                            Some("This action requires owner confirmation in its app.".to_owned());
                        return Err(atomic_abort());
                    }
                    let mut input_map = match resolve_slots(
                        outer.connection(),
                        &command,
                        &call.slots,
                        &chain_ids,
                    ) {
                        Ok(map) => map,
                        Err(err) => {
                            refused_reason = Some(err);
                            return Err(atomic_abort());
                        }
                    };
                    super::changes::protect_measurement(
                        outer.connection(),
                        &command,
                        &input_map,
                        self.health(),
                    )?;
                    let is_create = mints_id(&command);
                    if is_create && !input_map.contains_key("id") {
                        input_map.insert("id".to_owned(), Value::String(vault.ids().next()));
                    }
                    let invoke_key = format!("assist.confirm:{}:{idx}", proposal.pending_id);
                    let input_val = Value::Object(input_map.clone());
                    let ctx = crate::act::Ctx {
                        vault,
                        registry: &self.registry,
                        owner: &self.owner,
                        changes: &changes,
                        plane: &self.plane,
                        actor: Some("assist"),
                    };
                    let answer = if action_name.is_empty() || crate::catalog::app(app).is_none() {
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
                            refused_reason = Some(format!("{command}: {err}"));
                            return Err(atomic_abort());
                        }
                    };
                    if answer.status != wire::ActStatus::Executed as i32 {
                        refused_reason = Some(if answer.reason.is_empty() {
                            format!("{command} was refused")
                        } else {
                            answer.reason
                        });
                        return Err(atomic_abort());
                    }

                    let out_json: Value =
                        serde_json::from_slice(&answer.output).unwrap_or(Value::Null);
                    let entity_id = out_json
                        .get("id")
                        .and_then(Value::as_str)
                        .or_else(|| input_map.get("id").and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_owned();
                    chain_ids.push(entity_id.clone());

                    let mut touched = BTreeSet::new();
                    outer.observe_changes(vault, &mut cursor, |id, _, _| {
                        touched.insert(id.to_owned());
                        Ok(())
                    })?;
                    let fallback = answer.inverse.map_or_else(
                        || paired_undo(app, &command, &entity_id),
                        |inverse| wire::AssistUndo {
                            app: app.into(),
                            action: inverse.action,
                            input: inverse.input,
                        },
                    );
                    receipts.push(super::changes::Receipt {
                        touched,
                        fallback,
                        output: out_json,
                    });

                    if !entity_id.is_empty() {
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
                            entity_id,
                            title,
                            exact: true,
                            last_committed: true,
                            deleted: false,
                        });
                    }
                }

                outer.set_producer("assist.confirm");
                outer.set_actor(centraid_vault::history::Actor::Assistant);
                Ok((committed_entities, receipts))
            });

            match res {
                Ok(committed) => {
                    changes.tables_changed(&committed.tables);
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
                outcome: CommitOutcome::Refused { line: reason },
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
    fn dry_run_savepoint(&self, calls: &[ActCall], tz: &str) -> Result<SavepointPreview, String> {
        let detailed = self.dry_run_savepoint_detailed(calls, tz)?;
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(wire::AssistPending {
            pending_id: detailed.preview.proposal.pending_id.clone(),
            verbs: detailed.verbs,
            steps: detailed.steps,
            destructive: detailed.preview.proposal.destructive,
            more: detailed.more,
        });
        Ok(detailed.preview)
    }

    fn commit_pending(
        &self,
        proposal: &PendingProposal,
        tz: &str,
    ) -> Result<CommitOutcome, String> {
        Ok(self.commit_pending_detailed(proposal, tz)?.outcome)
    }

    fn execute_query(&self, query: &QueryCall, tz: &str) -> Result<QueryResult, String> {
        self.execute_scoped_query(query, &SessionState::default(), tz)
    }

    fn execute_scoped_query(
        &self,
        query: &QueryCall,
        state: &SessionState,
        tz: &str,
    ) -> Result<QueryResult, String> {
        self.with(|v| {
            v.read(|conn| Ok(super::query::run(conn, query, state, tz, self.health())))
                .map_err(|e| e.to_string())?
        })
    }

    fn grounding(
        &self,
        text: &str,
        state: &SessionState,
    ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
        self.with(|v| {
            v.read(|conn| {
                Ok(super::query::ground(
                    conn,
                    v,
                    text,
                    state,
                    &self.focused,
                    &self.visible,
                    self.health(),
                ))
            })
            .map_err(|e| e.to_string())?
        })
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
                    self.health(),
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
                        match super::query::trusted_card(
                            conn,
                            &entity.kind,
                            &entity.entity_id,
                            self.health(),
                        ) {
                            Ok(Some(live)) => {
                                entity.kind = live.entity;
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
}

fn expand_bulk_calls(calls: &[ActCall]) -> Vec<ActCall> {
    let mut out = Vec::new();
    for call in calls {
        let bulk_key = if matches!(call.slots.get("id"), Some(SlotValue::HandleList(_))) {
            Some("id")
        } else if matches!(call.slots.get("ids"), Some(SlotValue::HandleList(_))) {
            Some("ids")
        } else {
            None
        };
        if let Some(key) = bulk_key
            && let Some(SlotValue::HandleList(handles)) = call.slots.get(key)
        {
            for handle in handles {
                let mut single = call.clone();
                single.slots.remove(key);
                single
                    .slots
                    .insert("id".to_owned(), SlotValue::Handle(handle.clone()));
                out.push(single);
            }
        } else {
            out.push(call.clone());
        }
    }
    out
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
    command: &str,
    slots: &BTreeMap<String, SlotValue>,
    chain_ids: &[String],
) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (key, value) in slots {
        let resolved = match value {
            SlotValue::Text(s) | SlotValue::Enum(s) => Value::String(s.clone()),
            SlotValue::Bool(b) => Value::Bool(*b),
            SlotValue::Json(json) => json.clone(),
            SlotValue::Handle(h) => resolve_handle(h, chain_ids)?,
            SlotValue::HandleList(list) => {
                let mut arr = Vec::with_capacity(list.len());
                for h in list {
                    arr.push(resolve_handle(h, chain_ids)?);
                }
                Value::Array(arr)
            }
        };
        out.insert(key.clone(), resolved);
    }
    if let Some(action) = centraid_domain::ACTIONS
        .iter()
        .find(|a| a.command == command)
    {
        for field in action.input {
            let Some(text) = out.get(field.name).and_then(Value::as_str) else {
                continue;
            };
            use centraid_domain::action::Ty;
            let typed = match field.ty {
                Ty::Int if field.name.ends_with("_minor") && text.contains(' ') => {
                    let (amount, code) =
                        text.split_once(' ').ok_or("Use one currency per amount.")?;
                    let account = out
                        .get("account_id")
                        .and_then(Value::as_str)
                        .map(centraid_vault::id::parse_id_bytes)
                        .transpose()
                        .map_err(|e| e.to_string())?;
                    let id = out
                        .get("id")
                        .and_then(Value::as_str)
                        .map(centraid_vault::id::parse_id_bytes)
                        .transpose()
                        .map_err(|e| e.to_string())?;
                    let actual = if let Some(currency) = out.get("currency").and_then(Value::as_str)
                    {
                        currency.to_owned()
                    } else {
                        conn.query_row("SELECT coalesce((SELECT currency FROM account WHERE id=coalesce(?1,(SELECT account_id FROM txn WHERE id=?2),?2)),(SELECT currency FROM vault WHERE id=1))",centraid_vault::rusqlite::params![account,id],|row|row.get::<_,String>(0)).map_err(|e|e.to_string())?
                    };
                    if actual != code {
                        return Err(format!(
                            "The amount is in {code}, but this record uses {actual}."
                        ));
                    }
                    Value::from(super::query::minor_value(
                        amount,
                        centraid_domain::money::minor_units(code),
                    )?)
                }
                Ty::Int => Value::from(
                    text.parse::<i64>()
                        .map_err(|_| format!("{} needs a whole number.", field.name))?,
                ),
                Ty::Num => Value::Number(
                    serde_json::Number::from_f64(
                        text.parse()
                            .map_err(|_| format!("{} needs a number.", field.name))?,
                    )
                    .ok_or("The number must be finite.")?,
                ),
                Ty::Bool => Value::Bool(
                    text.parse()
                        .map_err(|_| format!("{} needs true or false.", field.name))?,
                ),
                _ => continue,
            };
            out.insert(field.name.into(), typed);
        }
    }
    Ok(out)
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
        | Handle::Proposal(s)
        | Handle::Undo(s)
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
        let query = QueryCall {
            kind: "task".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: None,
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

        let query = QueryCall {
            kind: "task".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: None,
        };
        let rows = door.execute_query(&query, "UTC").expect("query");
        assert_eq!(rows.cards[0].title, "User edited elsewhere");
    }

    #[test]
    fn locker_queries_are_refused_and_deleted_entities_are_revalidated() {
        let (_dir, handle) = open_test_core();
        let door = handle.assist_door();

        let locker_q = QueryCall {
            kind: "locker".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: None,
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
}
