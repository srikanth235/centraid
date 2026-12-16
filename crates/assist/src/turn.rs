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
    fn dry_run_savepoint(&self, calls: &[ActCall], tz: &str) -> Result<SavepointPreview, String>;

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
            if is_live_weather_request(user_text) {
                trace.selected_ir = Some("chat()".to_owned());
                trace.guard_status = Some("weather_boundary".to_owned());
                let outcome = TurnOutcome::Answered {
                    text: WEATHER_BOUNDARY.to_owned(),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                };
                finalize_trace(&mut trace, &outcome, None);
                record_trace(state, trace);
                return Ok(outcome);
            }
            if is_gibberish_input(user_text) {
                trace.selected_ir = Some("chat()".to_owned());
                trace.guard_status = Some("gibberish_boundary".to_owned());
                let outcome = TurnOutcome::Answered {
                    text: GIBBERISH_BOUNDARY.to_owned(),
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

        if ocr_lines.is_empty()
            && vision.is_none()
            && state.pending_proposal.is_none()
            && let Some((first_q, second_q)) = split_compound_read(user_text)
        {
            let mut s1 = state.clone();
            let mut s2 = state.clone();
            let out1 = self.compile_turn(
                model,
                door,
                &mut s1,
                &first_q,
                &[],
                None,
                tz,
                cancel.clone(),
                &mut |_| {},
            )?;
            let out2 = self.compile_turn(
                model,
                door,
                &mut s2,
                &second_q,
                &[],
                None,
                tz,
                cancel.clone(),
                &mut |_| {},
            )?;
            if let (
                TurnOutcome::Answered {
                    text: t1,
                    cards: c1,
                    pending: None,
                    ..
                },
                TurnOutcome::Answered {
                    text: t2,
                    cards: c2,
                    pending: None,
                    ..
                },
            ) = (out1, out2)
            {
                let mut cards = Vec::new();
                for card in c1.into_iter().take(4).chain(c2.into_iter().take(2)) {
                    if !cards.iter().any(|existing: &Card| existing.id == card.id) {
                        cards.push(card);
                    }
                }
                let combined = format!("{t1}\n\n{t2}");
                if !cards.is_empty() {
                    on_event(TurnEvent::Cards(cards.clone()));
                }
                on_event(TurnEvent::Token(combined.clone()));
                let outcome = TurnOutcome::Answered {
                    text: combined,
                    cards,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                };
                trace.guard_status = Some("compound_read_split".to_owned());
                finalize_trace(&mut trace, &outcome, None);
                record_trace(state, trace);
                return Ok(outcome);
            }
        }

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

        if ocr_lines.is_empty()
            && vision.is_none()
            && state.pending_proposal.is_none()
            && is_date_only_followup(user_text, &grounded)
            && let Some(prev) = state.last_query.clone()
            && let Some(date_val) = grounded
                .values
                .iter()
                .find(|v| v.kind == crate::ground::ValueKind::Date)
        {
            let date_key = prev
                .filters
                .keys()
                .find(|k| is_date_filter_key(k))
                .cloned()
                .unwrap_or_else(|| default_date_filter_key(&prev.kind).to_owned());
            let mut filters = BTreeMap::new();
            filters.insert(date_key, SlotValue::Text(date_val.normalized.clone()));
            carry_forward_non_date_filters(&mut filters, &prev.filters);
            let query = QueryCall {
                kind: prev.kind.clone(),
                within: None,
                exclude: Vec::new(),
                filters,
                aggregate: None,
                page: None,
            };
            trace.guard_status = Some("date_only_followup".to_owned());
            let outcome = if let Some(agg) = prev.aggregate.clone() {
                match door.execute_scoped_query(&query, state, tz) {
                    Ok(res) => {
                        let set_handle = Handle::Set(state.register_working_set(res.working_set));
                        let mut agg_filters = BTreeMap::new();
                        if let Some(ref field) = prev.agg_field {
                            agg_filters.insert("field".to_owned(), SlotValue::Enum(field.clone()));
                        }
                        let agg_query = QueryCall {
                            kind: "aggregate".to_owned(),
                            within: Some(set_handle),
                            exclude: Vec::new(),
                            filters: agg_filters,
                            aggregate: Some(agg.clone()),
                            page: None,
                        };
                        let out = self.run_query(&agg_query, door, state, tz, on_event);
                        if matches!(&out, TurnOutcome::Answered { .. }) {
                            state.last_query = Some(snapshot_query(
                                &query,
                                &query.kind,
                                Some(agg),
                                prev.agg_field.clone(),
                            ));
                        }
                        out
                    }
                    Err(detail) => TurnOutcome::Refused {
                        reason: "query_failed".to_owned(),
                        detail,
                    },
                }
            } else {
                let out = self.run_query(&query, door, state, tz, on_event);
                if matches!(&out, TurnOutcome::Answered { .. }) {
                    state.last_query = Some(snapshot_query(&query, &query.kind, None, None));
                }
                out
            };
            finalize_trace(&mut trace, &outcome, None);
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
        let best = AstGuard::pick_best_beam(&candidates, &grounded).unwrap_or(0);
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

        if let Some(clarify) =
            low_margin_write_clarification(&chosen.ir, chosen_prob, runner_up.as_ref())
        {
            trace.guard_status = Some("low_margin_write".to_owned());
            let outcome = TurnOutcome::Answered {
                text: clarify,
                cards: Vec::new(),
                chips: Vec::new(),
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
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        match parsed.ir {
            IntentIr::Do(mut calls) => {
                if calls.iter().any(|c| c.op == "touch.log") && is_external_send_request(user_text)
                {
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
                        return Ok(TurnOutcome::Answered {
                            text: NOTHING_FOUND.to_owned(),
                            cards: Vec::new(),
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        });
                    }
                    Ok(NestedFindOutcome::NeedTarget(prompt)) => {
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
                        Ok(self.preview_write(resolved, door, state, tz, on_event))
                    }
                }
            }
            IntentIr::Find(mut query) => {
                count_overdue_as_due(&mut query, grounded);
                if query.kind == "photo" {
                    decouple_photo_date_from_query(&mut query, grounded);
                }
                substitute_query_handles(&mut query, grounded, state);
                if let Err(err) = crate::check::check_query_coherence(&query) {
                    return Ok(TurnOutcome::Answered {
                        text: err.member_message(),
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }
                if query.kind == "document"
                    && let Some(SlotValue::Text(doc_id)) = query.filters.get("id").cloned()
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
                    if let Ok(Some(blocks)) = door.answer_from_document(&doc_id, question) {
                        let card_res = door.execute_query(&query, tz).ok();
                        let cards = card_res
                            .as_ref()
                            .map(|r| r.cards.clone())
                            .unwrap_or_default();
                        let doc_title = cards
                            .first()
                            .map(|c| c.title.clone())
                            .unwrap_or_else(|| "that document".to_owned());
                        let text = if blocks.is_empty() {
                            format!("I didn't find that in {doc_title}. You can open it below.")
                        } else {
                            format!("From {doc_title}:\n\n{}", blocks.join("\n\n"))
                        };
                        state.last_reply = Some(text.clone());
                        if let Some(card) = cards.first() {
                            state.push_salient(EntityHandle {
                                handle: String::new(),
                                kind: "document".to_owned(),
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
                if query.kind == "photo"
                    && !query.filters.contains_key("query")
                    && !query.filters.contains_key("text")
                    && !query.filters.contains_key("tag")
                    && !query.filters.contains_key("title")
                    && let Some(place) = extract_photo_place(user_text)
                {
                    query
                        .filters
                        .insert("query".to_owned(), SlotValue::Text(place));
                }
                if is_date_only_followup(user_text, grounded)
                    && let Some(prev) = state.last_query.clone()
                    && query.kind == prev.kind
                {
                    carry_forward_non_date_filters(&mut query.filters, &prev.filters);
                    if let Some(agg) = prev.aggregate {
                        let calc_src_query = query.clone();
                        match door.execute_scoped_query(&query, state, tz) {
                            Ok(res) => {
                                let set_handle =
                                    Handle::Set(state.register_working_set(res.working_set));
                                let mut filters = BTreeMap::new();
                                if let Some(ref field) = prev.agg_field {
                                    filters
                                        .insert("field".to_owned(), SlotValue::Enum(field.clone()));
                                }
                                let agg_query = QueryCall {
                                    kind: "aggregate".to_owned(),
                                    within: Some(set_handle),
                                    exclude: Vec::new(),
                                    filters,
                                    aggregate: Some(agg.clone()),
                                    page: None,
                                };
                                let outcome = self.run_query(&agg_query, door, state, tz, on_event);
                                if matches!(&outcome, TurnOutcome::Answered { .. }) {
                                    state.last_query = Some(snapshot_query(
                                        &calc_src_query,
                                        &calc_src_query.kind,
                                        Some(agg),
                                        prev.agg_field,
                                    ));
                                }
                                return Ok(outcome);
                            }
                            Err(detail) => {
                                return Ok(TurnOutcome::Refused {
                                    reason: "query_failed".to_owned(),
                                    detail,
                                });
                            }
                        }
                    }
                }
                let mut active_query = query;
                let mut staged_events = Vec::new();
                let mut outcome = self.run_query(&active_query, door, state, tz, &mut |ev| {
                    staged_events.push(ev);
                });
                if active_query.kind == "event" && is_milestone_query(user_text) {
                    let milestone_person = extract_milestone_person(user_text);
                    let has_matching_card = match (&outcome, milestone_person.as_deref()) {
                        (TurnOutcome::Answered { cards, .. }, Some(name)) => {
                            cards.iter().any(|c| card_mentions_person(c, name))
                        }
                        (TurnOutcome::Answered { cards, .. }, None) => !cards.is_empty(),
                        _ => true,
                    };
                    if !has_matching_card {
                        let mut person_filters = BTreeMap::new();
                        if let Some(ref name) = milestone_person {
                            person_filters
                                .insert("query".to_owned(), SlotValue::Text(name.clone()));
                        }
                        let person_query = QueryCall {
                            kind: "person".to_owned(),
                            within: None,
                            exclude: Vec::new(),
                            filters: person_filters,
                            aggregate: None,
                            page: None,
                        };
                        let mut probe_state = state.clone();
                        let mut probe_events = Vec::new();
                        if let TurnOutcome::Answered {
                            text,
                            cards,
                            chips,
                            guide,
                            pending,
                        } =
                            self.run_query(&person_query, door, &mut probe_state, tz, &mut |ev| {
                                probe_events.push(ev);
                            })
                        {
                            if !cards.is_empty() {
                                *state = probe_state;
                                active_query = person_query;
                                staged_events = probe_events;
                                let prefix = match &milestone_person {
                                    Some(name) => {
                                        format!("No calendar event found for {name}; in People: ")
                                    }
                                    None => "No calendar event found; in People: ".to_owned(),
                                };
                                outcome = TurnOutcome::Answered {
                                    text: format!("{prefix}{text}"),
                                    cards,
                                    chips,
                                    guide,
                                    pending,
                                };
                            } else if let Some(ref name) = milestone_person {
                                state.focus_entity = None;
                                state.visible_ids.clear();
                                staged_events.retain(|ev| !matches!(ev, TurnEvent::Cards(_)));
                                outcome = TurnOutcome::Answered {
                                    text: format!("No calendar event or contact found for {name}."),
                                    cards: Vec::new(),
                                    chips: Vec::new(),
                                    guide: None,
                                    pending: None,
                                };
                            }
                        }
                    }
                }
                let should_probe_note = match &outcome {
                    TurnOutcome::Answered { cards, .. } => match active_query.kind.as_str() {
                        "list" => cards.is_empty(),
                        "document" if !explicit_document_request(user_text) => {
                            cards.is_empty()
                                || cards.iter().all(|c| {
                                    is_trivial_doc_text(
                                        door.full_record_text("document", &c.id).as_deref(),
                                        &c.title,
                                    )
                                })
                        }
                        _ => false,
                    },
                    TurnOutcome::Refused { .. } => false,
                };
                if should_probe_note
                    && let TurnOutcome::Answered { cards, .. } = &outcome
                    && let Some(term) = sibling_note_term(&active_query, cards)
                {
                    let mut note_filters = BTreeMap::new();
                    note_filters.insert("query".to_owned(), SlotValue::Text(term));
                    let note_query = QueryCall {
                        kind: "note".to_owned(),
                        within: None,
                        exclude: Vec::new(),
                        filters: note_filters,
                        aggregate: None,
                        page: None,
                    };
                    let mut probe_state = state.clone();
                    let mut probe_events = Vec::new();
                    let probe_outcome =
                        self.run_query(&note_query, door, &mut probe_state, tz, &mut |ev| {
                            probe_events.push(ev);
                        });
                    if matches!(&probe_outcome, TurnOutcome::Answered { cards, .. } if !cards.is_empty())
                    {
                        *state = probe_state;
                        active_query = note_query;
                        staged_events = probe_events;
                        outcome = probe_outcome;
                    }
                }
                if active_query.kind == "event"
                    && is_availability_question(user_text)
                    && let Some(SlotValue::Text(dt)) = active_query.filters.get("start")
                    && dt.is_ascii()
                    && dt.len() >= 16
                    && dt.as_bytes()[10] == b'T'
                    && let Some((q_hour, q_min)) = parse_hh_mm(&dt[11..16])
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                {
                    *text = format_availability_answer(q_hour, q_min, cards);
                }
                for ev in staged_events {
                    on_event(ev);
                }
                if matches!(&outcome, TurnOutcome::Answered { .. }) {
                    state.last_query = Some(snapshot_query(
                        &active_query,
                        &active_query.kind,
                        None,
                        None,
                    ));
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
                let set_handle = match calc.source {
                    CalcSource::Set(h) => {
                        if let Some(ws) = state.working_set(&h.as_str())
                            && let Some(prev) = &state.last_query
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
                        h
                    }
                    CalcSource::Find(mut inner) => {
                        count_overdue_as_due(&mut inner, grounded);
                        if inner.kind == "photo" {
                            decouple_photo_date_from_query(&mut inner, grounded);
                        }
                        if inner.kind == "transaction"
                            && matches!(
                                calc.op,
                                crate::ir::CalcOp::Sum
                                    | crate::ir::CalcOp::Max
                                    | crate::ir::CalcOp::Min
                            )
                            && !inner.filters.contains_key("flow")
                            && is_spending_question(user_text)
                        {
                            inner
                                .filters
                                .insert("flow".to_owned(), SlotValue::Enum("outflow".to_owned()));
                        }
                        substitute_query_handles(&mut inner, grounded, state);
                        if let Err(err) = crate::check::check_query_coherence(&inner) {
                            return Ok(TurnOutcome::Answered {
                                text: err.member_message(),
                                cards: Vec::new(),
                                chips: Vec::new(),
                                guide: None,
                                pending: None,
                            });
                        }
                        if is_date_only_followup(user_text, grounded)
                            && let Some(prev) = state.last_query.clone()
                            && inner.kind == prev.kind
                        {
                            carry_forward_non_date_filters(&mut inner.filters, &prev.filters);
                        }
                        calc_snapshot_query = Some(inner.clone());
                        match door.execute_scoped_query(&inner, state, tz) {
                            Ok(res) => {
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
                    && !asks_for_count(user_text)
                    && let Handle::Set(ref h) = set_handle
                    && let Some(ws) = state.working_set(h)
                    && ws.total_count == 1
                    && matches!(ws.kind.as_str(), "note" | "document")
                {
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
            IntentIr::Chat(mut chat_call) => {
                if chat_call.source.is_none() {
                    if let Some(focus) = state.focus_entity.clone()
                        && !focus.deleted
                        && is_remaining_checklist_question(user_text)
                    {
                        let handle = if let Some(h) = state
                            .salience_ring
                            .iter()
                            .find(|e| e.entity_id == focus.entity_id && !e.deleted)
                            .map(|e| e.handle.clone())
                        {
                            h
                        } else {
                            state.push_salient(focus);
                            "@e1".to_owned()
                        };
                        chat_call.source = Some(ChatSource::Handle(Handle::Entity(handle)));
                    } else {
                        state.focus_entity = None;
                    }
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
            Err(detail) => {
                let classified = crate::check::classify_savepoint_error(&detail);
                TurnOutcome::Answered {
                    text: classified.member_message(),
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
        let mut dynamic = String::new();
        let is_continue = chat_call.source.is_none()
            && vision.is_none()
            && ocr.is_empty()
            && is_continue_request(user_text)
            && state
                .last_reply
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty());
        let include_history =
            chat_call.source.is_some() || is_continue || !is_standalone_open_chat(user_text);
        if include_history {
            for turn in &state.recent_turns {
                if is_refusal_reply(&turn.assistant) {
                    continue;
                }
                dynamic.push_str("<|im_start|>user\n");
                dynamic.push_str(&escape::vault_text(&turn.user));
                dynamic.push_str("<|im_end|>\n<|im_start|>assistant\n");
                dynamic.push_str(&escape::vault_text(&turn.assistant));
                dynamic.push_str("<|im_end|>\n");
            }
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
                if query.kind == "photo" {
                    decouple_photo_date_from_query(&mut query, grounded);
                }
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
        if let Some(reply) = remaining_checklist_reply(user_text, &source_cards, door) {
            on_event(TurnEvent::Token(reply.clone()));
            if !source_cards.is_empty() {
                on_event(TurnEvent::Cards(source_cards.clone()));
            }
            return Ok(TurnOutcome::Answered {
                text: reply,
                cards: source_cards,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }
        if is_continue {
            dynamic.push_str(
                "Continue directly from where your previous answer stopped without restarting or repeating earlier points.",
            );
        } else {
            dynamic.push_str(&escape::vault_text(user_text));
        }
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

        let req = GenerateRequest {
            static_prefix: prefix.to_owned(),
            dynamic_prompt: dynamic,
            gbnf_grammar: None,
            lora_mode: LoraMode::Off,
            kv_cartridge: model.cartridge_key(prefix, LoraMode::Off),
            vision,
            max_tokens,
            stop: vec!["<|im_end|>".to_owned()],
            cancel,
        };
        let out = model.generate(&req, &mut |tok| {
            on_event(TurnEvent::Token(tok.to_owned()));
        })?;
        let reply = if has_context_cards {
            strip_latex_delimiters(out.text.trim())
        } else {
            out.text.trim().to_owned()
        };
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
    if total == 1 && cards[0].entity == "note" && cards[0].subtitle.contains('\n') {
        let body = trim_truncated_note_preview(&cards[0].subtitle);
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

fn is_temporal_or_stop_word(word: &str) -> bool {
    word.bytes().any(|b| b.is_ascii_digit())
        || matches!(
            word,
            "today"
                | "tomorrow"
                | "yesterday"
                | "this"
                | "last"
                | "next"
                | "now"
                | "recent"
                | "recently"
                | "week"
                | "month"
                | "year"
                | "day"
                | "days"
                | "weeks"
                | "months"
                | "years"
                | "taken"
                | "captured"
                | "jan"
                | "january"
                | "feb"
                | "february"
                | "mar"
                | "march"
                | "apr"
                | "april"
                | "may"
                | "jun"
                | "june"
                | "jul"
                | "july"
                | "aug"
                | "august"
                | "sep"
                | "sept"
                | "september"
                | "oct"
                | "october"
                | "nov"
                | "november"
                | "dec"
                | "december"
                | "mon"
                | "monday"
                | "tue"
                | "tues"
                | "tuesday"
                | "wed"
                | "wednesday"
                | "thu"
                | "thurs"
                | "thursday"
                | "fri"
                | "friday"
                | "sat"
                | "saturday"
                | "sun"
                | "sunday"
        )
}

fn extract_photo_place(user_text: &str) -> Option<String> {
    let lower = user_text.to_ascii_lowercase();
    let mut positions: Vec<usize> = Vec::new();
    for prep in [" from ", " in ", " at "] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(prep) {
            positions.push(from + pos + prep.len());
            from += pos + prep.len();
        }
    }
    positions.sort_unstable();
    for start in positions {
        let tail = user_text[start..]
            .split(['?', '!', '.', ',', ';'])
            .next()
            .unwrap_or("");
        let mut kept: Vec<&str> = Vec::new();
        for raw in tail.split_whitespace() {
            let word = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'');
            if word.is_empty() {
                continue;
            }
            let w_low = word.to_ascii_lowercase();
            if is_temporal_or_stop_word(&w_low) {
                break;
            }
            if kept.is_empty() && matches!(w_low.as_str(), "the" | "a" | "an" | "my") {
                continue;
            }
            kept.push(word);
            if kept.len() >= 4 {
                break;
            }
        }
        if kept.last().is_some_and(|w| {
            matches!(
                w.to_ascii_lowercase().as_str(),
                "in" | "on" | "at" | "from" | "during" | "since" | "before" | "after"
            )
        }) {
            kept.pop();
        }
        let candidate = kept.join(" ");
        let cand_low = candidate.to_ascii_lowercase();
        if !candidate.is_empty()
            && !matches!(
                cand_low.as_str(),
                "vault"
                    | "photo"
                    | "photos"
                    | "picture"
                    | "pictures"
                    | "pics"
                    | "gallery"
                    | "camera"
                    | "camera roll"
                    | "library"
                    | "album"
                    | "albums"
            )
        {
            return Some(candidate);
        }
    }
    None
}

fn is_milestone_query(user_text: &str) -> bool {
    let lower = user_text.to_ascii_lowercase();
    lower.contains("birthday") || lower.contains("anniversary")
}

fn extract_milestone_person(user_text: &str) -> Option<String> {
    let is_filler = |w: &str| {
        matches!(
            w,
            "when"
                | "is"
                | "was"
                | "are"
                | "were"
                | "what"
                | "whats"
                | "find"
                | "show"
                | "tell"
                | "me"
                | "about"
                | "check"
                | "look"
                | "up"
                | "for"
                | "of"
                | "on"
                | "the"
                | "a"
                | "an"
                | "my"
                | "our"
                | "her"
                | "his"
                | "their"
                | "do"
                | "does"
                | "have"
                | "any"
                | "next"
        )
    };
    for marker in ["'s", "’s"] {
        if let Some(idx) = user_text.find(marker) {
            let after = &user_text[idx + marker.len()..];
            if after.is_empty()
                || after
                    .starts_with(|c: char| c.is_whitespace() || matches!(c, '?' | '!' | ',' | '.'))
            {
                let mut words: Vec<&str> = Vec::new();
                for raw in user_text[..idx].split_whitespace().rev() {
                    let w = raw.trim_matches(|c: char| !c.is_alphabetic() && c != '-');
                    if w.is_empty() {
                        break;
                    }
                    if is_filler(&w.to_ascii_lowercase()) {
                        break;
                    }
                    words.push(w);
                    if words.len() >= 3 {
                        break;
                    }
                }
                if !words.is_empty() {
                    words.reverse();
                    return Some(words.join(" "));
                }
            }
        }
    }
    let lower = user_text.to_ascii_lowercase();
    for phrase in [
        "birthday of ",
        "birthday for ",
        "anniversary of ",
        "anniversary for ",
    ] {
        if let Some(pos) = lower.find(phrase) {
            let tail = user_text[pos + phrase.len()..]
                .split(['?', '!', '.', ',', ';'])
                .next()
                .unwrap_or("");
            let mut words: Vec<&str> = Vec::new();
            for raw in tail.split_whitespace() {
                let w = raw.trim_matches(|c: char| !c.is_alphabetic() && c != '-');
                if w.is_empty() {
                    continue;
                }
                let wl = w.to_ascii_lowercase();
                if is_temporal_or_stop_word(&wl) || is_filler(&wl) {
                    break;
                }
                words.push(w);
                if words.len() >= 3 {
                    break;
                }
            }
            if !words.is_empty() {
                return Some(words.join(" "));
            }
        }
    }
    None
}

fn is_remaining_checklist_question(user_text: &str) -> bool {
    let lower = user_text.to_ascii_lowercase();
    [
        "still need",
        "left to",
        "remaining",
        "haven't",
        "havent",
        "unchecked",
        "missing from",
        "what else do i need",
        "need to pack",
        "need to buy",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn remaining_checklist_reply(
    user_text: &str,
    cards: &[Card],
    door: &dyn VaultDoor,
) -> Option<String> {
    if cards.is_empty() || !is_remaining_checklist_question(user_text) {
        return None;
    }
    let mut total_items = 0usize;
    let mut unchecked: Vec<String> = Vec::new();
    let mut partial = false;
    let mut titles: Vec<&str> = Vec::new();
    for card in cards {
        let mut saw_in_card = false;
        let full_note;
        let body = if card.entity == "note" && card.subtitle.chars().count() >= 512 {
            let Some(note) = door.full_record_text("note", &card.id) else {
                return Some(
                    "I can only see part of the list. Open the note to see what’s left.".to_owned(),
                );
            };
            full_note = note;
            &full_note
        } else {
            &card.subtitle
        };
        for line in body.lines() {
            let trimmed = line.trim_start();
            if let Some(item) = trimmed.strip_prefix("- [ ] ") {
                let item = item.trim();
                if !item.is_empty() {
                    if unchecked.len() == CARD_CAP {
                        partial = true;
                    } else {
                        let shown: String = item.chars().take(180).collect();
                        partial |= shown.len() < item.len();
                        unchecked.push(shown);
                    }
                    total_items += 1;
                    saw_in_card = true;
                }
            } else if trimmed.starts_with("- [x] ") || trimmed.starts_with("- [X] ") {
                total_items += 1;
                saw_in_card = true;
            }
        }
        if saw_in_card && !card.title.is_empty() && !titles.contains(&card.title.as_str()) {
            titles.push(card.title.as_str());
        }
    }
    if total_items == 0 {
        return None;
    }
    if partial {
        return Some(format!(
            "Still unchecked (partial list): {}… Open the note for the full list.",
            unchecked.join(", ")
        ));
    }
    if unchecked.is_empty() {
        Some(match titles.as_slice() {
            [title] => format!("Everything on {title} is checked off."),
            _ => "Everything on the checklist is checked off.".to_owned(),
        })
    } else {
        Some(match titles.as_slice() {
            [title] => format!("Still unchecked in {title}: {}.", unchecked.join(", ")),
            _ => format!("Still unchecked: {}.", unchecked.join(", ")),
        })
    }
}

fn summarize_card(card: &Card) -> String {
    if card.said.is_empty() {
        card.title.clone()
    } else {
        format!("{} ({})", card.title, card.said)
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

fn is_date_filter_key(key: &str) -> bool {
    matches!(
        key,
        "posted"
            | "due"
            | "starts"
            | "ends"
            | "day"
            | "month"
            | "updated"
            | "completed"
            | "created"
            | "taken"
            | "date"
    ) || key.ends_with("_before")
        || key.ends_with("_after")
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

fn carry_forward_non_date_filters(
    filters: &mut BTreeMap<String, SlotValue>,
    prev_filters: &BTreeMap<String, String>,
) {
    for (k, v) in prev_filters {
        if !is_date_filter_key(k) && !filters.contains_key(k) {
            filters.insert(k.clone(), SlotValue::Text(v.clone()));
        }
    }
}

fn default_date_filter_key(kind: &str) -> &'static str {
    match kind {
        "event" | "workout" => "start",
        "task" => "due",
        "transaction" => "posted",
        "daily_figure" => "day",
        "photo" => "taken",
        "budget" => "month",
        _ => "created",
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

fn is_standalone_open_chat(user_text: &str) -> bool {
    let lower = user_text.to_lowercase();
    let has_anaphora = [
        "that", "this", "it", "them", "those", "earlier", "above", "again", "instead",
    ]
    .iter()
    .any(|w| crate::ground::contains_whole_phrase(&lower, w));
    if has_anaphora {
        return false;
    }
    lower.contains("joke")
        || lower.contains("help me with")
        || lower.contains("what can you do")
        || lower.contains("weather")
}

fn clause_domain_only(clause: &str) -> Option<&'static str> {
    let words = normalized_words(clause);
    if words.len() < 2 {
        return None;
    }
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "steps" | "sleep" | "slept" | "heart" | "resting" | "rhr" | "calories" | "weight"
        )
    }) {
        return Some("health");
    }
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "due" | "overdue" | "task" | "tasks" | "reminder" | "reminders"
        )
    }) {
        return Some("tasks");
    }
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "calendar"
                | "meeting"
                | "meetings"
                | "appointment"
                | "appointments"
                | "event"
                | "events"
                | "schedule"
        )
    }) {
        return Some("calendar");
    }
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "spend" | "spent" | "spending" | "budget" | "transactions"
        )
    }) {
        return Some("money");
    }
    if words
        .iter()
        .any(|w| matches!(w.as_str(), "phone" | "email" | "contact" | "birthday"))
    {
        return Some("people");
    }
    None
}

fn clause_has_read_cue(clause: &str) -> bool {
    normalized_words(clause).iter().any(|w| {
        matches!(
            w.as_str(),
            "what"
                | "whats"
                | "how"
                | "show"
                | "list"
                | "give"
                | "get"
                | "find"
                | "tell"
                | "when"
                | "where"
                | "which"
                | "am"
                | "do"
        )
    })
}

fn split_compound_read(user_text: &str) -> Option<(String, String)> {
    let lower = user_text.to_lowercase();
    let sep = " and ";
    let pos = lower.find(sep)?;
    let first = user_text[..pos].trim().trim_end_matches([',', ';']);
    let second = user_text[pos + sep.len()..].trim();
    if !clause_has_read_cue(first) {
        return None;
    }
    let d1 = clause_domain_only(first)?;
    let d2 = clause_domain_only(second)?;
    if d1 == d2 {
        return None;
    }
    let second_query = if clause_has_read_cue(second) {
        second.to_owned()
    } else {
        format!("Show {second}")
    };
    Some((first.to_owned(), second_query))
}

fn is_date_only_followup(user_text: &str, grounded: &GroundedTurn) -> bool {
    let date_values: Vec<&str> = grounded
        .values
        .iter()
        .filter(|v| v.kind == crate::ground::ValueKind::Date)
        .map(|v| v.raw.as_str())
        .collect();
    if date_values.is_empty() {
        return false;
    }
    let words = normalized_words(user_text);
    if words.is_empty() || words.len() > 6 {
        return false;
    }
    let date_words: Vec<String> = date_values.into_iter().flat_map(normalized_words).collect();
    words.iter().all(|w| {
        date_words.iter().any(|dw| dw == w)
            || matches!(
                w.as_str(),
                "and"
                    | "what"
                    | "whats"
                    | "about"
                    | "how"
                    | "vs"
                    | "versus"
                    | "same"
                    | "for"
                    | "during"
                    | "in"
                    | "on"
                    | "over"
                    | "of"
                    | "the"
                    | "s"
                    | "to"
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

fn record_trace(state: &mut SessionState, trace: TurnTrace) {
    if std::env::var_os("CENTRAID_ASSIST_TRACE").is_some_and(|v| !v.is_empty() && v != "0")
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

fn strip_date_span(haystack: &str, raw: &str) -> Option<String> {
    let raw_trimmed = raw.trim();
    if raw_trimmed.is_empty() || !raw_trimmed.is_ascii() {
        return None;
    }
    let raw_lower = raw_trimmed.to_ascii_lowercase();
    let needle = raw_lower.as_bytes();
    let bytes = haystack.as_bytes();
    if needle.len() > bytes.len() {
        return None;
    }
    for start in 0..=bytes.len() - needle.len() {
        if !haystack.is_char_boundary(start) || !haystack.is_char_boundary(start + needle.len()) {
            continue;
        }
        let end = start + needle.len();
        if !bytes[start..end].eq_ignore_ascii_case(needle) {
            continue;
        }
        let left_ok = start == 0
            || haystack[..start]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_alphanumeric());
        let right_ok = end == haystack.len()
            || haystack[end..]
                .chars()
                .next()
                .is_some_and(|c| !c.is_alphanumeric());
        if !left_ok || !right_ok {
            continue;
        }
        let before = haystack[..start].trim_end();
        let mut cut_start = before.len();
        let before_low = before.to_ascii_lowercase();
        for prep in [
            "during", "before", "after", "since", "until", "from", "in", "on", "of",
        ] {
            if let Some(stem) = before_low.strip_suffix(prep)
                && (stem.is_empty()
                    || stem
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_alphanumeric()))
            {
                cut_start = stem.len();
                break;
            }
        }
        let left = haystack[..cut_start]
            .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';'));
        let right = haystack[end..]
            .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';'));
        let combined = match (left.is_empty(), right.is_empty()) {
            (true, true) => String::new(),
            (false, true) => left.to_owned(),
            (true, false) => right.to_owned(),
            (false, false) => format!("{left} {right}"),
        };
        return Some(combined);
    }
    None
}

fn decouple_photo_date_from_query(query: &mut QueryCall, grounded: &GroundedTurn) {
    if query.kind != "photo" {
        return;
    }
    let dates: Vec<&crate::ground::ExtractedValue> = grounded
        .values
        .iter()
        .filter(|v| v.kind == ValueKind::Date && !v.from_prior_reply)
        .collect();
    if dates.is_empty() {
        return;
    }
    let mut matched_handle: Option<String> = None;
    for key in ["query", "text", "title"] {
        let Some(SlotValue::Text(current)) = query.filters.get(key) else {
            continue;
        };
        let mut updated = current.clone();
        let mut changed = false;
        for dv in &dates {
            if let Some(stripped) = strip_date_span(&updated, &dv.raw) {
                updated = stripped;
                changed = true;
                if matched_handle.is_none() {
                    matched_handle = Some(dv.handle.clone());
                }
            }
        }
        if changed {
            if updated.trim().is_empty() {
                query.filters.remove(key);
            } else {
                query
                    .filters
                    .insert(key.to_owned(), SlotValue::Text(updated));
            }
        }
    }
    if !query.filters.keys().any(|k| is_date_filter_key(k)) {
        let handle = matched_handle.or_else(|| (dates.len() == 1).then(|| dates[0].handle.clone()));
        if let Some(h) = handle {
            query
                .filters
                .insert("taken".to_owned(), SlotValue::Handle(Handle::Date(h)));
        }
    }
}

fn card_mentions_person(card: &Card, person: &str) -> bool {
    let target_words = normalized_words(person);
    if target_words.is_empty() {
        return false;
    }
    let haystack_words: Vec<String> = [&card.title, &card.subtitle, &card.meta, &card.qualifier]
        .into_iter()
        .flat_map(|s| normalized_words(s))
        .collect();
    target_words
        .iter()
        .all(|w| haystack_words.iter().any(|hw| hw == w))
}

fn explicit_document_request(user_text: &str) -> bool {
    normalized_words(user_text).iter().any(|w| {
        matches!(
            w.as_str(),
            "doc"
                | "docs"
                | "document"
                | "documents"
                | "pdf"
                | "pdfs"
                | "file"
                | "files"
                | "scan"
                | "scans"
                | "attachment"
                | "attachments"
                | "contract"
                | "contracts"
                | "receipt"
                | "receipts"
                | "invoice"
                | "invoices"
                | "passport"
        )
    })
}

fn is_trivial_doc_text(text: Option<&str>, title: &str) -> bool {
    text.is_none_or(|t| {
        let trimmed = t.trim();
        trimmed.is_empty() || trimmed.eq_ignore_ascii_case(title.trim())
    })
}

fn sibling_note_term(query: &QueryCall, cards: &[Card]) -> Option<String> {
    if let Some(SlotValue::Text(t) | SlotValue::Enum(t)) = query
        .filters
        .get("query")
        .or_else(|| query.filters.get("title"))
    {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    cards.first().and_then(|c| {
        let trimmed = c.title.trim();
        let stem = trimmed
            .rsplit_once('.')
            .filter(|(_, ext)| !ext.is_empty() && ext.len() <= 5)
            .map_or(trimmed, |(base, _)| base.trim());
        (!stem.is_empty()).then(|| stem.to_owned())
    })
}

fn asks_for_count(user_text: &str) -> bool {
    let lower = user_text.to_ascii_lowercase();
    lower.contains("how many")
        || lower.contains("count")
        || lower.contains("number of")
        || lower.contains("total number")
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
const WEATHER_BOUNDARY: &str =
    "Centraid runs offline on your phone and doesn't have live weather forecasts.";
const GIBBERISH_BOUNDARY: &str =
    "I didn't understand that. Could you rephrase what you'd like to find or do?";

fn is_live_weather_request(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    let has_weather = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "weather" | "forecast" | "rain" | "raining" | "snow" | "snowing" | "humidity"
        )
    });
    if !has_weather {
        return false;
    }
    // Don't intercept vault queries like "show my notes about rain" or "add rain jacket".
    !words.iter().any(|w| {
        matches!(
            w.as_str(),
            "note"
                | "notes"
                | "photo"
                | "photos"
                | "task"
                | "tasks"
                | "reminder"
                | "reminders"
                | "add"
                | "create"
                | "save"
                | "pack"
                | "jacket"
                | "umbrella"
        )
    })
}

fn is_gibberish_input(user_text: &str) -> bool {
    let trimmed = user_text.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Allow non-ASCII scripts (e.g., Hindi/CJK/etc.) through.
    if trimmed.chars().any(|c| c.is_alphabetic() && !c.is_ascii()) {
        return false;
    }
    let alpha_words: Vec<&str> = trimmed
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    if alpha_words.is_empty() {
        return true;
    }
    let has_pronounceable = alpha_words.iter().any(|w| {
        let lw = w.to_ascii_lowercase();
        if matches!(
            lw.as_str(),
            "hi" | "ok" | "no" | "yr" | "hr" | "pm" | "am" | "my"
        ) {
            return true;
        }
        let has_vowel = lw
            .bytes()
            .any(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y'));
        if !has_vowel {
            return false;
        }
        // Reject obvious keyboard mashes like "asdfgh", "qwertyui", "zxcvbn".
        let mash = lw.contains("asdf")
            || lw.contains("sdfg")
            || lw.contains("dfgh")
            || lw.contains("zxcv")
            || lw.contains("qwer");
        !mash
    });
    !has_pronounceable
}

fn is_spending_question(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    words.iter().any(|w| {
        matches!(
            w.as_str(),
            "spend" | "spent" | "spending" | "expense" | "expenses" | "paid" | "cost" | "outflow"
        )
    })
}

const LOW_MARGIN_WRITE_PROB: f32 = 0.65;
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

fn low_margin_write_clarification(
    chosen: &IntentIr,
    chosen_prob: f32,
    runner_up: Option<&ParsedTurn>,
) -> Option<String> {
    if chosen_prob <= 0.0 || chosen_prob >= LOW_MARGIN_WRITE_PROB {
        return None;
    }
    let IntentIr::Do(primary_calls) = chosen else {
        return None;
    };
    let primary_op = primary_calls.first()?.op.as_str();
    let alt = runner_up?;
    let alt_op = match &alt.ir {
        IntentIr::Do(alt_calls) => alt_calls.first().map(|c| c.op.as_str()),
        _ => None,
    }?;
    if primary_op == alt_op {
        return None;
    }
    Some(format!(
        "I'm not sure whether you meant to {} or {}. Which one should I do?",
        human_op_label(primary_op),
        human_op_label(alt_op)
    ))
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

fn is_refusal_reply(reply: &str) -> bool {
    let lower = reply.to_ascii_lowercase();
    lower.contains("do not have the capability")
        || lower.contains("don't have the capability")
        || lower.contains("cannot generate")
        || lower.contains("can't generate")
        || lower.contains("cannot create funny")
        || lower.contains("unable to fulfill")
}

fn is_continue_request(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    matches!(
        words
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice(),
        ["continue"]
            | ["keep", "going"]
            | ["go", "on"]
            | ["more"]
            | ["continue", "please"]
            | ["keep", "going", "please"]
    )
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

fn is_availability_question(user_text: &str) -> bool {
    let lower = user_text.to_ascii_lowercase();
    lower.contains("am i free")
        || lower.contains("am i busy")
        || lower.contains("do i have anything")
        || lower.contains("got any openings")
        || lower.contains("available")
}

fn parse_hh_mm(s: &str) -> Option<(u16, u16)> {
    let bytes = s.as_bytes();
    if bytes.len() < 5 || bytes[2] != b':' {
        return None;
    }
    let h = s.get(0..2)?.parse::<u16>().ok()?;
    let m = s.get(3..5)?.parse::<u16>().ok()?;
    (h <= 23 && m <= 59).then_some((h, m))
}

fn find_time_span_in_text(text: &str) -> Option<(u16, Option<u16>, String)> {
    let bytes = text.as_bytes();
    for (pos, _) in text.char_indices() {
        let rest = text.get(pos..)?;
        if let Some((sh, sm)) = parse_hh_mm(rest) {
            if pos > 0 && bytes[pos - 1].is_ascii_digit() {
                continue;
            }
            if pos + 5 < bytes.len() && bytes[pos + 5].is_ascii_digit() {
                continue;
            }
            let after = &rest[5..];
            for sep in ["–", "-"] {
                if let Some(after_sep) = after.strip_prefix(sep) {
                    let candidate =
                        if after_sep.len() >= 16 && after_sep.as_bytes().get(10) == Some(&b'T') {
                            &after_sep[11..]
                        } else {
                            after_sep
                        };
                    if let Some((eh, em)) = parse_hh_mm(candidate)
                        && candidate
                            .as_bytes()
                            .get(5)
                            .is_none_or(|b| !b.is_ascii_digit())
                    {
                        return Some((
                            sh * 60 + sm,
                            Some(eh * 60 + em),
                            format!("{sh:02}:{sm:02}–{eh:02}:{em:02}"),
                        ));
                    }
                }
            }
            return Some((sh * 60 + sm, None, format!("{sh:02}:{sm:02}")));
        }
    }
    None
}

fn format_availability_answer(q_hour: u16, q_min: u16, cards: &[crate::result::Card]) -> String {
    let q_total = q_hour * 60 + q_min;
    let mut conflicts = Vec::new();
    for card in cards {
        let span_hit =
            find_time_span_in_text(&card.said).or_else(|| find_time_span_in_text(&card.subtitle));
        if let Some((start_min, end_opt, span)) = span_hit {
            let overlaps = match end_opt {
                Some(end_min) => start_min <= q_total && q_total < end_min,
                None => start_min == q_total,
            };
            if overlaps {
                conflicts.push(format!("{} ({span})", card.title));
            }
        }
    }
    if conflicts.is_empty() {
        format!("You're free at {q_hour:02}:{q_min:02} — nothing is scheduled.")
    } else {
        format!(
            "You're busy at {q_hour:02}:{q_min:02} with {}.",
            conflicts.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct CancelDuringGroundingDoor {
        cancel: CancelFlag,
    }

    impl VaultDoor for CancelDuringGroundingDoor {
        fn dry_run_savepoint(&self, _: &[ActCall], _: &str) -> Result<SavepointPreview, String> {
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
        ) -> Result<SavepointPreview, String> {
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
            ) -> Result<SavepointPreview, String> {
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
    fn date_only_followup_carries_category_and_aggregate() {
        struct FollowupDoor;

        impl VaultDoor for FollowupDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, String> {
                unreachable!()
            }

            fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }

            fn execute_query(&self, query: &QueryCall, _: &str) -> Result<QueryResult, String> {
                if query.kind == "aggregate" {
                    return Ok(QueryResult {
                        working_set: WorkingSet {
                            handle: "@s2".to_owned(),
                            kind: "transaction".to_owned(),
                            predicate: String::new(),
                            sort: String::new(),
                            total_count: 2,
                            cursor: None,
                            entity_ids: Vec::new(),
                        },
                        cards: Vec::new(),
                        has_more: false,
                        next_page_count: None,
                        summary: Some("-₹12,860.00".to_owned()),
                    });
                }
                assert_eq!(query.kind, "transaction");
                assert_eq!(
                    query.filters.get("category"),
                    Some(&SlotValue::Text("groceries".to_owned())),
                    "follow-up must carry forward category: {:?}",
                    query.filters
                );
                assert!(query.filters.contains_key("posted"));
                Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@s1".to_owned(),
                        kind: "transaction".to_owned(),
                        predicate: "category='groceries'".to_owned(),
                        sort: "updated_at DESC".to_owned(),
                        total_count: 2,
                        cursor: None,
                        entity_ids: Vec::new(),
                    },
                    cards: Vec::new(),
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

        let model = ScriptedTestModel {
            ir: "find(transaction, posted=@d1)".to_owned(),
        };
        let mut state = SessionState {
            last_query: Some(crate::state::LastQuery {
                kind: "transaction".to_owned(),
                filters: BTreeMap::from([
                    ("category".to_owned(), "groceries".to_owned()),
                    ("posted".to_owned(), "2026-12".to_owned()),
                ]),
                aggregate: Some("sum".to_owned()),
                agg_field: Some("amount".to_owned()),
            }),
            ..SessionState::default()
        };
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &FollowupDoor,
                &mut state,
                "What about last month?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("follow-up succeeds");
        assert!(matches!(out, TurnOutcome::Answered { ref text, .. } if text == "-₹12,860.00"));
        assert_eq!(
            state
                .last_query
                .as_ref()
                .and_then(|q| q.filters.get("category"))
                .map(String::as_str),
            Some("groceries")
        );
    }

    #[test]
    fn date_only_followup_carries_daily_figure_metric() {
        struct StepsDoor;

        impl VaultDoor for StepsDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, String> {
                unreachable!()
            }

            fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }

            fn execute_query(&self, query: &QueryCall, _: &str) -> Result<QueryResult, String> {
                assert_eq!(query.kind, "daily_figure");
                assert_eq!(
                    query.filters.get("metric"),
                    Some(&SlotValue::Text("steps".to_owned()))
                );
                Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@s2".to_owned(),
                        kind: "daily_figure".to_owned(),
                        predicate: String::new(),
                        sort: String::new(),
                        total_count: 1,
                        cursor: None,
                        entity_ids: Vec::new(),
                    },
                    cards: vec![Card::new("health", "daily_figure", "steps", "Steps")],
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

        let model = ScriptedTestModel {
            ir: "find(daily_figure, day=@d1)".to_owned(),
        };
        let mut state = SessionState {
            last_query: Some(crate::state::LastQuery {
                kind: "daily_figure".to_owned(),
                filters: BTreeMap::from([
                    ("metric".to_owned(), "steps".to_owned()),
                    ("day".to_owned(), "2026-12-15".to_owned()),
                ]),
                aggregate: None,
                agg_field: None,
            }),
            ..SessionState::default()
        };
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &StepsDoor,
                &mut state,
                "And yesterday?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("steps follow-up succeeds");
        assert!(matches!(out, TurnOutcome::Answered { cards, .. } if cards.len() == 1));
    }

    #[test]
    fn pagination_followup_advances_working_set_without_model() {
        struct PageDoor;

        impl VaultDoor for PageDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, String> {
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
    fn photo_place_fallback_injects_query_only_when_unfiltered() {
        assert_eq!(
            extract_photo_place("Show me photos from Goa"),
            Some("Goa".to_owned())
        );
        assert_eq!(
            extract_photo_place("Photos taken in Cubbon Park yesterday"),
            Some("Cubbon Park".to_owned())
        );
        assert_eq!(extract_photo_place("Show me photos from yesterday"), None);
        for request in [
            "Show photos from Goa in December",
            "Photos from Goa on Monday",
            "Photos from Goa during 2025",
        ] {
            assert_eq!(extract_photo_place(request).as_deref(), Some("Goa"));
        }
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
    fn birthday_event_empty_falls_back_to_people_lookup() {
        struct BirthdayDoor;

        impl VaultDoor for BirthdayDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, String> {
                unreachable!()
            }

            fn commit_pending(&self, _: &Proposal, _: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }

            fn execute_query(&self, query: &QueryCall, _: &str) -> Result<QueryResult, String> {
                if query.kind == "event" {
                    return Ok(QueryResult {
                        working_set: WorkingSet {
                            handle: "@s1".to_owned(),
                            kind: "event".to_owned(),
                            predicate: String::new(),
                            sort: String::new(),
                            total_count: 0,
                            cursor: None,
                            entity_ids: Vec::new(),
                        },
                        cards: Vec::new(),
                        has_more: false,
                        next_page_count: None,
                        summary: None,
                    });
                }
                assert_eq!(query.kind, "person");
                assert_eq!(
                    query.filters.get("query"),
                    Some(&SlotValue::Text("Priya".to_owned()))
                );
                Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@s2".to_owned(),
                        kind: "person".to_owned(),
                        predicate: String::new(),
                        sort: String::new(),
                        total_count: 1,
                        cursor: None,
                        entity_ids: vec![[2u8; 16]],
                    },
                    cards: vec![
                        Card::new("people", "person", "p1", "Priya Nair")
                            .meta("Sister · birthday: 1988-12-19")
                            .said("Sister · birthday: 1988-12-19"),
                    ],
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

        let model = ScriptedTestModel {
            ir: "find(event, query=\"Priya birthday\")".to_owned(),
        };
        let mut state = SessionState::default();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &BirthdayDoor,
                &mut state,
                "When is Priya's birthday?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("birthday fallback succeeds");
        match out {
            TurnOutcome::Answered { text, cards, .. } => {
                assert!(text.contains("People"), "{text}");
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].title, "Priya Nair");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[test]
    fn grounded_chat_returns_checked_source_cards() {
        struct ChatCardDoor;

        impl VaultDoor for ChatCardDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, String> {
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

    #[test]
    fn incomplete_checklist_evidence_never_reports_completion() {
        let question = "What do I still need to pack?";
        for body in ["- [x] Socks\n".repeat(60), "- [ ] Socks\n".repeat(7)] {
            let card = Card::new("notes", "note", "n1", "Packing list").subtitle(body);
            let reply = remaining_checklist_reply(question, &[card], &MultiMatchDoor).unwrap();
            assert!(reply.contains("part"), "{reply}");
            assert!(!reply.contains("checked off"), "{reply}");
        }
    }

    #[test]
    fn checklist_remaining_items_extract_unchecked_and_all_checked_without_chat_model() {
        struct ChecklistDoor {
            subtitle: &'static str,
        }

        impl VaultDoor for ChecklistDoor {
            fn dry_run_savepoint(
                &self,
                _: &[ActCall],
                _: &str,
            ) -> Result<SavepointPreview, String> {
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
                    Card::new("notes", "note", "n1", "Packing list").subtitle(self.subtitle),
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

        struct RouteOnceModel {
            calls: AtomicUsize,
        }

        impl Model for RouteOnceModel {
            fn has_vision(&self) -> bool {
                false
            }

            fn has_adapter(&self) -> bool {
                true
            }

            fn generate(
                &self,
                _: &GenerateRequest,
                on_token: &mut dyn FnMut(&str),
            ) -> Result<GenerateOutput, ModelError> {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                assert_eq!(
                    n, 0,
                    "expected checklist fast path to skip second generate call"
                );
                let ir = "chat(@s1)";
                on_token(ir);
                Ok(GenerateOutput {
                    text: ir.to_owned(),
                    decision_prob: Some(0.99),
                    tokens_generated: 1,
                })
            }
        }

        let make_state = || {
            let mut state = SessionState::default();
            state.register_working_set(WorkingSet {
                handle: "@s1".to_owned(),
                kind: "note".to_owned(),
                predicate: "title='Packing list'".to_owned(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: vec![[4u8; 16]],
            });
            state
        };

        let model = RouteOnceModel {
            calls: AtomicUsize::new(0),
        };
        let mut state = make_state();
        let door = ChecklistDoor {
            subtitle: "- [x] Adapter\n- [ ] Rain jacket\n- [ ] Sunscreen",
        };
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "What do I still need to pack?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("unchecked checklist reply succeeds");
        assert_eq!(model.calls.load(Ordering::SeqCst), 1);
        match out {
            TurnOutcome::Answered { text, cards, .. } => {
                assert!(text.contains("Rain jacket"), "{text}");
                assert!(text.contains("Sunscreen"), "{text}");
                assert!(!text.contains("Adapter"), "{text}");
                assert_eq!(cards.len(), 1);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let model_done = RouteOnceModel {
            calls: AtomicUsize::new(0),
        };
        let mut state_done = make_state();
        let door_done = ChecklistDoor {
            subtitle: "- [x] Adapter\n- [X] Passport",
        };
        let out_done = TurnEngine::compiled()
            .run_turn(
                &model_done,
                &door_done,
                &mut state_done,
                "What is still left to pack?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("all-checked reply succeeds");
        assert_eq!(model_done.calls.load(Ordering::SeqCst), 1);
        match out_done {
            TurnOutcome::Answered { text, cards, .. } => {
                assert_eq!(text, "Everything on Packing list is checked off.");
                assert_eq!(cards.len(), 1);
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
        fn dry_run_savepoint(&self, _: &[ActCall], _: &str) -> Result<SavepointPreview, String> {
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
    fn event_availability_question_reports_conflicts_or_free() {
        let model = Beat1RouterModel::new("find(event, start=@d1)");
        let make_door = || {
            Beat1Door::empty(Box::new(|_| {
                Ok(QueryResult {
                    working_set: ws("event", 2),
                    cards: vec![
                        Card::new("calendar", "event", "ev1", "Lunch with Ana")
                            .said("today 11:15–12:30, Café Lume"),
                        Card::new("calendar", "event", "ev2", "Lease call")
                            .said("today 11:45–12:45"),
                    ],
                    has_more: false,
                    next_page_count: None,
                    summary: None,
                })
            }))
        };
        let mut busy_state = SessionState::default();
        let busy = TurnEngine::compiled()
            .run_turn(
                &model,
                &make_door(),
                &mut busy_state,
                "Am I free today at noon?",
                &[],
                None,
                "Asia/Kolkata",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("busy availability runs");
        match busy {
            TurnOutcome::Answered { text, cards, .. } => {
                assert_eq!(cards.len(), 2);
                assert_eq!(
                    text,
                    "You're busy at 12:00 with Lunch with Ana (11:15–12:30), Lease call (11:45–12:45)."
                );
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let mut free_state = SessionState::default();
        let free = TurnEngine::compiled()
            .run_turn(
                &model,
                &make_door(),
                &mut free_state,
                "Am I free today at 4 pm?",
                &[],
                None,
                "Asia/Kolkata",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("free availability runs");
        match free {
            TurnOutcome::Answered { text, .. } => {
                assert_eq!(text, "You're free at 16:00 — nothing is scheduled.");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[test]
    fn decouple_photo_date_strips_date_and_sets_taken_filter() {
        let model = Beat1RouterModel::new("find(photo, query=\"Goa in November 2026\")");
        let seen_taken = std::sync::Arc::new(std::sync::Mutex::new(None));
        let seen_query = std::sync::Arc::new(std::sync::Mutex::new(None));
        let seen_taken_c = std::sync::Arc::clone(&seen_taken);
        let seen_query_c = std::sync::Arc::clone(&seen_query);
        let door = Beat1Door::empty(Box::new(move |q| {
            *seen_taken_c.lock().unwrap() = q.filters.get("taken").cloned();
            *seen_query_c.lock().unwrap() = q.filters.get("query").cloned();
            Ok(QueryResult {
                working_set: ws("photo", 1),
                cards: vec![Card::new("photos", "photo", "p1", "Late light")],
                has_more: false,
                summary: None,
                next_page_count: None,
            })
        }));
        let mut state = SessionState::default();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "Show photos from Goa in November 2026",
                &[],
                None,
                "Asia/Kolkata",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("photo search succeeds");
        assert!(matches!(out, TurnOutcome::Answered { .. }));
        assert_eq!(
            *seen_taken.lock().unwrap(),
            Some(SlotValue::Text("2026-11".to_owned()))
        );
        assert_eq!(
            *seen_query.lock().unwrap(),
            Some(SlotValue::Text("Goa".to_owned()))
        );
        let trace = state.last_trace.as_ref().unwrap();
        assert!(
            trace
                .executed_query
                .as_deref()
                .is_some_and(|s| s.contains("taken=\"2026-11\"") && s.contains("query=\"Goa\"")),
            "{trace:?}"
        );
    }

    #[test]
    fn milestone_fallback_ignores_other_peoples_birthdays_and_queries_people() {
        let model = Beat1RouterModel::new("find(event, query=\"birthday\")");
        let door = Beat1Door::empty(Box::new(|q| {
            if q.kind == "event" {
                Ok(QueryResult {
                    working_set: ws("event", 2),
                    cards: vec![
                        Card::new("calendar", "event", "ev1", "Ana's birthday"),
                        Card::new("calendar", "event", "ev2", "Ada's birthday"),
                    ],
                    has_more: false,
                    summary: None,
                    next_page_count: None,
                })
            } else if q.kind == "person" {
                assert_eq!(
                    q.filters.get("query"),
                    Some(&SlotValue::Text("Priya Nair".to_owned()))
                );
                Ok(QueryResult {
                    working_set: ws("person", 1),
                    cards: vec![Card::new("people", "person", "per1", "Priya Nair")],
                    has_more: false,
                    summary: None,
                    next_page_count: None,
                })
            } else {
                unreachable!()
            }
        }));
        let mut state = SessionState::default();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "When is Priya Nair's birthday?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("milestone fallback succeeds");
        match out {
            TurnOutcome::Answered { text, cards, .. } => {
                assert!(
                    text.starts_with("No calendar event found for Priya Nair; in People:"),
                    "{text}"
                );
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].entity, "person");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let empty_door = Beat1Door::empty(Box::new(|q| {
            if q.kind == "event" {
                Ok(QueryResult {
                    working_set: ws("event", 1),
                    cards: vec![Card::new("calendar", "event", "ev1", "Ana's birthday")],
                    has_more: false,
                    summary: None,
                    next_page_count: None,
                })
            } else {
                Ok(QueryResult {
                    working_set: ws("person", 0),
                    cards: Vec::new(),
                    has_more: false,
                    summary: None,
                    next_page_count: None,
                })
            }
        }));
        let mut state2 = SessionState::default();
        let out2 = TurnEngine::compiled()
            .run_turn(
                &model,
                &empty_door,
                &mut state2,
                "When is Priya Nair's birthday?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("empty milestone fallback succeeds");
        match out2 {
            TurnOutcome::Answered { text, cards, .. } => {
                assert_eq!(text, "No calendar event or contact found for Priya Nair.");
                assert!(cards.is_empty());
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[test]
    fn sibling_note_probe_recovers_empty_document_and_empty_list_unless_explicit_doc() {
        let model = Beat1RouterModel::new("find(document, query=\"packing list\")");
        let door = Beat1Door::empty(Box::new(|q| match q.kind.as_str() {
            "document" => Ok(QueryResult {
                working_set: ws("document", 1),
                cards: vec![Card::new("docs", "document", "doc1", "Packing list.txt")],
                has_more: false,
                summary: None,
                next_page_count: None,
            }),
            "note" => Ok(QueryResult {
                working_set: ws("note", 1),
                cards: vec![Card::new("notes", "note", "note1", "Packing list")],
                has_more: false,
                summary: None,
                next_page_count: None,
            }),
            _ => unreachable!(),
        }));
        let mut state = SessionState::default();
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "Find my packing list",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("sibling probe succeeds");
        match out {
            TurnOutcome::Answered { cards, .. } => {
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0].entity, "note");
                assert_eq!(
                    state.focus_entity.as_ref().map(|e| e.entity_id.as_str()),
                    Some("note1")
                );
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let model_doc = Beat1RouterModel::new("find(document, query=\"passport\")");
        let doc_only = Beat1Door::empty(Box::new(|q| match q.kind.as_str() {
            "document" => Ok(QueryResult {
                working_set: ws("document", 0),
                cards: Vec::new(),
                has_more: false,
                summary: None,
                next_page_count: None,
            }),
            "note" => panic!("should not probe notes on explicit document request"),
            _ => unreachable!(),
        }));
        let mut doc_state = SessionState::default();
        let doc_out = TurnEngine::compiled()
            .run_turn(
                &model_doc,
                &doc_only,
                &mut doc_state,
                "Find my passport scan",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("explicit doc stays scoped");
        match doc_out {
            TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("in Documents."), "{text}");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[test]
    fn calc_count_on_single_note_redirects_to_grounded_chat_and_focus_carries_forward() {
        let mut state = SessionState::default();
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "note".to_owned(),
            predicate: String::new(),
            sort: String::new(),
            total_count: 1,
            cursor: None,
            entity_ids: vec![[1; 16]],
        });
        let mut model = Beat1RouterModel::new("calc(@s1, count)");
        model.chat_reply = "3% from January.";
        let mut door = Beat1Door::empty(Box::new(|_| unreachable!()));
        door.cards_by_id.insert(
            "@s1".to_owned(),
            vec![Card::new("notes", "note", "lease1", "Lease renewal")],
        );
        door.full_texts.insert(
            ("note".to_owned(), "lease1".to_owned()),
            "Rent goes up 3% from January.".to_owned(),
        );
        let out = TurnEngine::compiled()
            .run_turn(
                &model,
                &door,
                &mut state,
                "How much will my rent increase?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("single-note calc redirects cleanly");
        match out {
            TurnOutcome::Answered { text, cards, .. } => {
                assert_eq!(text, "3% from January.");
                assert_eq!(cards.len(), 1);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        assert_eq!(model.chat_calls.load(Ordering::SeqCst), 1);
        let dyn_prompt = model.last_dynamic.lock().unwrap().clone().unwrap();
        assert!(
            dyn_prompt.contains("Rent goes up 3% from January."),
            "{dyn_prompt}"
        );

        // Now test FOCUS carrying forward into ungrounded chat() on a long checklist note.
        let mut long_body = "- [x] Item\n".repeat(48);
        long_body.push_str("- [ ] Sunscreen\n");
        assert!(long_body.len() > 512);
        let preview_sub: String = long_body.chars().take(512).collect();
        let mut focus_door = Beat1Door::empty(Box::new(move |_| {
            Ok(QueryResult {
                working_set: ws("note", 1),
                cards: vec![
                    Card::new("notes", "note", "pack1", "Packing list")
                        .subtitle(preview_sub.clone()),
                ],
                has_more: false,
                summary: None,
                next_page_count: None,
            })
        }));
        focus_door.cards_by_id.insert(
            "pack1".to_owned(),
            vec![Card::new("notes", "note", "pack1", "Packing list").subtitle(long_body.clone())],
        );
        focus_door
            .full_texts
            .insert(("note".to_owned(), "pack1".to_owned()), long_body);

        let mut focus_state = SessionState::default();
        let read_model = Beat1RouterModel::new("find(note, query=\"packing list\")");
        let first = TurnEngine::compiled()
            .run_turn(
                &read_model,
                &focus_door,
                &mut focus_state,
                "Show my packing list",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("first turn reads packing list");
        if let TurnOutcome::Answered { text, .. } = first {
            assert!(
                text.ends_with("… (open the note for the full text)"),
                "{text}"
            );
            assert_eq!(text.lines().rev().nth(1), Some("- [x] Item"), "{text}");
        } else {
            panic!("expected answer");
        }
        assert_eq!(
            focus_state
                .focus_entity
                .as_ref()
                .map(|e| e.entity_id.as_str()),
            Some("pack1")
        );

        let followup_model = Beat1RouterModel::new("chat()");
        let second = TurnEngine::compiled()
            .run_turn(
                &followup_model,
                &focus_door,
                &mut focus_state,
                "What do I still need to pack?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("focus checklist follow-up succeeds");
        match second {
            TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("Sunscreen"), "{text}");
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

        let open_model = Beat1RouterModel::new("chat()");
        let mut st2 = SessionState::default();
        TurnEngine::compiled()
            .run_turn(
                &open_model,
                &empty_door,
                &mut st2,
                "What can you help me with?",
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
        assert!(ask.contains("task cancel") && ask.contains("task complete"));
        assert!(
            low_margin_write_clarification(&primary_write.ir, 0.92, Some(&alt_write)).is_none()
        );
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
