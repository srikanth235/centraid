use std::collections::BTreeMap;

use crate::escape;
use crate::grammar::compile_provenance_gbnf_with_state;
use crate::ground::{CeixHit, GroundedTurn, PreGrounder, ScreenFocus};
use crate::ir::{
    ActCall, AstGuard, ChatCall, Handle, IntentIr, ParsedTurn, QueryCall, ResolvedWrite, SlotValue,
    parse_ir, resolve_partial_ir,
};
use crate::manifest::CatalogManifest;
use crate::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError, VisionInput,
};
use crate::result::{CARD_CAP, Card, Chip, ChipKind, Guide};
use crate::state::{EntityHandle, PendingProposal, SessionState, WorkingSet, static_system_prefix};

/// What a read that matches nothing says, in the live chat and in the saved one.
pub const NOTHING_FOUND: &str = "Nothing in your vault answers that.";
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
    fn commit_pending(&self, proposal: &PendingProposal, tz: &str)
    -> Result<CommitOutcome, String>;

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
        let (hits, focus) = match door.grounding(user_text, state) {
            Ok(context) => context,
            Err(detail) => {
                return Ok(TurnOutcome::Refused {
                    reason: "grounding_failed".to_owned(),
                    detail,
                });
            }
        };
        let mut grounded = self.grounder.ground_for_model(
            user_text,
            ocr_lines,
            state,
            &self.catalog,
            &hits,
            focus.as_ref(),
            tz,
            model,
        );
        if model.token_count("").is_some() {
            let _ = grounded.fit_token_budget_for_input(
                state,
                &self.catalog,
                vision.is_some(),
                |text| model.token_count(text).unwrap_or(usize::MAX),
            );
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
            max_tokens: 64,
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
            return Ok(TurnOutcome::Refused {
                reason: "ast_guard".to_owned(),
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
                let mut staged = state.clone();
                let outcome = self.apply_draft_chip(chip, door, &mut staged, tz, on_event);
                if let TurnOutcome::Answered { text, .. } = &outcome {
                    staged.replace_recent_reply(text);
                    *state = staged;
                }
                outcome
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
                    if !state.retract_pending() {
                        return Ok(TurnOutcome::Refused {
                            reason: "no_pending_change".to_owned(),
                            detail: "There is no change to cancel.".to_owned(),
                        });
                    }
                    let text = "Cancelled the pending change.".to_owned();
                    return Ok(TurnOutcome::Answered {
                        text,
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    });
                }

                if calls.len() == 1 && calls[0].op == "undo" {
                    if state.last_undo_calls.is_empty()
                        || !matches!(
                            calls[0].slots.get("id"),
                            Some(SlotValue::Handle(Handle::Undo(_)))
                        )
                    {
                        return Ok(TurnOutcome::Refused {
                            reason: "undo_unavailable".to_owned(),
                            detail: "There is no change to undo.".to_owned(),
                        });
                    }
                    return Ok(self.preview_write(
                        state.last_undo_calls.clone(),
                        door,
                        state,
                        tz,
                        on_event,
                    ));
                }
                let effective_calls = match merge_pending_revision(&calls, state) {
                    Ok(calls) => calls,
                    Err(detail) => {
                        return Ok(TurnOutcome::Refused {
                            reason: "ambiguous_revision".to_owned(),
                            detail,
                        });
                    }
                };
                match resolve_partial_ir(&effective_calls, grounded, state, &self.catalog) {
                    ResolvedWrite::Draft {
                        draft,
                        chips,
                        question,
                    } => {
                        state.pending_proposal = None;
                        state.pending_draft = Some(draft);
                        state.draft_choices.clone_from(&chips);
                        Ok(TurnOutcome::Answered {
                            text: question,
                            cards: Vec::new(),
                            chips,
                            guide: None,
                            pending: None,
                        })
                    }
                    ResolvedWrite::Complete { calls: resolved } => {
                        Ok(self.preview_write(resolved, door, state, tz, on_event))
                    }
                }
            }
            IntentIr::Query(mut query) => {
                if query.kind == "locker" || query.kind == "locker_item" {
                    return Ok(self.locker_wall_outcome());
                }
                for value in query.filters.values_mut() {
                    if let SlotValue::Handle(h) = value {
                        *value = crate::ir::substitute_handle(h, grounded, state);
                    }
                }
                Ok(self.run_query(&query, door, state, tz, on_event))
            }
            IntentIr::Guide(guide_call) => {
                let Some(known) = self
                    .catalog
                    .guide(&guide_call.id)
                    .filter(|guide| guide.route == guide_call.route)
                else {
                    return Ok(TurnOutcome::Refused {
                        reason: "unknown_guide".to_owned(),
                        detail: "That screen is unavailable.".to_owned(),
                    });
                };
                let title = known.title.clone();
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
                Ok(TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    chips: vec![chip],
                    guide: Some(guide),
                    pending: None,
                })
            }
            IntentIr::Chat(chat_call) => self.run_chat(
                &chat_call,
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
                state.pending_draft = None;
                state.draft_choices.clear();
                state.pending_proposal = Some(preview.proposal.clone());
                on_event(TurnEvent::Pending(preview.proposal.clone()));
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
                let text = match result.summary {
                    Some(summary) => summary,
                    None if total == 0 => NOTHING_FOUND.to_owned(),
                    None => format!("Found {total} {}.", kind_label(&kind, total)),
                };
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
        chat_call: &ChatCall,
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
        const PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. Answer the member concisely. For questions about their vault or image use only supplied facts, and say what is missing.\n<|im_end|>\n";
        let mut dynamic = String::from("<|im_start|>user\n");
        if vision.is_some() {
            dynamic.push_str("<__media__>\n");
        }
        if !ocr.is_empty() {
            dynamic.push_str("Recognized text:\n");
            for line in ocr {
                dynamic.push_str(&escape::vault_text(line));
                dynamic.push('\n');
            }
        }
        if let Some(ctx) = &chat_call.context {
            let rows = match door.grounded_cards(ctx, state, tz) {
                Ok(rows) => rows,
                Err(detail) => {
                    return Ok(TurnOutcome::Refused {
                        reason: "context_unavailable".to_owned(),
                        detail,
                    });
                }
            };
            if let Handle::Set(h) = ctx
                && let Some(set) = state.working_set(h)
            {
                dynamic.push_str(&format!(
                    "Matching rows: {}. Showing up to {}.\n",
                    set.total_count, CARD_CAP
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
        }
        dynamic.push_str(&state.render_session_state());
        dynamic.push_str(&escape::vault_text(user_text));
        dynamic.push_str(crate::state::ASSISTANT_START);

        let req = GenerateRequest {
            static_prefix: PREFIX.to_owned(),
            dynamic_prompt: dynamic,
            gbnf_grammar: None,
            lora_mode: LoraMode::Off,
            kv_cartridge: model.cartridge_key(PREFIX, LoraMode::Off),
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

    fn apply_draft_chip(
        &self,
        chip: &Chip,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        if !state.draft_choices.iter().any(|offered| offered == chip) {
            return TurnOutcome::Refused {
                reason: "stale_chip".to_owned(),
                detail: "This choice is no longer available.".to_owned(),
            };
        }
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

        if !draft.missing_slots.iter().any(|missing| missing == lhs)
            || step_idx >= draft.calls.len()
        {
            state.pending_draft = Some(draft);
            return TurnOutcome::Refused {
                reason: "stale_chip".to_owned(),
                detail: "This choice is no longer needed.".to_owned(),
            };
        }
        let slot_val = if let Some(id) = raw_val.strip_prefix("entity:") {
            let mut entity = EntityHandle {
                handle: String::new(),
                kind: String::new(),
                entity_id: id.to_owned(),
                title: chip.label.clone(),
                exact: false,
                last_committed: false,
                deleted: false,
            };
            door.revalidate_entities(std::slice::from_mut(&mut entity));
            if entity.deleted {
                state.pending_draft = Some(draft);
                return TurnOutcome::Refused {
                    reason: "stale_chip".to_owned(),
                    detail: "This item is no longer available.".to_owned(),
                };
            }
            SlotValue::Handle(Handle::Entity(id.to_owned()))
        } else if let Some(value) = raw_val.strip_prefix("value:") {
            SlotValue::Text(value.to_owned())
        } else if let Ok(value) = raw_val.parse::<bool>() {
            SlotValue::Bool(value)
        } else {
            SlotValue::Enum(raw_val.to_owned())
        };
        let slots = &mut draft.calls[step_idx].slots;
        if let Some((name, index)) = slot_name.strip_suffix(']').and_then(|s| s.split_once('[')) {
            let target = index
                .parse::<usize>()
                .ok()
                .and_then(|i| match slots.get_mut(name) {
                    Some(SlotValue::HandleList(list)) => list.get_mut(i),
                    _ => None,
                });
            let (Some(target), SlotValue::Handle(bound)) = (target, slot_val) else {
                state.pending_draft = Some(draft);
                return TurnOutcome::Refused {
                    reason: "stale_chip".to_owned(),
                    detail: "This choice is no longer available.".to_owned(),
                };
            };
            *target = bound;
        } else {
            slots.insert(slot_name.to_owned(), slot_val);
        }
        draft.missing_slots.retain(|missing| missing != lhs);
        state.draft_choices.retain(|choice| {
            choice
                .payload
                .split_once('=')
                .is_some_and(|(slot, _)| draft.missing_slots.iter().any(|missing| missing == slot))
        });

        if draft.missing_slots.is_empty() {
            self.preview_write(draft.calls, door, state, tz, on_event)
        } else {
            let remaining = draft.missing_slots.join(", ");
            state.pending_draft = Some(draft);
            TurnOutcome::Answered {
                text: format!("Still need: {remaining}."),
                cards: Vec::new(),
                chips: state.draft_choices.clone(),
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

fn merge_pending_revision(calls: &[ActCall], state: &SessionState) -> Result<Vec<ActCall>, String> {
    let patches: Vec<_> = calls
        .iter()
        .filter(|call| {
            matches!(
                call.slots.get("id"),
                Some(SlotValue::Handle(Handle::Proposal(_)))
            )
        })
        .collect();
    if patches.is_empty() {
        return Ok(calls.to_vec());
    }
    let existing = state
        .pending_calls()
        .ok_or("The change is no longer pending.")?;
    if patches.len() != calls.len() {
        return Err("Revise the pending change separately from new actions.".to_owned());
    }
    let mut merged = existing.to_vec();
    for patch in patches {
        let step = if patch.op == "proposal.revise" {
            let index = match patch.slots.get("step") {
                Some(SlotValue::Enum(raw)) => {
                    raw.parse::<usize>().ok().and_then(|n| n.checked_sub(1))
                }
                _ => None,
            };
            index
                .and_then(|i| merged.get_mut(i))
                .ok_or("That step is no longer pending.")?
        } else {
            let (kind, "edit") = patch.op.split_once('.').ok_or("Unknown revision.")? else {
                return Err("Choose a step in the pending change to revise.".to_owned());
            };
            let mut matching = merged
                .iter_mut()
                .filter(|call| call.op.split('.').next() == Some(kind));
            let step = matching
                .next()
                .ok_or("That item is not in the pending change.")?;
            if matching.next().is_some() {
                return Err("Choose which step in the pending change to revise.".to_owned());
            }
            step
        };
        for (k, v) in &patch.slots {
            if k != "id" && k != "step" {
                step.slots.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(merged)
}
