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
        if let TurnOutcome::Answered { text, .. } = &outcome {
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
        if model.token_count("").is_some() {
            grounded.fit_token_budget_for_input(state, &self.catalog, vision.is_some(), |text| {
                model.token_count(text).unwrap_or(usize::MAX)
            });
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
        if generations[0]
            .decision_prob
            .is_some_and(|p| p < BEAM_PROB_THRESHOLD)
            && let Some(next) = model.alternate(&request)?
        {
            generations.push(next);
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
                proposal
                    .missing_slots
                    .iter()
                    .find_map(|key| {
                        let (step, name) = key.split_once(':')?;
                        (name == field_spec).then(|| {
                            (
                                step.parse::<usize>().unwrap_or(0),
                                name.to_owned(),
                                key.clone(),
                            )
                        })
                    })
                    .unwrap_or_else(|| (0, field_spec.to_owned(), format!("0:{field_spec}")))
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
                let expanded = match self.expand_nested_finds(calls, grounded, door, state, tz) {
                    Ok(Some(expanded)) => expanded,
                    Ok(None) => {
                        return Ok(TurnOutcome::Answered {
                            text: NOTHING_FOUND.to_owned(),
                            cards: Vec::new(),
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        });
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
                Ok(self.run_query(&query, door, state, tz, on_event))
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
                let set_handle = match calc.source {
                    CalcSource::Set(h) => h,
                    CalcSource::Find(mut inner) => {
                        count_overdue_as_due(&mut inner, grounded);
                        substitute_query_handles(&mut inner, grounded, state);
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
                    within: Some(set_handle),
                    exclude: Vec::new(),
                    filters,
                    aggregate: Some(calc.op.as_str().to_owned()),
                    page: None,
                };
                Ok(self.run_query(&query, door, state, tz, on_event))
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
        grounded: &GroundedTurn,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
    ) -> Result<Option<Vec<ActCall>>, String> {
        let mut out = Vec::with_capacity(calls.len());
        for mut call in calls {
            let mut replacements = Vec::new();
            for (key, val) in &call.slots {
                if let SlotValue::Find(inner) = val {
                    if inner.filters.len() == 1
                        && let Some(SlotValue::Handle(which @ Handle::Ambiguous(_))) =
                            inner.filters.get("id")
                    {
                        replacements.push((key.clone(), SlotValue::Handle(which.clone())));
                        continue;
                    }
                    let mut query = (**inner).clone();
                    substitute_query_handles(&mut query, grounded, state);
                    let result = door.execute_scoped_query(&query, state, tz)?;
                    if result.working_set.total_count == 0 || result.cards.is_empty() {
                        return Ok(None);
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
            out.push(call);
        }
        Ok(Some(out))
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
        const GROUNDED_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. Answer the member concisely using only the supplied vault records or image. If a requested detail is not in the supplied facts, say so briefly.\n<|im_end|>\n";
        const OPEN_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist, a helpful, concise on-device assistant. Answer general questions, explain concepts, translate text, draft messages, or tell harmless jokes directly and naturally. You do not have live internet access, so never invent real-time weather, news, or prices.\n<|im_end|>\n";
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
            }
            true
        } else {
            false
        };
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
        Ok(TurnOutcome::Answered {
            text: reply,
            cards: Vec::new(),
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
        self.run_query(&query, door, state, tz, on_event)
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
    if card.said.is_empty() {
        card.title.clone()
    } else {
        format!("{} ({})", card.title, card.said)
    }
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
