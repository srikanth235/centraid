use std::collections::BTreeMap;

use centraid_domain::action::slot_prompt;

use crate::escape;
use crate::grammar::compile_provenance_gbnf_with_state;
use crate::ground::{CeixHit, GroundedTurn, PreGrounder, ScreenFocus};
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
        if let TurnOutcome::Answered { text, chips, .. } = &outcome {
            staged.active_page = offered_page(chips);
            staged.record_turn(user_text, text);
            *state = staged;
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
        if ocr_lines.is_empty()
            && vision.is_none()
            && let Some(guide_id) = classify_locker_secret_request(user_text)
        {
            return Ok(self.locker_guide_outcome(guide_id));
        }
        let (hits, focus) = match door.grounding(user_text, state) {
            Ok(context) => context,
            Err(detail) => {
                return Ok(TurnOutcome::Refused {
                    reason: "grounding_failed".to_owned(),
                    detail,
                });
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
        if is_pagination_followup(user_text)
            && let Some(set) = active_page_set(state)
        {
            let set_handle = set.handle.clone();
            let mut filters = BTreeMap::new();
            filters.insert("dir".to_owned(), SlotValue::Enum("next".to_owned()));
            let query = QueryCall {
                kind: "page".to_owned(),
                within: Some(Handle::Set(set_handle)),
                exclude: Vec::new(),
                filters,
                aggregate: None,
                page: Some(CARD_CAP as u32),
            };
            return Ok(self.run_query(&query, door, state, tz, on_event));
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
            return Ok(TurnOutcome::Refused {
                reason: "unparsable".to_owned(),
                detail: diagnostic,
            });
        }
        let best = AstGuard::pick_best_beam(&candidates, &grounded).unwrap_or(0);
        let chosen = candidates.swap_remove(best).0;

        if let Err(err) = AstGuard::check(&chosen.ir) {
            if matches!(err, AstGuardError::LockerBoundary { .. }) {
                return Ok(self.locker_wall_outcome());
            }
            return Ok(TurnOutcome::Refused {
                reason: "ast_guard".to_owned(),
                detail: err.to_string(),
            });
        }

        if let Err(err) = AstGuard::check_provenance(&chosen.ir, &grounded, state) {
            let reason = match err {
                AstGuardError::DeletedEntity { .. } => "entity_deleted",
                _ => "ast_guard",
            };
            return Ok(TurnOutcome::Refused {
                reason: reason.to_owned(),
                detail: err.to_string(),
            });
        }

        let next_focus = grounded.date_anchor(&chosen.ir);
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let outcome = self.dispatch_parsed(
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
        if let Some(date) = next_focus {
            state.date_focus = Some(date);
        }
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
                if let Some(pending) = &state.pending_proposal
                    && calls.len() == 1
                    && pending.calls.len() == 1
                    && calls[0].op == pending.calls[0].op
                {
                    for (k, v) in &pending.calls[0].slots {
                        calls[0].slots.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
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
                match resolve_partial_ir(&expanded, grounded, state, &self.catalog) {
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
                substitute_query_handles(&mut query, grounded, state);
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
                let mut outcome = self.run_query(&active_query, door, state, tz, on_event);
                if active_query.kind == "event"
                    && matches!(
                        &outcome,
                        TurnOutcome::Answered { text, cards, .. }
                            if cards.is_empty() && text == NOTHING_FOUND
                    )
                    && is_milestone_query(user_text)
                {
                    let mut person_filters = BTreeMap::new();
                    if let Some(name) = extract_milestone_person(user_text) {
                        person_filters.insert("query".to_owned(), SlotValue::Text(name));
                    }
                    let person_query = QueryCall {
                        kind: "person".to_owned(),
                        within: None,
                        exclude: Vec::new(),
                        filters: person_filters,
                        aggregate: None,
                        page: None,
                    };
                    if let TurnOutcome::Answered {
                        text,
                        cards,
                        chips,
                        guide,
                        pending,
                    } = self.run_query(&person_query, door, state, tz, on_event)
                        && !cards.is_empty()
                    {
                        active_query = person_query;
                        outcome = TurnOutcome::Answered {
                            text: format!("No calendar event found; in People: {text}"),
                            cards,
                            chips,
                            guide,
                            pending,
                        };
                    }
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
                        substitute_query_handles(&mut inner, grounded, state);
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
            IntentIr::Chat(chat_call) => self.run_chat(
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
            ),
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
                    if is_destructive
                        && inner.filters.is_empty()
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
                let text = result
                    .summary
                    .unwrap_or_else(|| format_query_summary(query, &kind, total, &result.cards));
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
        const GROUNDED_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. Answer the member concisely using only the supplied vault records or image. Include concrete details such as times, locations, numbers, and unchecked items when present, and never invent extra lists or facts not in the records. If a requested detail is not in the supplied facts, say so briefly.\n<|im_end|>\n";
        const OPEN_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist, a helpful, concise on-device assistant. Answer general questions, explain concepts, translate text, draft messages, or tell harmless jokes directly and naturally. When asked what you can help with, give one brief, non-repetitive list of capabilities and never repeat bullet points. You do not have live internet access, so never invent real-time weather, news, or prices, and do not ask for dates or locations to look them up.\n<|im_end|>\n";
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

        let mut source_cards = Vec::new();
        let has_context_cards = if let Some((total, rows)) = context_cards {
            if let Some(count) = total {
                dynamic.push_str(&format!(
                    "Matching rows: {count}. Showing up to {CARD_CAP}.\n"
                ));
            }
            for card in rows.iter().take(CARD_CAP) {
                if matches!(card.entity.as_str(), "locker" | "locker_item") || card.app == "locker"
                {
                    return Ok(self.locker_wall_outcome());
                }
                for field in [&card.title, &card.subtitle, &card.meta, &card.qualifier] {
                    if !field.is_empty() {
                        let bounded: String = field.chars().take(180).collect();
                        dynamic.push_str(&escape::vault_text(&bounded));
                        dynamic.push(' ');
                    }
                }
                dynamic.push('\n');
                source_cards.push(card.clone());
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
        dynamic.push_str(&escape::vault_text(user_text));
        dynamic.push_str(crate::state::ASSISTANT_START);

        let prefix = if has_context_cards || has_vision || !ocr.is_empty() {
            GROUNDED_CHAT_PREFIX
        } else {
            OPEN_CHAT_PREFIX
        };

        let req = GenerateRequest {
            static_prefix: prefix.to_owned(),
            dynamic_prompt: dynamic,
            gbnf_grammar: None,
            lora_mode: LoraMode::Off,
            kv_cartridge: model.cartridge_key(prefix, LoraMode::Off),
            vision,
            max_tokens: 256,
            stop: vec!["<|im_end|>".to_owned()],
            cancel,
        };
        let out = model.generate(&req, &mut |tok| {
            on_event(TurnEvent::Token(tok.to_owned()));
        })?;
        let reply = out.text.trim().to_owned();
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
        return NOTHING_FOUND.to_owned();
    }
    let label = kind_label(kind, total);
    if cards.is_empty() {
        return format!("Found {total} {label}.");
    }
    if total == 1 && cards[0].entity == "note" && cards[0].subtitle.contains('\n') {
        return format!("Found 1 note: {}\n\n{}", cards[0].title, cards[0].subtitle);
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
            let Some(note) = door.note_body(&card.id) else {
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
}
