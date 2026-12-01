use std::collections::BTreeMap;

use crate::escape;
use crate::grammar::compile_provenance_gbnf_with_state;
use crate::ground::{GroundedTurn, PreGrounder};
use crate::ir::{
    ActCall, AstGuard, ChatCall, Handle, IntentIr, ParsedTurn, QueryCall, ResolvedWrite, SlotValue,
    parse_ir, resolve_partial_ir,
};
use crate::manifest::CatalogManifest;
use crate::model::{CancelFlag, GenerateRequest, LoraMode, Model, ModelError, VisionInput};
use crate::result::{CARD_CAP, Card, Chip, ChipKind, Guide};
use crate::state::{EntityHandle, PendingProposal, SessionState, WorkingSet, static_system_prefix};

const BEAM_PROB_THRESHOLD: f32 = 0.85;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEvent {
    Activity { app: String, op: String },
    Cards(Vec<Card>),
    Token(String),
    Pending(PendingProposal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnOutcome {
    Answered {
        text: String,
        cards: Vec<Card>,
        chips: Vec<Chip>,
        guide: Option<Guide>,
        pending: Option<PendingProposal>,
    },
    Refused {
        reason: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavepointPreview {
    pub proposal: PendingProposal,
    pub summary_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitOutcome {
    Applied {
        line: String,
        committed_entities: Vec<EntityHandle>,
    },
    Stale {
        line: String,
    },
    Refused {
        line: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryResult {
    pub working_set: WorkingSet,
    pub cards: Vec<Card>,
    pub has_more: bool,
}

pub trait VaultDoor: Send + Sync {
    /// Runs `calls` inside `SAVEPOINT assist_preview`, captures row diffs and pre-images, then rolls back.
    ///
    /// # Errors
    /// Returns a human-readable error if validation or preview execution fails.
    fn dry_run_savepoint(&self, calls: &[ActCall], tz: &str) -> Result<SavepointPreview, String>;

    /// Re-checks pre-images and commits `proposal` atomically.
    ///
    /// # Errors
    /// Returns an error on vault I/O failure.
    fn commit_pending(&self, proposal: &PendingProposal, tz: &str)
    -> Result<CommitOutcome, String>;

    /// Executes a structured query against SQLite and returns a bounded page + [`WorkingSet`].
    ///
    /// # Errors
    /// Returns an error if the query cannot be executed.
    fn execute_query(&self, query: &QueryCall, tz: &str) -> Result<QueryResult, String>;

    /// Revalidates entity handles in the salience ring against SQLite at turn start, marking
    /// deleted/trashed rows with `deleted = true`.
    fn revalidate_entities(&self, entities: &mut [EntityHandle]);
}

pub struct TurnEngine {
    grounder: PreGrounder,
    catalog: CatalogManifest,
}

impl TurnEngine {
    #[must_use]
    pub fn new(catalog: CatalogManifest) -> Self {
        Self {
            grounder: PreGrounder::new(),
            catalog,
        }
    }

    #[must_use]
    pub fn catalog(&self) -> &CatalogManifest {
        &self.catalog
    }

    /// Runs a single turn against `model` and `door`, updating `state`.
    ///
    /// # Errors
    /// Returns [`ModelError`] on engine failure or cancellation.
    #[allow(clippy::too_many_arguments)]
    pub fn run_turn(
        &self,
        model: &dyn Model,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        user_text: &str,
        ocr_lines: &[String],
        vision: Option<VisionInput>,
        tz: &str,
        cancel: CancelFlag,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        door.revalidate_entities(&mut state.salience_ring);
        state.retain_ocr(ocr_lines);

        let grounded = self.grounder.ground_with_catalog(
            user_text,
            ocr_lines,
            state,
            &self.catalog,
            &[],
            None,
            tz,
            None,
        );
        let grammar = compile_provenance_gbnf_with_state(&grounded, &self.catalog, state);
        let request = GenerateRequest {
            static_prefix: static_system_prefix().to_owned(),
            dynamic_prompt: grounded.render_dynamic_prompt_with_state(state, &self.catalog),
            gbnf_grammar: Some(grammar),
            lora_mode: if model.has_adapter() {
                LoraMode::On
            } else {
                LoraMode::Off
            },
            kv_cartridge: None,
            vision,
            max_tokens: 64,
            stop: vec!["<|im_end|>".to_owned()],
            cancel: cancel.clone(),
        };

        let (first_parsed, first_prob) = match Self::generate_and_parse(model, &request)? {
            Ok((parsed, prob)) => (parsed, prob),
            Err(detail) => {
                return Ok(TurnOutcome::Refused {
                    reason: "unparsable".to_owned(),
                    detail,
                });
            }
        };

        let chosen = if first_prob.is_some_and(|p| p < BEAM_PROB_THRESHOLD) {
            let mut candidates = vec![(first_parsed, first_prob.unwrap_or(0.5))];
            if let Ok((second_parsed, second_prob)) = Self::generate_and_parse(model, &request)? {
                candidates.push((second_parsed, second_prob.unwrap_or(0.5)));
            }
            if let Some(best_idx) = AstGuard::pick_best_beam(&candidates, &grounded) {
                candidates.swap_remove(best_idx).0
            } else {
                candidates.swap_remove(0).0
            }
        } else {
            first_parsed
        };

        if let Err(err) = AstGuard::check(&chosen.ir) {
            return Ok(TurnOutcome::Refused {
                reason: "ast_guard".to_owned(),
                detail: err.to_string(),
            });
        }

        self.dispatch_parsed(
            chosen, &grounded, model, door, state, user_text, tz, cancel, on_event,
        )
    }

    /// Handles a 0-ms quick-tap chip (`ResolveSlot`, `ShowMore`, `OpenRoute`) without invoking the LLM.
    pub fn handle_chip_tap(
        &self,
        chip: &Chip,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        match chip.kind {
            ChipKind::ResolveSlot => self.apply_draft_chip(chip, door, state, tz, on_event),
            ChipKind::ShowMore => self.advance_working_set(chip, door, state, tz, on_event),
            ChipKind::OpenRoute => {
                let guide = self
                    .catalog
                    .guides
                    .iter()
                    .find(|g| g.route == chip.payload || g.id == chip.payload)
                    .map(|g| Guide {
                        id: g.id.clone(),
                        title: g.title.clone(),
                        route: g.route.clone(),
                    })
                    .unwrap_or_else(|| Guide {
                        id: chip.id.clone(),
                        title: chip.label.clone(),
                        route: chip.payload.clone(),
                    });
                TurnOutcome::Answered {
                    text: format!("Open {}.", guide.title),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: Some(guide),
                    pending: None,
                }
            }
        }
    }

    /// Commits the currently parked [`PendingProposal`] and promotes committed rows to `[LAST_COMMITTED]` + `@u0`.
    ///
    /// # Errors
    /// Returns an error if no proposal is pending or the vault commit fails.
    pub fn confirm_pending(
        &self,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
    ) -> Result<CommitOutcome, String> {
        let proposal = state
            .pending_proposal
            .clone()
            .ok_or_else(|| "no pending proposal to confirm".to_owned())?;
        let outcome = door.commit_pending(&proposal, tz)?;
        if let CommitOutcome::Applied {
            line,
            committed_entities,
        } = &outcome
        {
            state.promote_committed(committed_entities.clone(), line.clone());
        }
        Ok(outcome)
    }

    // Single unescape-before-parse site enforced by `tests/unescape_guard.rs`.
    fn generate_and_parse(
        model: &dyn Model,
        request: &GenerateRequest,
    ) -> Result<Result<(ParsedTurn, Option<f32>), String>, ModelError> {
        let generated = model.generate(request, &mut |_| {})?;
        let unescaped = escape::unescape(&generated.text);
        Ok(parse_ir(&unescaped).map(|parsed| (parsed, generated.decision_prob)))
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_parsed(
        &self,
        parsed: ParsedTurn,
        grounded: &GroundedTurn,
        model: &dyn Model,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        user_text: &str,
        tz: &str,
        cancel: CancelFlag,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        match parsed.ir {
            IntentIr::Act(calls) => {
                if calls.iter().any(|c| c.op.starts_with("locker")) {
                    return Ok(self.locker_wall_outcome());
                }
                if let Some(deleted_handle) = find_deleted_entity_ref(&calls, state) {
                    return Ok(TurnOutcome::Refused {
                        reason: "entity_deleted".to_owned(),
                        detail: format!(
                            "Referenced item {deleted_handle} was deleted since it was last shown."
                        ),
                    });
                }
                if is_retract_pending(&calls) {
                    state.retract_pending();
                    let text = "Cancelled the pending change.".to_owned();
                    state.record_turn(user_text, &text);
                    return Ok(TurnOutcome::Answered {
                        text,
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }

                let effective_calls = merge_pending_revision(&calls, state);
                match resolve_partial_ir(&effective_calls, grounded, state, &self.catalog) {
                    ResolvedWrite::Draft {
                        draft,
                        chips,
                        question,
                    } => {
                        state.pending_draft = Some(draft);
                        state.record_turn(user_text, &question);
                        Ok(TurnOutcome::Answered {
                            text: question,
                            cards: Vec::new(),
                            chips,
                            guide: None,
                            pending: None,
                        })
                    }
                    ResolvedWrite::Complete { calls: resolved } => {
                        Ok(self.preview_write(resolved, door, state, user_text, tz, on_event))
                    }
                }
            }
            IntentIr::Query(query) => {
                if query.kind == "locker" || query.kind == "locker_item" {
                    return Ok(self.locker_wall_outcome());
                }
                Ok(self.run_query(&query, door, state, user_text, tz, on_event))
            }
            IntentIr::Guide(guide_call) => {
                let title = self
                    .catalog
                    .guide(&guide_call.id)
                    .map_or_else(|| guide_call.id.clone(), |g| g.title.clone());
                let guide = Guide {
                    id: guide_call.id.clone(),
                    title: title.clone(),
                    route: guide_call.route.clone(),
                };
                let chip = Chip {
                    id: format!("open_{}", guide.id),
                    label: title.clone(),
                    kind: ChipKind::OpenRoute,
                    payload: guide.route.clone(),
                };
                let text = format!("Open {title} to continue.");
                state.record_turn(user_text, &text);
                Ok(TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    chips: vec![chip],
                    guide: Some(guide),
                    pending: None,
                })
            }
            IntentIr::Chat(chat_call) => {
                self.run_chat(&chat_call, model, state, user_text, cancel, on_event)
            }
        }
    }

    fn preview_write(
        &self,
        calls: Vec<ActCall>,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        user_text: &str,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        if let Some(first) = calls.first() {
            let app = self
                .catalog
                .action(&first.op)
                .map_or_else(|| "vault".to_owned(), |a| a.app.clone());
            on_event(TurnEvent::Activity {
                app,
                op: first.op.clone(),
            });
        }
        match door.dry_run_savepoint(&calls, tz) {
            Ok(preview) => {
                let text = if preview.summary_lines.is_empty() {
                    "Ready to apply this change.".to_owned()
                } else {
                    preview.summary_lines.join("\n")
                };
                state.pending_draft = None;
                state.pending_proposal = Some(preview.proposal.clone());
                on_event(TurnEvent::Pending(preview.proposal.clone()));
                if !user_text.is_empty() {
                    state.record_turn(user_text, &text);
                }
                TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: Some(preview.proposal),
                }
            }
            Err(detail) => TurnOutcome::Refused {
                reason: "savepoint_rejected".to_owned(),
                detail,
            },
        }
    }

    fn run_query(
        &self,
        query: &QueryCall,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        user_text: &str,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let app = self
            .catalog
            .read(&query.kind)
            .map_or_else(|| "vault".to_owned(), |r| r.app.clone());
        on_event(TurnEvent::Activity {
            app,
            op: query.kind.clone(),
        });
        match door.execute_query(query, tz) {
            Ok(result) => {
                let total = result.working_set.total_count;
                let kind = result.working_set.kind.clone();
                let set_handle = state.register_working_set(result.working_set);
                let visible: Vec<EntityHandle> = result
                    .cards
                    .iter()
                    .take(CARD_CAP)
                    .enumerate()
                    .map(|(i, c)| EntityHandle {
                        handle: format!("@e{}", i + 1),
                        kind: c.entity.clone(),
                        entity_id: c.id.clone(),
                        title: c.title.clone(),
                        exact: false,
                        last_committed: false,
                        deleted: false,
                    })
                    .collect();
                if !visible.is_empty() {
                    state.set_visible_entities(visible);
                }
                if !result.cards.is_empty() {
                    on_event(TurnEvent::Cards(result.cards.clone()));
                }
                let mut chips = Vec::new();
                if result.has_more {
                    chips.push(Chip {
                        id: format!("show_more_{set_handle}"),
                        label: "Show more".to_owned(),
                        kind: ChipKind::ShowMore,
                        payload: set_handle,
                    });
                }
                let text = format!("Found {total} {kind} item(s).");
                if !user_text.is_empty() {
                    state.record_turn(user_text, &text);
                }
                TurnOutcome::Answered {
                    text,
                    cards: result.cards,
                    chips,
                    guide: None,
                    pending: None,
                }
            }
            Err(detail) => TurnOutcome::Refused {
                reason: "query_failed".to_owned(),
                detail,
            },
        }
    }

    fn run_chat(
        &self,
        chat_call: &ChatCall,
        model: &dyn Model,
        state: &mut SessionState,
        user_text: &str,
        cancel: CancelFlag,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        let mut dynamic = String::new();
        dynamic.push_str("<|im_start|>user\n");
        if let Some(ctx) = &chat_call.context {
            dynamic.push_str("CONTEXT: ");
            match ctx {
                Handle::Set(h) => {
                    if let Some(set) = state.working_set(h) {
                        dynamic.push_str(&escape::vault_text(&format!(
                            "{} ({}, {} items)",
                            set.handle, set.kind, set.total_count
                        )));
                    }
                }
                Handle::Entity(h) => {
                    if let Some(ent) = state.salience_ring.iter().find(|e| e.handle == *h) {
                        dynamic.push_str(&escape::vault_text(&format!(
                            "{} ({}: {})",
                            ent.handle, ent.kind, ent.title
                        )));
                    }
                }
                _ => {}
            }
            dynamic.push('\n');
        }
        dynamic.push_str(&state.render_session_state());
        dynamic.push_str(&escape::vault_text(user_text));
        dynamic.push_str("<|im_end|>\n<|im_start|>assistant\n");

        let req = GenerateRequest {
            static_prefix: "<|im_start|>system\nYou are Centraid Assist. Answer concisely using only grounded context.\n<|im_end|>\n".to_owned(),
            dynamic_prompt: dynamic,
            gbnf_grammar: None,
            lora_mode: LoraMode::Off,
            kv_cartridge: None,
            vision: None,
            max_tokens: 256,
            stop: vec!["<|im_end|>".to_owned()],
            cancel,
        };
        let out = model.generate(&req, &mut |tok| {
            on_event(TurnEvent::Token(tok.to_owned()));
        })?;
        let reply = out.text.trim().to_owned();
        state.record_turn(user_text, &reply);
        Ok(TurnOutcome::Answered {
            text: reply,
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: None,
        })
    }

    fn apply_draft_chip(
        &self,
        chip: &Chip,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let Some(mut draft) = state.pending_draft.take() else {
            return TurnOutcome::Refused {
                reason: "no_pending_draft".to_owned(),
                detail: "There is no active draft to update.".to_owned(),
            };
        };
        let Some((lhs, raw_val)) = chip.payload.split_once('=') else {
            state.pending_draft = Some(draft);
            return TurnOutcome::Refused {
                reason: "invalid_chip_payload".to_owned(),
                detail: format!("Malformed chip payload: {}", chip.payload),
            };
        };
        let Some((step_str, slot_name)) = lhs.split_once(':') else {
            state.pending_draft = Some(draft);
            return TurnOutcome::Refused {
                reason: "invalid_chip_payload".to_owned(),
                detail: format!("Malformed chip slot key: {lhs}"),
            };
        };
        let Ok(step_idx) = step_str.parse::<usize>() else {
            state.pending_draft = Some(draft);
            return TurnOutcome::Refused {
                reason: "invalid_chip_payload".to_owned(),
                detail: format!("Invalid step index: {step_str}"),
            };
        };

        if let Some(call) = draft.calls.get_mut(step_idx) {
            let slot_val = if raw_val.starts_with("@e") {
                SlotValue::Handle(Handle::Entity(raw_val.to_owned()))
            } else if raw_val == "true" {
                SlotValue::Bool(true)
            } else if raw_val == "false" {
                SlotValue::Bool(false)
            } else {
                SlotValue::Enum(raw_val.to_owned())
            };
            call.slots.insert(slot_name.to_owned(), slot_val);
            draft.missing_slots.retain(|m| m != lhs);
        }

        if draft.missing_slots.is_empty() {
            self.preview_write(draft.calls, door, state, "", tz, on_event)
        } else {
            let remaining = draft.missing_slots.join(", ");
            state.pending_draft = Some(draft);
            TurnOutcome::Answered {
                text: format!("Still need: {remaining}."),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            }
        }
    }

    fn advance_working_set(
        &self,
        chip: &Chip,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let mut filters = BTreeMap::new();
        filters.insert("dir".to_owned(), SlotValue::Enum("next".to_owned()));
        let query = QueryCall {
            kind: "page".to_owned(),
            within: Some(Handle::Set(chip.payload.clone())),
            exclude: Vec::new(),
            filters,
            aggregate: None,
            page: Some(CARD_CAP as u32),
        };
        self.run_query(&query, door, state, "", tz, on_event)
    }

    fn locker_wall_outcome(&self) -> TurnOutcome {
        let guide = self
            .catalog
            .guide("locker.wall")
            .map(|g| Guide {
                id: g.id.clone(),
                title: g.title.clone(),
                route: g.route.clone(),
            })
            .unwrap_or_else(|| Guide {
                id: "locker.wall".to_owned(),
                title: "Open Locker".to_owned(),
                route: "@screen.locker".to_owned(),
            });
        TurnOutcome::Answered {
            text:
                "Locker secrets stay private on their own screen. Open Locker to view or edit them."
                    .to_owned(),
            cards: Vec::new(),
            chips: vec![Chip {
                id: "open_locker_wall".to_owned(),
                label: guide.title.clone(),
                kind: ChipKind::OpenRoute,
                payload: guide.route.clone(),
            }],
            guide: Some(guide),
            pending: None,
        }
    }
}

fn find_deleted_entity_ref(calls: &[ActCall], state: &SessionState) -> Option<String> {
    for call in calls {
        for val in call.slots.values() {
            match val {
                SlotValue::Handle(Handle::Entity(h)) => {
                    if state
                        .salience_ring
                        .iter()
                        .any(|e| e.handle == *h && e.deleted)
                    {
                        return Some(h.clone());
                    }
                }
                SlotValue::HandleList(list) => {
                    for h in list {
                        if let Handle::Entity(eh) = h
                            && state
                                .salience_ring
                                .iter()
                                .any(|e| e.handle == *eh && e.deleted)
                        {
                            return Some(eh.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn is_retract_pending(calls: &[ActCall]) -> bool {
    calls.len() == 1
        && matches!(
            calls[0].op.as_str(),
            "proposal.retract" | "pending.retract" | "proposal.cancel" | "cancel"
        )
        && calls[0]
            .slots
            .values()
            .any(|v| matches!(v, SlotValue::Handle(Handle::Proposal(_))))
}

fn merge_pending_revision(calls: &[ActCall], state: &SessionState) -> Vec<ActCall> {
    let Some(existing) = &state.pending_proposal else {
        return calls.to_vec();
    };
    let targets_pending = calls.iter().any(|c| {
        c.slots
            .values()
            .any(|v| matches!(v, SlotValue::Handle(Handle::Proposal(_))))
    });
    if !targets_pending || existing.calls.is_empty() {
        return calls.to_vec();
    }
    let mut merged = existing.calls.clone();
    if let Some(patch) = calls.first() {
        for (k, v) in &patch.slots {
            if !matches!(v, SlotValue::Handle(Handle::Proposal(_))) {
                merged[0].slots.insert(k.clone(), v.clone());
            }
        }
    }
    merged
}
