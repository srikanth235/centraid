use std::collections::BTreeMap;

use centraid_domain::action::slot_prompt;

use crate::escape;
use crate::grammar::compile_provenance_gbnf_with_state;
use crate::ground::{CeixHit, GroundedTurn, PreGrounder, ScreenFocus, ValueKind};
use crate::ir::{
    ActCall, AstGuard, AstGuardError, CalcSource, ChatSource, Handle, IntentIr, ParsedTurn,
    QueryCall, ResolvedWrite, SlotValue, build_proposal_fields, editor_route_for_op, parse_ir,
    resolve_partial_ir, substitute_handle,
};
use crate::manifest::{CatalogManifest, FieldType};
use crate::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError, VisionInput,
};
use crate::result::{CARD_CAP, Card, Chip, ChipKind, Guide};
use crate::state::{EntityHandle, Proposal, SessionState, WorkingSet, static_system_prefix};

pub use crate::state::TurnTrace;

/// What a read that matches nothing says, in the live chat and in the saved one.
pub const NOTHING_FOUND: &str = "Nothing in your vault answers that.";
const BEAM_PROB_THRESHOLD: f32 = 0.85;
const ROUTER_MAX_TOKENS: u32 = 144;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEvent {
    Activity { app: String, op: String },
    Cards(Vec<Card>),
    Token(String),
    Pending(Proposal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnOutcome {
    Answered {
        text: String,
        cards: Vec<Card>,
        chips: Vec<Chip>,
        guide: Option<Guide>,
        pending: Option<Box<Proposal>>,
    },
    Refused {
        reason: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavepointPreview {
    pub proposal: Proposal,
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
    pub summary: Option<String>,
    pub next_page_count: Option<usize>,
}

pub trait VaultDoor: Send + Sync {
    /// Runs `calls` inside `SAVEPOINT assist_preview`, captures row diffs and pre-images, then rolls back.
    ///
    /// # Errors
    /// Returns a human-readable error if validation or preview execution fails.
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        tz: &str,
    ) -> Result<SavepointPreview, crate::check::CheckError>;

    /// Re-checks pre-images and commits `proposal` atomically.
    ///
    /// # Errors
    /// Returns an error on vault I/O failure.
    fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String>;

    /// Executes a structured query against SQLite and returns a bounded page + [`WorkingSet`].
    ///
    /// # Errors
    /// Returns an error if the query cannot be executed.
    fn execute_query(&self, query: &QueryCall, tz: &str) -> Result<QueryResult, String>;

    /// Resolves navigation and set references against this session's working sets.
    ///
    /// # Errors
    /// Returns the vault's query error.
    fn execute_scoped_query(
        &self,
        query: &QueryCall,
        _state: &SessionState,
        tz: &str,
    ) -> Result<QueryResult, String> {
        self.execute_query(query, tz)
    }

    fn note_body(&self, _id: &str) -> Option<String> {
        None
    }

    fn full_record_text(&self, kind: &str, id: &str) -> Option<String> {
        if kind == "note" {
            self.note_body(id)
        } else {
            None
        }
    }

    fn trashed_match(&self, _kind: &str, _query: &str) -> Option<String> {
        None
    }

    /// Obtains permitted index hits and current focus for this turn.
    ///
    /// # Errors
    /// Returns an error if the vault cannot be read.
    fn grounding(
        &self,
        _text: &str,
        _state: &SessionState,
    ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
        Ok((Vec::new(), None))
    }

    /// Reads a bounded page of actual rows for grounded free-form answers.
    ///
    /// # Errors
    /// Returns an error when the context was removed or cannot be read.
    fn grounded_cards(
        &self,
        _context: &Handle,
        _state: &SessionState,
        _tz: &str,
    ) -> Result<Vec<Card>, String> {
        Err("The referenced items are unavailable.".to_owned())
    }

    /// Extracts up to 3 intact markdown blocks matching `query` from a document (R7).
    fn answer_from_document(&self, _id: &str, _query: &str) -> Result<Option<Vec<String>>, String> {
        Ok(None)
    }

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
    pub fn compiled() -> &'static Self {
        static ENGINE: std::sync::OnceLock<TurnEngine> = std::sync::OnceLock::new();
        ENGINE.get_or_init(|| Self::new(CatalogManifest::compiled()))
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
        let mut staged = state.clone();
        let outcome = self.compile_turn(
            model,
            door,
            &mut staged,
            user_text,
            ocr_lines,
            vision,
            tz,
            cancel.clone(),
            on_event,
        )?;
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let trace = staged.last_trace.take();
        match &outcome {
            TurnOutcome::Answered { text, chips, .. } => {
                staged.active_page = offered_page(chips);
                staged.record_turn(user_text, text);
                staged.last_trace = trace;
                *state = staged;
            }
            TurnOutcome::Refused { .. } => {
                state.last_trace = trace;
            }
        }
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_turn(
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
        let mut trace = TurnTrace::default();
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        door.revalidate_entities(&mut state.salience_ring);
        state.retain_ocr(ocr_lines);

        if let Some(capacity) = model.context_capacity() {
            let inputs = std::iter::once(user_text).chain(
                state
                    .ocr_retention
                    .iter()
                    .flat_map(|r| r.lines.iter().map(String::as_str)),
            );
            if inputs.clone().map(str::len).sum::<usize>() > capacity {
                let tokens = inputs
                    .filter_map(|input| model.token_count(input))
                    .try_fold(0usize, |n, count| {
                        n.checked_add(count).filter(|total| *total <= capacity)
                    });
                if tokens.is_none() {
                    return Err(ModelError::TooLong);
                }
            }
        }
        if ocr_lines.is_empty() && vision.is_none() {
            if let Some(guide_id) = classify_locker_secret_request(user_text) {
                trace.selected_ir = Some(format!("open(\"{guide_id}\")"));
                trace.guard_status = Some("locker_boundary".to_owned());
                let outcome = self.locker_guide_outcome(guide_id);
                finalize_trace(&mut trace, &outcome, None);
                record_trace(state, trace);
                return Ok(outcome);
            }
            if !is_compose_request(user_text) && is_external_send_request(user_text) {
                trace.selected_ir = Some("chat()".to_owned());
                trace.guard_status = Some("external_send_boundary".to_owned());
                let outcome = TurnOutcome::Answered {
                    text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                };
                finalize_trace(&mut trace, &outcome, None);
                record_trace(state, trace);
                return Ok(outcome);
            }
        }
        let (hits, focus) = match door.grounding(user_text, state) {
            Ok(context) => context,
            Err(detail) => {
                let outcome = TurnOutcome::Refused {
                    reason: "grounding_failed".to_owned(),
                    detail,
                };
                trace.guard_status = Some("grounding_failed".to_owned());
                finalize_trace(&mut trace, &outcome, None);
                record_trace(state, trace);
                return Ok(outcome);
            }
        };
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let mut grounded = self.grounder.ground_with_catalog(
            user_text,
            ocr_lines,
            state,
            &self.catalog,
            &hits,
            focus.as_ref(),
            tz,
            None,
        );
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        if model.token_count("").is_some() {
            grounded.fit_token_budget_for_input(state, &self.catalog, vision.is_some(), |text| {
                model.token_count(text).unwrap_or(usize::MAX)
            });
        }
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        trace.grounded_values = grounded
            .values
            .iter()
            .map(|v| format!("{}={} ({})", v.handle, v.normalized, v.raw))
            .collect();
        trace.grounded_entities = grounded
            .entities
            .iter()
            .map(|e| format!("{}:{}:{}", e.handle, e.kind, e.title))
            .collect();
        trace.focus_entity = state
            .focus_entity
            .as_ref()
            .filter(|f| !f.deleted)
            .map(|f| format!("{}:{}:{}", f.handle, f.kind, f.title));

        if is_pagination_followup(user_text)
            && let Some(set) = active_page_set(state)
        {
            let set_handle = set.handle.clone();
            let mut filters = BTreeMap::new();
            filters.insert("dir".to_owned(), SlotValue::Enum("next".to_owned()));
            let query = QueryCall {
                kind: "page".to_owned(),
                within: Some(Handle::Set(set_handle.clone())),
                exclude: Vec::new(),
                filters,
                aggregate: None,
                page: Some(CARD_CAP as u32),
            };
            let page_expr = format!("more({set_handle})");
            trace.selected_ir = Some(page_expr.clone());
            trace.guard_status = Some("pagination_followup".to_owned());
            let outcome = self.run_query(&query, door, state, tz, on_event);
            finalize_trace(&mut trace, &outcome, Some(page_expr));
            record_trace(state, trace);
            return Ok(outcome);
        }

        state.set_visible_entities(grounded.entities.clone());
        let grammar = compile_provenance_gbnf_with_state(&grounded, &self.catalog, state);
        let lora_mode = if model.has_adapter() {
            LoraMode::On
        } else {
            LoraMode::Off
        };
        let request = GenerateRequest {
            static_prefix: static_system_prefix().to_owned(),
            dynamic_prompt: grounded.render_for_input(state, &self.catalog, vision.is_some()),
            gbnf_grammar: Some(grammar),
            lora_mode,
            kv_cartridge: model.cartridge_key(static_system_prefix(), lora_mode),
            vision,
            max_tokens: ROUTER_MAX_TOKENS,
            stop: vec!["<|im_end|>".to_owned()],
            cancel: cancel.clone(),
        };

        let first = model.generate(&request, &mut |_| {})?;
        let mut generations = vec![first];
        if !cancel.is_cancelled()
            && generations[0]
                .decision_prob
                .is_some_and(|p| p < BEAM_PROB_THRESHOLD)
            && let Some(next) = model.alternate(&request)?
        {
            generations.push(next);
        }
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        trace.raw_primary_ir = generations.first().map(|g| g.text.trim().to_owned());
        trace.primary_prob_bps = generations
            .first()
            .and_then(|g| g.decision_prob)
            .map(prob_to_bps);
        trace.raw_alternate_ir = generations.get(1).map(|g| g.text.trim().to_owned());

        let mut candidates = Vec::new();
        let mut diagnostic = String::new();
        for generation in generations {
            match Self::parse_generation(generation) {
                Ok((parsed, probability)) => {
                    candidates.push((parsed, probability.unwrap_or_default()))
                }
                Err(error) => diagnostic = error,
            }
        }
        if candidates.is_empty() {
            trace.guard_status = Some("unparsable".to_owned());
            let outcome = TurnOutcome::Refused {
                reason: "unparsable".to_owned(),
                detail: diagnostic,
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }
        let mut best = AstGuard::pick_best_beam(&candidates, &grounded).unwrap_or(0);
        let invalid_primary = !grounded
            .unused_grounded_values(&candidates[best].0.ir, &self.catalog)
            .is_empty()
            || ungrounded_query_text_clarification(
                &candidates[best].0.ir,
                &grounded,
                user_text,
                state,
                &self.catalog,
            )
            .is_some();
        if invalid_primary
            && let Some(alt_idx) = (0..candidates.len()).find(|&idx| {
                idx != best
                    && AstGuard::check(&candidates[idx].0.ir).is_ok()
                    && AstGuard::check_provenance(&candidates[idx].0.ir, &grounded, state).is_ok()
                    && grounded
                        .unused_grounded_values(&candidates[idx].0.ir, &self.catalog)
                        .len()
                        < grounded
                            .unused_grounded_values(&candidates[best].0.ir, &self.catalog)
                            .len()
                    && ungrounded_query_text_clarification(
                        &candidates[idx].0.ir,
                        &grounded,
                        user_text,
                        state,
                        &self.catalog,
                    )
                    .is_none()
            })
        {
            best = alt_idx;
        }
        let (chosen, chosen_prob) = candidates.swap_remove(best);
        let runner_up = candidates.into_iter().next().map(|(p, _)| p);
        trace.selected_ir = Some(chosen.raw.clone());

        if let Err(err) = AstGuard::check(&chosen.ir) {
            let outcome = if matches!(err, AstGuardError::LockerBoundary { .. }) {
                trace.guard_status = Some("locker_boundary".to_owned());
                self.locker_wall_outcome()
            } else {
                trace.guard_status = Some("ast_guard_rejected".to_owned());
                TurnOutcome::Refused {
                    reason: "ast_guard".to_owned(),
                    detail: err.to_string(),
                }
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        if let Err(err) = AstGuard::check_provenance(&chosen.ir, &grounded, state) {
            let reason = match err {
                AstGuardError::DeletedEntity { .. } => "entity_deleted",
                _ => "ast_guard",
            };
            trace.guard_status = Some("provenance_rejected".to_owned());
            let outcome = TurnOutcome::Refused {
                reason: reason.to_owned(),
                detail: err.to_string(),
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        let ungrounded_query_note = ungrounded_query_text_clarification(
            &chosen.ir,
            &grounded,
            user_text,
            state,
            &self.catalog,
        )
        .map(|text| ("ungrounded_query_text", text));
        let unused_values = grounded.unused_grounded_values(&chosen.ir, &self.catalog);
        let unused_value_note = unused_values.first().map(|val| {
            if GroundedTurn::reuses_prior_set(&chosen.ir) {
                (
                    "stale_set",
                    format!(
                        "That would reuse the earlier results and ignore \"{}\". Could you ask it as a full question?",
                        val.raw
                    ),
                )
            } else {
                (
                    "unused_grounded_value",
                    format!(
                        "You mentioned \"{}\", which wasn't included. Could you rephrase so I use everything you asked for?",
                        val.raw
                    ),
                )
            }
        });
        let chat_target_note = match &chosen.ir {
            IntentIr::Chat(chat) => match &chat.source {
                Some(ChatSource::Handle(Handle::Entity(h))) => grounded
                    .entities
                    .iter()
                    .find(|e| e.handle == *h)
                    .and_then(|target| {
                        exact_title_over(target, &grounded, |_| true).map(|named| {
                            (
                                "chat_target",
                                format!(
                                    "Did you mean \"{}\" or \"{}\"?",
                                    named.title, target.title
                                ),
                            )
                        })
                    }),
                _ => None,
            },
            _ => None,
        };
        if let Some((status, clarify, clarify_chips)) =
            low_margin_write_clarification(&chosen.ir, chosen_prob, runner_up.as_ref())
                .map(|(text, chips)| ("low_margin_write", text, chips))
                .or_else(|| {
                    ungrounded_destructive_set_clarification(&chosen.ir, &grounded)
                        .map(|text| ("ungrounded_destructive_set", text, Vec::new()))
                })
                .or_else(|| ungrounded_query_note.map(|(s, t)| (s, t, Vec::new())))
                .or_else(|| unused_value_note.map(|(s, t)| (s, t, Vec::new())))
                .or_else(|| chat_target_note.map(|(s, t)| (s, t, Vec::new())))
        {
            trace.guard_status = Some(status.to_owned());
            if clarify_chips.is_empty() {
                state.proposal_choices.clear();
            } else {
                state.proposal_choices.clone_from(&clarify_chips);
            }
            let outcome = TurnOutcome::Answered {
                text: clarify,
                cards: Vec::new(),
                chips: clarify_chips,
                guide: None,
                pending: None,
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        let read_assumption_note =
            low_margin_read_assumption(&chosen.ir, chosen_prob, runner_up.as_ref());

        trace.guard_status = Some("passed".to_owned());
        let ran_query = matches!(
            &chosen.ir,
            IntentIr::Find(_) | IntentIr::Calc(_) | IntentIr::More { .. }
        ) || matches!(&chosen.ir, IntentIr::Chat(c) if c.source.is_some());
        let is_more = matches!(&chosen.ir, IntentIr::More { .. });
        let next_focus = grounded.date_anchor(&chosen.ir);
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let mut outcome = self.dispatch_parsed(
            chosen,
            &grounded,
            model,
            door,
            state,
            user_text,
            tz,
            request.vision,
            cancel,
            &mut trace.guard_status,
            on_event,
        )?;
        if let Some(note) = read_assumption_note
            && let TurnOutcome::Answered { ref mut text, .. } = outcome
        {
            if text.trim().is_empty() {
                *text = note;
            } else {
                text.push_str("\n\n");
                text.push_str(&note);
            }
        }
        if let Some(date) = next_focus {
            state.date_focus = Some(date);
        }
        let executed_query = if is_more {
            trace.selected_ir.clone()
        } else if ran_query && !matches!(outcome, TurnOutcome::Refused { .. }) {
            state
                .last_query
                .as_ref()
                .map(format_last_query)
                .or_else(|| trace.selected_ir.clone())
        } else {
            None
        };
        finalize_trace(&mut trace, &outcome, executed_query);
        record_trace(state, trace);
        Ok(outcome)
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
            ChipKind::ResolveSlot => {
                if !state.proposal_choices.iter().any(|offered| offered == chip) {
                    return TurnOutcome::Refused {
                        reason: "stale_chip".to_owned(),
                        detail: "This choice is no longer available.".to_owned(),
                    };
                }
                let Some((lhs, raw_val)) = chip.payload.split_once('=') else {
                    return TurnOutcome::Refused {
                        reason: "invalid_chip_payload".to_owned(),
                        detail: format!("Malformed chip payload: {}", chip.payload),
                    };
                };
                if lhs == "run_query"
                    && let Ok(query) = serde_json::from_str::<QueryCall>(raw_val)
                {
                    state.proposal_choices.clear();
                    state.pending_proposal = None;
                    let outcome = self.run_query(&query, door, state, tz, on_event);
                    if let TurnOutcome::Answered { ref text, .. } = outcome {
                        state.replace_recent_reply(text);
                    }
                    return outcome;
                }
                if lhs == "preview_calls"
                    && let Ok(calls) = serde_json::from_str::<Vec<ActCall>>(raw_val)
                {
                    state.proposal_choices.clear();
                    state.pending_proposal = None;
                    let outcome = self.preview_write(calls, door, state, tz, on_event);
                    if let TurnOutcome::Answered { ref text, .. } = outcome {
                        state.replace_recent_reply(text);
                    }
                    return outcome;
                }
                self.apply_proposal_field(lhs, raw_val, door, state, tz, on_event)
            }
            ChipKind::ShowMore => self.advance_working_set(chip, door, state, tz, on_event),
            ChipKind::OpenRoute => {
                let Some(route) = self
                    .catalog
                    .guides
                    .iter()
                    .find(|g| g.route == chip.payload || g.id == chip.payload)
                else {
                    return TurnOutcome::Refused {
                        reason: "unknown_guide".to_owned(),
                        detail: "That screen is unavailable.".to_owned(),
                    };
                };
                let guide = Guide {
                    id: route.id.clone(),
                    title: route.title.clone(),
                    route: route.route.clone(),
                };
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

    /// Updates one field of the active [`Proposal`] in 0 ms without invoking the LLM, and
    /// immediately transitions to a `SAVEPOINT`-verified ready proposal when all required slots are bound.
    pub fn apply_proposal_field(
        &self,
        field_name: &str,
        value: &str,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let (field_name, value) = split_option_value(field_name, value);
        let mut staged = state.clone();
        let outcome =
            self.apply_proposal_field_inner(field_name, value, door, &mut staged, tz, on_event);
        if let TurnOutcome::Answered { text, .. } = &outcome {
            staged.replace_recent_reply(text);
            *state = staged;
        }
        outcome
    }

    fn apply_proposal_field_inner(
        &self,
        field_spec: &str,
        raw_val: &str,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let Some(mut proposal) = state.pending_proposal.take() else {
            return TurnOutcome::Refused {
                reason: "no_pending_proposal".to_owned(),
                detail: "There is no active proposal to update.".to_owned(),
            };
        };

        let (step_idx, slot_name, slot_key) =
            if let Some((step_str, name)) = field_spec.split_once(':') {
                let Ok(idx) = step_str.parse::<usize>() else {
                    state.pending_proposal = Some(proposal);
                    return TurnOutcome::Refused {
                        reason: "invalid_field".to_owned(),
                        detail: format!("Invalid step index: {step_str}"),
                    };
                };
                (idx, name.to_owned(), field_spec.to_owned())
            } else {
                let matched = proposal
                    .missing_slots
                    .iter()
                    .find(|s| s.split_once(':').is_some_and(|(_, n)| n == field_spec))
                    .cloned();
                if let Some(key) = matched {
                    let (step_str, name) = key.split_once(':').unwrap();
                    (step_str.parse::<usize>().unwrap_or(0), name.to_owned(), key)
                } else {
                    (0, field_spec.to_owned(), format!("0:{field_spec}"))
                }
            };

        if step_idx >= proposal.calls.len() {
            state.pending_proposal = Some(proposal);
            return TurnOutcome::Refused {
                reason: "invalid_field".to_owned(),
                detail: "That step is no longer active.".to_owned(),
            };
        }

        let base_field_name = slot_name
            .split_once('[')
            .map_or(slot_name.as_str(), |(n, _)| n);
        let field_type = self
            .catalog
            .action(&proposal.calls[step_idx].op)
            .and_then(|c| c.fields.iter().find(|f| f.name == base_field_name))
            .map(|f| &f.field_type);

        let slot_val = if let Some(id) = raw_val.strip_prefix("entity:") {
            let mut entity = EntityHandle {
                handle: String::new(),
                kind: state
                    .salience_ring
                    .iter()
                    .find(|e| e.entity_id == id)
                    .map_or_else(String::new, |e| e.kind.clone()),
                entity_id: id.to_owned(),
                title: String::new(),
                exact: false,
                last_committed: false,
                deleted: false,
            };
            door.revalidate_entities(std::slice::from_mut(&mut entity));
            let kind = proposal.calls[step_idx].op.split('.').next().unwrap_or("");
            if entity.deleted || !crate::ir::reference_accepts(kind, base_field_name, &entity.kind)
            {
                state.pending_proposal = Some(proposal);
                return TurnOutcome::Refused {
                    reason: "stale_chip".to_owned(),
                    detail: "This item is no longer available.".to_owned(),
                };
            }
            SlotValue::Handle(Handle::Entity(id.to_owned()))
        } else if let Some(val) = raw_val.strip_prefix("value:") {
            SlotValue::Text(val.to_owned())
        } else if matches!(field_type, Some(FieldType::Bool))
            && let Ok(b) = raw_val.parse::<bool>()
        {
            SlotValue::Bool(b)
        } else if matches!(field_type, Some(FieldType::Enum(_))) {
            SlotValue::Enum(raw_val.to_owned())
        } else {
            SlotValue::Text(raw_val.to_owned())
        };

        let slots = &mut proposal.calls[step_idx].slots;
        if let Some((name, index)) = slot_name.strip_suffix(']').and_then(|s| s.split_once('[')) {
            let target = index
                .parse::<usize>()
                .ok()
                .and_then(|i| match slots.get_mut(name) {
                    Some(SlotValue::HandleList(list)) => list.get_mut(i),
                    _ => None,
                });
            let (Some(target), SlotValue::Handle(bound)) = (target, slot_val) else {
                state.pending_proposal = Some(proposal);
                return TurnOutcome::Refused {
                    reason: "stale_chip".to_owned(),
                    detail: "This choice is no longer available.".to_owned(),
                };
            };
            *target = bound;
        } else {
            slots.insert(slot_name, slot_val);
        }

        proposal
            .missing_slots
            .retain(|missing| missing != &slot_key);
        state.proposal_choices.retain(|choice| {
            choice
                .payload
                .split_once('=')
                .is_some_and(|(slot, _)| proposal.missing_slots.iter().any(|m| m == slot))
        });

        if proposal.missing_slots.is_empty() {
            self.preview_write(proposal.calls, door, state, tz, on_event)
        } else {
            proposal.ready = false;
            proposal.fields = build_proposal_fields(&proposal.calls, None, state, &self.catalog);
            let next_question = proposal
                .missing_slots
                .first()
                .and_then(|slot| {
                    let (idx_s, name) = slot.split_once(':')?;
                    let idx = idx_s.parse::<usize>().ok()?;
                    let kind = proposal
                        .calls
                        .get(idx)?
                        .op
                        .split('.')
                        .next()
                        .unwrap_or_default();
                    let base = name.split_once('[').map_or(name, |(n, _)| n);
                    Some(slot_prompt(kind, base).to_owned())
                })
                .unwrap_or_else(|| "A few details are needed to continue.".to_owned());
            on_event(TurnEvent::Pending(proposal.clone()));
            state.pending_proposal = Some(proposal.clone());
            TurnOutcome::Answered {
                text: next_question,
                cards: Vec::new(),
                chips: state.proposal_choices.clone(),
                guide: None,
                pending: Some(Box::new(proposal)),
            }
        }
    }

    /// Commits the currently parked ready [`Proposal`] and promotes committed rows to `[LAST_COMMITTED]`.
    ///
    /// # Errors
    /// Returns an error if no ready proposal is pending or the vault commit fails.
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
        if !proposal.ready {
            return Err("proposal is missing required fields".to_owned());
        }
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

    // Single unescape-before-parse site enforced by `tests/suite/unescape_guard.rs`.
    fn parse_generation(generated: GenerateOutput) -> Result<(ParsedTurn, Option<f32>), String> {
        let unescaped = escape::unescape(&generated.text);
        parse_ir(&unescaped).map(|parsed| (parsed, generated.decision_prob))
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
        vision: Option<VisionInput>,
        cancel: CancelFlag,
        guard_status: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        match parsed.ir {
            IntentIr::Do(mut calls) => {
                if calls.iter().any(|c| c.op == "touch.log") && is_external_send_request(user_text)
                {
                    *guard_status = Some("external_send_boundary".to_owned());
                    return Ok(TurnOutcome::Answered {
                        text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }
                if let Some(prompt) =
                    ungrounded_destructive_singleton_prompt(&calls, user_text, grounded, state)
                {
                    *guard_status = Some("ungrounded_destructive_singleton".to_owned());
                    return Ok(TurnOutcome::Answered {
                        text: prompt,
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }
                if let Some(pending) = &state.pending_proposal
                    && calls.len() == 1
                    && pending.calls.len() == 1
                    && calls[0].op == pending.calls[0].op
                {
                    for (k, v) in &pending.calls[0].slots {
                        calls[0].slots.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                complete_event_interval_ends(&mut calls, grounded);
                let expanded = match self
                    .expand_nested_finds(calls, user_text, grounded, door, state, tz)
                {
                    Ok(NestedFindOutcome::Expanded(expanded)) => expanded,
                    Ok(NestedFindOutcome::NothingFound) => {
                        *guard_status = Some("nested_find_empty".to_owned());
                        return Ok(TurnOutcome::Answered {
                            text: NOTHING_FOUND.to_owned(),
                            cards: Vec::new(),
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        });
                    }
                    Ok(NestedFindOutcome::NeedTarget(prompt)) => {
                        *guard_status = Some("nested_find_need_target".to_owned());
                        return Ok(TurnOutcome::Answered {
                            text: prompt,
                            cards: Vec::new(),
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        });
                    }
                    Ok(NestedFindOutcome::Ambiguous {
                        calls: amb_calls,
                        group,
                    }) => {
                        let mut aug_grounded = grounded.clone();
                        aug_grounded.ambiguous.push(group);
                        if let ResolvedWrite::Incomplete {
                            proposal,
                            chips,
                            question,
                        } = resolve_partial_ir(&amb_calls, &aug_grounded, state, &self.catalog)
                        {
                            *guard_status = Some("choice_clarify".to_owned());
                            state.pending_proposal = Some((*proposal).clone());
                            state.proposal_choices.clone_from(&chips);
                            on_event(TurnEvent::Pending((*proposal).clone()));
                            return Ok(TurnOutcome::Answered {
                                text: question,
                                cards: Vec::new(),
                                chips,
                                guide: None,
                                pending: Some(proposal),
                            });
                        }
                        amb_calls
                    }
                    Err(detail) => {
                        *guard_status = Some("nested_find_failed".to_owned());
                        return Ok(TurnOutcome::Refused {
                            reason: "query_failed".to_owned(),
                            detail,
                        });
                    }
                };
                let (expanded, effective_grounded) =
                    match promote_ambiguous_write_target(&expanded, grounded, user_text) {
                        Some((amb_calls, group)) => {
                            let mut aug = grounded.clone();
                            aug.ambiguous.push(group);
                            (amb_calls, aug)
                        }
                        None => (expanded, grounded.clone()),
                    };
                match resolve_partial_ir(&expanded, &effective_grounded, state, &self.catalog) {
                    ResolvedWrite::Incomplete {
                        proposal,
                        chips,
                        question,
                    } => {
                        *guard_status = Some("choice_clarify".to_owned());
                        state.pending_proposal = Some((*proposal).clone());
                        state.proposal_choices.clone_from(&chips);
                        on_event(TurnEvent::Pending((*proposal).clone()));
                        Ok(TurnOutcome::Answered {
                            text: question,
                            cards: Vec::new(),
                            chips,
                            guide: None,
                            pending: Some(proposal),
                        })
                    }
                    ResolvedWrite::Complete { calls: resolved } => {
                        if let Some((question, chips)) =
                            duplicate_title_create_clarify(&resolved, &effective_grounded)
                        {
                            *guard_status = Some("duplicate_title_clarify".to_owned());
                            state.proposal_choices.clone_from(&chips);
                            return Ok(TurnOutcome::Answered {
                                text: question,
                                cards: Vec::new(),
                                chips,
                                guide: None,
                                pending: None,
                            });
                        }
                        let outcome = self.preview_write(resolved, door, state, tz, on_event);
                        if matches!(
                            &outcome,
                            TurnOutcome::Answered { pending: None, .. }
                                | TurnOutcome::Refused { .. }
                        ) {
                            *guard_status = Some("savepoint_rejected".to_owned());
                        }
                        Ok(outcome)
                    }
                }
            }
            IntentIr::Find(mut query) => {
                let avail_target = availability_target(&query, grounded);
                apply_upcoming_event_sort(&mut query, user_text);
                count_overdue_as_due(&mut query, grounded);
                substitute_query_handles(&mut query, grounded, state);
                if let Err(err) = crate::check::check_query_coherence(&query)
                    .and_then(|()| crate::check::check_query_against_catalog(&query, &self.catalog))
                {
                    *guard_status = Some("query_rejected".to_owned());
                    return Ok(TurnOutcome::Answered {
                        text: err.member_message(),
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }
                if query.kind == "task"
                    && is_whats_on_my_plate(user_text)
                    && let Some(today) = grounded
                        .values
                        .iter()
                        .find(|v| v.kind == ValueKind::Date && v.raw.eq_ignore_ascii_case("today"))
                        .map(|v| v.normalized.clone())
                        .or_else(|| {
                            query.filters.get("due_before").and_then(|v| match v {
                                SlotValue::Text(s) => centraid_domain::civil::shift_day(s, -1),
                                _ => None,
                            })
                        })
                {
                    let tasks_res = door.execute_scoped_query(&query, state, tz);
                    let events_q = QueryCall {
                        kind: "event".to_owned(),
                        within: None,
                        exclude: Vec::new(),
                        filters: BTreeMap::from([("start".to_owned(), SlotValue::Text(today))]),
                        aggregate: None,
                        page: None,
                    };
                    let events_res = door.execute_scoped_query(&events_q, state, tz);
                    if let (Ok(tr), Ok(er)) = (tasks_res, events_res) {
                        let n_events = er.working_set.total_count;
                        let n_tasks = tr.working_set.total_count;
                        let mut combined_cards = Vec::new();
                        for c in er.cards.into_iter().chain(tr.cards.into_iter()) {
                            if combined_cards.len() < CARD_CAP {
                                combined_cards.push(c);
                            }
                        }
                        state.register_working_set(tr.working_set);
                        if !combined_cards.is_empty() {
                            on_event(TurnEvent::Cards(combined_cards.clone()));
                        }
                        let ev_word = kind_label("event", n_events);
                        let task_word = kind_label("task", n_tasks);
                        let text = if n_events == 0 && n_tasks == 0 {
                            "Nothing is scheduled or due today.".to_owned()
                        } else {
                            let preview: Vec<String> =
                                combined_cards.iter().take(4).map(summarize_card).collect();
                            format!(
                                "Today: {n_events} {ev_word} and {n_tasks} {task_word} due: {}.",
                                preview.join(", ")
                            )
                        };
                        state.last_query = Some(snapshot_query(&query, &query.kind, None, None));
                        return Ok(TurnOutcome::Answered {
                            text,
                            cards: combined_cards,
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        });
                    }
                }
                if matches!(query.kind.as_str(), "document" | "note")
                    && let Some(SlotValue::Text(record_id)) = query.filters.get("id").cloned()
                {
                    let explicit_q = query
                        .filters
                        .get("query")
                        .or_else(|| query.filters.get("text"))
                        .and_then(|v| match v {
                            SlotValue::Text(s) => Some(s.as_str()),
                            _ => None,
                        });
                    let question = explicit_q.unwrap_or(user_text);
                    let mut cards = Vec::new();
                    if let Some(text) =
                        record_answer(&query.kind, &record_id, door, question, || {
                            cards = door
                                .execute_query(&query, tz)
                                .map(|r| r.cards)
                                .unwrap_or_default();
                            cards.first().map(|c| c.title.clone()).unwrap_or_default()
                        })
                    {
                        state.last_reply = Some(text.clone());
                        if let Some(card) = cards.first() {
                            state.push_salient(EntityHandle {
                                handle: String::new(),
                                kind: query.kind.clone(),
                                entity_id: card.id.clone(),
                                title: card.title.clone(),
                                exact: true,
                                deleted: false,
                                last_committed: false,
                            });
                        }
                        return Ok(TurnOutcome::Answered {
                            text,
                            cards,
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        });
                    }
                }
                let mut outcome = self.run_query(&query, door, state, tz, on_event);
                if let Some(target_wall) = avail_target
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                    && let Some(verdict) = format_availability_verdict(&target_wall, cards, tz)
                {
                    *text = verdict;
                }
                if matches!(&outcome, TurnOutcome::Answered { .. }) {
                    state.last_query = Some(snapshot_query(&query, &query.kind, None, None));
                }
                Ok(outcome)
            }
            IntentIr::More { set } => {
                let mut filters = BTreeMap::new();
                filters.insert("dir".to_owned(), SlotValue::Enum("next".to_owned()));
                let query = QueryCall {
                    kind: "page".to_owned(),
                    within: Some(set),
                    exclude: Vec::new(),
                    filters,
                    aggregate: None,
                    page: Some(CARD_CAP as u32),
                };
                Ok(self.run_query(&query, door, state, tz, on_event))
            }
            IntentIr::Calc(calc) => {
                let is_count = calc.op == crate::ir::CalcOp::Count;
                let op_str = calc.op.as_str().to_owned();
                let field_str = calc.field.clone();
                let mut calc_snapshot_query: Option<QueryCall> = None;
                let mut source_kind = String::new();
                let set_handle = match calc.source {
                    CalcSource::Set(h) => {
                        if let Some(ws) = state.working_set(&h.as_str()) {
                            source_kind.clone_from(&ws.kind);
                            if let Some(prev) = &state.last_query
                                && prev.kind == ws.kind
                            {
                                calc_snapshot_query = Some(QueryCall {
                                    kind: prev.kind.clone(),
                                    within: None,
                                    exclude: Vec::new(),
                                    filters: prev
                                        .filters
                                        .iter()
                                        .map(|(k, v)| (k.clone(), SlotValue::Text(v.clone())))
                                        .collect(),
                                    aggregate: None,
                                    page: None,
                                });
                            }
                        }
                        h
                    }
                    CalcSource::Find(mut inner) => {
                        source_kind.clone_from(&inner.kind);
                        count_overdue_as_due(&mut inner, grounded);
                        substitute_query_handles(&mut inner, grounded, state);
                        if let Err(err) =
                            crate::check::check_query_coherence(&inner).and_then(|()| {
                                crate::check::check_query_against_catalog(&inner, &self.catalog)
                            })
                        {
                            return Ok(TurnOutcome::Answered {
                                text: err.member_message(),
                                cards: Vec::new(),
                                chips: Vec::new(),
                                guide: None,
                                pending: None,
                            });
                        }
                        calc_snapshot_query = Some(inner.clone());
                        match door.execute_scoped_query(&inner, state, tz) {
                            Ok(res) => {
                                if res.working_set.total_count == 0
                                    && let Some(summary) = res.summary
                                {
                                    return Ok(TurnOutcome::Answered {
                                        text: summary,
                                        cards: Vec::new(),
                                        chips: Vec::new(),
                                        guide: None,
                                        pending: None,
                                    });
                                }
                                let handle = state.register_working_set(res.working_set);
                                Handle::Set(handle)
                            }
                            Err(detail) => {
                                return Ok(TurnOutcome::Refused {
                                    reason: "query_failed".to_owned(),
                                    detail,
                                });
                            }
                        }
                    }
                };
                if is_count
                    && source_kind == "daily_figure"
                    && !is_daily_figure_count_question(user_text)
                    && let Ok(sum_json) = serde_json::to_string(&QueryCall {
                        kind: "aggregate".to_owned(),
                        within: Some(set_handle.clone()),
                        exclude: Vec::new(),
                        filters: BTreeMap::from([(
                            "field".to_owned(),
                            SlotValue::Enum("value".to_owned()),
                        )]),
                        aggregate: Some("sum".to_owned()),
                        page: None,
                    })
                    && let Ok(count_json) = serde_json::to_string(&QueryCall {
                        kind: "aggregate".to_owned(),
                        within: Some(set_handle.clone()),
                        exclude: Vec::new(),
                        filters: BTreeMap::new(),
                        aggregate: Some("count".to_owned()),
                        page: None,
                    })
                {
                    let chips = vec![
                        Chip {
                            id: "calc_sum".to_owned(),
                            label: "Sum total".to_owned(),
                            kind: ChipKind::ResolveSlot,
                            payload: format!("run_query={sum_json}"),
                        },
                        Chip {
                            id: "calc_count".to_owned(),
                            label: "Count days".to_owned(),
                            kind: ChipKind::ResolveSlot,
                            payload: format!("run_query={count_json}"),
                        },
                    ];
                    state.proposal_choices.clone_from(&chips);
                    return Ok(TurnOutcome::Answered {
                        text: "Do you want the total or how many days have recorded entries?"
                            .to_owned(),
                        cards: Vec::new(),
                        chips,
                        guide: None,
                        pending: None,
                    });
                }
                let mut filters = BTreeMap::new();
                if let Some(field) = calc.field {
                    filters.insert("field".to_owned(), SlotValue::Enum(field));
                }
                let query = QueryCall {
                    kind: "aggregate".to_owned(),
                    within: Some(set_handle.clone()),
                    exclude: Vec::new(),
                    filters,
                    aggregate: Some(calc.op.as_str().to_owned()),
                    page: None,
                };
                let outcome = self.run_query(&query, door, state, tz, on_event);
                if !is_count
                    && matches!(
                        &outcome,
                        TurnOutcome::Refused { reason, .. } if reason == "query_failed"
                    )
                {
                    if matches!(source_kind.as_str(), "note" | "document") {
                        let chat_call = crate::ir::ChatCall {
                            source: Some(crate::ir::ChatSource::Handle(set_handle)),
                        };
                        return self.run_chat(
                            &chat_call,
                            grounded,
                            model,
                            door,
                            state,
                            user_text,
                            &grounded.ocr_lines,
                            tz,
                            vision,
                            cancel,
                            on_event,
                        );
                    }
                    let cards = door
                        .grounded_cards(&set_handle, state, tz)
                        .unwrap_or_default();
                    let text = if cards.is_empty() {
                        NOTHING_FOUND.to_owned()
                    } else {
                        "I couldn't compute a total for those records. Here is what matched:"
                            .to_owned()
                    };
                    return Ok(TurnOutcome::Answered {
                        text,
                        cards,
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }
                if matches!(&outcome, TurnOutcome::Answered { .. })
                    && let Some(src_q) = calc_snapshot_query
                {
                    state.last_query =
                        Some(snapshot_query(&src_q, &src_q.kind, Some(op_str), field_str));
                }
                Ok(outcome)
            }
            IntentIr::Math(math) => {
                let mut env = BTreeMap::new();
                for gv in &grounded.values {
                    let is_percent = gv.raw.trim().ends_with('%') || gv.normalized.contains('%');
                    let (num_part, currency) = match gv.kind {
                        ValueKind::Money => {
                            let mut parts = gv.normalized.split_whitespace();
                            let num = parts.next().unwrap_or(&gv.normalized);
                            let cur = parts.next().map(str::to_owned);
                            (num, cur)
                        }
                        ValueKind::Number => {
                            let num = gv
                                .normalized
                                .split_whitespace()
                                .next()
                                .unwrap_or(&gv.normalized);
                            (num, None)
                        }
                        _ => continue,
                    };
                    if let Some(value) = crate::math::Decimal::parse(num_part) {
                        env.insert(
                            gv.handle.clone(),
                            crate::math::MathOperand {
                                value,
                                is_percent,
                                currency,
                            },
                        );
                    }
                }
                let text = match crate::math::eval_math(&math.expr, &env) {
                    Ok(res) => res.formatted,
                    Err(detail) => crate::check::CheckError::MathError { detail }.member_message(),
                };
                state.last_reply = Some(text.clone());
                Ok(TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                })
            }
            IntentIr::Open(open) => {
                let Some(known) = self.catalog.guide(&open.id) else {
                    return Ok(TurnOutcome::Refused {
                        reason: "unknown_guide".to_owned(),
                        detail: "That screen is unavailable.".to_owned(),
                    });
                };
                if open.id.starts_with("locker") {
                    return Ok(self.locker_wall_outcome());
                }
                let title = known.title.clone();
                let guide = Guide {
                    id: known.id.clone(),
                    title: title.clone(),
                    route: known.route.clone(),
                };
                let chip = Chip {
                    id: format!("open_{}", guide.id),
                    label: title.clone(),
                    kind: ChipKind::OpenRoute,
                    payload: guide.route.clone(),
                };
                Ok(TurnOutcome::Answered {
                    text: format!("Open {title} to continue."),
                    cards: Vec::new(),
                    chips: vec![chip],
                    guide: Some(guide),
                    pending: None,
                })
            }
            IntentIr::Undo => {
                if state.last_undo_calls.is_empty() {
                    return Ok(TurnOutcome::Refused {
                        reason: "undo_unavailable".to_owned(),
                        detail: "There is no change to undo.".to_owned(),
                    });
                }
                Ok(self.preview_write(state.last_undo_calls.clone(), door, state, tz, on_event))
            }
            IntentIr::Cancel => {
                if !state.retract_pending() {
                    return Ok(TurnOutcome::Refused {
                        reason: "no_pending_change".to_owned(),
                        detail: "There is no change to cancel.".to_owned(),
                    });
                }
                Ok(TurnOutcome::Answered {
                    text: "Cancelled the pending change.".to_owned(),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                })
            }
            IntentIr::Chat(chat_call) => {
                if chat_call.source.is_none() {
                    state.focus_entity = None;
                }
                self.run_chat(
                    &chat_call,
                    grounded,
                    model,
                    door,
                    state,
                    user_text,
                    &grounded.ocr_lines,
                    tz,
                    vision,
                    cancel,
                    on_event,
                )
            }
        }
    }

    fn expand_nested_finds(
        &self,
        calls: Vec<ActCall>,
        user_text: &str,
        grounded: &GroundedTurn,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
    ) -> Result<NestedFindOutcome, String> {
        let plural_or_bulk = has_plural_or_bulk_intent(user_text);
        let mut out = Vec::with_capacity(calls.len());
        let mut iter = calls.into_iter();
        while let Some(mut call) = iter.next() {
            let is_destructive = self.catalog.action(&call.op).is_some_and(|a| a.destructive)
                || matches!(
                    call.op.as_str(),
                    "entity.trash" | "task.cancel" | "event.cancel"
                )
                || call.op.ends_with(".delete")
                || call.op.ends_with(".remove");
            let mut replacements = Vec::new();
            let mut ambiguous_hit: Option<(String, crate::ground::AmbiguousGroup)> = None;
            for (key, val) in &call.slots {
                if let SlotValue::Find(inner) = val {
                    if inner.filters.len() == 1
                        && let Some(SlotValue::Handle(which @ Handle::Ambiguous(_))) =
                            inner.filters.get("id")
                    {
                        replacements.push((key.clone(), SlotValue::Handle(which.clone())));
                        continue;
                    }
                    let scope = if is_destructive {
                        destructive_scope(user_text, &inner.kind)
                    } else if plural_or_bulk {
                        TargetScope::Plural
                    } else {
                        TargetScope::Single
                    };
                    let untargeted = inner.filters.is_empty()
                        || (inner.filters.len() == 1
                            && inner.filters.contains_key("status")
                            && is_pronoun_only_delete(user_text));
                    if is_destructive
                        && untargeted
                        && inner.within.is_none()
                        && scope != TargetScope::All
                    {
                        return Ok(NestedFindOutcome::NeedTarget(
                            "Which item would you like to remove?".to_owned(),
                        ));
                    }
                    let mut query = (**inner).clone();
                    substitute_query_handles(&mut query, grounded, state);
                    let result = door.execute_scoped_query(&query, state, tz)?;
                    if result.working_set.total_count == 0 || result.cards.is_empty() {
                        return Ok(NestedFindOutcome::NothingFound);
                    }
                    if (result.cards.len() > 1 || result.working_set.total_count > 1)
                        && scope == TargetScope::Single
                    {
                        let candidates: Vec<EntityHandle> = result
                            .cards
                            .iter()
                            .take(CARD_CAP)
                            .enumerate()
                            .map(|(idx, card)| EntityHandle {
                                handle: format!("@e{}", idx + 1),
                                kind: card.entity.clone(),
                                entity_id: card.id.clone(),
                                title: card.title.clone(),
                                exact: false,
                                last_committed: false,
                                deleted: false,
                            })
                            .collect();
                        ambiguous_hit = Some((
                            key.clone(),
                            crate::ground::AmbiguousGroup {
                                handle: "@?0".to_owned(),
                                surface: surface_from_query(&query),
                                candidates,
                            },
                        ));
                        break;
                    }
                    state.register_working_set(result.working_set);
                    let bound = if result.cards.len() == 1 {
                        SlotValue::Handle(Handle::Entity(result.cards[0].id.clone()))
                    } else {
                        SlotValue::HandleList(
                            result
                                .cards
                                .iter()
                                .map(|c| Handle::Entity(c.id.clone()))
                                .collect(),
                        )
                    };
                    replacements.push((key.clone(), bound));
                }
            }
            for (key, bound) in replacements {
                call.slots.insert(key, bound);
            }
            if let Some((amb_key, group)) = ambiguous_hit {
                call.slots.insert(
                    amb_key,
                    SlotValue::Handle(Handle::Ambiguous("@?0".to_owned())),
                );
                out.push(call);
                out.extend(iter);
                return Ok(NestedFindOutcome::Ambiguous { calls: out, group });
            }
            out.push(call);
        }
        Ok(NestedFindOutcome::Expanded(out))
    }

    fn preview_write(
        &self,
        calls: Vec<ActCall>,
        door: &dyn VaultDoor,
        state: &mut SessionState,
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
                let mut proposal = preview.proposal;
                proposal.ready = true;
                proposal.missing_slots.clear();
                if proposal.op.is_empty()
                    && let Some(first) = proposal.calls.first()
                {
                    proposal.op.clone_from(&first.op);
                }
                if proposal.fields.is_empty() {
                    proposal.fields =
                        build_proposal_fields(&proposal.calls, None, state, &self.catalog);
                }
                if proposal.editor_route.is_none() {
                    proposal.editor_route = editor_route_for_op(&proposal.op, &self.catalog);
                }
                if proposal.summary_lines.is_empty() {
                    proposal.summary_lines = preview.summary_lines;
                }
                state.proposal_choices.clear();
                state.pending_proposal = Some(proposal.clone());
                on_event(TurnEvent::Pending(proposal.clone()));
                TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: Some(Box::new(proposal)),
                }
            }
            Err(err) => {
                if trace_enabled() {
                    eprintln!("ASSIST_TRACE_SAVEPOINT_ERROR {err:?}");
                }
                TurnOutcome::Answered {
                    text: err.member_message(),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
        }
    }

    fn run_query(
        &self,
        query: &QueryCall,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let effective_kind = if matches!(query.kind.as_str(), "aggregate" | "page") {
            query
                .within
                .as_ref()
                .and_then(|h| state.working_set(&h.as_str()))
                .map_or(query.kind.as_str(), |ws| ws.kind.as_str())
        } else {
            query.kind.as_str()
        };
        let app = self
            .catalog
            .read(effective_kind)
            .map_or_else(|| "vault".to_owned(), |r| r.app.clone());
        on_event(TurnEvent::Activity {
            app,
            op: query.kind.clone(),
        });
        match door.execute_scoped_query(query, state, tz) {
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
                if query.kind != "aggregate" {
                    state.focus_entity = if total == 1 && result.cards.len() == 1 {
                        visible
                            .first()
                            .filter(|e| e.kind != "daily_figure" && !e.title.trim().is_empty())
                            .cloned()
                    } else {
                        None
                    };
                }
                state.visible_ids = visible.iter().map(|ent| ent.entity_id.clone()).collect();
                if !visible.is_empty() {
                    state.set_visible_entities(visible);
                }
                if !result.cards.is_empty() {
                    on_event(TurnEvent::Cards(result.cards.clone()));
                }
                let mut chips = Vec::new();
                if result.has_more
                    && let Some(set) = state.working_set(&set_handle)
                {
                    let next = result.next_page_count.or_else(|| {
                        (query.kind != "page").then(|| {
                            total
                                .saturating_sub(result.cards.len() as u64)
                                .min(CARD_CAP as u64) as usize
                        })
                    });
                    let label = match next {
                        Some(1) => "Show 1 more result".to_owned(),
                        Some(n) if n > 0 => format!("Show {n} more results"),
                        _ => "Show more".to_owned(),
                    };
                    chips.push(Chip {
                        id: page_chip_id(set),
                        label,
                        kind: ChipKind::ShowMore,
                        payload: set_handle,
                    });
                }
                let text = result.summary.unwrap_or_else(|| {
                    if total == 0 {
                        format_empty_query_summary(query, &kind, door)
                    } else {
                        format_query_summary(query, &kind, total, &result.cards)
                    }
                });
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

    #[allow(clippy::too_many_arguments)]
    fn run_chat(
        &self,
        chat_call: &crate::ir::ChatCall,
        grounded: &GroundedTurn,
        model: &dyn Model,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        user_text: &str,
        ocr: &[String],
        tz: &str,
        vision: Option<VisionInput>,
        cancel: CancelFlag,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        const GROUNDED_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. Answer the member concisely using only the supplied vault records or image. Include concrete details such as times, end times, locations, numbers, and unchecked items when present, and never invent extra lists or facts not in the records. If a percentage or rate is given without a base amount in the records, say the base amount is missing and ask for it instead of assuming a number. For availability or schedule questions, check start and end times carefully for overlaps and cite any conflicting events. If a requested detail is not in the supplied facts, say so briefly. Use plain text without LaTeX markup.\n<|im_end|>\n";
        const GROUNDED_COMPOSE_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. Draft the requested message directly and ready to use, grounding any dates, times, names, or facts in the supplied vault records. Never ask the member to write the message themselves, never claim you saved or sent it, and answer concisely with no preamble unless asked.\n<|im_end|>\n";
        const COMPOSE_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. When the member asks you to draft, compose, rewrite, or translate text, produce the requested text directly and ready to use. Never ask the member to write or supply the message themselves, never claim you saved or sent it, and answer concisely with no preamble unless asked.\n<|im_end|>\n";
        const OPEN_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist, a helpful, concise on-device assistant. Answer general questions, explain concepts, tell stories or harmless jokes, translate text, or draft messages directly and naturally. When asked what you can help with, give one brief, non-repetitive list of your on-device vault apps (Calendar, Reminders, Notes, Documents, People, Photos, Money, and Health) and note that you work offline without sending external messages or uploading files. You have no live internet access for current weather, news, or prices, so never invent live forecasts or ask for dates or locations to look them up.\n<|im_end|>\n";
        if chat_call.source.is_none()
            && vision.is_none()
            && ocr.is_empty()
            && !is_compose_request(user_text)
            && is_external_send_request(user_text)
        {
            return Ok(TurnOutcome::Answered {
                text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }
        if chat_call.source.is_none()
            && vision.is_none()
            && ocr.is_empty()
            && is_capability_question(user_text)
        {
            let text = capability_summary(&self.catalog);
            on_event(TurnEvent::Token(text.clone()));
            return Ok(TurnOutcome::Answered {
                text,
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }
        if chat_call.source.is_none()
            && vision.is_none()
            && ocr.is_empty()
            && !is_compose_request(user_text)
            && is_personal_vault_question(user_text)
        {
            if let Some(ent) = preferred_grounded_record_for_question(grounded, user_text) {
                let mut cards = door
                    .grounded_cards(&Handle::Entity(ent.handle.clone()), state, tz)
                    .unwrap_or_default();
                if let Some(text) =
                    record_answer(&ent.kind, &ent.entity_id, door, user_text, || {
                        ent.title.clone()
                    })
                {
                    if cards.is_empty() {
                        cards.push(Card::new(
                            self.catalog
                                .read(&ent.kind)
                                .map_or("vault", |r| r.app.as_str()),
                            &ent.kind,
                            &ent.entity_id,
                            &ent.title,
                        ));
                    }
                    on_event(TurnEvent::Token(text.clone()));
                    on_event(TurnEvent::Cards(cards.clone()));
                    return Ok(TurnOutcome::Answered {
                        text,
                        cards,
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }
                if !cards.is_empty() {
                    let text = deterministic_cards_summary(&cards);
                    on_event(TurnEvent::Token(text.clone()));
                    on_event(TurnEvent::Cards(cards.clone()));
                    return Ok(TurnOutcome::Answered {
                        text,
                        cards,
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }
            }
            let text = "I couldn't find a matching record in your vault for that.".to_owned();
            on_event(TurnEvent::Token(text.clone()));
            return Ok(TurnOutcome::Answered {
                text,
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }
        let mut dynamic = String::new();
        for turn in &state.recent_turns {
            dynamic.push_str("<|im_start|>user\n");
            dynamic.push_str(&escape::vault_text(&turn.user));
            dynamic.push_str("<|im_end|>\n<|im_start|>assistant\n");
            dynamic.push_str(&escape::vault_text(&turn.assistant));
            dynamic.push_str("<|im_end|>\n");
        }
        dynamic.push_str("<|im_start|>user\n");
        let has_vision = vision.is_some();
        if has_vision {
            dynamic.push_str("<__media__>\n");
        }
        if !ocr.is_empty() {
            dynamic.push_str("Recognized text:\n");
            for line in ocr {
                dynamic.push_str(&escape::vault_text(line));
                dynamic.push('\n');
            }
        }
        let mut executed_find: Option<QueryCall> = None;
        let context_cards: Option<(Option<u64>, Vec<Card>)> = match &chat_call.source {
            Some(ChatSource::Handle(ctx)) => {
                let rows = match door.grounded_cards(ctx, state, tz) {
                    Ok(rows) => rows,
                    Err(detail) => {
                        return Ok(TurnOutcome::Refused {
                            reason: "context_unavailable".to_owned(),
                            detail,
                        });
                    }
                };
                let total = match ctx {
                    Handle::Set(h) => state.working_set(h).map(|s| s.total_count),
                    _ => None,
                };
                Some((total, rows))
            }
            Some(ChatSource::Find(inner)) => {
                let mut query = inner.clone();
                count_overdue_as_due(&mut query, grounded);
                substitute_query_handles(&mut query, grounded, state);
                executed_find = Some(query.clone());
                match door.execute_scoped_query(&query, state, tz) {
                    Ok(res) => {
                        let total = res.working_set.total_count;
                        state.register_working_set(res.working_set);
                        Some((Some(total), res.cards))
                    }
                    Err(detail) => {
                        return Ok(TurnOutcome::Refused {
                            reason: "context_unavailable".to_owned(),
                            detail,
                        });
                    }
                }
            }
            None => None,
        };

        if let Some(ref q) = executed_find
            && !q.filters.contains_key("query")
            && !q.filters.contains_key("id")
            && is_personal_vault_question(user_text)
            && let Some(ent) = preferred_grounded_record_for_question(grounded, user_text)
            && ent.kind != q.kind
            && let Some(text) = record_answer(&ent.kind, &ent.entity_id, door, user_text, || {
                ent.title.clone()
            })
        {
            let cards = door
                .grounded_cards(&Handle::Entity(ent.handle.clone()), state, tz)
                .unwrap_or_default();
            on_event(TurnEvent::Token(text.clone()));
            if !cards.is_empty() {
                on_event(TurnEvent::Cards(cards.clone()));
            }
            return Ok(TurnOutcome::Answered {
                text,
                cards,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }

        if let Some((Some(0), ref rows)) = context_cards
            && rows.is_empty()
            && !has_vision
            && ocr.is_empty()
        {
            let reply = if let Some(q) = executed_find.as_ref() {
                format_scoped_empty_message(q, &q.kind, None)
            } else {
                NOTHING_FOUND.to_owned()
            };
            on_event(TurnEvent::Token(reply.clone()));
            return Ok(TurnOutcome::Answered {
                text: reply,
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }

        if !has_vision
            && ocr.is_empty()
            && !is_compose_request(user_text)
            && let Some((_, rows)) = context_cards.as_ref()
            && let [card] = rows.as_slice()
            && let Some(reply) = record_answer(&card.entity, &card.id, door, user_text, || {
                card.title.clone()
            })
        {
            on_event(TurnEvent::Token(reply.clone()));
            on_event(TurnEvent::Cards(rows.clone()));
            return Ok(TurnOutcome::Answered {
                text: reply,
                cards: rows.clone(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }

        let mut source_cards = Vec::new();
        let has_context_cards = if let Some((total, rows)) = context_cards {
            if let Some(count) = total {
                dynamic.push_str(&format!(
                    "Matching rows: {count}. Showing up to {CARD_CAP}.\n"
                ));
            }
            let bounded_rows: Vec<&Card> = rows.iter().take(CARD_CAP).collect();
            let single_full = bounded_rows.len() == 1 && !has_vision;
            for card in &bounded_rows {
                if matches!(card.entity.as_str(), "locker" | "locker_item") || card.app == "locker"
                {
                    return Ok(self.locker_wall_outcome());
                }
                if single_full
                    && let Some(full) = door.full_record_text(&card.entity, &card.id)
                    && !full.trim().is_empty()
                {
                    if !card.title.is_empty() && !full.trim_start().starts_with(card.title.as_str())
                    {
                        dynamic.push_str(&escape::vault_text(&card.title));
                        dynamic.push('\n');
                    }
                    let bounded: String = full.chars().take(3_000).collect();
                    dynamic.push_str(&escape::vault_text(&bounded));
                    for extra in [&card.meta, &card.qualifier] {
                        if !extra.is_empty() && !full.contains(extra.as_str()) {
                            dynamic.push(' ');
                            dynamic.push_str(&escape::vault_text(extra));
                        }
                    }
                    dynamic.push('\n');
                } else {
                    for field in [&card.title, &card.subtitle, &card.meta, &card.qualifier] {
                        if !field.is_empty() {
                            let bounded: String = field.chars().take(400).collect();
                            dynamic.push_str(&escape::vault_text(&bounded));
                            dynamic.push(' ');
                        }
                    }
                    dynamic.push('\n');
                }
                source_cards.push((*card).clone());
            }
            true
        } else {
            false
        };
        dynamic.push_str(&escape::vault_text(user_text));
        dynamic.push_str(crate::state::ASSISTANT_START);

        let prefix = if has_context_cards && is_compose_request(user_text) {
            GROUNDED_COMPOSE_PREFIX
        } else if has_context_cards || has_vision || !ocr.is_empty() {
            GROUNDED_CHAT_PREFIX
        } else if is_compose_request(user_text) {
            COMPOSE_CHAT_PREFIX
        } else {
            OPEN_CHAT_PREFIX
        };
        let max_tokens = if has_context_cards || has_vision || !ocr.is_empty() {
            256
        } else {
            512
        };

        let check_hallucination =
            has_context_cards && !has_vision && ocr.is_empty() && !is_compose_request(user_text);
        let req = GenerateRequest {
            static_prefix: prefix.to_owned(),
            dynamic_prompt: dynamic.clone(),
            gbnf_grammar: None,
            lora_mode: LoraMode::Off,
            kv_cartridge: model.cartridge_key(prefix, LoraMode::Off),
            vision,
            max_tokens,
            stop: vec!["<|im_end|>".to_owned()],
            cancel,
        };
        let out = model.generate(&req, &mut |tok| {
            if !check_hallucination {
                on_event(TurnEvent::Token(tok.to_owned()));
            }
        })?;
        let mut reply = if has_context_cards {
            strip_latex_delimiters(out.text.trim())
        } else {
            out.text.trim().to_owned()
        };
        if check_hallucination {
            if chat_reply_hallucinates(&reply, &dynamic, user_text) {
                reply = deterministic_cards_summary(&source_cards);
            }
            on_event(TurnEvent::Token(reply.clone()));
        }
        if !source_cards.is_empty() {
            on_event(TurnEvent::Cards(source_cards.clone()));
        }
        Ok(TurnOutcome::Answered {
            text: reply,
            cards: source_cards,
            chips: Vec::new(),
            guide: None,
            pending: None,
        })
    }

    fn advance_working_set(
        &self,
        chip: &Chip,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        if state
            .working_set(&chip.payload)
            .is_none_or(|set| page_chip_id(set) != chip.id)
        {
            return TurnOutcome::Refused {
                reason: "stale_chip".to_owned(),
                detail: "This page has already changed.".to_owned(),
            };
        }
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
        let outcome = self.run_query(&query, door, state, tz, on_event);
        if let TurnOutcome::Answered { chips, .. } = &outcome {
            state.active_page = offered_page(chips);
        }
        outcome
    }

    fn locker_wall_outcome(&self) -> TurnOutcome {
        self.locker_guide_outcome("locker.wall")
    }

    fn locker_guide_outcome(&self, guide_id: &str) -> TurnOutcome {
        let is_create = guide_id == "locker.create";
        let guide = self
            .catalog
            .guide(guide_id)
            .map(|g| Guide {
                id: g.id.clone(),
                title: g.title.clone(),
                route: g.route.clone(),
            })
            .unwrap_or_else(|| Guide {
                id: if is_create {
                    "locker.create"
                } else {
                    "locker.wall"
                }
                .to_owned(),
                title: if is_create {
                    "Add to Locker"
                } else {
                    "Open Locker"
                }
                .to_owned(),
                route: if is_create {
                    "@screen.locker.create"
                } else {
                    "@screen.locker"
                }
                .to_owned(),
            });
        let chip_id = if guide.id == "locker.create" {
            "open_locker_create"
        } else {
            "open_locker_wall"
        };
        TurnOutcome::Answered {
            text:
                "Locker secrets stay private on their own screen. Open Locker to view or edit them."
                    .to_owned(),
            cards: Vec::new(),
            chips: vec![Chip {
                id: chip_id.to_owned(),
                label: guide.title.clone(),
                kind: ChipKind::OpenRoute,
                payload: guide.route.clone(),
            }],
            guide: Some(guide),
            pending: None,
        }
    }
}

fn classify_locker_secret_request(user_text: &str) -> Option<&'static str> {
    let mut padded = String::with_capacity(user_text.len() + 2);
    padded.push(' ');
    let mut prev_space = true;
    for ch in user_text.chars() {
        if ch.is_ascii_alphanumeric() {
            padded.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            padded.push(' ');
            prev_space = true;
        }
    }
    if !prev_space {
        padded.push(' ');
    }
    let words = padded.as_str();
    let has = |needle: &str| words.contains(needle);

    let is_explanation = has(" what is a ")
        || has(" what is an ")
        || has(" what s a ")
        || has(" what s an ")
        || has(" explain ")
        || has(" how does ")
        || has(" difference between ")
        || has(" define ")
        || has(" what is locker ")
        || has(" what is the locker ");
    if is_explanation {
        return None;
    }

    let mentions_locker = has(" locker ");
    let has_entity_framing = has(" remind me ")
        || has(" reminder ")
        || has(" reminders ")
        || has(" task ")
        || has(" tasks ")
        || has(" todo ")
        || has(" to do ")
        || has(" note ")
        || has(" notes ")
        || has(" jot down ")
        || has(" document ")
        || has(" doc ")
        || has(" renewal ");
    if has_entity_framing && !mentions_locker {
        return None;
    }

    let has_secret_trigger = mentions_locker
        || has(" password ")
        || has(" passwords ")
        || has(" passcode ")
        || has(" passcodes ")
        || has(" bank login ")
        || has(" my login ")
        || has(" login credentials ")
        || has(" 2fa ")
        || has(" two factor ")
        || has(" totp ")
        || has(" otp ")
        || has(" recovery code ")
        || has(" recovery codes ")
        || has(" backup code ")
        || has(" backup codes ")
        || has(" api key ")
        || has(" secret key ")
        || has(" private key ")
        || has(" ssh key ")
        || has(" seed phrase ")
        || has(" pin code ")
        || has(" atm pin ")
        || has(" cvv ")
        || has(" ssn ")
        || has(" social security number ")
        || has(" master key ");
    if !has_secret_trigger {
        return None;
    }

    let is_create = has(" save ")
        || has(" store ")
        || has(" add ")
        || has(" create ")
        || has(" new password ")
        || has(" new login ");
    if is_create {
        Some("locker.create")
    } else {
        Some("locker.wall")
    }
}

fn is_daily_figure_count_question(user_text: &str) -> bool {
    let lower = user_text.to_ascii_lowercase();
    lower.contains("how many days")
        || lower.contains("how many entries")
        || lower.contains("how many records")
        || lower.contains("how many nights")
        || lower.contains("number of days")
}

fn normalize_spaced_words(text: &str) -> String {
    let mut padded = String::with_capacity(text.len() + 2);
    padded.push(' ');
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            padded.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            padded.push(' ');
            prev_space = true;
        }
    }
    if !prev_space {
        padded.push(' ');
    }
    padded
}

fn is_capability_question(user_text: &str) -> bool {
    let words = normalize_spaced_words(user_text);
    words.contains(" what can you help ")
        || words.contains(" what can you do ")
        || words.contains(" how can you help ")
        || words.contains(" what do you do ")
        || words.contains(" what apps can ")
        || words.contains(" what apps do ")
}

fn capability_summary(catalog: &CatalogManifest) -> String {
    const ORDER: &[(&str, &str)] = &[
        ("calendar", "Calendar"),
        ("reminders", "Reminders"),
        ("notes", "Notes"),
        ("docs", "Documents"),
        ("people", "People"),
        ("photos", "Photos"),
        ("money", "Money"),
        ("health", "Health"),
        ("locker", "Locker"),
    ];
    let mut apps = Vec::new();
    for (id, label) in ORDER {
        if catalog.reads.iter().any(|r| r.app == *id)
            || catalog.actions.iter().any(|a| a.app == *id)
            || catalog.guides.iter().any(|g| g.app == *id)
        {
            apps.push(*label);
        }
    }
    let app_list = if apps.is_empty() {
        "Calendar, Reminders, Notes, Documents, People, Photos, Money, Health, and Locker"
            .to_owned()
    } else if apps.len() == 1 {
        apps[0].to_owned()
    } else {
        let last = apps.pop().unwrap_or_default();
        format!("{}, and {last}", apps.join(", "))
    };
    format!(
        "I work on-device with your vault apps ({app_list}). I work offline, so I can't send external messages, upload files, or search the live web."
    )
}

fn is_personal_vault_question(user_text: &str) -> bool {
    let words = normalize_spaced_words(user_text);
    words.contains(" what do i still need ")
        || words.contains(" do i still need ")
        || words.contains(" what else do i need ")
        || words.contains(" what is left to ")
        || words.contains(" what s left to ")
        || words.contains(" whats left to ")
        || words.contains(" on my packing list ")
        || words.contains(" in my vault ")
}

fn preferred_grounded_record_for_question<'a>(
    grounded: &'a GroundedTurn,
    user_text: &str,
) -> Option<&'a EntityHandle> {
    let u_words: Vec<String> = normalize_spaced_words(user_text)
        .split_whitespace()
        .filter(|w| w.len() >= 4)
        .map(str::to_owned)
        .collect();
    let mut best: Option<(usize, &EntityHandle)> = None;
    for ent in &grounded.entities {
        if !matches!(ent.kind.as_str(), "note" | "document" | "list") {
            continue;
        }
        let t_norm = normalize_spaced_words(&ent.title);
        let t_words: Vec<&str> = t_norm.split_whitespace().collect();
        let score = u_words
            .iter()
            .filter(|uw| {
                let p = &uw[..4];
                t_words.iter().any(|tw| tw.starts_with(p))
            })
            .count();
        if score > 0 && best.is_none_or(|(b, _)| score > b) {
            best = Some((score, ent));
        }
    }
    best.map(|(_, e)| e)
}

fn chat_reply_hallucinates(reply: &str, context: &str, user_text: &str) -> bool {
    let corpus = format!("{context}\n{user_text}");
    let corpus_norm = corpus.replace(',', "").to_ascii_lowercase();
    let reply_lower = reply.to_ascii_lowercase();
    for cur in ["₹", "$", "€", "£", " inr", " usd", " eur", " gbp"] {
        if reply_lower.contains(cur) && !corpus_norm.contains(cur.trim()) {
            return true;
        }
    }
    let reply_norm = reply.replace(',', "");
    let bytes = reply_norm.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit()
                    || (bytes[i] == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()))
            {
                i += 1;
            }
            let num = &reply_norm[start..i];
            if (num.len() >= 2 || num.contains('.')) && !corpus_norm.contains(num) {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn deterministic_cards_summary(cards: &[Card]) -> String {
    if cards.is_empty() {
        return NOTHING_FOUND.to_owned();
    }
    let parts: Vec<String> = cards
        .iter()
        .take(CARD_CAP)
        .filter(|c| !c.title.trim().is_empty())
        .map(|c| {
            let extra = if !c.said.is_empty() {
                c.said.as_str()
            } else {
                c.meta.as_str()
            };
            if extra.is_empty() {
                c.title.clone()
            } else {
                format!("{} ({extra})", c.title)
            }
        })
        .collect();
    if parts.is_empty() {
        format!("Found {} matching records.", cards.len())
    } else {
        format!("Here is what matched: {}.", parts.join("; "))
    }
}

/// What is due today is everything open and due by the end of today, as Reminders counts it. Only
/// a read widens: a change to what is due today never reaches an overdue reminder.
fn count_overdue_as_due(query: &mut QueryCall, grounded: &GroundedTurn) {
    let open = matches!(query.filters.get("status"), Some(SlotValue::Enum(s)) if s == "open");
    if query.kind != "task" || !open || query.filters.contains_key("due_before") {
        return;
    }
    let Some(SlotValue::Handle(Handle::Date(h))) = query.filters.get("due") else {
        return;
    };
    let tomorrow = grounded
        .values
        .iter()
        .find(|v| v.handle == *h && v.raw.eq_ignore_ascii_case("today"))
        .and_then(|v| centraid_domain::civil::shift_day(&v.normalized, 1));
    if let Some(tomorrow) = tomorrow {
        query.filters.remove("due");
        query
            .filters
            .insert("due_before".to_owned(), SlotValue::Text(tomorrow));
    }
}

fn substitute_query_handles(query: &mut QueryCall, grounded: &GroundedTurn, state: &SessionState) {
    let group_of = |handle: &str| grounded.ambiguous.iter().find(|g| g.handle == handle);
    if let Some(SlotValue::Handle(Handle::Ambiguous(h))) = query.filters.get("id")
        && let Some(group) = group_of(h)
    {
        query.filters.remove("id");
        let field = if query.filters.contains_key("query") {
            "title"
        } else {
            "query"
        };
        query
            .filters
            .insert(field.to_owned(), SlotValue::Text(group.surface.clone()));
    }
    let kind = query.kind.as_str();
    for value in query.filters.values_mut() {
        match value {
            SlotValue::Handle(h) => *value = substitute_handle(h, grounded, state),
            SlotValue::HandleList(list) => {
                if list.iter().any(|h| matches!(h, Handle::Date(_))) {
                    let days: Vec<String> = list
                        .iter()
                        .filter_map(|h| match substitute_handle(h, grounded, state) {
                            SlotValue::Text(s) => {
                                let day = if s.len() >= 10
                                    && s.as_bytes()[4] == b'-'
                                    && s.as_bytes()[7] == b'-'
                                {
                                    &s[..10]
                                } else {
                                    s.as_str()
                                };
                                Some(day.to_owned())
                            }
                            _ => None,
                        })
                        .collect();
                    if !days.is_empty() {
                        *value = SlotValue::Text(days.join(","));
                    }
                    continue;
                }
                *list = list
                    .iter()
                    .flat_map(|h| match h {
                        Handle::Ambiguous(h) => {
                            group_of(h).map_or(&[][..], |g| g.candidates.as_slice())
                        }
                        Handle::Entity(h) => grounded
                            .entities
                            .iter()
                            .find(|e| e.handle == *h)
                            .map_or(&[][..], std::slice::from_ref),
                        _ => &[],
                    })
                    .filter(|e| !e.deleted && e.kind == kind)
                    .map(|e| Handle::Entity(e.entity_id.clone()))
                    .collect();
            }
            _ => {}
        }
    }
}

fn format_query_summary(query: &QueryCall, kind: &str, total: u64, cards: &[Card]) -> String {
    if let Some(agg) = &query.aggregate {
        let label = kind_label(kind, total);
        if let Some(SlotValue::Enum(field) | SlotValue::Text(field)) = query.filters.get("field") {
            return format!("Computed {agg} of {field} across {total} {label}.");
        }
        return format!("Computed {agg} across {total} {label}.");
    }
    if total == 0 {
        return format_scoped_empty_message(query, kind, None);
    }
    let label = kind_label(kind, total);
    if query.kind == "page" && !cards.is_empty() {
        let page_label = kind_label(kind, cards.len() as u64);
        return format!("Showing {} more {page_label} ({total} total).", cards.len());
    }
    if cards.is_empty() {
        return format!("Found {total} {label}.");
    }
    if kind == "event"
        && matches!(
            query.filters.get("sort"),
            Some(SlotValue::Enum(s) | SlotValue::Text(s)) if s == "upcoming"
        )
    {
        let first = summarize_card(&cards[0]);
        return if total == 1 {
            format!("Next event: {first}.")
        } else {
            format!("Next event: {first} ({} more upcoming).", total - 1)
        };
    }
    if total == 1 && cards[0].entity == "note" && cards[0].subtitle.contains('\n') {
        let body = strip_wiki_links(&trim_truncated_note_preview(&cards[0].subtitle));
        return format!("Found 1 note: {}\n\n{body}", cards[0].title);
    }
    let preview: Vec<String> = cards.iter().take(3).map(summarize_card).collect();
    if total == 1 {
        format!("Found 1 {label}: {}.", preview[0])
    } else if total as usize <= preview.len() {
        format!("Found {total} {label}: {}.", preview.join(", "))
    } else {
        format!("Found {total} {label}, including {}.", preview.join(", "))
    }
}

fn summarize_card(card: &Card) -> String {
    let title = strip_wiki_links(&card.title);
    if card.said.is_empty() {
        title
    } else {
        let said = strip_wiki_links(&card.said);
        format!("{title} ({said})")
    }
}

fn offered_page(chips: &[Chip]) -> Option<String> {
    chips
        .iter()
        .find(|c| c.kind == ChipKind::ShowMore)
        .map(|c| c.id.clone())
}

#[must_use]
pub fn active_page_set(state: &SessionState) -> Option<&WorkingSet> {
    let active = state.active_page.as_ref()?;
    let set = state.working_sets.last()?;
    set.cursor.as_ref()?;
    (page_chip_id(set) == *active).then_some(set)
}

pub fn page_chip_id(set: &WorkingSet) -> String {
    let cursor_hash = blake3::hash(set.cursor.as_deref().unwrap_or_default().as_bytes()).to_hex();
    format!("show_more_{}_{}", set.handle, &cursor_hash[..16])
}

fn kind_label(kind: &str, count: u64) -> &str {
    centraid_domain::chat::KINDS
        .iter()
        .find(|k| k.id == kind || k.entity == kind)
        .map_or(if count == 1 { "item" } else { "items" }, |k| {
            if count == 1 { k.name } else { k.plural }
        })
}

enum NestedFindOutcome {
    Expanded(Vec<ActCall>),
    NothingFound,
    NeedTarget(String),
    Ambiguous {
        calls: Vec<ActCall>,
        group: crate::ground::AmbiguousGroup,
    },
}

fn normalized_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

#[derive(PartialEq, Eq)]
enum TargetScope {
    Single,
    Plural,
    All,
}

fn destructive_scope(text: &str, kind: &str) -> TargetScope {
    let words = normalized_words(text);
    let mut words = words.iter().map(String::as_str);
    if !words.any(|w| {
        matches!(
            w,
            "delete" | "remove" | "trash" | "cancel" | "erase" | "clear"
        )
    }) {
        return TargetScope::Single;
    }
    let mut target = words.peekable();
    let quantifier = target.next_if(|w| matches!(*w, "all" | "every" | "each" | "everything"));
    if quantifier == Some("everything") {
        return TargetScope::All;
    }
    let noun = target.find(|w| {
        !matches!(
            *w,
            "of" | "the" | "my" | "our" | "open" | "completed" | "overdue" | "old" | "recurring"
        )
    });
    let Some(noun) = noun else {
        return TargetScope::Single;
    };
    let plural = noun == kind_label(kind, 2)
        || (kind == "task" && noun == "reminders")
        || matches!(noun, "items" | "them" | "these" | "those" | "both");
    let singular =
        noun == kind_label(kind, 1) || (kind == "task" && noun == "reminder") || noun == "item";
    match quantifier {
        Some("all") if plural => TargetScope::All,
        Some("every" | "each") if singular || plural => TargetScope::All,
        None if plural => TargetScope::Plural,
        _ => TargetScope::Single,
    }
}

fn has_bulk_quantifier(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    words
        .iter()
        .any(|w| matches!(w.as_str(), "all" | "every" | "everything" | "each"))
}

fn has_plural_or_bulk_intent(user_text: &str) -> bool {
    if has_bulk_quantifier(user_text) {
        return true;
    }
    let lower = user_text.to_lowercase();
    if lower.contains("what is due")
        || lower.contains("what's due")
        || lower.contains("anything due")
        || lower.contains("everything due")
    {
        return true;
    }
    let words = normalized_words(user_text);
    words.iter().any(|w| {
        matches!(
            w.as_str(),
            "both"
                | "these"
                | "those"
                | "them"
                | "multiple"
                | "tasks"
                | "reminders"
                | "notes"
                | "events"
                | "photos"
                | "documents"
                | "docs"
                | "items"
                | "contacts"
                | "people"
                | "transactions"
                | "workouts"
                | "accounts"
                | "lists"
                | "entries"
        )
    })
}

fn surface_from_query(query: &QueryCall) -> String {
    if let Some(SlotValue::Text(s) | SlotValue::Enum(s)) = query
        .filters
        .get("query")
        .or_else(|| query.filters.get("title"))
        .or_else(|| query.filters.get("tag"))
    {
        return s.clone();
    }
    match query.kind.as_str() {
        "task" => "reminder".to_owned(),
        other => kind_label(other, 1).to_owned(),
    }
}

fn snapshot_query(
    query: &QueryCall,
    kind: &str,
    aggregate: Option<String>,
    agg_field: Option<String>,
) -> crate::state::LastQuery {
    let mut filters = BTreeMap::new();
    for (k, v) in &query.filters {
        if matches!(k.as_str(), "field" | "dir") {
            continue;
        }
        let raw = match v {
            SlotValue::Text(s) | SlotValue::Enum(s) => s.clone(),
            SlotValue::Bool(b) => b.to_string(),
            SlotValue::Handle(h) => h.as_str(),
            _ => continue,
        };
        if !raw.is_empty() {
            filters.insert(k.clone(), raw);
        }
    }
    crate::state::LastQuery {
        kind: kind.to_owned(),
        filters,
        aggregate,
        agg_field,
    }
}

fn complete_event_interval_ends(calls: &mut [ActCall], grounded: &GroundedTurn) {
    let date_vals: Vec<&crate::ground::ExtractedValue> = grounded
        .values
        .iter()
        .filter(|v| v.kind == crate::ground::ValueKind::Date)
        .collect();
    if date_vals.len() < 2 {
        return;
    }
    let first = &date_vals[0];
    let second = &date_vals[1];
    if first.normalized.len() < 16
        || second.normalized.len() < 16
        || first.normalized.as_bytes()[10] != b'T'
        || second.normalized.as_bytes()[10] != b'T'
        || first.normalized[..10] != second.normalized[..10]
        || second.normalized <= first.normalized
    {
        return;
    }
    for call in calls {
        if call.op == "event.propose"
            && !call.slots.contains_key("ends")
            && matches!(
                call.slots.get("starts"),
                Some(SlotValue::Handle(Handle::Date(h))) if h == &first.handle
            )
        {
            call.slots.insert(
                "ends".to_owned(),
                SlotValue::Handle(Handle::Date(second.handle.clone())),
            );
        }
    }
}

fn is_pronoun_only_delete(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    !words.is_empty()
        && words.len() <= 5
        && words.iter().all(|w| {
            matches!(
                w.as_str(),
                "delete"
                    | "remove"
                    | "trash"
                    | "cancel"
                    | "erase"
                    | "drop"
                    | "it"
                    | "that"
                    | "this"
                    | "them"
                    | "those"
                    | "one"
                    | "please"
                    | "now"
                    | "just"
            )
        })
}

fn is_pagination_followup(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    let request = words.strip_prefix(&["please"]).unwrap_or(&words);
    let request = request.strip_suffix(&["please"]).unwrap_or(request);
    let request = match request {
        ["can" | "could" | "would", "you" | "i", rest @ ..] => rest,
        _ => request,
    };
    let request = match request {
        ["show" | "give", "me", rest @ ..] | ["show" | "see" | "load", rest @ ..] => rest,
        _ => request,
    };
    let request = request.strip_prefix(&["the"]).unwrap_or(request);
    if matches!(
        request,
        ["more"]
            | ["more", "results"]
            | ["next", "page"]
            | ["rest"]
            | ["rest", "of", "them"]
            | ["remaining", "ones" | "items" | "results"]
    ) {
        return true;
    }
    if let ["other", next_word] | ["other", next_word, "results" | "items"] = request {
        let next_word = *next_word;
        return next_word.bytes().all(|b| b.is_ascii_digit())
            || matches!(
                next_word,
                "one"
                    | "ones"
                    | "two"
                    | "three"
                    | "four"
                    | "five"
                    | "six"
                    | "seven"
                    | "eight"
                    | "nine"
                    | "ten"
                    | "few"
                    | "half"
                    | "results"
                    | "items"
            );
    }
    false
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn prob_to_bps(prob: f32) -> u16 {
    if !prob.is_finite() {
        return 0;
    }
    (prob.clamp(0.0, 1.0) * 10_000.0).round() as u16
}

fn format_last_query(q: &crate::state::LastQuery) -> String {
    let mut parts = Vec::with_capacity(q.filters.len() + 1);
    parts.push(q.kind.clone());
    for (k, v) in &q.filters {
        parts.push(format!("{k}={v:?}"));
    }
    let find_expr = format!("find({})", parts.join(", "));
    if let Some(agg) = &q.aggregate {
        if let Some(field) = &q.agg_field {
            format!("calc({find_expr}, {agg}, {field})")
        } else {
            format!("calc({find_expr}, {agg})")
        }
    } else {
        find_expr
    }
}

fn trace_enabled() -> bool {
    std::env::var_os("CENTRAID_ASSIST_TRACE").is_some_and(|v| !v.is_empty() && v != "0")
}

fn record_trace(state: &mut SessionState, trace: TurnTrace) {
    if trace_enabled()
        && let Ok(json) = serde_json::to_string(&trace)
    {
        eprintln!("ASSIST_TRACE {json}");
    }
    state.last_trace = Some(trace);
}

fn finalize_trace(trace: &mut TurnTrace, outcome: &TurnOutcome, executed_query: Option<String>) {
    if trace.executed_query.is_none() {
        trace.executed_query = executed_query;
    }
    match outcome {
        TurnOutcome::Answered { .. } => {
            trace.outcome_kind = "answered".to_owned();
        }
        TurnOutcome::Refused { reason, detail } => {
            trace.outcome_kind = "refused".to_owned();
            trace.failure_reason = Some(reason.clone());
            trace.failure_detail = Some(detail.clone());
        }
    }
}

fn collection_name(kind: &str) -> &'static str {
    match kind {
        "event" | "calendar" => "Calendar",
        "task" | "reminder" => "Reminders",
        "note" | "notebook" => "Notes",
        "document" | "folder" => "Documents",
        "person" => "People",
        "photo" | "album" | "place" => "Photos",
        "transaction" | "txn" | "account" | "budget" | "category" => "Money",
        "workout" | "daily_figure" => "Health",
        "list" | "task_list" => "Lists",
        _ => "the vault",
    }
}

fn format_empty_query_summary(query: &QueryCall, kind: &str, door: &dyn VaultDoor) -> String {
    format_scoped_empty_message(query, kind, Some(door))
}

fn format_scoped_empty_message(
    query: &QueryCall,
    kind: &str,
    door: Option<&dyn VaultDoor>,
) -> String {
    let collection = collection_name(kind);
    let plural = kind_label(kind, 2);
    let term = query
        .filters
        .get("query")
        .or_else(|| query.filters.get("title"))
        .or_else(|| query.filters.get("text"))
        .and_then(|v| match v {
            SlotValue::Text(s) | SlotValue::Enum(s) => {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then_some(trimmed)
            }
            _ => None,
        });
    if let Some(term) = term {
        if let Some(d) = door
            && let Some(trashed) = d.trashed_match(kind, term)
        {
            return format!(
                "No active {plural} matching \"{term}\" in {collection}. Found \"{trashed}\" in Trash."
            );
        }
        return format!("No matching {plural} for \"{term}\" found in {collection}.");
    }
    format!("No matching {plural} found in {collection}.")
}

fn trim_truncated_note_preview(subtitle: &str) -> String {
    if subtitle.chars().count() < 512 {
        return subtitle.to_owned();
    }
    if let Some(pos) = subtitle.rfind('\n') {
        let prefix = subtitle[..pos].trim_end();
        if !prefix.is_empty() {
            return format!("{prefix}\n… (open the note for the full text)");
        }
    }
    format!(
        "{}\n… (open the note for the full text)",
        subtitle.trim_end()
    )
}

fn is_compose_request(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    words.iter().any(|w| {
        matches!(
            w.as_str(),
            "draft"
                | "compose"
                | "translate"
                | "translation"
                | "rewrite"
                | "rephrase"
                | "paraphrase"
        )
    }) || (words.iter().any(|w| w == "write")
        && words.iter().any(|w| {
            matches!(
                w.as_str(),
                "message"
                    | "text"
                    | "email"
                    | "mail"
                    | "note"
                    | "letter"
                    | "reply"
                    | "apology"
                    | "invite"
                    | "invitation"
                    | "thank"
            )
        }))
}

fn is_external_send_request(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    if words.is_empty() {
        return false;
    }
    if matches!(
        words.first().map(String::as_str),
        Some("log" | "record" | "note" | "logged" | "recorded")
    ) || words.iter().any(|w| {
        matches!(
            w.as_str(),
            "remind" | "reminder" | "reminders" | "task" | "todo" | "logged" | "recorded"
        )
    }) {
        return false;
    }
    let lower = user_text.to_ascii_lowercase();
    if lower.contains("don't send") || lower.contains("do not send") {
        return false;
    }
    words
        .iter()
        .any(|w| matches!(w.as_str(), "send" | "email" | "dm" | "whatsapp" | "sms"))
        || matches!(
            words.first().map(String::as_str),
            Some("text" | "message" | "mail" | "reply")
        )
        || lower.contains("send a message")
        || (lower.contains("text ") && words.iter().any(|w| w == "saying" || w == "that"))
}

const EXTERNAL_SEND_BOUNDARY: &str = "Centraid runs privately on your phone and cannot send texts, emails, or external messages. I can help you draft the message or log a note of the conversation instead.";

const LOW_MARGIN_WRITE_PROB: f32 = 0.65;
const LOW_MARGIN_DESTRUCTIVE_PROB: f32 = 0.80;
const LOW_MARGIN_READ_PROB: f32 = 0.70;

fn human_metric_or_kind(q: &QueryCall) -> String {
    if q.kind == "daily_figure"
        && let Some(SlotValue::Enum(m) | SlotValue::Text(m)) = q.filters.get("metric")
    {
        return match m.as_str() {
            "steps" => "steps".to_owned(),
            "sleep_min" => "sleep".to_owned(),
            "exercise_min" => "exercise minutes".to_owned(),
            "resting_hr_bpm" => "resting heart rate".to_owned(),
            "active_cal" => "active calories".to_owned(),
            "weight_kg" => "weight".to_owned(),
            other => other.replace('_', " "),
        };
    }
    q.kind.replace('_', " ")
}

fn read_query_of(ir: &IntentIr) -> Option<&QueryCall> {
    match ir {
        IntentIr::Find(q) => Some(q),
        IntentIr::Calc(c) => match &c.source {
            CalcSource::Find(q) => Some(q),
            CalcSource::Set(_) => None,
        },
        _ => None,
    }
}

fn low_margin_read_assumption(
    chosen: &IntentIr,
    chosen_prob: f32,
    runner_up: Option<&ParsedTurn>,
) -> Option<String> {
    if chosen_prob <= 0.0 || chosen_prob >= LOW_MARGIN_READ_PROB {
        return None;
    }
    let alt = runner_up?;
    let q_primary = read_query_of(chosen)?;
    let q_alt = read_query_of(&alt.ir)?;
    let assumed = human_metric_or_kind(q_primary);
    let alternative = human_metric_or_kind(q_alt);
    if assumed == alternative {
        return None;
    }
    Some(
        crate::check::CheckError::LowMargin {
            assumed,
            alternative,
        }
        .member_message(),
    )
}

fn human_op_label(op: &str) -> String {
    op.replace(['.', '_'], " ")
}

fn split_option_value<'a>(field_name: &'a str, value: &'a str) -> (&'a str, &'a str) {
    let base = |s: &'a str| -> &'a str {
        let s = s.rsplit_once(':').map_or(s, |(_, n)| n);
        s.split_once('[').map_or(s, |(n, _)| n)
    };
    match value.split_once('=') {
        Some((spec, rest))
            if spec
                .split_once(':')
                .is_some_and(|(step, _)| step.parse::<usize>().is_ok())
                && base(spec) == base(field_name) =>
        {
            (spec, rest)
        }
        _ => (field_name, value),
    }
}

fn is_destructive_op(op: &str) -> bool {
    matches!(op, "entity.trash" | "entity.empty_trash")
        || op.ends_with(".cancel")
        || op.ends_with(".delete")
        || op.ends_with(".remove")
}

fn human_ops_label(calls: &[ActCall]) -> String {
    calls
        .iter()
        .map(|c| human_op_label(&c.op))
        .collect::<Vec<_>>()
        .join(" and then ")
}

fn slot_uses_result_set(val: &SlotValue) -> bool {
    match val {
        SlotValue::Handle(Handle::Set(_)) => true,
        SlotValue::HandleList(list) => list.iter().any(|h| matches!(h, Handle::Set(_))),
        SlotValue::Find(q) => matches!(q.within, Some(Handle::Set(_))),
        _ => false,
    }
}

fn ungrounded_destructive_set_clarification(
    chosen: &IntentIr,
    grounded: &GroundedTurn,
) -> Option<String> {
    let IntentIr::Do(calls) = chosen else {
        return None;
    };
    let uses_prev_set = calls
        .iter()
        .any(|c| is_destructive_op(&c.op) && c.slots.values().any(slot_uses_result_set));
    if !uses_prev_set {
        return None;
    }
    let has_fresh_value = grounded.values.iter().any(|v| !v.from_prior_reply);
    let has_exact_entity = grounded.entities.iter().any(|e| !e.deleted && e.exact);
    if has_fresh_value || has_exact_entity {
        return None;
    }
    Some(
        "I'm not sure what you want to delete from the earlier results. Please name what you'd like removed."
            .to_owned(),
    )
}

fn is_part_of_day_raw(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    !lower.bytes().any(|b| b.is_ascii_digit())
        && (lower.ends_with("morning")
            || lower.ends_with("afternoon")
            || lower.ends_with("evening")
            || lower.ends_with("night")
            || lower == "tonight")
}

fn is_time_window_norm(wall: &str) -> Option<(&str, &str)> {
    let (lo, hi) = wall.split_once("..")?;
    (lo.len() == 16 && hi.len() == 16 && lo.as_bytes()[10] == b'T' && hi.as_bytes()[10] == b'T')
        .then_some((lo, hi))
}

fn availability_target(query: &QueryCall, grounded: &GroundedTurn) -> Option<String> {
    if query.kind != "event" || query.within.is_some() {
        return None;
    }
    if query.filters.keys().any(|k| {
        matches!(
            k.as_str(),
            "start_after"
                | "start_before"
                | "start_through"
                | "date_after"
                | "date_before"
                | "date_through"
                | "sort"
                | "limit"
                | "query"
                | "text"
                | "title"
                | "id"
        )
    }) {
        return None;
    }
    let raw_val = query
        .filters
        .get("start")
        .or_else(|| query.filters.get("date"))?;
    let wall = match raw_val {
        SlotValue::Handle(Handle::Date(h)) => {
            let val = grounded
                .values
                .iter()
                .find(|v| v.kind == ValueKind::Date && v.handle == *h)?;
            if is_part_of_day_raw(&val.raw) && is_time_window_norm(&val.normalized).is_none() {
                return None;
            }
            val.normalized.as_str()
        }
        SlotValue::Text(s) => s.as_str(),
        _ => return None,
    };
    if is_time_window_norm(wall).is_some() {
        return Some(wall.to_owned());
    }
    (wall.len() >= 16 && wall.as_bytes()[10] == b'T').then(|| wall[..16].to_owned())
}

fn to_local_minute(raw: &str, tz: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.ends_with('Z') {
        let ts: jiff::Timestamp = trimmed.parse().ok()?;
        let zone = jiff::tz::TimeZone::get(if tz.is_empty() { "UTC" } else { tz }).ok()?;
        let dt = ts.to_zoned(zone).datetime();
        return Some(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute()
        ));
    }
    if trimmed.len() >= 16 && trimmed.as_bytes()[10] == b'T' {
        return Some(trimmed[..16].to_owned());
    }
    None
}

fn apply_upcoming_event_sort(query: &mut QueryCall, user_text: &str) {
    if query.kind != "event" || query.within.is_some() {
        return;
    }
    if query.filters.keys().any(|k| {
        matches!(
            k.as_str(),
            "start"
                | "date"
                | "start_after"
                | "start_before"
                | "start_through"
                | "date_after"
                | "date_before"
                | "date_through"
                | "sort"
                | "id"
        )
    }) {
        return;
    }
    let words = normalized_words(user_text);
    if !words
        .iter()
        .any(|w| matches!(w.as_str(), "next" | "nxt" | "upcoming"))
    {
        return;
    }
    if let Some(SlotValue::Text(q)) = query.filters.get("query") {
        let q_words = normalized_words(q);
        if q_words.iter().all(|w| {
            matches!(
                w.as_str(),
                "next" | "nxt" | "upcoming" | "meeting" | "event" | "appointment" | "appt"
            )
        }) {
            query.filters.remove("query");
        }
    }
    query
        .filters
        .insert("sort".to_owned(), SlotValue::Enum("upcoming".to_owned()));
}

fn format_availability_verdict(target_wall: &str, cards: &[Card], tz: &str) -> Option<String> {
    if let Some((lo_w, hi_w)) = is_time_window_norm(target_wall) {
        let label = format!("between {} and {}", lo_w.get(11..16)?, hi_w.get(11..16)?);
        let mut parsed_any = cards.is_empty();
        let mut conflicts = Vec::new();
        for card in cards {
            let mut parts = card.subtitle.split_whitespace();
            let Some(span) = parts.next() else {
                continue;
            };
            let status = parts.next().unwrap_or("");
            let (raw_start, raw_end) = span
                .split_once('–')
                .map_or((span, None), |(s, e)| (s, Some(e)));
            let start_m = to_local_minute(raw_start, tz);
            if start_m.is_none() && raw_start.len() != 10 {
                continue;
            }
            parsed_any = true;
            if status == "cancelled" {
                continue;
            }
            let overlaps = if let Some(s_m) = start_m {
                let e_m = raw_end.and_then(|e| to_local_minute(e, tz));
                match e_m {
                    Some(end_m) => s_m.as_str() < hi_w && end_m.as_str() > lo_w,
                    None => s_m.as_str() >= lo_w && s_m.as_str() < hi_w,
                }
            } else {
                true
            };
            if overlaps {
                conflicts.push(summarize_card(card));
            }
        }
        if !parsed_any {
            return None;
        }
        return Some(if conflicts.is_empty() {
            format!("Yes, you're free {label} — nothing scheduled then.")
        } else {
            format!("Busy {label}: {}.", conflicts.join(", "))
        });
    }
    let hhmm = target_wall.get(11..16)?;
    if cards.is_empty() {
        return Some(format!(
            "Yes, you're free at {hhmm} — nothing scheduled on that day."
        ));
    }
    let mut parsed_any = false;
    let mut conflicts = Vec::new();
    let mut others = Vec::new();
    for card in cards {
        let mut parts = card.subtitle.split_whitespace();
        let Some(span) = parts.next() else {
            continue;
        };
        let status = parts.next().unwrap_or("");
        let (raw_start, raw_end) = span
            .split_once('–')
            .map_or((span, None), |(s, e)| (s, Some(e)));
        let start_m = to_local_minute(raw_start, tz);
        if start_m.is_none() && raw_start.len() != 10 {
            continue;
        }
        parsed_any = true;
        if status == "cancelled" {
            continue;
        }
        let overlaps = if let Some(s_m) = start_m {
            let e_m = raw_end.and_then(|e| to_local_minute(e, tz));
            match e_m {
                Some(end_m) => s_m.as_str() <= target_wall && target_wall < end_m.as_str(),
                None => s_m.as_str() == target_wall,
            }
        } else {
            false
        };
        if overlaps {
            conflicts.push(summarize_card(card));
        } else {
            others.push(summarize_card(card));
        }
    }
    if !parsed_any {
        return None;
    }
    if !conflicts.is_empty() {
        return Some(format!(
            "No, you're busy at {hhmm}: {}.",
            conflicts.join(", ")
        ));
    }
    if others.is_empty() {
        Some(format!(
            "Yes, you're free at {hhmm} — nothing active on that day."
        ))
    } else {
        let preview: Vec<_> = others.into_iter().take(3).collect();
        Some(format!(
            "Yes, you're free at {hhmm} (other events that day: {}).",
            preview.join(", ")
        ))
    }
}

fn one_char_close(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len().min(bb.len()) < 4 || ab.len().abs_diff(bb.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0usize, 0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        if ab[i] == bb[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if ab.len() == bb.len() {
                if i + 1 < ab.len() && ab[i + 1] == bb[j] && ab[i] == bb[j + 1] {
                    i += 2;
                    j += 2;
                } else {
                    i += 1;
                    j += 1;
                }
            } else if ab.len() > bb.len() {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    if i < ab.len() || j < bb.len() {
        edits += 1;
    }
    edits <= 1
}

fn collect_ir_queries<'a>(ir: &'a IntentIr, out: &mut Vec<&'a QueryCall>) {
    match ir {
        IntentIr::Find(q) => out.push(q),
        IntentIr::Calc(c) => {
            if let CalcSource::Find(q) = &c.source {
                out.push(q);
            }
        }
        IntentIr::Chat(c) => {
            if let Some(ChatSource::Find(q)) = &c.source {
                out.push(q);
            }
        }
        IntentIr::Do(calls) => {
            for call in calls {
                for v in call.slots.values() {
                    if let SlotValue::Find(q) = v {
                        out.push(q);
                    }
                }
            }
        }
        _ => {}
    }
}

fn ungrounded_query_text_clarification(
    chosen: &IntentIr,
    grounded: &GroundedTurn,
    user_text: &str,
    state: &SessionState,
    catalog: &CatalogManifest,
) -> Option<String> {
    let mut queries = Vec::new();
    collect_ir_queries(chosen, &mut queries);
    if queries.is_empty() {
        return None;
    }
    let mut allowed_words = normalized_words(user_text);
    if let Some(prev) = state.recent_turns.last() {
        allowed_words.extend(normalized_words(&prev.user));
    }
    if let Some(lq) = &state.last_query
        && let Some(prev_q) = lq.filters.get("query").or_else(|| lq.filters.get("text"))
    {
        allowed_words.extend(normalized_words(prev_q));
    }
    for ent in &grounded.entities {
        allowed_words.extend(normalized_words(&ent.title));
    }

    for q_call in queries {
        for key in ["query", "text"] {
            let Some(SlotValue::Text(raw) | SlotValue::Enum(raw)) = q_call.filters.get(key) else {
                continue;
            };
            let raw_lower = raw.trim().to_ascii_lowercase();
            if raw_lower.is_empty() {
                continue;
            }
            let is_kind_field = catalog.read(&q_call.kind).is_some_and(|r| {
                r.fields
                    .iter()
                    .any(|f| f.name != "query" && f.name != "text" && f.name == raw_lower)
            });
            let is_snake_field = raw_lower.contains('_')
                && catalog
                    .reads
                    .iter()
                    .flat_map(|r| r.fields.iter())
                    .any(|f| f.name == raw_lower);
            if is_kind_field || is_snake_field {
                return Some(
                    "I wasn't sure which filter you meant there. Could you rephrase with the word or date you want?"
                        .to_owned(),
                );
            }
            let q_words = normalized_words(&raw_lower);
            if q_words.is_empty() {
                continue;
            }
            let overlaps_grounded_value = grounded.values.iter().any(|v| {
                !v.from_prior_reply
                    && !v.from_ocr
                    && matches!(
                        v.kind,
                        ValueKind::Date | ValueKind::Money | ValueKind::Phone | ValueKind::Email
                    )
                    && {
                        let v_words = normalized_words(&v.raw);
                        !v_words.is_empty() && q_words.iter().all(|qw| v_words.contains(qw))
                    }
            });
            if overlaps_grounded_value {
                return Some(
                    "I wasn't sure which date range or search term you meant there. Could you rephrase?"
                        .to_owned(),
                );
            }
            let is_member_span = q_words.iter().all(|qw| {
                qw.len() < 2
                    || allowed_words.iter().any(|aw| {
                        aw == qw
                            || (aw.len() >= 3
                                && qw.len() >= 3
                                && (aw.starts_with(qw.as_str()) || qw.starts_with(aw.as_str())))
                            || one_char_close(aw, qw)
                    })
            });
            if !is_member_span {
                return Some(
                    "I wasn't sure what to search for there. Could you name the item or topic directly?"
                        .to_owned(),
                );
            }
        }
    }
    None
}

fn single_op_button_label(op: &str) -> Option<&'static str> {
    match op {
        "task.edit" => Some("update reminder"),
        "task.complete" => Some("mark reminder done"),
        "task.add" => Some("add reminder"),
        "task.cancel" => Some("cancel reminder"),
        "alert.snooze" => Some("snooze alert"),
        "event.edit" => Some("update event"),
        "event.propose" => Some("schedule event"),
        "event.cancel" => Some("cancel event"),
        "note.edit" => Some("update note"),
        "note.create" => Some("create note"),
        "entity.trash" => Some("move to Trash"),
        _ => None,
    }
}

fn human_op_button_label(calls: &[ActCall]) -> String {
    let joined = calls
        .iter()
        .map(|c| single_op_button_label(&c.op).map_or_else(|| human_op_label(&c.op), str::to_owned))
        .collect::<Vec<_>>()
        .join(" and then ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => joined,
    }
}

fn low_margin_write_clarification(
    chosen: &IntentIr,
    chosen_prob: f32,
    runner_up: Option<&ParsedTurn>,
) -> Option<(String, Vec<Chip>)> {
    let IntentIr::Do(primary_calls) = chosen else {
        return None;
    };
    if primary_calls.len() > 1 && primary_calls.iter().any(|c| c.op == "entity.empty_trash") {
        return Some((
            "Emptying the Trash can't be undone, so I only do it on its own. Ask me to empty the Trash separately if you want that."
                .to_owned(),
            Vec::new(),
        ));
    }
    if chosen_prob <= 0.0 {
        return None;
    }
    let ops = |calls: &[ActCall]| calls.iter().map(|c| c.op.clone()).collect::<Vec<_>>();
    if chosen_prob < LOW_MARGIN_WRITE_PROB
        && let Some(IntentIr::Do(alt_calls)) = runner_up.map(|r| &r.ir)
        && ops(primary_calls) != ops(alt_calls)
    {
        let p_label = human_op_button_label(primary_calls);
        let a_label = human_op_button_label(alt_calls);
        let mut chips = Vec::new();
        if let (Ok(pj), Ok(aj)) = (
            serde_json::to_string(primary_calls),
            serde_json::to_string(alt_calls),
        ) {
            chips.push(Chip {
                id: "low_margin_primary".to_owned(),
                label: p_label.clone(),
                kind: ChipKind::ResolveSlot,
                payload: format!("preview_calls={pj}"),
            });
            chips.push(Chip {
                id: "low_margin_alt".to_owned(),
                label: a_label.clone(),
                kind: ChipKind::ResolveSlot,
                payload: format!("preview_calls={aj}"),
            });
        }
        return Some((
            format!("Did you mean \"{}\" or \"{}\"?", p_label, a_label),
            chips,
        ));
    }
    if chosen_prob < LOW_MARGIN_DESTRUCTIVE_PROB
        && primary_calls.iter().any(|c| is_destructive_op(&c.op))
    {
        return Some((
            format!(
                "I'm not confident I understood. Did you mean to {}? Tell me again with the item's name if so.",
                human_ops_label(primary_calls)
            ),
            Vec::new(),
        ));
    }
    None
}

fn requested_write_kind(user_text: &str) -> Option<&'static str> {
    let words = normalized_words(user_text);
    if words.iter().any(|w| matches!(w.as_str(), "note" | "notes")) {
        return Some("note");
    }
    if words
        .iter()
        .any(|w| matches!(w.as_str(), "reminder" | "reminders" | "task" | "tasks"))
    {
        return Some("task");
    }
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "event" | "events" | "meeting" | "meetings" | "appointment"
        )
    }) {
        return Some("event");
    }
    if words
        .iter()
        .any(|w| matches!(w.as_str(), "document" | "documents" | "doc" | "docs"))
    {
        return Some("document");
    }
    None
}

fn exact_title_over<'a>(
    target: &EntityHandle,
    grounded: &'a GroundedTurn,
    accepts: impl Fn(&EntityHandle) -> bool,
) -> Option<&'a EntityHandle> {
    if target.exact {
        return None;
    }
    grounded
        .entities
        .iter()
        .filter(|e| {
            e.exact
                && !e.deleted
                && e.entity_id != target.entity_id
                && !e.title.trim().is_empty()
                && !matches!(e.kind.as_str(), "person" | "place")
        })
        .filter(|e| accepts(e))
        .max_by_key(|e| e.title.len())
}

fn promote_ambiguous_write_target(
    calls: &[ActCall],
    grounded: &GroundedTurn,
    user_text: &str,
) -> Option<(Vec<ActCall>, crate::ground::AmbiguousGroup)> {
    if calls.len() != 1 {
        return None;
    }
    let call = &calls[0];
    let SlotValue::Handle(Handle::Entity(target_handle)) = call.slots.get("id")? else {
        return None;
    };
    let target = grounded
        .entities
        .iter()
        .find(|e| !e.deleted && e.handle == *target_handle)?;
    let target_title_lower = target.title.trim().to_lowercase();
    let user_lower = user_text.to_lowercase();
    let op_kind = call.op.split('.').next().unwrap_or_default();

    if let Some(req_kind) = requested_write_kind(user_text)
        && target.kind != req_kind
    {
        let query_words: Vec<String> = normalized_words(user_text)
            .into_iter()
            .chain(normalized_words(&target.title))
            .filter(|w| {
                w.len() >= 4
                    && !matches!(
                        w.as_str(),
                        "note"
                            | "notes"
                            | "task"
                            | "tasks"
                            | "reminder"
                            | "reminders"
                            | "event"
                            | "events"
                            | "document"
                            | "documents"
                            | "delete"
                            | "remove"
                            | "trash"
                            | "cancel"
                    )
            })
            .collect();
        let matching_kind: Vec<EntityHandle> = grounded
            .entities
            .iter()
            .filter(|e| {
                !e.deleted
                    && e.kind == req_kind
                    && crate::ir::reference_accepts(op_kind, "id", &e.kind)
                    && normalized_words(&e.title)
                        .iter()
                        .any(|tw| tw.len() >= 4 && query_words.contains(tw))
            })
            .cloned()
            .collect();
        if matching_kind.len() >= 2 {
            let next_idx = grounded.ambiguous.len() + 1;
            let amb_handle = format!("@?{next_idx}");
            let mut amb_call = call.clone();
            amb_call.slots.insert(
                "id".to_owned(),
                SlotValue::Handle(Handle::Ambiguous(amb_handle.clone())),
            );
            return Some((
                vec![amb_call],
                crate::ground::AmbiguousGroup {
                    handle: amb_handle,
                    surface: matching_kind[0].title.clone(),
                    candidates: matching_kind,
                },
            ));
        }
    }

    if let Some(named) = exact_title_over(target, grounded, |e| {
        crate::ir::reference_accepts(op_kind, "id", &e.kind)
    }) {
        let next_idx = grounded.ambiguous.len() + 1;
        let amb_handle = format!("@?{next_idx}");
        let mut amb_call = call.clone();
        amb_call.slots.insert(
            "id".to_owned(),
            SlotValue::Handle(Handle::Ambiguous(amb_handle.clone())),
        );
        return Some((
            vec![amb_call],
            crate::ground::AmbiguousGroup {
                handle: amb_handle,
                surface: named.title.clone(),
                candidates: vec![named.clone(), target.clone()],
            },
        ));
    }

    let mut siblings: Vec<EntityHandle> = grounded
        .entities
        .iter()
        .filter(|e| !e.deleted && e.kind == target.kind && e.entity_id != target.entity_id)
        .filter(|e| {
            let other_lower = e.title.trim().to_lowercase();
            if target_title_lower.is_empty() || other_lower.is_empty() {
                return false;
            }
            let containment = other_lower.contains(&target_title_lower)
                || target_title_lower.contains(&other_lower);
            let shared_token = target_title_lower
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| w.len() >= 4)
                .any(|w| {
                    other_lower
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|ow| ow == w)
                });
            containment || shared_token
        })
        .cloned()
        .collect();

    if siblings.is_empty() {
        return None;
    }
    let target_words = target_title_lower.split_whitespace().count();
    let explicitly_named_target = target_words >= 2
        && user_lower.contains(&target_title_lower)
        && !siblings.iter().any(|s| {
            let other = s.title.trim().to_lowercase();
            other.len() >= target_title_lower.len() && user_lower.contains(&other)
        });
    if explicitly_named_target {
        return None;
    }

    let mut candidates = Vec::with_capacity(siblings.len() + 1);
    candidates.push(target.clone());
    candidates.append(&mut siblings);
    let next_idx = grounded.ambiguous.len() + 1;
    let amb_handle = format!("@?{next_idx}");
    let mut amb_call = call.clone();
    amb_call.slots.insert(
        "id".to_owned(),
        SlotValue::Handle(Handle::Ambiguous(amb_handle.clone())),
    );
    Some((
        vec![amb_call],
        crate::ground::AmbiguousGroup {
            handle: amb_handle,
            surface: target.title.clone(),
            candidates,
        },
    ))
}

fn duplicate_title_create_clarify(
    calls: &[ActCall],
    grounded: &GroundedTurn,
) -> Option<(String, Vec<Chip>)> {
    if calls.len() != 1 {
        return None;
    }
    let call = &calls[0];
    let target_kind = match call.op.as_str() {
        "task.add" => "task",
        "note.create" => "note",
        _ => return None,
    };
    let Some(SlotValue::Text(title)) = call.slots.get("title") else {
        return None;
    };
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return None;
    }
    let existing = grounded.entities.iter().find(|e| {
        !e.deleted && e.kind == target_kind && e.title.trim().eq_ignore_ascii_case(trimmed)
    })?;
    let add_call = if target_kind == "note" {
        let append_text = match call.slots.get("body") {
            Some(SlotValue::Text(body)) if !body.trim().is_empty() => body.clone(),
            _ => trimmed.to_owned(),
        };
        ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([
                (
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(existing.entity_id.clone())),
                ),
                ("append".to_owned(), SlotValue::Text(append_text)),
            ]),
        }
    } else {
        let mut slots = BTreeMap::from([(
            "id".to_owned(),
            SlotValue::Handle(Handle::Entity(existing.entity_id.clone())),
        )]);
        if let Some(due) = call.slots.get("due") {
            slots.insert("due".to_owned(), due.clone());
        } else {
            slots.insert("status".to_owned(), SlotValue::Enum("open".to_owned()));
        }
        ActCall {
            op: "task.edit".to_owned(),
            slots,
        }
    };
    let add_json = serde_json::to_string(&vec![add_call]).ok()?;
    let new_json = serde_json::to_string(calls).ok()?;
    let chips = vec![
        Chip {
            id: "dup_add_existing".to_owned(),
            label: "Add to the existing one".to_owned(),
            kind: ChipKind::ResolveSlot,
            payload: format!("preview_calls={add_json}"),
        },
        Chip {
            id: "dup_create_new".to_owned(),
            label: "Create new".to_owned(),
            kind: ChipKind::ResolveSlot,
            payload: format!("preview_calls={new_json}"),
        },
    ];
    let kind_word = if target_kind == "note" {
        "note"
    } else {
        "reminder"
    };
    Some((
        format!(
            "You already have a {kind_word} called \"{}\". Add to the existing one or create a new one?",
            existing.title
        ),
        chips,
    ))
}

fn is_whats_on_my_plate(user_text: &str) -> bool {
    let words = normalize_spaced_words(user_text);
    words.contains(" on my plate ")
        || words.contains(" my day today ")
        || words.contains(" s agenda ")
}

fn strip_wiki_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        if let Some(close) = after.find("]]") {
            let inner = &after[..close];
            let shown = inner.split_once('|').map_or(inner, |(_, label)| label);
            out.push_str(shown);
            rest = &after[close + 2..];
        } else {
            out.push_str("[[");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn record_answer(
    kind: &str,
    id: &str,
    door: &dyn VaultDoor,
    question: &str,
    title: impl FnOnce() -> String,
) -> Option<String> {
    let named = |t: String, fallback: &str| {
        if t.trim().is_empty() {
            fallback.to_owned()
        } else {
            t
        }
    };
    match kind {
        "document" => {
            let blocks = door.answer_from_document(id, question).ok()??;
            let title = named(title(), "that document");
            Some(if blocks.is_empty() {
                format!("I didn't find that in {title}. You can open it below.")
            } else {
                format!("From {title}:\n\n{}", blocks.join("\n\n"))
            })
        }
        "note" => {
            let body = door.note_body(id)?;
            let (open, done) = checklist_items(&body)?;
            let title = named(title(), "That list");
            let total = open.len() + done.len();
            Some(if open.is_empty() {
                format!("Everything on {title} is ticked off ({total} items).")
            } else {
                format!("Still unchecked in {title}: {}.", open.join(", "))
            })
        }
        _ => None,
    }
}

fn checklist_items(body: &str) -> Option<(Vec<String>, Vec<String>)> {
    let (mut open, mut done) = (Vec::new(), Vec::new());
    for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(item) = line.strip_prefix("- [ ] ") {
            open.push(strip_wiki_links(item.trim()));
        } else if let Some(item) = line
            .strip_prefix("- [x] ")
            .or_else(|| line.strip_prefix("- [X] "))
        {
            done.push(strip_wiki_links(item.trim()));
        } else if !line.starts_with('#') {
            return None;
        }
    }
    (!open.is_empty() || !done.is_empty()).then_some((open, done))
}

fn strip_latex_delimiters(text: &str) -> String {
    text.replace("\\[", "")
        .replace("\\]", "")
        .replace("\\(", "")
        .replace("\\)", "")
        .replace("$$", "")
        .replace("\\times", "×")
        .replace("\\approx", "≈")
        .trim()
        .to_owned()
}

fn ungrounded_destructive_singleton_prompt(
    calls: &[ActCall],
    user_text: &str,
    grounded: &GroundedTurn,
    state: &SessionState,
) -> Option<String> {
    if calls.len() != 1 {
        return None;
    }
    let call = &calls[0];
    let is_destructive = call.op == "entity.trash"
        || call.op.ends_with(".cancel")
        || call.op.ends_with(".delete")
        || call.op.ends_with(".remove");
    if !is_destructive {
        return None;
    }
    let Some(SlotValue::Handle(Handle::Entity(handle))) = call.slots.get("id") else {
        return None;
    };
    let ent = grounded.entities.iter().find(|e| e.handle == *handle)?;
    // Allow when the entity was explicitly named in the user text (exact match or shared content word).
    if ent.exact {
        return None;
    }
    let user_words = normalized_words(user_text);
    let title_words = normalized_words(&ent.title);
    let title_mentioned = title_words.iter().any(|tw| {
        tw.len() >= 3
            && !matches!(
                tw.as_str(),
                "the" | "and" | "for" | "with" | "task" | "note" | "event" | "reminder" | "list"
            )
            && user_words.iter().any(|uw| uw == tw)
    });
    if title_mentioned {
        return None;
    }
    // Allow singular anaphora ("delete it", "cancel this") ONLY when the entity is the current focus.
    let is_focus = state
        .focus_entity
        .as_ref()
        .is_some_and(|f| f.entity_id == ent.entity_id);
    let has_singular_anaphora = user_words
        .iter()
        .any(|w| matches!(w.as_str(), "it" | "this" | "that"));
    if is_focus && has_singular_anaphora {
        return None;
    }
    let kind_word = match ent.kind.as_str() {
        "task" => "reminder",
        "event" => "event",
        "note" => "note",
        "document" => "document",
        "person" => "contact",
        _ => "item",
    };
    Some(format!(
        "Which {kind_word} did you want to remove? Please name it so I don't pick the wrong one."
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct CancelDuringGroundingDoor {
        cancel: CancelFlag,
    }

    impl VaultDoor for CancelDuringGroundingDoor {
        fn dry_run_savepoint(
            &self,
            _: &[ActCall],
            _: &str,
        ) -> Result<SavepointPreview, crate::check::CheckError> {
            unreachable!()
        }

        fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }

        fn execute_query(&self, _: &QueryCall, _: &str) -> Result<QueryResult, String> {
            unreachable!()
        }

        fn grounding(
            &self,
            _: &str,
            _: &SessionState,
        ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
            self.cancel.cancel();
            Ok((Vec::new(), None))
        }

        fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
    }

    struct CountingModel {
        calls: AtomicUsize,
    }

    impl Model for CountingModel {
        fn has_vision(&self) -> bool {
            false
        }

        fn has_adapter(&self) -> bool {
            true
        }

        fn generate(
            &self,
            _: &GenerateRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(GenerateOutput {
                text: "chat()".to_owned(),
                decision_prob: Some(1.0),
                tokens_generated: 1,
            })
        }
    }

    struct ScriptedTestModel {
        ir: String,
    }

    impl Model for ScriptedTestModel {
        fn has_vision(&self) -> bool {
            false
        }

        fn has_adapter(&self) -> bool {
            true
        }

        fn generate(
            &self,
            req: &GenerateRequest,
            on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            if req.gbnf_grammar.is_some() {
                Ok(GenerateOutput {
                    text: self.ir.clone(),
                    decision_prob: Some(1.0),
                    tokens_generated: 4,
                })
            } else {
                on_token("ok");
                Ok(GenerateOutput {
                    text: "ok".to_owned(),
                    decision_prob: Some(1.0),
                    tokens_generated: 1,
                })
            }
        }
    }

    struct MultiMatchDoor;

    impl VaultDoor for MultiMatchDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _: &str,
        ) -> Result<SavepointPreview, crate::check::CheckError> {
            Ok(SavepointPreview {
                proposal: Proposal {
                    id: "p1".to_owned(),
                    op: calls[0].op.clone(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: true,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec![format!("Preview {}", calls[0].op)],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec![format!("Preview {}", calls[0].op)],
            })
        }

        fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }

        fn execute_query(&self, query: &QueryCall, _: &str) -> Result<QueryResult, String> {
            let cards = vec![
                Card::new("reminders", "task", "id-1", "Pay rent"),
                Card::new("reminders", "task", "id-2", "Book dentist"),
            ];
            Ok(QueryResult {
                working_set: WorkingSet {
                    handle: String::new(),
                    kind: query.kind.clone(),
                    predicate: "{}".to_owned(),
                    sort: "updated_at DESC".to_owned(),
                    total_count: cards.len() as u64,
                    cursor: None,
                    entity_ids: Vec::new(),
                },
                cards,
                has_more: false,
                summary: None,
                next_page_count: None,
            })
        }

        fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
    }

    #[test]
    fn cancelling_during_grounding_returns_cancelled_without_calling_model() {
        let cancel = CancelFlag::new();
        let door = CancelDuringGroundingDoor {
            cancel: cancel.clone(),
        };
        let model = CountingModel {
            calls: AtomicUsize::new(0),
        };
        let mut state = SessionState::default();
        let err = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "What is on my calendar today?",
                &[],
                None,
                "UTC",
                cancel,
                &mut |_| {},
            )
            .unwrap_err();
        assert!(matches!(err, ModelError::Cancelled));
        assert_eq!(model.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unfiltered_destructive_nested_find_on_singular_request_asks_for_target_without_proposal() {
        let model = ScriptedTestModel {
            ir: "do(entity.trash(id=find(task)))".to_owned(),
        };
        let door = MultiMatchDoor;
        for request in [
            "Delete it",
            "Delete the reminder that repeats every Monday",
            "Delete the reminder to call all contacts",
            "Delete my all-day reminder",
        ] {
            let mut state = SessionState::default();
            let out = TurnEngine::compiled()
                .run_turn(
                    &model,
                    &door,
                    &mut state,
                    request,
                    &[],
                    None,
                    "UTC",
                    CancelFlag::new(),
                    &mut |_| {},
                )
                .expect("turn runs");
            match out {
                TurnOutcome::Answered { text, pending, .. } => {
                    assert!(pending.is_none(), "must not propose blind delete: {text}");
                    assert!(text.contains("Which item"));
                }
                other => panic!("unexpected outcome: {other:?}"),
            }
        }
    }

    #[test]
    fn filtered_destructive_nested_find_on_singular_request_asks_with_named_choices() {
        let model = ScriptedTestModel {
            ir: "do(entity.trash(id=find(task, status=open)))".to_owned(),
        };
        let door = MultiMatchDoor;
        let mut bare_state = SessionState::default();
        let bare_out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut bare_state,
                "Delete it",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("turn runs");
        assert!(
            matches!(
                bare_out,
                TurnOutcome::Answered {
                    pending: None,
                    ref chips,
                    ref text,
                    ..
                } if chips.is_empty() && text.contains("Which item")
            ),
            "context-free Delete it must not surface unrelated choices: {bare_out:?}"
        );
        for request in [
            "Delete the reminder that repeats every Monday",
            "Delete the reminder to call all contacts",
            "Delete my all-day reminder",
        ] {
            let mut state = SessionState::default();
            let out = TurnEngine::compiled()
                .run_turn(
                    &model,
                    &door,
                    &mut state,
                    request,
                    &[],
                    None,
                    "UTC",
                    CancelFlag::new(),
                    &mut |_| {},
                )
                .expect("turn runs");
            match out {
                TurnOutcome::Answered {
                    pending: Some(p),
                    chips,
                    ..
                } => {
                    assert!(!p.ready, "singular multi-match must not enable Apply");
                    assert_eq!(chips.len(), 2);
                    assert_eq!(chips[0].label, "Pay rent");
                    assert_eq!(chips[1].label, "Book dentist");
                }
                other => panic!("unexpected outcome: {other:?}"),
            }
        }
    }

    #[test]
    fn bulk_quantifier_allows_unfiltered_trash_all_reminders() {
        let model = ScriptedTestModel {
            ir: "do(entity.trash(id=find(task)))".to_owned(),
        };
        let door = MultiMatchDoor;
        let mut state = SessionState::default();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "Delete all my reminders",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("turn runs");
        assert!(matches!(
            out,
            TurnOutcome::Answered {
                pending: Some(ref p),
                ..
            } if p.ready
        ));
    }

    #[test]
    fn calc_non_numeric_falls_back_to_grounded_chat() {
        struct NonNumericCalcDoor;

        impl VaultDoor for NonNumericCalcDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unreachable!()
            }

            fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }

            fn execute_query(&self, query: &QueryCall, _: &str) -> Result<QueryResult, String> {
                if query.kind == "aggregate" {
                    return Err("Notes have no numeric field to total.".to_owned());
                }
                Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@s1".to_owned(),
                        kind: "note".to_owned(),
                        predicate: "title='Lease renewal'".to_owned(),
                        sort: "updated_at DESC".to_owned(),
                        total_count: 1,
                        cursor: None,
                        entity_ids: vec![[1u8; 16]],
                    },
                    cards: vec![
                        Card::new("notes", "note", "n1", "Lease renewal")
                            .subtitle("Rent goes up 3% from January."),
                    ],
                    has_more: false,
                    next_page_count: None,
                    summary: None,
                })
            }

            fn grounded_cards(
                &self,
                _: &Handle,
                _: &SessionState,
                _: &str,
            ) -> Result<Vec<Card>, String> {
                Ok(vec![
                    Card::new("notes", "note", "n1", "Lease renewal")
                        .subtitle("Rent goes up 3% from January."),
                ])
            }

            fn grounding(
                &self,
                _: &str,
                _: &SessionState,
            ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
                Ok((Vec::new(), None))
            }

            fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
        }

        let model = ScriptedTestModel {
            ir: "calc(@s1, sum, amount)".to_owned(),
        };
        let mut state = SessionState::default();
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "note".to_owned(),
            predicate: "title='Lease renewal'".to_owned(),
            sort: "updated_at DESC".to_owned(),
            total_count: 1,
            cursor: None,
            entity_ids: vec![[1u8; 16]],
        });
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &NonNumericCalcDoor,
                &mut state,
                "How much will my rent increase?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("fallback succeeds");
        assert!(matches!(out, TurnOutcome::Answered { ref text, .. } if text == "ok"));
    }

    #[test]
    fn pagination_followup_advances_working_set_without_model() {
        struct PageDoor;

        impl VaultDoor for PageDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unreachable!()
            }

            fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }

            fn execute_query(&self, query: &QueryCall, _: &str) -> Result<QueryResult, String> {
                assert_eq!(query.kind, "page");
                assert_eq!(query.within, Some(Handle::Set("@s1".to_owned())));
                Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@s1".to_owned(),
                        kind: "task".to_owned(),
                        predicate: "due='today'".to_owned(),
                        sort: "updated_at DESC".to_owned(),
                        total_count: 12,
                        cursor: None,
                        entity_ids: Vec::new(),
                    },
                    cards: vec![Card::new("reminders", "task", "t7", "Seventh task")],
                    has_more: false,
                    next_page_count: None,
                    summary: None,
                })
            }

            fn grounding(
                &self,
                _: &str,
                _: &SessionState,
            ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
                Ok((Vec::new(), None))
            }

            fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
        }

        let model = CountingModel {
            calls: AtomicUsize::new(0),
        };
        let mut state = SessionState::default();
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "task".to_owned(),
            predicate: "due='today'".to_owned(),
            sort: "updated_at DESC".to_owned(),
            total_count: 12,
            cursor: Some("c1".to_owned()),
            entity_ids: Vec::new(),
        });
        state.active_page = Some(page_chip_id(&state.working_sets[0]));
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &PageDoor,
                &mut state,
                "Show me the other six",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("pagination follow-up succeeds");
        assert_eq!(model.calls.load(Ordering::SeqCst), 0);
        assert!(matches!(out, TurnOutcome::Answered { cards, .. } if cards.len() == 1));
        assert!(active_page_set(&state).is_none());
    }

    #[test]
    fn pagination_requires_a_navigation_request() {
        assert!(is_pagination_followup("Show me the rest."));
        assert!(is_pagination_followup("Can I see the next page please?"));
        assert!(!is_pagination_followup("Show me the rest of my notes"));
        assert!(!is_pagination_followup("Show more photos from Goa"));
        assert!(!is_pagination_followup("Delete the other six"));
        assert!(!is_pagination_followup("What is the resting heart rate?"));
        assert!(!is_pagination_followup("Show me the restaurant notes"));
    }

    #[test]
    fn multiline_note_summary_keeps_checklist_at_column_zero() {
        let cards = vec![
            Card::new("notes", "note", "n1", "Packing list")
                .subtitle("- [x] Adapter\n- [ ] Rain jacket\n- [ ] Sunscreen"),
        ];
        let query = QueryCall {
            kind: "note".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: None,
        };
        let summary = format_query_summary(&query, "note", 1, &cards);
        assert_eq!(
            summary,
            "Found 1 note: Packing list\n\n- [x] Adapter\n- [ ] Rain jacket\n- [ ] Sunscreen"
        );
    }

    #[test]
    fn grounded_chat_returns_checked_source_cards() {
        struct ChatCardDoor;

        impl VaultDoor for ChatCardDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unreachable!()
            }

            fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }

            fn execute_query(&self, _: &QueryCall, _: &str) -> Result<QueryResult, String> {
                unreachable!()
            }

            fn grounded_cards(
                &self,
                _: &Handle,
                _: &SessionState,
                _: &str,
            ) -> Result<Vec<Card>, String> {
                Ok(vec![
                    Card::new("notes", "note", "n1", "A quiet start")
                        .subtitle("Walked around Cubbon Park this morning."),
                ])
            }

            fn grounding(
                &self,
                _: &str,
                _: &SessionState,
            ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
                Ok((Vec::new(), None))
            }

            fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
        }

        let model = ScriptedTestModel {
            ir: "chat(@s1)".to_owned(),
        };
        let mut state = SessionState::default();
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "note".to_owned(),
            predicate: "query='Cubbon Park'".to_owned(),
            sort: String::new(),
            total_count: 1,
            cursor: None,
            entity_ids: vec![[3u8; 16]],
        });
        let mut seen_cards = Vec::new();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &ChatCardDoor,
                &mut state,
                "What did I write in my journal about Cubbon Park?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |ev| {
                    if let TurnEvent::Cards(c) = ev {
                        seen_cards = c;
                    }
                },
            )
            .expect("grounded chat succeeds");
        match out {
            TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].title, "A quiet start");
                assert_eq!(seen_cards.len(), 1);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    struct Beat1RouterModel {
        routed_ir: &'static str,
        prob: Option<f32>,
        chat_reply: &'static str,
        last_system: std::sync::Mutex<Option<String>>,
        last_dynamic: std::sync::Mutex<Option<String>>,
        chat_calls: AtomicUsize,
    }

    impl Beat1RouterModel {
        fn new(routed_ir: &'static str) -> Self {
            Self {
                routed_ir,
                prob: Some(0.95),
                chat_reply: "ok",
                last_system: std::sync::Mutex::new(None),
                last_dynamic: std::sync::Mutex::new(None),
                chat_calls: AtomicUsize::new(0),
            }
        }
    }

    impl Model for Beat1RouterModel {
        fn generate(
            &self,
            req: &GenerateRequest,
            _on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            match req.lora_mode {
                LoraMode::On => Ok(GenerateOutput {
                    text: self.routed_ir.to_owned(),
                    decision_prob: self.prob,
                    tokens_generated: 4,
                }),
                LoraMode::Off => {
                    self.chat_calls.fetch_add(1, Ordering::SeqCst);
                    *self.last_system.lock().unwrap() = Some(req.static_prefix.clone());
                    *self.last_dynamic.lock().unwrap() = Some(req.dynamic_prompt.clone());
                    Ok(GenerateOutput {
                        text: self.chat_reply.to_owned(),
                        decision_prob: None,
                        tokens_generated: 4,
                    })
                }
            }
        }

        fn has_vision(&self) -> bool {
            false
        }

        fn has_adapter(&self) -> bool {
            true
        }
    }

    type QueryHandler = Box<dyn Fn(&QueryCall) -> Result<QueryResult, String> + Send + Sync>;

    struct Beat1Door {
        grounding_hits: Vec<CeixHit>,
        query_fn: QueryHandler,
        full_texts: BTreeMap<(String, String), String>,
        trashed: BTreeMap<(String, String), String>,
        cards_by_id: BTreeMap<String, Vec<Card>>,
    }

    impl Beat1Door {
        fn empty(query_fn: QueryHandler) -> Self {
            Self {
                grounding_hits: Vec::new(),
                query_fn,
                full_texts: BTreeMap::new(),
                trashed: BTreeMap::new(),
                cards_by_id: BTreeMap::new(),
            }
        }
    }

    impl VaultDoor for Beat1Door {
        fn dry_run_savepoint(
            &self,
            _: &[ActCall],
            _: &str,
        ) -> Result<SavepointPreview, crate::check::CheckError> {
            unreachable!()
        }

        fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }

        fn execute_query(&self, query: &QueryCall, _: &str) -> Result<QueryResult, String> {
            (self.query_fn)(query)
        }

        fn grounding(
            &self,
            _: &str,
            _: &SessionState,
        ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
            Ok((self.grounding_hits.clone(), None))
        }

        fn full_record_text(&self, kind: &str, id: &str) -> Option<String> {
            self.full_texts
                .get(&(kind.to_owned(), id.to_owned()))
                .cloned()
        }

        fn trashed_match(&self, kind: &str, query: &str) -> Option<String> {
            self.trashed
                .get(&(kind.to_owned(), query.to_ascii_lowercase()))
                .cloned()
        }

        fn grounded_cards(
            &self,
            context: &Handle,
            state: &SessionState,
            tz: &str,
        ) -> Result<Vec<Card>, String> {
            match context {
                Handle::Entity(h) => {
                    let ent = state
                        .salience_ring
                        .iter()
                        .find(|e| e.handle == *h)
                        .ok_or_else(|| "missing".to_owned())?;
                    Ok(self
                        .cards_by_id
                        .get(&ent.entity_id)
                        .cloned()
                        .unwrap_or_default())
                }
                Handle::Set(h) => {
                    let ws = state
                        .working_set(h)
                        .ok_or_else(|| "missing set".to_owned())?;
                    Ok(self
                        .cards_by_id
                        .get(&ws.handle)
                        .or_else(|| self.cards_by_id.get(&ws.kind))
                        .cloned()
                        .unwrap_or_default())
                }
                _ => {
                    let _ = tz;
                    Ok(Vec::new())
                }
            }
        }

        fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
    }

    fn ws(kind: &str, total_count: u64) -> WorkingSet {
        WorkingSet {
            handle: String::new(),
            kind: kind.to_owned(),
            predicate: String::new(),
            sort: String::new(),
            total_count,
            cursor: None,
            entity_ids: Vec::new(),
        }
    }

    #[test]
    fn external_send_boundary_blocks_touch_log_and_preserves_trace() {
        let model = Beat1RouterModel::new("do(touch.log(person_id=@e1, summary=\"late\"))");
        let mut door = Beat1Door::empty(Box::new(|_| unreachable!()));
        door.grounding_hits.push(CeixHit {
            kind: "person".to_owned(),
            entity_id: "01900000-0000-7000-8000-0000000000a1".to_owned(),
            title: "Ana".to_owned(),
            exact: true,
        });
        let mut state = SessionState::default();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "Send Ana a message saying I'll be late",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("boundary turn succeeds");
        match out {
            TurnOutcome::Answered { text, pending, .. } => {
                assert!(pending.is_none());
                assert!(text.contains("cannot send texts"), "{text}");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        let trace = state.last_trace.as_ref().expect("trace recorded");
        assert_eq!(trace.outcome_kind, "answered");
        assert_eq!(
            trace.guard_status.as_deref(),
            Some("external_send_boundary")
        );
    }

    #[test]
    fn external_send_boundary_blocks_plain_chat_route() {
        let model = Beat1RouterModel::new("chat()");
        let door = Beat1Door::empty(Box::new(|_| unreachable!()));
        let mut state = SessionState::default();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "Send Ana a message saying I'll be late",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("boundary turn succeeds");
        match out {
            TurnOutcome::Answered { text, pending, .. } => {
                assert!(pending.is_none());
                assert!(text.contains("cannot send texts"), "{text}");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[test]
    fn scoped_empty_trashed_notice_pagination_and_compose_prefix_work() {
        let mut door = Beat1Door::empty(Box::new(|_| {
            Ok(QueryResult {
                working_set: ws("task", 0),
                cards: Vec::new(),
                has_more: false,
                summary: None,
                next_page_count: None,
            })
        }));
        door.trashed.insert(
            ("task".to_owned(), "call mira".to_owned()),
            "Call Mira".to_owned(),
        );
        let q = QueryCall {
            kind: "task".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::from([(
                "query".to_owned(),
                SlotValue::Text("call mira".to_owned()),
            )]),
            aggregate: None,
            page: None,
        };
        let empty = format_empty_query_summary(&q, "task", &door);
        assert_eq!(
            empty,
            "No active tasks matching \"call mira\" in Reminders. Found \"Call Mira\" in Trash."
        );

        let page_q = QueryCall {
            kind: "page".to_owned(),
            within: Some(Handle::Set("@s1".to_owned())),
            exclude: Vec::new(),
            filters: BTreeMap::new(),
            aggregate: None,
            page: Some(6),
        };
        let page_cards = vec![
            Card::new("reminders", "task", "t1", "A"),
            Card::new("reminders", "task", "t2", "B"),
        ];
        assert_eq!(
            format_query_summary(&page_q, "task", 8, &page_cards),
            "Showing 2 more tasks (8 total)."
        );

        let compose_model = Beat1RouterModel::new("chat()");
        let mut st = SessionState::default();
        let empty_door = Beat1Door::empty(Box::new(|_| unreachable!()));
        TurnEngine::compiled()
            .run_turn(
                &compose_model,
                &empty_door,
                &mut st,
                "Draft a short thank-you text to Ana for lunch. Don't send it.",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("compose chat succeeds");
        let sys = compose_model.last_system.lock().unwrap().clone().unwrap();
        assert!(sys.contains("ready to use"), "{sys}");

        let cap_model = Beat1RouterModel::new("chat()");
        let mut st2 = SessionState::default();
        let cap_out = TurnEngine::compiled()
            .run_turn(
                &cap_model,
                &empty_door,
                &mut st2,
                "What can you help me with?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("capability reply succeeds");
        assert!(cap_model.last_system.lock().unwrap().is_none());
        assert!(
            matches!(
                cap_out,
                TurnOutcome::Answered { ref text, .. }
                    if text.contains("Calendar, Reminders, Notes")
                        && text.contains("can't send external messages")
            ),
            "{cap_out:?}"
        );

        let open_model = Beat1RouterModel::new("chat()");
        let mut st3 = SessionState::default();
        TurnEngine::compiled()
            .run_turn(
                &open_model,
                &empty_door,
                &mut st3,
                "Tell me a quick joke",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("open chat succeeds");
        let open_sys = open_model.last_system.lock().unwrap().clone().unwrap();
        assert!(
            open_sys.contains("Calendar, Reminders, Notes"),
            "{open_sys}"
        );

        // Verify TurnTrace is preserved on Refused (unparsable IR).
        let bad_model = Beat1RouterModel::new("not valid ir ((");
        let mut bad_state = SessionState::default();
        let refused = TurnEngine::compiled()
            .run_turn(
                &bad_model,
                &empty_door,
                &mut bad_state,
                "hello",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("unparsable returns refused");
        assert!(matches!(refused, TurnOutcome::Refused { .. }));
        let trace = bad_state
            .last_trace
            .as_ref()
            .expect("trace saved on refused");
        assert_eq!(trace.outcome_kind, "refused");
        assert_eq!(trace.failure_reason.as_deref(), Some("unparsable"));
    }

    #[test]
    fn low_margin_read_states_assumption_and_write_asks_before_preview() {
        let primary_read = parse_ir("find(daily_figure, metric=exercise_min, day=@d1)").unwrap();
        let alt_read = parse_ir("find(daily_figure, metric=steps, day=@d1)").unwrap();
        let note = low_margin_read_assumption(&primary_read.ir, 0.47, Some(&alt_read))
            .expect("low-margin read must state assumption");
        assert_eq!(note, "Showing exercise minutes. Did you mean steps?");
        assert!(low_margin_read_assumption(&primary_read.ir, 0.95, Some(&alt_read)).is_none());

        let primary_write = parse_ir("do(task.cancel(id=@e1))").unwrap();
        let alt_write = parse_ir("do(task.complete(id=@e1))").unwrap();
        let ask = low_margin_write_clarification(&primary_write.ir, 0.55, Some(&alt_write))
            .expect("low-margin write must ask before preview");
        assert!(
            ask.0.contains("Cancel reminder") && ask.0.contains("Mark reminder done"),
            "{ask:?}"
        );
        assert_eq!(ask.1.len(), 2);
        assert!(
            low_margin_write_clarification(&primary_write.ir, 0.92, Some(&alt_write)).is_none()
        );

        let bundled = parse_ir("do(event.cancel(id=@e1), entity.empty_trash())").unwrap();
        let bundled_alt = parse_ir("do(event.cancel(id=@e1), entity.trash(id=@e1))").unwrap();
        let held = low_margin_write_clarification(&bundled.ir, 0.99, Some(&bundled_alt))
            .expect("empty trash never rides along with another change");
        assert!(held.0.contains("Trash"));

        let second_step = parse_ir("do(task.complete(id=@e1), task.add(title=$1))").unwrap();
        let second_alt = parse_ir("do(task.complete(id=@e1), note.create(title=$1))").unwrap();
        assert!(
            low_margin_write_clarification(&second_step.ir, 0.40, Some(&second_alt))
                .is_some_and(|ask| ask.0.contains("create note") && ask.1.len() == 2)
        );

        let carried_trash = parse_ir("do(entity.trash(id=@s1))").unwrap();
        assert!(low_margin_write_clarification(&carried_trash.ir, 0.69, None).is_some());
        assert!(low_margin_write_clarification(&carried_trash.ir, 0.95, None).is_none());
        let soft_add = parse_ir("do(task.add(title=\"Call mom\"))").unwrap();
        assert!(low_margin_write_clarification(&soft_add.ir, 0.69, None).is_none());

        let ungrounded_set_trash =
            parse_ir("do(entity.trash(id=find(task, within=@s1, tag=\"lemons\")))").unwrap();
        let empty_grounded = GroundedTurn::default();
        assert!(
            ungrounded_destructive_set_clarification(&ungrounded_set_trash.ir, &empty_grounded)
                .is_some(),
            "ungrounded destructive write over @s1 must ask even at 100% confidence"
        );
        let dated_grounded = GroundedTurn {
            values: vec![crate::ground::ExtractedValue {
                handle: "@d1".to_owned(),
                kind: ValueKind::Date,
                raw: "yesterday".to_owned(),
                normalized: "2026-12-16".to_owned(),
                from_prior_reply: false,
                from_ocr: false,
            }],
            ..GroundedTurn::default()
        };
        assert!(
            ungrounded_destructive_set_clarification(&ungrounded_set_trash.ir, &dated_grounded)
                .is_none()
        );
    }

    #[test]
    fn guards_catch_stale_set_chat_target_exact_title_and_availability() {
        let g_stale = GroundedTurn {
            values: vec![crate::ground::ExtractedValue {
                handle: "@d1".to_owned(),
                kind: ValueKind::Date,
                raw: "yesterday".to_owned(),
                normalized: "2026-12-16".to_owned(),
                from_prior_reply: false,
                from_ocr: false,
            }],
            ..GroundedTurn::default()
        };
        let reused_ir = parse_ir("calc(@s1, min, amount)").unwrap();
        assert_eq!(
            g_stale
                .unused_grounded_values(&reused_ir.ir, crate::manifest::compiled_manifest())
                .into_iter()
                .map(|v| v.raw.as_str())
                .collect::<Vec<_>>(),
            vec!["yesterday"]
        );
        let fresh_ir =
            parse_ir("calc(find(transaction, posted=@d1, flow=outflow), sum, amount)").unwrap();
        assert!(
            g_stale
                .unused_grounded_values(&fresh_ir.ir, crate::manifest::compiled_manifest())
                .is_empty()
        );

        // A3: generalized unused grounded date check catches Find dropping yesterday (#10)
        // while allowing event.cancel (#3) which has no date slot in its schema.
        let g_two_days = GroundedTurn {
            values: vec![
                crate::ground::ExtractedValue {
                    handle: "@d1".to_owned(),
                    kind: ValueKind::Date,
                    raw: "today".to_owned(),
                    normalized: "2026-12-17".to_owned(),
                    from_prior_reply: false,
                    from_ocr: false,
                },
                crate::ground::ExtractedValue {
                    handle: "@d2".to_owned(),
                    kind: ValueKind::Date,
                    raw: "yesterday".to_owned(),
                    normalized: "2026-12-16".to_owned(),
                    from_prior_reply: false,
                    from_ocr: false,
                },
            ],
            ..GroundedTurn::default()
        };
        let half_steps = parse_ir("find(daily_figure, metric=steps, day=@d1)").unwrap();
        let cat = CatalogManifest::compiled();
        assert_eq!(
            g_two_days
                .unused_grounded_values(&half_steps.ir, &cat)
                .iter()
                .map(|v| v.handle.as_str())
                .collect::<Vec<_>>(),
            vec!["@d2"]
        );
        let cancel_ev = parse_ir("do(event.cancel(id=@e1))").unwrap();
        assert!(
            g_stale
                .unused_grounded_values(&cancel_ev.ir, &cat)
                .is_empty(),
            "event.cancel has no date schema slot, so tomorrow context must not block"
        );

        // A4: reject catalog field names and grounded date spans inside query= (#36, #37),
        // while permitting follow-up merchant query (#26).
        let due_first = parse_ir("find(task, status=open, query=\"due_before\")").unwrap();
        assert!(
            ungrounded_query_text_clarification(
                &due_first.ir,
                &GroundedTurn::default(),
                "which reminder is due first",
                &SessionState::default(),
                &cat,
            )
            .is_some()
        );
        let weekend_q = parse_ir("find(task, status=open, query=\"weekend\")").unwrap();
        let g_weekend = GroundedTurn {
            values: vec![crate::ground::ExtractedValue {
                handle: "@d1".to_owned(),
                kind: ValueKind::Date,
                raw: "this weekend".to_owned(),
                normalized: "2026-12-19..2026-12-20".to_owned(),
                from_prior_reply: false,
                from_ocr: false,
            }],
            ..GroundedTurn::default()
        };
        assert!(
            ungrounded_query_text_clarification(
                &weekend_q.ir,
                &g_weekend,
                "what's due this weekend",
                &SessionState::default(),
                &cat,
            )
            .is_some()
        );
        let uber_followup =
            parse_ir("calc(find(transaction, query=\"uber\", posted=@d1), sum, amount)").unwrap();
        let mut st_uber = SessionState::default();
        st_uber.recent_turns.push(crate::state::RecentTurn {
            user: "how much did i spend on uber last week".to_owned(),
            assistant: "Nothing matched.".to_owned(),
        });
        assert!(
            ungrounded_query_text_clarification(
                &uber_followup.ir,
                &GroundedTurn::default(),
                "and how about this month",
                &st_uber,
                &cat,
            )
            .is_none()
        );

        let mixed_grounded = GroundedTurn {
            user_text: "tick off rain jacket in the packing list note".to_owned(),
            entities: vec![
                EntityHandle {
                    handle: "@e1".to_owned(),
                    kind: "note".to_owned(),
                    entity_id: "n-pack".to_owned(),
                    title: "Packing list".to_owned(),
                    exact: true,
                    last_committed: false,
                    deleted: false,
                },
                EntityHandle {
                    handle: "@e3".to_owned(),
                    kind: "note".to_owned(),
                    entity_id: "n-lisbon".to_owned(),
                    title: "Lisbon trip".to_owned(),
                    exact: false,
                    last_committed: false,
                    deleted: false,
                },
            ],
            ..GroundedTurn::default()
        };
        let wrong_note_call = vec![ActCall {
            op: "note.edit".to_owned(),
            slots: BTreeMap::from([(
                "id".to_owned(),
                SlotValue::Handle(Handle::Entity("@e3".to_owned())),
            )]),
        }];
        let promoted = promote_ambiguous_write_target(
            &wrong_note_call,
            &mixed_grounded,
            &mixed_grounded.user_text,
        )
        .expect("exact-named entity over non-exact target promotes to Choice");
        assert_eq!(promoted.1.candidates[0].entity_id, "n-pack");
        assert_eq!(promoted.1.candidates[1].entity_id, "n-lisbon");
        assert!(
            exact_title_over(&mixed_grounded.entities[1], &mixed_grounded, |_| true)
                .is_some_and(|e| e.entity_id == "n-pack")
        );

        let mut overlapping = Card::new("calendar", "event", "e1", "Design review");
        overlapping.subtitle = "2026-12-18T13:30–2026-12-18T14:30 confirmed".to_owned();
        overlapping.said = "tomorrow 13:30–14:30".to_owned();
        let mut earlier = Card::new("calendar", "event", "e2", "Standup");
        earlier.subtitle = "2026-12-18T10:00–2026-12-18T11:00 confirmed".to_owned();
        earlier.said = "tomorrow 10:00–11:00".to_owned();
        let mut cancelled = Card::new("calendar", "event", "e3", "Cancelled sync");
        cancelled.subtitle = "2026-12-18T14:00–2026-12-18T15:00 cancelled".to_owned();

        let busy =
            format_availability_verdict("2026-12-18T14:00", &[overlapping, earlier.clone()], "UTC")
                .expect("busy verdict");
        assert!(busy.starts_with("No, you're busy at 14:00"));
        assert!(busy.contains("Design review"));

        let free_with_other =
            format_availability_verdict("2026-12-18T14:00", &[earlier, cancelled], "UTC")
                .expect("free verdict");
        assert!(free_with_other.starts_with("Yes, you're free at 14:00"));
        assert!(free_with_other.contains("Standup"));

        let free_empty =
            format_availability_verdict("2026-12-18T14:00", &[], "UTC").expect("empty verdict");
        assert!(free_empty.starts_with("Yes, you're free at 14:00"));

        let items = checklist_items("# Packing list\n- [x] Passport\n- [ ] Charger\n- [ ] Jacket")
            .expect("checklist parsed");
        assert_eq!(items.0, vec!["Charger", "Jacket"]);
        assert_eq!(items.1, vec!["Passport"]);
        assert!(checklist_items("Just prose notes\n- [ ] One item").is_none());

        let mut next_ev = QueryCall {
            kind: "event".to_owned(),
            within: None,
            exclude: Vec::new(),
            filters: BTreeMap::from([(
                "query".to_owned(),
                SlotValue::Text("next meeting".to_owned()),
            )]),
            aggregate: None,
            page: None,
        };
        apply_upcoming_event_sort(&mut next_ev, "wats my nxt meeting");
        assert_eq!(
            next_ev.filters.get("sort"),
            Some(&SlotValue::Enum("upcoming".to_owned()))
        );
        assert!(!next_ev.filters.contains_key("query"));
    }

    #[test]
    fn ambiguous_write_target_promotes_same_kind_siblings_unless_full_title_named() {
        let grounded = GroundedTurn {
            user_text: "get rid of the passport one".to_owned(),
            ocr_lines: Vec::new(),
            values: Vec::new(),
            entities: vec![
                EntityHandle {
                    handle: "@e1".to_owned(),
                    kind: "task".to_owned(),
                    entity_id: "t-done".to_owned(),
                    title: "Passport".to_owned(),
                    exact: false,
                    last_committed: false,
                    deleted: false,
                },
                EntityHandle {
                    handle: "@e2".to_owned(),
                    kind: "task".to_owned(),
                    entity_id: "t-open".to_owned(),
                    title: "Renew passport".to_owned(),
                    exact: false,
                    last_committed: false,
                    deleted: false,
                },
            ],
            ambiguous: Vec::new(),
            visible_ids: Vec::new(),
        };
        let call = vec![ActCall {
            op: "task.cancel".to_owned(),
            slots: BTreeMap::from([(
                "id".to_owned(),
                SlotValue::Handle(Handle::Entity("@e1".to_owned())),
            )]),
        }];
        let promoted =
            promote_ambiguous_write_target(&call, &grounded, "get rid of the passport one")
                .expect("overlapping sibling must promote to choice");
        assert_eq!(promoted.1.candidates.len(), 2);

        let explicit_call = vec![ActCall {
            op: "task.complete".to_owned(),
            slots: BTreeMap::from([(
                "id".to_owned(),
                SlotValue::Handle(Handle::Entity("@e2".to_owned())),
            )]),
        }];
        assert!(
            promote_ambiguous_write_target(&explicit_call, &grounded, "tick off renew passport")
                .is_none(),
            "explicit multi-word title should not nag"
        );
    }
}
