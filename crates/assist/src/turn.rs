use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::action::slot_prompt;
use centraid_domain::chat::KINDS;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

use crate::ast::{
    AggFunc, ArithOp, BoolExpr, CmpOp, DoStep, DoValue, EvalExpr, EvalProgram, PredValue,
    RefTarget, SelectItem, SelectStmt, SortDir, Statement, TableSelect,
};
use crate::escape;
use crate::exec::{
    ActCall, Handle, QueryCall, SlotValue, build_proposal_fields, editor_route_for_op,
    reference_accepts,
};
use crate::gbnf::compile_gbnf;
use crate::ground::{AmbiguousGroup, CeixHit, ScreenFocus};
use crate::lex::LexedTurn;
use crate::manifest::{CatalogManifest, FieldType};
use crate::math::{Decimal, DimUnit, Quantity};
use crate::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError, VisionInput,
};
use crate::parse::{parse_statement, validate_statement};
use crate::prompt::{PromptContext, render_dynamic_prompt, render_static_prefix};
use crate::result::{CARD_CAP, Card, Chip, ChipKind, Guide};
use crate::schema::{AssistSchema, TableDef};
use crate::state::{EntityHandle, Proposal, SessionState, TurnTrace, WorkingSet};
use crate::temporal::{
    EvaluatedTemporal, HolidayKind, IntervalSpec, TemporalSpec, apply_interval_shift,
};

pub const NOTHING_FOUND: &str = "Nothing in your vault answers that.";
const BEAM_PROB_THRESHOLD: f32 = 0.85;
const ROUTER_MAX_TOKENS: u32 = 160;
const LOW_MARGIN_WRITE_PROB: f32 = 0.65;
const LOW_MARGIN_DESTRUCTIVE_PROB: f32 = 0.80;
const LOW_MARGIN_READ_PROB: f32 = 0.55;
const LOW_MARGIN_SCALAR_PROB: f32 = 0.70;
const EXTERNAL_SEND_BOUNDARY: &str = "Centraid runs privately on your phone and cannot send texts, emails, or external messages. I can help you draft the message or log a note of the conversation instead.";

pub use crate::state::TurnTrace as AssistTurnTrace;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnSource {
    Text,
    Attachment,
    Starter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StarterRead {
    Query(QueryCall),
    Summary { app: String, text: String },
}

pub trait VaultDoor: Send + Sync {
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        tz: &str,
    ) -> Result<SavepointPreview, crate::check::CheckError>;

    fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String>;

    fn execute_query(&self, query: &QueryCall, tz: &str) -> Result<QueryResult, String>;

    fn execute_scoped_query(
        &self,
        query: &QueryCall,
        _state: &SessionState,
        tz: &str,
    ) -> Result<QueryResult, String> {
        self.execute_query(query, tz)
    }

    fn turn_source(&self) -> TurnSource {
        TurnSource::Text
    }

    fn starter_read(&self, _question: &str, _tz: &str) -> Result<StarterRead, String> {
        Err("This suggestion is no longer available.".to_owned())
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

    fn grounding(
        &self,
        _text: &str,
        _state: &SessionState,
    ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
        Ok((Vec::new(), None))
    }

    fn grounded_cards(
        &self,
        _context: &Handle,
        _state: &SessionState,
        _tz: &str,
    ) -> Result<Vec<Card>, String> {
        Err("The referenced items are unavailable.".to_owned())
    }

    fn answer_from_document(&self, _id: &str, _query: &str) -> Result<Option<Vec<String>>, String> {
        Ok(None)
    }

    fn revalidate_entities(&self, entities: &mut [EntityHandle]);

    fn vault_now_iso(&self, _tz: &str) -> Option<String> {
        None
    }

    fn read_scalar_time(&self, _kind: &str, _id: &str) -> Option<String> {
        None
    }

    fn eval_binding(
        &self,
        _query: &QueryCall,
        _select_col: Option<&str>,
        _state: &SessionState,
        _tz: &str,
    ) -> Result<Option<(Quantity, String)>, String> {
        Ok(None)
    }
}

pub struct TurnEngine {
    catalog: CatalogManifest,
    schema: AssistSchema,
}

impl TurnEngine {
    #[must_use]
    pub fn new(catalog: CatalogManifest) -> Self {
        let schema = AssistSchema::from_domain_and_catalog(&catalog);
        Self { catalog, schema }
    }

    #[must_use]
    pub fn compiled() -> &'static Self {
        static ENGINE: std::sync::OnceLock<TurnEngine> = std::sync::OnceLock::new();
        ENGINE.get_or_init(|| Self::new(crate::manifest::compiled_manifest().clone()))
    }

    #[must_use]
    pub fn catalog(&self) -> &CatalogManifest {
        &self.catalog
    }

    #[must_use]
    pub fn schema(&self) -> &AssistSchema {
        &self.schema
    }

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
        state.retain_ocr(ocr_lines);
        let source = door.turn_source();
        if source == TurnSource::Starter {
            let outcome = match door.starter_read(user_text, tz) {
                Ok(StarterRead::Query(query)) => {
                    trace.executed_query = Some(query.kind.clone());
                    self.run_query(&query, door, state, tz, None, on_event)
                }
                Ok(StarterRead::Summary { app, text }) => {
                    on_event(TurnEvent::Activity {
                        app,
                        op: "summary".into(),
                    });
                    TurnOutcome::Answered {
                        text,
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    }
                }
                Err(detail) => TurnOutcome::Refused {
                    reason: "unavailable".to_owned(),
                    detail,
                },
            };
            trace.guard_status = Some("starter".to_owned());
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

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
            trace.selected_ir = Some(format!("OPEN(\"{guide_id}\")"));
            trace.guard_status = Some("locker_boundary".to_owned());
            let outcome = self.locker_guide_outcome(guide_id);
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        if source == TurnSource::Text
            && vision.is_none()
            && state.ocr_retention.is_empty()
            && state.pending_proposal.is_none()
            && let Some(expr) = crate::parse::calculation(user_text)
        {
            let prog = EvalProgram {
                bindings: Vec::new(),
                expr,
            };
            let stmt = Statement::Eval(prog.clone());
            let numbers = LexedTurn::extract(user_text, &[], None);
            if validate_statement(&stmt, &self.schema).is_ok()
                && check_number_provenance(&stmt, &numbers).is_none()
            {
                trace.selected_ir = Some(stmt.to_string());
                state.prev_stmt.clone_from(&trace.selected_ir);
                trace.guard_status = Some("calculation".to_owned());
                let mut executed = None;
                let outcome = self.run_eval_program(
                    &prog,
                    user_text,
                    &resolve_now(None, tz),
                    None,
                    door,
                    state,
                    tz,
                    &mut trace.guard_status,
                    &mut executed,
                );
                finalize_trace(&mut trace, &outcome, executed);
                record_trace(state, trace);
                return Ok(outcome);
            }
        }
        door.revalidate_entities(&mut state.salience_ring);
        let (hits, focus) = door
            .grounding(user_text, state)
            .unwrap_or_else(|_| (Vec::new(), None));
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }

        let now = resolve_now(door.vault_now_iso(tz).as_deref(), tz);
        let today_line = format!("{}", now.date().strftime("%Y-%m-%d (%A)"));

        let lexed = LexedTurn::extract(user_text, &state.prev_money, state.scope_app.as_deref());
        trace.grounded_values = lexed
            .numbers
            .iter()
            .map(|n| format!("num:{n}"))
            .chain(lexed.money.iter().map(|m| format!("money:{m}")))
            .collect();
        trace.grounded_entities = hits
            .iter()
            .map(|h| format!("{}:{}", h.kind, h.title))
            .collect();
        let active_focus = state
            .focus_entity
            .as_ref()
            .filter(|f| !f.deleted)
            .map(|f| (f.kind.clone(), f.title.clone()))
            .or_else(|| {
                focus.as_ref().and_then(|sf| {
                    sf.entity
                        .as_ref()
                        .map(|e| (e.kind.clone(), e.title.clone()))
                })
            });
        trace.focus_entity = active_focus.as_ref().map(|(k, t)| format!("{k}:{t}"));

        let extra_actions = self.runtime_extra_actions();
        let ocr_active = state.active_ocr_lines();
        let pending_summary = state.pending_proposal.as_ref().map(|p| p.op.as_str());
        let ctx = PromptContext {
            today_line: &today_line,
            prev_stmt: state.prev_stmt.as_deref(),
            focus: active_focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
            pending: pending_summary,
            undo: state.last_undo_summary.as_deref(),
            hints: &hits,
            extra_actions: &extra_actions,
            ocr_lines: &ocr_active,
            user_text,
            image: vision.is_some(),
        };

        let static_prefix = render_static_prefix();
        let dynamic_prompt = render_dynamic_prompt(&ctx);
        let grammar = compile_gbnf(&self.schema, &lexed, &extra_actions, active_focus.is_some());
        let lora_mode = if model.has_adapter() {
            LoraMode::On
        } else {
            LoraMode::Off
        };
        let request = GenerateRequest {
            static_prefix: static_prefix.to_owned(),
            dynamic_prompt,
            gbnf_grammar: Some(grammar),
            lora_mode,
            kv_cartridge: model.cartridge_key(static_prefix, lora_mode),
            vision: vision.clone(),
            max_tokens: ROUTER_MAX_TOKENS,
            stop: vec!["<|im_end|>".to_owned()],
            cancel: cancel.clone(),
        };

        let first = model.generate(&request, &mut |_| {})?;
        let mut alternate_raw = None;
        let mut alternate_stmt = None;
        if !cancel.is_cancelled()
            && first.decision_prob.is_some_and(|p| p < BEAM_PROB_THRESHOLD)
            && let Some(alt) = model.alternate(&request)?
        {
            alternate_raw = Some(alt.text.trim().to_owned());
            if let Ok((astmt, _)) = Self::parse_generation(alt) {
                alternate_stmt = Some(astmt);
            }
        }
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }

        trace.raw_primary_ir = Some(first.text.trim().to_owned());
        trace.primary_prob_bps = first.decision_prob.map(prob_to_bps);
        trace.raw_alternate_ir = alternate_raw;

        let (stmt, prob) = match Self::parse_generation(first) {
            Ok((stmt, prob)) => (stmt, prob),
            Err(err) => {
                trace.guard_status = Some("parse_error".to_owned());
                let outcome = TurnOutcome::Refused {
                    reason: "parse_error".to_owned(),
                    detail: "I couldn't understand that request cleanly. Could you rephrase it?"
                        .to_owned(),
                };
                let mut err_trace = trace;
                err_trace.failure_reason = Some("parse_error".to_owned());
                err_trace.failure_detail = Some(err);
                finalize_trace(&mut err_trace, &outcome, None);
                record_trace(state, err_trace);
                return Ok(outcome);
            }
        };

        if let Err(err) = validate_statement(&stmt, &self.schema) {
            trace.selected_ir = Some(stmt.to_string());
            trace.guard_status = Some("schema_rejected".to_owned());
            let outcome = TurnOutcome::Answered {
                text: format!("I can't run that directly ({err})."),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        if matches!(stmt, Statement::Do(_))
            && !is_compose_request(user_text)
            && is_external_send_request(user_text)
        {
            trace.selected_ir = Some(stmt.to_string());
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

        if let Some(msg) = check_number_provenance(&stmt, &lexed) {
            trace.selected_ir = Some(stmt.to_string());
            trace.guard_status = Some("number_provenance".to_owned());
            let outcome = TurnOutcome::Answered {
                text: msg,
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        state.prev_stmt = Some(stmt.to_string());
        trace.selected_ir = Some(stmt.to_string());

        let mut guard_status = Some("passed".to_owned());
        let mut executed_query = None;

        let outcome = match stmt {
            Statement::Open(id) => {
                if id == "locker.wall"
                    && classify_locker_secret_request(user_text).is_none()
                    && prob.is_some_and(|p| p < LOW_MARGIN_SCALAR_PROB)
                {
                    trace.guard_status = Some("low_margin_open".to_owned());
                    self.run_chat(
                        model,
                        door,
                        state,
                        user_text,
                        &hits,
                        vision,
                        cancel.clone(),
                        on_event,
                    )?
                } else {
                    self.handle_open(&id)
                }
            }
            Statement::More => {
                if let Some(set) = active_page_set(state) {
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
                    executed_query = Some(format!("MORE({set_handle})"));
                    self.run_query(&query, door, state, tz, None, on_event)
                } else {
                    self.run_chat(
                        model, door, state, user_text, &hits, vision, cancel, on_event,
                    )?
                }
            }
            Statement::Cancel => {
                if state.retract_pending() {
                    TurnOutcome::Answered {
                        text: "Cancelled the pending change.".to_owned(),
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    }
                } else {
                    TurnOutcome::Answered {
                        text: "There is no pending change to cancel.".to_owned(),
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    }
                }
            }
            Statement::Undo => {
                if state.last_undo_calls.is_empty() {
                    TurnOutcome::Refused {
                        reason: "undo_unavailable".to_owned(),
                        detail: "There is no recent change to undo.".to_owned(),
                    }
                } else {
                    self.preview_write(state.last_undo_calls.clone(), door, state, tz, on_event)
                }
            }
            Statement::Chat => self.run_chat(
                model, door, state, user_text, &hits, vision, cancel, on_event,
            )?,
            Statement::Select(SelectStmt::FreeAt(t)) => Self::run_free_at(
                &t,
                &now,
                door,
                state,
                tz,
                &mut guard_status,
                &mut executed_query,
            ),
            Statement::Eval(prog) => self.run_eval_program(
                &prog,
                user_text,
                &now,
                prob,
                door,
                state,
                tz,
                &mut guard_status,
                &mut executed_query,
            ),
            Statement::Select(SelectStmt::Table(table_sel)) => {
                if let Some(p) = prob
                    && p < LOW_MARGIN_READ_PROB
                {
                    guard_status = Some("low_margin_read".to_owned());
                    let implausible_date_diff =
                        table_sel.table == "daily_figures" && is_date_diff_question(user_text);
                    if !implausible_date_diff
                        && let Some(Statement::Select(SelectStmt::Table(alt_sel))) = alternate_stmt
                        && alt_sel.table == table_sel.table
                    {
                        let (primary, secondary) =
                            if select_has_ungrounded_temporal(&table_sel, user_text)
                                && !select_has_ungrounded_temporal(&alt_sel, user_text)
                            {
                                (alt_sel, table_sel)
                            } else {
                                (table_sel, alt_sel)
                            };
                        self.run_table_select(
                            &primary,
                            user_text,
                            &hits,
                            &now,
                            door,
                            state,
                            tz,
                            Some(&secondary),
                            &mut executed_query,
                            on_event,
                        )
                    } else {
                        TurnOutcome::Answered {
                            text: "I'm not sure whether you're asking about your vault records or something general. Could you clarify?".to_owned(),
                            cards: Vec::new(),
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        }
                    }
                } else {
                    self.run_table_select(
                        &table_sel,
                        user_text,
                        &hits,
                        &now,
                        door,
                        state,
                        tz,
                        None,
                        &mut executed_query,
                        on_event,
                    )
                }
            }
            Statement::Do(steps) => self.run_do(
                steps,
                user_text,
                &now,
                prob,
                &hits,
                door,
                state,
                tz,
                &mut guard_status,
                on_event,
            ),
        };

        trace.guard_status = guard_status;
        finalize_trace(&mut trace, &outcome, executed_query);
        record_trace(state, trace);
        Ok(outcome)
    }

    // Single unescape-before-parse site enforced by `tests/suite/unescape_guard.rs`.
    fn parse_generation(generated: GenerateOutput) -> Result<(Statement, Option<f32>), String> {
        let unescaped = escape::unescape(&generated.text);
        parse_statement(&unescaped)
            .map(|stmt| (stmt, generated.decision_prob))
            .map_err(|e| e.to_string())
    }

    fn runtime_extra_actions(&self) -> Vec<crate::manifest::ActionCard> {
        let base_ops: BTreeSet<&str> = crate::manifest::compiled_manifest()
            .actions
            .iter()
            .map(|a| a.op.as_str())
            .collect();
        self.catalog
            .actions
            .iter()
            .filter(|a| !base_ops.contains(a.op.as_str()))
            .cloned()
            .collect()
    }

    fn handle_open(&self, guide_id: &str) -> TurnOutcome {
        if guide_id.starts_with("locker.") {
            return self.locker_guide_outcome(guide_id);
        }
        let Some(route) = self.catalog.guide(guide_id) else {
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
            chips: vec![Chip {
                id: format!("open_{}", guide.id.replace('.', "_")),
                label: guide.title.clone(),
                kind: ChipKind::OpenRoute,
                payload: guide.route.clone(),
            }],
            guide: Some(guide),
            pending: None,
        }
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
                    let outcome = self.run_query(&query, door, state, tz, None, on_event);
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
            if entity.deleted || !reference_accepts(kind, base_field_name, &entity.kind) {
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
            proposal.fields = build_proposal_fields(&proposal.calls, &[], state, &self.catalog);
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
                        build_proposal_fields(&proposal.calls, &[], state, &self.catalog);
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
            Err(err) => TurnOutcome::Answered {
                text: err.member_message(),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_free_at(
        t: &str,
        now: &Zoned,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        guard_status: &mut Option<String>,
        executed_query: &mut Option<String>,
    ) -> TurnOutcome {
        match eval_temporal_zoned(t, now) {
            Ok(eval) => {
                let (filter_val, window_label) = match &eval {
                    EvaluatedTemporal::Instant(s) => {
                        let end = s
                            .parse::<jiff::civil::DateTime>()
                            .ok()
                            .and_then(|dt| dt.checked_add(jiff::Span::new().minutes(1)).ok())
                            .map(|dt| dt.strftime("%Y-%m-%dT%H:%M").to_string())
                            .unwrap_or_else(|| s.clone());
                        (format!("{s}..{end}"), s.clone())
                    }
                    EvaluatedTemporal::DateTimeRange { start, end }
                    | EvaluatedTemporal::DateRange { start, end } => {
                        (format!("{start}..{end}"), format!("{start} – {end}"))
                    }
                    EvaluatedTemporal::Date(d) | EvaluatedTemporal::BeforeDate(d) => {
                        (d.clone(), d.clone())
                    }
                };
                let mut filters = BTreeMap::new();
                filters.insert("start".to_owned(), SlotValue::Text(filter_val.clone()));
                let query = QueryCall {
                    kind: "event".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters,
                    aggregate: None,
                    page: Some(CARD_CAP as u32),
                };
                *executed_query = Some(format!("free_at({filter_val})"));
                match door.execute_scoped_query(&query, state, tz) {
                    Ok(res) => {
                        let header = format!("Schedule · {window_label}");
                        let body = if res.cards.is_empty() {
                            "Yes, you're free then.".to_owned()
                        } else {
                            let conflicts: Vec<String> = res
                                .cards
                                .iter()
                                .take(CARD_CAP)
                                .map(summarize_card)
                                .collect();
                            format!("No, you're busy then: {}.", conflicts.join(", "))
                        };
                        TurnOutcome::Answered {
                            text: format!("{header}\n\n{body}"),
                            cards: res.cards,
                            chips: Vec::new(),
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
            Err(e) => {
                *guard_status = Some("temporal_parse_error".to_owned());
                TurnOutcome::Answered {
                    text: format!("I couldn't resolve that time ({e})."),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_eval_program(
        &self,
        prog: &EvalProgram,
        user_text: &str,
        now: &Zoned,
        prob: Option<f32>,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        guard_status: &mut Option<String>,
        executed_query: &mut Option<String>,
    ) -> TurnOutcome {
        if prog.bindings.is_empty()
            && eval_expr_needs_scalar_guard(&prog.expr)
            && prob.is_some_and(|p| p < LOW_MARGIN_SCALAR_PROB)
        {
            *guard_status = Some("low_margin_scalar".to_owned());
            return TurnOutcome::Answered {
                text: "I'm not sure I read the exact date or numbers for that calculation. Could you rephrase?".to_owned(),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
        }

        let mut regs: Vec<Quantity> = Vec::with_capacity(prog.bindings.len());
        let mut headers: Vec<String> = Vec::with_capacity(prog.bindings.len());
        let mut receipts: Vec<String> = Vec::with_capacity(prog.bindings.len());

        for (idx, sel) in prog.bindings.iter().enumerate() {
            let Some(table) = self.schema.table(&sel.table) else {
                return TurnOutcome::Refused {
                    reason: "unknown_table".to_owned(),
                    detail: format!("Unknown table `{}`.", sel.table),
                };
            };
            let query_and_header =
                match compile_table_select(sel, table, user_text, now, door, state) {
                    CompiledSelect::Single(q, header) => (q, header),
                    CompiledSelect::Error(detail) => {
                        return TurnOutcome::Answered {
                            text: detail,
                            cards: Vec::new(),
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        };
                    }
                    CompiledSelect::Compare(_, _) => {
                        return TurnOutcome::Refused {
                            reason: "unsupported_eval_binding".to_owned(),
                            detail: "I couldn't evaluate a multi-branch query inside a formula."
                                .to_owned(),
                        };
                    }
                };
            let (query, header) = query_and_header;
            let select_col = sel.columns.iter().find_map(|c| match c {
                SelectItem::Column(col) if col != "*" => Some(col.as_str()),
                _ => None,
            });
            let bound = match door.eval_binding(&query, select_col, state, tz) {
                Ok(Some(found)) => Some(found),
                Ok(None) => match extract_eval_result_from_mock_query(door, &query, state, tz) {
                    Ok(found) => found,
                    Err(detail) => {
                        return TurnOutcome::Refused {
                            reason: "query_failed".to_owned(),
                            detail,
                        };
                    }
                },
                Err(detail) => {
                    return TurnOutcome::Refused {
                        reason: "query_failed".to_owned(),
                        detail,
                    };
                }
            };
            if let Some((qty, desc)) = bound {
                regs.push(qty);
                headers.push(header);
                receipts.push(format!("${} = {desc}", idx + 1));
            } else if idx > 0
                && let Some(first) = regs.first()
                && sel.columns.iter().any(|c| {
                    matches!(
                        c,
                        SelectItem::CountStar
                            | SelectItem::Agg {
                                func: AggFunc::Sum,
                                ..
                            }
                    )
                })
            {
                let zero = zero_quantity_like(first, &query);
                receipts.push(format!("${} = {}", idx + 1, zero.format_human()));
                regs.push(zero);
                headers.push(header);
            } else {
                *executed_query = Some(prog.to_string());
                return TurnOutcome::Answered {
                    text: format!("{header}\n\n{NOTHING_FOUND}"),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                };
            }
        }

        match eval_eval_expr(&prog.expr, &regs, now, false) {
            Ok(result) => {
                *executed_query = Some(prog.to_string());
                let text = if prog.bindings.is_empty() {
                    match &prog.expr {
                        EvalExpr::Today => {
                            let d = now.date();
                            format!("Today · {d}\n\n{}", result.format_human())
                        }
                        EvalExpr::Weekday(_) => match &result {
                            Quantity::WeekdayName { date, weekday } => {
                                format!("Calendar · {date}\n\n{date} is a {weekday}.")
                            }
                            other => format!("Calendar\n\n{}", other.format_human()),
                        },
                        EvalExpr::InUnit { unit, .. } => {
                            format!(
                                "Convert · {} → {}\n\n{}",
                                prog.expr,
                                unit.as_str(),
                                result.format_human()
                            )
                        }
                        _ if matches!(result, Quantity::Date(_) | Quantity::WeekdayName { .. })
                            || eval_expr_is_date_math(&prog.expr) =>
                        {
                            format!("Date math · {}\n\n{}", prog.expr, result.format_human())
                        }
                        _ => format!("Calculation · {}\n\n{}", prog.expr, result.format_human()),
                    }
                } else {
                    let header = headers.join(" · ");
                    format!(
                        "{header}\n\n{} ({})",
                        result.format_human(),
                        receipts.join("; ")
                    )
                };
                TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
            Err(msg) => {
                *guard_status = Some("math_failed".to_owned());
                TurnOutcome::Answered {
                    text: msg,
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_table_select(
        &self,
        sel: &TableSelect,
        user_text: &str,
        hints: &[CeixHit],
        now: &Zoned,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        alt_sel: Option<&TableSelect>,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        if sel.table == "vault" {
            return self.run_vault_select(sel, door, state, executed_query, on_event);
        }
        let Some(table) = self.schema.table(&sel.table) else {
            return TurnOutcome::Refused {
                reason: "unknown_table".to_owned(),
                detail: format!("Unknown table `{}`.", sel.table),
            };
        };

        let compiled = compile_table_select(sel, table, user_text, now, door, state);
        match compiled {
            CompiledSelect::Single(query, header) => {
                *executed_query = Some(sel.to_string());
                let mut outcome = self.run_query(&query, door, state, tz, Some(&header), on_event);
                let has_person_hint = hints.iter().any(|h| h.kind == "person");
                let empty_account = table.kind_id == "account"
                    && matches!(outcome, TurnOutcome::Answered { ref text, ref cards, .. } if cards.is_empty() && text.contains(NOTHING_FOUND));
                if table.kind_id != "person"
                    && (has_person_hint || empty_account)
                    && let Some(person_q) = extract_who_is_query(user_text)
                {
                    let mut p_filters = BTreeMap::new();
                    p_filters.insert("query".to_owned(), SlotValue::Text(person_q.clone()));
                    let pq = QueryCall {
                        kind: "person".to_owned(),
                        within: None,
                        exclude: Vec::new(),
                        filters: p_filters,
                        aggregate: None,
                        page: Some(CARD_CAP as u32),
                    };
                    let p_header = format!("People · \"{person_q}\"");
                    let p_out = self.run_query(&pq, door, state, tz, Some(&p_header), on_event);
                    if matches!(p_out, TurnOutcome::Answered { ref cards, .. } if !cards.is_empty())
                    {
                        outcome = p_out;
                    }
                }
                let is_empty_or_err = matches!(&outcome, TurnOutcome::Refused { .. })
                    || matches!(
                        &outcome,
                        TurnOutcome::Answered { text, cards, .. }
                        if cards.is_empty() && text.contains(NOTHING_FOUND)
                    );
                if is_empty_or_err {
                    let kind_hits: Vec<&CeixHit> = hints
                        .iter()
                        .filter(|h| h.kind == table.kind_id)
                        .take(CARD_CAP)
                        .collect();
                    if !kind_hits.is_empty() {
                        let app = KINDS
                            .iter()
                            .find(|k| k.id == table.kind_id)
                            .map_or("vault", |k| k.app);
                        let titles: Vec<&str> =
                            kind_hits.iter().map(|h| h.title.as_str()).collect();
                        let mut cards = Vec::with_capacity(kind_hits.len());
                        for h in kind_hits {
                            cards.push(Card::new(app, &h.kind, &h.entity_id, &h.title));
                        }
                        on_event(TurnEvent::Cards(cards.clone()));
                        outcome = TurnOutcome::Answered {
                            text: format!(
                                "{header}\n\nNo exact match, but these relate to that: {}.",
                                titles.join(", ")
                            ),
                            cards,
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        };
                    }
                }
                if let Some(alt) = alt_sel
                    && let CompiledSelect::Single(alt_query, alt_header) =
                        compile_table_select(alt, table, user_text, now, door, state)
                    && let TurnOutcome::Answered { ref mut chips, .. } = outcome
                    && let Ok(payload) = serde_json::to_string(&alt_query)
                {
                    chips.push(Chip {
                        id: "alt_read".to_owned(),
                        label: format!("Try {alt_header}"),
                        kind: ChipKind::ResolveSlot,
                        payload: format!("run_query={payload}"),
                    });
                }
                outcome
            }
            CompiledSelect::Compare(branches, header) => {
                *executed_query = Some(sel.to_string());
                let mut all_cards = Vec::new();
                let mut parts = Vec::new();
                for (label, q) in branches {
                    if let Ok(res) = door.execute_scoped_query(&q, state, tz) {
                        let summary = res.summary.unwrap_or_else(|| {
                            if res.working_set.total_count == 0 {
                                "0".to_owned()
                            } else {
                                format!("{} matching", res.working_set.total_count)
                            }
                        });
                        parts.push(format!("{label}: {summary}"));
                        for c in res.cards {
                            if all_cards.len() < CARD_CAP {
                                all_cards.push(c);
                            }
                        }
                    }
                }
                if !all_cards.is_empty() {
                    on_event(TurnEvent::Cards(all_cards.clone()));
                }
                let text = if parts.is_empty() {
                    format!("{header}\n\n{NOTHING_FOUND}")
                } else {
                    format!("{header}\n\n{}", parts.join("\n"))
                };
                TurnOutcome::Answered {
                    text,
                    cards: all_cards,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
            CompiledSelect::Error(detail) => TurnOutcome::Answered {
                text: detail,
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            },
        }
    }

    fn run_vault_select(
        &self,
        sel: &TableSelect,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let mut about_term = String::new();
        let mut kind_filter = None;
        if let Some(filter) = &sel.filter {
            extract_vault_filters(filter, &mut about_term, &mut kind_filter);
        }
        *executed_query = Some(sel.to_string());
        let search_text = if about_term.is_empty() {
            String::new()
        } else {
            about_term.clone()
        };
        let (hits, _) = door
            .grounding(&search_text, state)
            .unwrap_or_else(|_| (Vec::new(), None));
        let mut by_kind: BTreeMap<String, Vec<CeixHit>> = BTreeMap::new();
        for hit in hits {
            if hit.kind == "locker_item" {
                continue;
            }
            if let Some(k) = &kind_filter
                && &hit.kind != k
            {
                continue;
            }
            by_kind.entry(hit.kind.clone()).or_default().push(hit);
        }
        let mut cards = Vec::new();
        let mut lines = Vec::new();
        for (kind, items) in &by_kind {
            let label = kind_label(kind, items.len() as u64);
            let titles: Vec<&str> = items.iter().take(4).map(|h| h.title.as_str()).collect();
            lines.push(format!("{} {label}: {}", items.len(), titles.join(", ")));
            for h in items {
                if cards.len() < CARD_CAP {
                    let app = KINDS
                        .iter()
                        .find(|k| k.id == h.kind)
                        .map_or("vault", |k| k.app);
                    cards.push(Card::new(app, &h.kind, &h.entity_id, &h.title));
                }
            }
        }
        if !cards.is_empty() {
            on_event(TurnEvent::Cards(cards.clone()));
        }
        let header = if about_term.is_empty() {
            "Vault".to_owned()
        } else {
            format!("Vault · \"{about_term}\"")
        };
        let body = if lines.is_empty() {
            NOTHING_FOUND.to_owned()
        } else {
            lines.join("\n")
        };
        TurnOutcome::Answered {
            text: format!("{header}\n\n{body}"),
            cards,
            chips: Vec::new(),
            guide: None,
            pending: None,
        }
    }

    fn run_query(
        &self,
        query: &QueryCall,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        header: Option<&str>,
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
            Ok(mut result) => {
                let total = result.working_set.total_count;
                let kind = result.working_set.kind.clone();
                if total == 0
                    && let Some(relaxed) = relax_empty_query(query, door, state, tz)
                {
                    let body = relaxed;
                    let text = match header {
                        Some(h) if !h.is_empty() => format!("{h}\n\n{body}"),
                        _ => body,
                    };
                    return TurnOutcome::Answered {
                        text,
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    };
                }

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
                let body = if total == 1
                    && result.cards.len() == 1
                    && result.cards[0].entity == "note"
                    && let Some(full) = door.note_body(&result.cards[0].id)
                    && let Some(checklist) = format_checklist_summary(&result.cards[0].title, &full)
                {
                    checklist
                } else {
                    result
                        .summary
                        .take()
                        .unwrap_or_else(|| format_query_summary(query, &kind, total, &result.cards))
                };
                let text = match header {
                    Some(h) if !h.is_empty() && !body.starts_with(h) => format!("{h}\n\n{body}"),
                    _ => body,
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
    fn run_do(
        &self,
        raw_steps: Vec<DoStep>,
        user_text: &str,
        now: &Zoned,
        prob: Option<f32>,
        hints: &[CeixHit],
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        guard_status: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        if !is_compose_request(user_text) && is_external_send_request(user_text) {
            *guard_status = Some("external_send_boundary".to_owned());
            return TurnOutcome::Answered {
                text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
        }

        let steps = dedupe_do_steps(raw_steps);
        if steps.iter().any(|s| s.op == "note.remove_item") && !user_asks_to_remove(user_text) {
            *guard_status = Some("unexpected_remove".to_owned());
            return TurnOutcome::Answered {
                text: "It sounds like you wanted to add items rather than remove them. Could you rephrase?".to_owned(),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
        }

        if let Some(dup_outcome) = maybe_duplicate_note_choice(&steps, hints, state) {
            *guard_status = Some("duplicate_title_clarify".to_owned());
            let (proposal, chips, text) = dup_outcome;
            state.proposal_choices = chips.clone();
            state.pending_proposal = Some(proposal.clone());
            on_event(TurnEvent::Pending(proposal.clone()));
            return TurnOutcome::Answered {
                text,
                cards: Vec::new(),
                chips,
                guide: None,
                pending: Some(Box::new(proposal)),
            };
        }

        let mut calls = Vec::new();
        let mut ambiguous_groups = Vec::new();
        let mut missing_slots = Vec::new();

        for (step_idx, step) in steps.iter().enumerate() {
            match lower_do_step(
                step,
                step_idx,
                user_text,
                now,
                hints,
                door,
                state,
                &mut ambiguous_groups,
                &mut missing_slots,
            ) {
                Ok(mut lowered) => calls.append(&mut lowered),
                Err(msg) => {
                    *guard_status = Some("do_lowering_error".to_owned());
                    return TurnOutcome::Answered {
                        text: msg,
                        cards: Vec::new(),
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    };
                }
            }
        }

        if let Some(empty_group) = ambiguous_groups.iter().find(|g| g.candidates.is_empty()) {
            *guard_status = Some("target_not_found".to_owned());
            return TurnOutcome::Answered {
                text: format!(
                    "I couldn't find anything matching \"{}\" in your vault.",
                    empty_group.surface
                ),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
        }

        if !missing_slots.is_empty() || !ambiguous_groups.is_empty() {
            *guard_status = Some("choice_clarify".to_owned());
            let fields = build_proposal_fields(&calls, &ambiguous_groups, state, &self.catalog);
            let mut choices = Vec::new();
            for f in &fields {
                for opt in &f.options {
                    choices.push(Chip {
                        id: opt.id.clone(),
                        label: opt.label.clone(),
                        kind: ChipKind::ResolveSlot,
                        payload: opt.value.clone(),
                    });
                }
            }
            let question = fields.iter().find(|f| !f.question.is_empty()).map_or_else(
                || "Which item did you mean?".to_owned(),
                |f| f.question.clone(),
            );
            let op = calls.first().map_or_else(String::new, |c| c.op.clone());
            let proposal = Proposal {
                id: format!("pending-{}", state.turn_count + 1),
                op: op.clone(),
                ready: false,
                destructive: calls.iter().any(|c| is_destructive_op(&c.op)),
                calls,
                fields,
                missing_slots,
                summary_lines: vec![question.clone()],
                editor_route: editor_route_for_op(&op, &self.catalog),
                pre_images: BTreeMap::new(),
            };
            state.proposal_choices = choices.clone();
            state.pending_proposal = Some(proposal.clone());
            on_event(TurnEvent::Pending(proposal.clone()));
            return TurnOutcome::Answered {
                text: question,
                cards: Vec::new(),
                chips: choices,
                guide: None,
                pending: Some(Box::new(proposal)),
            };
        }

        let destructive = calls.iter().any(|c| is_destructive_op(&c.op));
        let threshold = if destructive {
            LOW_MARGIN_DESTRUCTIVE_PROB
        } else {
            LOW_MARGIN_WRITE_PROB
        };
        if let Some(p) = prob
            && p < threshold
        {
            *guard_status = Some("low_margin_write".to_owned());
            if destructive || p < 0.52 {
                return TurnOutcome::Answered {
                    text: "I wasn't confident about the exact change you wanted. Could you rephrase with the item or time?".to_owned(),
                    cards: Vec::new(),
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                };
            }
        }

        self.preview_write(calls, door, state, tz, on_event)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_chat(
        &self,
        model: &dyn Model,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        user_text: &str,
        hints: &[CeixHit],
        vision: Option<VisionInput>,
        cancel: CancelFlag,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        const GROUNDED_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. Answer the member concisely using only the supplied vault records or image. Include concrete details such as times, end times, locations, numbers, and unchecked items when present, and never invent extra lists or facts not in the records. Use plain text without markdown headings or LaTeX markup.\n<|im_end|>\n";
        const COMPOSE_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. When the member asks you to draft, compose, rewrite, or translate text, produce the requested text directly and ready to use. Never claim you saved or sent it, and answer concisely with no preamble unless asked.\n<|im_end|>\n";
        const OPEN_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist, a helpful, concise on-device assistant. Answer general questions, explain concepts, translate text, or draft messages directly in plain text without markdown headings or LaTeX markup. You have no live internet access for current weather, news, or prices, so never invent live forecasts, never offer to look up current weather or live data, and never ask for dates or locations to look them up.\n<|im_end|>\n";

        if vision.is_none() && !is_compose_request(user_text) && is_external_send_request(user_text)
        {
            return Ok(TurnOutcome::Answered {
                text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                cards: Vec::new(),
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }
        if vision.is_none() && is_capability_question(user_text) {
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

        let mut context_facts = Vec::new();
        for h in hints
            .iter()
            .filter(|h| hint_relevant_to_chat(h, user_text, state))
            .take(3)
        {
            if let Some(body) = door.full_record_text(&h.kind, &h.entity_id) {
                let clean = strip_wiki_links(&body);
                context_facts.push(format!("[{}: {}]\n{}", h.kind, h.title, clean));
            } else if !h.title.is_empty() {
                context_facts.push(format!("[{}: {}]", h.kind, h.title));
            }
        }

        let static_prefix = if is_compose_request(user_text) {
            COMPOSE_CHAT_PREFIX
        } else if !context_facts.is_empty() || vision.is_some() {
            GROUNDED_CHAT_PREFIX
        } else {
            OPEN_CHAT_PREFIX
        };

        let mut dynamic = String::new();
        for turn in &state.recent_turns {
            dynamic.push_str("<|im_start|>user\n");
            dynamic.push_str(&escape::vault_text(&turn.user));
            dynamic.push_str("<|im_end|>\n<|im_start|>assistant\n");
            dynamic.push_str(&escape::vault_text(&turn.assistant));
            dynamic.push_str("<|im_end|>\n");
        }
        dynamic.push_str("<|im_start|>user\n");
        if vision.is_some() {
            dynamic.push_str("<__media__>\n");
        }
        if !context_facts.is_empty() {
            dynamic.push_str("VAULT FACTS:\n");
            for f in &context_facts {
                dynamic.push_str(&escape::vault_text(f));
                dynamic.push('\n');
            }
        }
        dynamic.push_str(&escape::vault_text(user_text));
        dynamic.push_str(crate::state::ASSISTANT_START);

        let req = GenerateRequest {
            static_prefix: static_prefix.to_owned(),
            dynamic_prompt: dynamic,
            gbnf_grammar: None,
            lora_mode: LoraMode::Off,
            kv_cartridge: model.cartridge_key(static_prefix, LoraMode::Off),
            vision,
            max_tokens: 256,
            stop: vec!["<|im_end|>".to_owned()],
            cancel,
        };
        let mut streamed_raw = String::new();
        let mut emitted_len = 0usize;
        let out = model.generate(&req, &mut |tok| {
            streamed_raw.push_str(tok);
            let clean = strip_thinking(&streamed_raw);
            if !clean.is_empty() && clean.len() > emitted_len && clean.is_char_boundary(emitted_len)
            {
                on_event(TurnEvent::Token(clean[emitted_len..].to_owned()));
                emitted_len = clean.len();
            }
        })?;
        let reply = strip_markdown_noise(&strip_false_live_lookup(&strip_wiki_links(
            strip_thinking(out.text.trim()).trim(),
        )));
        Ok(TurnOutcome::Answered {
            text: if reply.is_empty() {
                "I'm here offline on your device and ready to help with your vault.".to_owned()
            } else {
                reply
            },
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
        let Some(ws) = state.working_set(&chip.payload).cloned() else {
            return TurnOutcome::Refused {
                reason: "stale_chip".to_owned(),
                detail: "That result list is no longer active.".to_owned(),
            };
        };
        let mut filters = BTreeMap::new();
        filters.insert("dir".to_owned(), SlotValue::Enum("next".to_owned()));
        let query = QueryCall {
            kind: "page".to_owned(),
            within: Some(Handle::Set(ws.handle)),
            exclude: Vec::new(),
            filters,
            aggregate: None,
            page: Some(CARD_CAP as u32),
        };
        let outcome = self.run_query(&query, door, state, tz, None, on_event);
        if let TurnOutcome::Answered { ref text, .. } = outcome {
            state.replace_recent_reply(text);
        }
        outcome
    }
}

enum CompiledSelect {
    Single(QueryCall, String),
    Compare(Vec<(String, QueryCall)>, String),
    Error(String),
}

fn compile_table_select(
    sel: &TableSelect,
    table: &TableDef,
    user_text: &str,
    now: &Zoned,
    door: &dyn VaultDoor,
    state: &SessionState,
) -> CompiledSelect {
    let mut base_filters = BTreeMap::new();
    let mut header_parts = vec![kind_label(&table.kind_id, 2).to_owned()];

    if let Some(order) = &sel.order_by {
        let sort_val = match (&order.column[..], order.dir) {
            ("amount" | "amount_minor", SortDir::Desc) => "amount_desc",
            ("amount" | "amount_minor", SortDir::Asc) => "amount_asc",
            ("value", SortDir::Desc) => "value_desc",
            ("value", SortDir::Asc) => "value_asc",
            ("moving", SortDir::Desc) => "moving_desc",
            ("moving", SortDir::Asc) => "moving_asc",
            ("distance", SortDir::Desc) => "distance_desc",
            ("distance", SortDir::Asc) => "distance_asc",
            ("due", SortDir::Asc) => "due_asc",
            ("due", SortDir::Desc) => "due_desc",
            ("starts" | "taken_at" | "posted_on" | "day", SortDir::Desc) => "newest",
            ("starts" | "taken_at" | "posted_on" | "day", SortDir::Asc) => "oldest",
            (_, SortDir::Desc) => "newest",
            (_, SortDir::Asc) => "oldest",
        };
        base_filters.insert("sort".to_owned(), SlotValue::Enum(sort_val.to_owned()));
    }

    if let Some(lim) = sel.limit {
        base_filters.insert("limit".to_owned(), SlotValue::Text(lim.to_string()));
    }
    if let Some(group_col) = &sel.group_by {
        base_filters.insert("group_by".to_owned(), SlotValue::Enum(group_col.clone()));
    }

    let (agg, agg_field) = extract_aggregate(&sel.columns);
    if let Some(f) = &agg_field {
        base_filters.insert("field".to_owned(), SlotValue::Enum(f.clone()));
    }

    if let Some(filter) = &sel.filter {
        if let Some(branches) = try_split_compare_or(filter) {
            let mut compare_calls = Vec::new();
            for (label, branch) in branches {
                let mut f = base_filters.clone();
                if let Err(e) = apply_bool_expr(
                    &branch,
                    table,
                    user_text,
                    now,
                    door,
                    state,
                    &mut f,
                    &mut Vec::new(),
                ) {
                    return CompiledSelect::Error(e);
                }
                compare_calls.push((
                    label,
                    QueryCall {
                        kind: table.kind_id.clone(),
                        within: None,
                        exclude: Vec::new(),
                        filters: f,
                        aggregate: agg.clone(),
                        page: Some(sel.limit.unwrap_or(CARD_CAP as u32)),
                    },
                ));
            }
            return CompiledSelect::Compare(compare_calls, header_parts.join(" · "));
        }
        if let Err(e) = apply_bool_expr(
            filter,
            table,
            user_text,
            now,
            door,
            state,
            &mut base_filters,
            &mut header_parts,
        ) {
            return CompiledSelect::Error(e);
        }
    }

    if table.kind_id == "transaction"
        && agg.is_some()
        && !base_filters.contains_key("posted")
        && user_asks_all_time(user_text)
    {
        base_filters.insert(
            "posted".to_owned(),
            SlotValue::Text("1970-01-01..2099-12-31".to_owned()),
        );
        header_parts.push("All time".to_owned());
    }

    CompiledSelect::Single(
        QueryCall {
            kind: table.kind_id.clone(),
            within: None,
            exclude: Vec::new(),
            filters: base_filters,
            aggregate: agg,
            page: Some(sel.limit.unwrap_or(CARD_CAP as u32)),
        },
        header_parts.join(" · "),
    )
}

fn try_split_compare_or(expr: &BoolExpr) -> Option<Vec<(String, BoolExpr)>> {
    fn collect_or_about(e: &BoolExpr, out: &mut Vec<(String, BoolExpr)>) -> bool {
        match e {
            BoolExpr::Or(l, r) => collect_or_about(l, out) && collect_or_about(r, out),
            BoolExpr::About(term) => {
                out.push((term.clone(), e.clone()));
                true
            }
            BoolExpr::Cmp {
                value: PredValue::Str(s),
                ..
            } => {
                out.push((s.clone(), e.clone()));
                true
            }
            _ => false,
        }
    }
    match expr {
        BoolExpr::And(l, r) => {
            let mut left_or = Vec::new();
            if collect_or_about(l, &mut left_or) && left_or.len() >= 2 {
                return Some(
                    left_or
                        .into_iter()
                        .map(|(lbl, b)| (lbl, BoolExpr::And(Box::new(b), r.clone())))
                        .collect(),
                );
            }
            let mut right_or = Vec::new();
            if collect_or_about(r, &mut right_or) && right_or.len() >= 2 {
                return Some(
                    right_or
                        .into_iter()
                        .map(|(lbl, b)| (lbl, BoolExpr::And(l.clone(), Box::new(b))))
                        .collect(),
                );
            }
            None
        }
        BoolExpr::Or(_, _) => {
            let mut branches = Vec::new();
            if collect_or_about(expr, &mut branches) && branches.len() >= 2 {
                Some(branches)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_bool_expr(
    expr: &BoolExpr,
    table: &TableDef,
    user_text: &str,
    now: &Zoned,
    _door: &dyn VaultDoor,
    state: &SessionState,
    filters: &mut BTreeMap<String, SlotValue>,
    header_parts: &mut Vec<String>,
) -> Result<(), String> {
    let normalize_temporal = |raw: &str| -> String {
        let mut candidate = raw.to_owned();
        if let Ok(TemporalSpec::MonthDay {
            month,
            day,
            year: None,
        }) = TemporalSpec::parse(&candidate)
            && !user_mentions_day_number(user_text, day)
        {
            candidate = month_name_for_num(month).to_owned();
        }
        if let Ok(TemporalSpec::MonthOnly { month, year: None }) = TemporalSpec::parse(&candidate) {
            if matches!(table.kind_id.as_str(), "event" | "task")
                && !is_past_tense_question(user_text)
                && month < now.date().month()
            {
                return format!("{} {}", month_name_for_num(month), now.date().year() + 1);
            }
            return candidate;
        }
        if table.kind_id == "daily_figure"
            && is_past_tense_question(user_text)
            && is_bare_weekday(&candidate)
        {
            format!("last {}", candidate.trim().to_ascii_lowercase())
        } else {
            candidate
        }
    };
    match expr {
        BoolExpr::And(l, r) => {
            apply_bool_expr(
                l,
                table,
                user_text,
                now,
                _door,
                state,
                filters,
                header_parts,
            )?;
            apply_bool_expr(
                r,
                table,
                user_text,
                now,
                _door,
                state,
                filters,
                header_parts,
            )?;
        }
        BoolExpr::Or(l, r) => {
            if let (BoolExpr::During(t1), BoolExpr::During(t2)) = (l.as_ref(), r.as_ref()) {
                let d1 = eval_temporal_filter(&normalize_temporal(t1), now)?;
                let d2 = eval_temporal_filter(&normalize_temporal(t2), now)?;
                let date_key = table.primary_date.as_deref().unwrap_or("day");
                let combined = format!("{},{}", d1.0, d2.0);
                header_parts.push(format!("{} & {}", d1.1, d2.1));
                filters.insert(date_key.to_owned(), SlotValue::Text(combined));
            } else {
                apply_bool_expr(
                    l,
                    table,
                    user_text,
                    now,
                    _door,
                    state,
                    filters,
                    header_parts,
                )?;
            }
        }
        BoolExpr::During(t) => {
            if t.eq_ignore_ascii_case("overdue") && table.kind_id == "task" {
                let today = now.date().to_string();
                filters.insert("due_before".to_owned(), SlotValue::Text(today));
                header_parts.push("Overdue".to_owned());
                return Ok(());
            }
            let (val, label) = eval_temporal_filter(&normalize_temporal(t), now)?;
            let date_key = match table.kind_id.as_str() {
                "event" => "start",
                "task" => "due",
                "transaction" => "posted",
                "daily_figure" => "day",
                "workout" => "start",
                other => {
                    let _ = other;
                    table.primary_date.as_deref().unwrap_or("date")
                }
            };
            filters.insert(date_key.to_owned(), SlotValue::Text(val));
            header_parts.push(label);
        }
        BoolExpr::About(term) => {
            filters.insert("query".to_owned(), SlotValue::Text(term.clone()));
            header_parts.push(format!("\"{term}\""));
        }
        BoolExpr::Ref(target) => match target {
            RefTarget::It => {
                if let Some(focus) = &state.focus_entity
                    && !focus.deleted
                {
                    filters.insert("id".to_owned(), SlotValue::Text(focus.entity_id.clone()));
                    header_parts.push(focus.title.clone());
                }
            }
            RefTarget::Name(name) => {
                if let Some(hit) = state.salience_ring.iter().find(|e| {
                    !e.deleted && e.kind == table.kind_id && e.title.eq_ignore_ascii_case(name)
                }) {
                    filters.insert("id".to_owned(), SlotValue::Text(hit.entity_id.clone()));
                    header_parts.push(hit.title.clone());
                } else {
                    filters.insert("query".to_owned(), SlotValue::Text(name.clone()));
                    header_parts.push(format!("\"{name}\""));
                }
            }
            RefTarget::Step(_) => {}
        },
        BoolExpr::Cmp { column, op, value } => {
            if column == "in_notebook" && table.kind_id == "note" {
                if !filters.contains_key("query")
                    && let PredValue::Ref(RefTarget::Name(n)) | PredValue::Str(n) = value
                    && !n.trim().is_empty()
                {
                    filters.insert("query".to_owned(), SlotValue::Text(n.clone()));
                    header_parts.push(format!("\"{n}\""));
                }
                return Ok(());
            }
            if *op != CmpOp::Eq && column != "amount" {
                // Keep comparative filters as text hints where supported.
            }
            let key = match (table.kind_id.as_str(), column.as_str()) {
                (_, "flow") => "flow",
                ("person", "reconnect") => "due_reconnect",
                ("transaction", "posted_on") => "posted",
                ("event", "starts") => "start",
                ("task", "due") => "due",
                (_, other) => other,
            };
            let slot_val = match value {
                PredValue::Str(s) => {
                    let mapped = if column == "flow" {
                        match s.as_str() {
                            "spending" => "outflow",
                            "income" => "inflow",
                            other => other,
                        }
                    } else {
                        s.as_str()
                    };
                    if table.columns.iter().any(|c| {
                        c.name == *column && matches!(c.ty, crate::schema::ColType::Enum(_))
                    }) {
                        SlotValue::Enum(mapped.to_owned())
                    } else {
                        SlotValue::Text(mapped.to_owned())
                    }
                }
                PredValue::Number(n) => SlotValue::Text(n.clone()),
                PredValue::Bool(b) => SlotValue::Bool(*b),
                PredValue::At(t) => {
                    let (val, _) = eval_temporal_filter(t, now)?;
                    SlotValue::Text(val)
                }
                PredValue::Ref(RefTarget::Name(n)) => SlotValue::Text(n.clone()),
                PredValue::Ref(RefTarget::It) => {
                    if let Some(focus) = &state.focus_entity {
                        SlotValue::Text(focus.entity_id.clone())
                    } else {
                        SlotValue::Text(String::new())
                    }
                }
                PredValue::Ref(RefTarget::Step(_)) => SlotValue::Text(String::new()),
            };
            filters.insert(key.to_owned(), slot_val);
        }
    }
    Ok(())
}

fn temporal_start_str(eval: &EvaluatedTemporal) -> &str {
    match eval {
        EvaluatedTemporal::Instant(s)
        | EvaluatedTemporal::Date(s)
        | EvaluatedTemporal::BeforeDate(s) => s.as_str(),
        EvaluatedTemporal::DateRange { start, .. }
        | EvaluatedTemporal::DateTimeRange { start, .. } => start.as_str(),
    }
}

fn eval_temporal_zoned(raw: &str, now: &Zoned) -> Result<EvaluatedTemporal, String> {
    let spec = TemporalSpec::parse(raw).map_err(|e| e.to_string())?;
    let now_iso = now.timestamp().to_string();
    let tz = now.time_zone().iana_name().unwrap_or("UTC");
    spec.eval(Some(&now_iso), tz, None)
        .map_err(|e| e.to_string())
}

fn eval_temporal_filter(raw: &str, now: &Zoned) -> Result<(String, String), String> {
    let evaluated = eval_temporal_zoned(raw, now)?;
    match evaluated {
        EvaluatedTemporal::Instant(iso) | EvaluatedTemporal::Date(iso) => {
            let short = iso.get(..10).unwrap_or(iso.as_str()).to_owned();
            Ok((iso, short))
        }
        EvaluatedTemporal::DateRange { start, end }
        | EvaluatedTemporal::DateTimeRange { start, end } => {
            let s = start.get(..10).unwrap_or(start.as_str());
            let e = end.get(..10).unwrap_or(end.as_str());
            Ok((format!("{start}..{end}"), format!("{s} – {e}")))
        }
        EvaluatedTemporal::BeforeDate(d) => Ok((d.clone(), format!("before {d}"))),
    }
}

fn extract_aggregate(cols: &[SelectItem]) -> (Option<String>, Option<String>) {
    for c in cols {
        match c {
            SelectItem::CountStar => return (Some("count".to_owned()), None),
            SelectItem::Agg { func, column } => {
                let op = match func {
                    AggFunc::Sum => "sum",
                    AggFunc::Avg => "avg",
                    AggFunc::Min => "min",
                    AggFunc::Max => "max",
                };
                let mapped_col = match column.as_str() {
                    "amount_minor" => "amount",
                    "value" => "value",
                    other => other,
                };
                return (Some(op.to_owned()), Some(mapped_col.to_owned()));
            }
            _ => {}
        }
    }
    (None, None)
}

fn extract_vault_filters(expr: &BoolExpr, about: &mut String, kind: &mut Option<String>) {
    match expr {
        BoolExpr::About(s) => {
            if about.is_empty() {
                *about = s.clone();
            }
        }
        BoolExpr::Ref(RefTarget::Name(s)) => {
            if about.is_empty() {
                *about = s.clone();
            }
        }
        BoolExpr::Cmp {
            column,
            value: PredValue::Str(s),
            ..
        } if column == "kind" => {
            *kind = Some(s.clone());
        }
        BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
            extract_vault_filters(l, about, kind);
            extract_vault_filters(r, about, kind);
        }
        _ => {}
    }
}

fn relax_empty_query(
    query: &QueryCall,
    door: &dyn VaultDoor,
    state: &SessionState,
    tz: &str,
) -> Option<String> {
    let time_keys = ["posted", "due", "start", "day", "due_before"];
    let had_time = time_keys.iter().any(|k| query.filters.contains_key(*k));
    if !had_time {
        return None;
    }
    let mut relaxed = query.clone();
    for k in time_keys {
        relaxed.filters.remove(k);
    }
    let res = door.execute_scoped_query(&relaxed, state, tz).ok()?;
    if res.working_set.total_count == 0 {
        return None;
    }
    let n = res.working_set.total_count;
    let label = kind_label(&query.kind, n);
    Some(format!(
        "None in that date range, though I found {n} matching {label} across your vault overall."
    ))
}

fn dedupe_do_steps(steps: Vec<DoStep>) -> Vec<DoStep> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        let key = step.to_string();
        if seen.insert(key) {
            out.push(step);
        }
    }
    out
}

fn user_asks_to_remove(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "remove",
        "delete",
        "drop",
        "clear",
        "take off",
        "cross off",
        "uncheck",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

fn maybe_duplicate_note_choice(
    steps: &[DoStep],
    hints: &[CeixHit],
    state: &SessionState,
) -> Option<(Proposal, Vec<Chip>, String)> {
    if steps.len() != 1 || steps[0].op != "note.create" {
        return None;
    }
    let title = steps[0]
        .args
        .iter()
        .find(|(k, _)| k == "title")
        .and_then(|(_, v)| match v {
            DoValue::Str(s) => Some(s.as_str()),
            _ => None,
        })?;
    let existing = hints
        .iter()
        .find(|h| h.kind == "note" && h.title.eq_ignore_ascii_case(title))
        .map(|h| (h.entity_id.clone(), h.title.clone()))
        .or_else(|| {
            state
                .salience_ring
                .iter()
                .find(|e| !e.deleted && e.kind == "note" && e.title.eq_ignore_ascii_case(title))
                .map(|e| (e.entity_id.clone(), e.title.clone()))
        })?;

    let body = steps[0]
        .args
        .iter()
        .find(|(k, _)| k == "body")
        .and_then(|(_, v)| match v {
            DoValue::Str(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default();

    let append_calls = vec![ActCall {
        op: "note.edit".to_owned(),
        slots: BTreeMap::from([
            (
                "id".to_owned(),
                SlotValue::Handle(Handle::Entity(existing.0)),
            ),
            ("append".to_owned(), SlotValue::Text(body.clone())),
        ]),
    }];
    let create_calls = vec![ActCall {
        op: "note.create".to_owned(),
        slots: BTreeMap::from([
            ("title".to_owned(), SlotValue::Text(title.to_owned())),
            ("body".to_owned(), SlotValue::Text(body)),
        ]),
    }];
    let append_json = serde_json::to_string(&append_calls).ok()?;
    let create_json = serde_json::to_string(&create_calls).ok()?;
    let chips = vec![
        Chip {
            id: "dup_note_append".to_owned(),
            label: "Add to the existing one".to_owned(),
            kind: ChipKind::ResolveSlot,
            payload: format!("preview_calls={append_json}"),
        },
        Chip {
            id: "dup_note_create".to_owned(),
            label: "Create a new note".to_owned(),
            kind: ChipKind::ResolveSlot,
            payload: format!("preview_calls={create_json}"),
        },
    ];
    let text = format!(
        "You already have a note named \"{}\". Add to the existing one or create a new one?",
        existing.1
    );
    let proposal = Proposal {
        id: format!("dup-note-{}", state.turn_count + 1),
        op: "note.create".to_owned(),
        ready: false,
        destructive: false,
        calls: create_calls,
        fields: Vec::new(),
        missing_slots: vec!["0:id".to_owned()],
        summary_lines: vec![text.clone()],
        editor_route: None,
        pre_images: BTreeMap::new(),
    };
    Some((proposal, chips, text))
}

#[allow(clippy::too_many_arguments)]
fn lower_do_step(
    step: &DoStep,
    step_idx: usize,
    user_text: &str,
    now: &Zoned,
    hints: &[CeixHit],
    door: &dyn VaultDoor,
    state: &SessionState,
    ambiguous: &mut Vec<AmbiguousGroup>,
    missing: &mut Vec<String>,
) -> Result<Vec<ActCall>, String> {
    if matches!(
        step.op.as_str(),
        "note.append" | "note.remove_item" | "note.toggle_item"
    ) {
        let mut id_slot = None;
        let mut items = Vec::new();
        for (k, v) in &step.args {
            match (k.as_str(), v) {
                ("id", DoValue::Ref(target)) => {
                    id_slot = Some(resolve_ref_slot(
                        step_idx,
                        "note.edit",
                        "id",
                        target,
                        user_text,
                        hints,
                        state,
                        ambiguous,
                        missing,
                    ));
                }
                ("items", DoValue::StrList(list)) => items = list.clone(),
                ("items", DoValue::Str(s)) => items.push(s.clone()),
                _ => {}
            }
        }
        let patch_key = match step.op.as_str() {
            "note.append" => "append",
            "note.remove_item" => "remove_item",
            _ => "toggle_item",
        };
        let mut out = Vec::new();
        for item in items {
            let mut slots = BTreeMap::new();
            if let Some(id_val) = &id_slot {
                slots.insert("id".to_owned(), id_val.clone());
            }
            slots.insert(patch_key.to_owned(), SlotValue::Text(item));
            out.push(ActCall {
                op: "note.edit".to_owned(),
                slots,
            });
        }
        return Ok(out);
    }

    let mut slots = BTreeMap::new();
    let mut pending_shift: Option<IntervalSpec> = None;
    let mut implicit_today_time_fields: Vec<String> = Vec::new();

    for (k, v) in &step.args {
        if k == "shift"
            && let DoValue::Interval(raw) = v
        {
            pending_shift = Some(IntervalSpec::parse(raw).map_err(|e| e.to_string())?);
            continue;
        }
        if k == "rule" && !user_asks_for_repeat(user_text) {
            continue;
        }
        let val = match v {
            DoValue::Ref(target) => resolve_ref_slot(
                step_idx, &step.op, k, target, user_text, hints, state, ambiguous, missing,
            ),
            DoValue::SelectIds(subq) => {
                let Some(t) = AssistSchema::compiled().table(&subq.table) else {
                    return Err(format!("Unknown table `{}` in subquery.", subq.table));
                };
                match compile_table_select(subq, t, user_text, now, door, state) {
                    CompiledSelect::Single(q, _) => SlotValue::Find(Box::new(q)),
                    CompiledSelect::Compare(mut branches, _) => {
                        if let Some((_, q)) = branches.pop() {
                            SlotValue::Find(Box::new(q))
                        } else {
                            return Err("Could not compile target query.".to_owned());
                        }
                    }
                    CompiledSelect::Error(e) => return Err(e),
                }
            }
            DoValue::At(t) => {
                let eval = eval_temporal_zoned(t, now)?;
                let lower_t = t.trim().to_ascii_lowercase();
                if matches!(step.op.as_str(), "event.edit" | "task.edit")
                    && (k == "starts" || k == "due")
                    && !user_mentions_explicit_date(user_text)
                    && (lower_t.starts_with("today ") || is_bare_hhmm(&lower_t))
                {
                    implicit_today_time_fields.push(k.clone());
                }
                SlotValue::Text(temporal_start_str(&eval).to_owned())
            }
            DoValue::Interval(raw) => SlotValue::Text(raw.clone()),
            DoValue::Str(s) | DoValue::Ident(s) | DoValue::Number(s) => SlotValue::Text(s.clone()),
            DoValue::Bool(b) => SlotValue::Bool(*b),
            DoValue::StrList(list) => SlotValue::Text(list.join("\n")),
        };
        slots.insert(k.clone(), val);
    }

    if matches!(
        step.op.as_str(),
        "transaction.add" | "transaction.edit" | "budget.set"
    ) && let Some(SlotValue::Text(raw_amt)) = slots.remove("amount")
    {
        let Some(mut minor) = parse_human_amount_to_minor(&raw_amt) else {
            return Err(format!("I couldn't parse the amount \"{raw_amt}\"."));
        };
        if step.op == "transaction.add"
            && minor > 0
            && !raw_amt.trim_start().starts_with('+')
            && !user_mentions_income(user_text)
        {
            minor = -minor;
        }
        slots.insert(
            "amount_minor".to_owned(),
            SlotValue::Text(minor.to_string()),
        );
    }

    let kind = step.op.split('.').next().unwrap_or("");
    if !implicit_today_time_fields.is_empty()
        && let Some(SlotValue::Handle(Handle::Entity(id))) = slots.get("id")
        && let Some(existing_iso) = door.read_scalar_time(kind, id)
        && let Some(existing_date) = existing_iso.get(..10)
    {
        for field in &implicit_today_time_fields {
            if let Some(SlotValue::Text(new_iso)) = slots.get_mut(field)
                && let Some(time_part) = new_iso.get(10..)
                && time_part.starts_with('T')
            {
                *new_iso = format!("{existing_date}{time_part}");
            }
        }
    }

    if let Some(interval) = pending_shift {
        let entity_id = match slots.get("id") {
            Some(SlotValue::Handle(Handle::Entity(id))) => Some(id.clone()),
            _ => None,
        };
        let target_field = if kind == "event" { "starts" } else { "due" };
        slots.remove(target_field);
        if let Some(id) = entity_id
            && let Some(base_iso) = door.read_scalar_time(kind, &id)
        {
            let shifted = apply_interval_shift(&base_iso, interval).map_err(|e| e.to_string())?;
            slots
                .entry(target_field.to_owned())
                .or_insert_with(|| SlotValue::Text(shifted));
        } else {
            let dated_alt: Vec<&CeixHit> = hints
                .iter()
                .filter(|h| h.kind == kind && door.read_scalar_time(kind, &h.entity_id).is_some())
                .collect();
            if dated_alt.len() == 1
                && let Some(base_iso) = door.read_scalar_time(kind, &dated_alt[0].entity_id)
            {
                let shifted =
                    apply_interval_shift(&base_iso, interval).map_err(|e| e.to_string())?;
                let target_field = if kind == "event" { "starts" } else { "due" };
                slots.insert(
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Entity(dated_alt[0].entity_id.clone())),
                );
                slots
                    .entry(target_field.to_owned())
                    .or_insert_with(|| SlotValue::Text(shifted));
            } else if dated_alt.len() > 1 {
                let amb_id = format!("@a{}", ambiguous.len() + 1);
                let cands = dated_alt
                    .into_iter()
                    .enumerate()
                    .map(|(i, h)| EntityHandle {
                        handle: format!("@h{}", i + 1),
                        kind: h.kind.clone(),
                        entity_id: h.entity_id.clone(),
                        title: h.title.clone(),
                        exact: h.exact,
                        last_committed: false,
                        deleted: false,
                    })
                    .collect();
                ambiguous.push(AmbiguousGroup {
                    handle: amb_id.clone(),
                    surface: kind.to_owned(),
                    candidates: cands,
                });
                slots.insert(
                    "id".to_owned(),
                    SlotValue::Handle(Handle::Ambiguous(amb_id)),
                );
                missing.push(format!("{step_idx}:id"));
            } else {
                return Err("I couldn't read the current time of that item to shift it.".to_owned());
            }
        }
    }

    if let Some(card) = AssistSchema::compiled().action(&step.op) {
        for f in &card.fields {
            let slot_key = format!("{step_idx}:{}", f.name);
            let satisfied = slots.contains_key(&f.name)
                || (f.name == "amount" && slots.contains_key("amount_minor"));
            if f.required && !satisfied && !missing.contains(&slot_key) {
                missing.push(slot_key);
            }
        }
    }

    Ok(vec![ActCall {
        op: step.op.clone(),
        slots,
    }])
}

#[allow(clippy::too_many_arguments)]
fn resolve_ref_slot(
    step_idx: usize,
    op: &str,
    field: &str,
    target: &RefTarget,
    user_text: &str,
    hints: &[CeixHit],
    state: &SessionState,
    ambiguous: &mut Vec<AmbiguousGroup>,
    missing: &mut Vec<String>,
) -> SlotValue {
    match target {
        RefTarget::Step(n) => SlotValue::Handle(Handle::ChainRef(*n)),
        RefTarget::It => {
            if let Some(focus) = state.focus_entity.as_ref().filter(|f| !f.deleted)
                && reference_accepts(op, field, &focus.kind)
            {
                return SlotValue::Handle(Handle::Entity(focus.entity_id.clone()));
            }
            let amb_id = format!("@a{}", ambiguous.len() + 1);
            missing.push(format!("{step_idx}:{field}"));
            SlotValue::Handle(Handle::Ambiguous(amb_id))
        }
        RefTarget::Name(surface) => {
            let surface_lower = surface.to_ascii_lowercase();
            let mut cands: Vec<EntityHandle> = Vec::new();
            let mut seen_ids = BTreeSet::new();

            for h in hints {
                if reference_accepts(op, field, &h.kind) && seen_ids.insert(h.entity_id.clone()) {
                    cands.push(EntityHandle {
                        handle: format!("@h{}", cands.len() + 1),
                        kind: h.kind.clone(),
                        entity_id: h.entity_id.clone(),
                        title: h.title.clone(),
                        exact: h.exact || h.title.eq_ignore_ascii_case(surface),
                        last_committed: false,
                        deleted: false,
                    });
                }
            }
            for e in &state.salience_ring {
                if !e.deleted
                    && reference_accepts(op, field, &e.kind)
                    && e.title.to_ascii_lowercase().contains(&surface_lower)
                    && seen_ids.insert(e.entity_id.clone())
                {
                    let mut cloned = e.clone();
                    cloned.exact = e.title.eq_ignore_ascii_case(surface);
                    cands.push(cloned);
                }
            }

            let matching_title: Vec<EntityHandle> = cands
                .iter()
                .filter(|c| c.exact || c.title.to_ascii_lowercase().contains(&surface_lower))
                .cloned()
                .collect();
            if !matching_title.is_empty() {
                cands = matching_title;
            }

            if matches!(op.split('.').next(), Some("flag" | "tag"))
                && let Some(expected_kind) = explicit_kind_in_text(user_text)
            {
                let by_kind: Vec<EntityHandle> = cands
                    .iter()
                    .filter(|c| c.kind == expected_kind)
                    .cloned()
                    .collect();
                if !by_kind.is_empty() {
                    cands = by_kind;
                }
            }

            cands.sort_by_key(|c| (!c.exact, !c.last_committed));

            if cands.len() == 1 || (cands.len() > 1 && cands[0].exact && !cands[1].exact) {
                return SlotValue::Handle(Handle::Entity(cands[0].entity_id.clone()));
            }
            let amb_id = format!("@a{}", ambiguous.len() + 1);
            ambiguous.push(AmbiguousGroup {
                handle: amb_id.clone(),
                surface: surface.clone(),
                candidates: cands,
            });
            missing.push(format!("{step_idx}:{field}"));
            SlotValue::Handle(Handle::Ambiguous(amb_id))
        }
    }
}

fn check_number_provenance(stmt: &Statement, lexed: &LexedTurn) -> Option<String> {
    let mut bad = Vec::new();
    match stmt {
        Statement::Select(SelectStmt::FreeAt(_)) => {}
        Statement::Select(SelectStmt::Table(t)) => {
            collect_unproven_table_numbers(t, lexed, &mut bad);
        }
        Statement::Eval(prog) => {
            for binding in &prog.bindings {
                collect_unproven_table_numbers(binding, lexed, &mut bad);
            }
            collect_unproven_eval_expr(&prog.expr, lexed, &mut bad);
        }
        Statement::Do(steps) => {
            for s in steps {
                for (_, val) in &s.args {
                    if let DoValue::Number(n) = val
                        && !lexed.contains_number(n)
                    {
                        bad.push(n.clone());
                    }
                }
            }
        }
        _ => {}
    }
    if bad.is_empty() {
        None
    } else {
        Some(format!(
            "I couldn't verify the number {} from your message.",
            bad[0]
        ))
    }
}

fn collect_unproven_table_numbers(t: &TableSelect, lexed: &LexedTurn, bad: &mut Vec<String>) {
    if let Some(lim) = t.limit {
        let s = lim.to_string();
        if !matches!(s.as_str(), "1" | "3" | "5" | "10") && !lexed.contains_number(&s) {
            bad.push(s);
        }
    }
    if let Some(filter) = &t.filter {
        collect_unproven_filter_numbers(filter, lexed, bad);
    }
}

fn collect_unproven_filter_numbers(expr: &BoolExpr, lexed: &LexedTurn, bad: &mut Vec<String>) {
    match expr {
        BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
            collect_unproven_filter_numbers(l, lexed, bad);
            collect_unproven_filter_numbers(r, lexed, bad);
        }
        BoolExpr::Cmp {
            value: PredValue::Number(n),
            ..
        } => {
            if !lexed.contains_number(n) {
                bad.push(n.clone());
            }
        }
        _ => {}
    }
}

fn collect_unproven_eval_expr(expr: &EvalExpr, lexed: &LexedTurn, bad: &mut Vec<String>) {
    match expr {
        EvalExpr::Reg(_) | EvalExpr::Today | EvalExpr::DateOf(_) | EvalExpr::DaysIn(_) => {}
        EvalExpr::Number(n) | EvalExpr::Percent(n) | EvalExpr::WithUnit { value: n, .. } => {
            if n != "100" && !lexed.contains_number(n) {
                bad.push(n.clone());
            }
        }
        EvalExpr::Weekday(inner) | EvalExpr::Neg(inner) | EvalExpr::InUnit { expr: inner, .. } => {
            collect_unproven_eval_expr(inner, lexed, bad);
        }
        EvalExpr::Binary { left, right, .. } => {
            collect_unproven_eval_expr(left, lexed, bad);
            collect_unproven_eval_expr(right, lexed, bad);
        }
    }
}

fn hint_relevant_to_chat(hit: &CeixHit, user_text: &str, state: &SessionState) -> bool {
    if hit.exact {
        return true;
    }
    if state
        .focus_entity
        .as_ref()
        .is_some_and(|f| !f.deleted && f.entity_id == hit.entity_id)
    {
        return true;
    }
    let u_lower = user_text.to_ascii_lowercase();
    let t_lower = hit.title.to_ascii_lowercase();
    if t_lower.len() >= 3 && u_lower.contains(&t_lower) {
        return true;
    }
    let user_tokens: BTreeSet<String> = u_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 4)
        .map(str::to_owned)
        .collect();
    hit.title
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| {
            w.len() >= 4
                && !matches!(
                    *w,
                    "with" | "from" | "this" | "that" | "your" | "have" | "note" | "plan" | "list"
                )
        })
        .any(|w| user_tokens.contains(w))
}

fn strip_markdown_noise(text: &str) -> String {
    let cleaned = text
        .replace("\\(", "")
        .replace("\\)", "")
        .replace("\\[", "")
        .replace("\\]", "")
        .replace("$$", "");
    let lines: Vec<&str> = cleaned
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') {
                trimmed.trim_start_matches('#').trim_start()
            } else {
                line
            }
        })
        .collect();
    lines.join("\n").trim().to_owned()
}

fn explicit_kind_in_text(user_text: &str) -> Option<&'static str> {
    let words = normalize_spaced_words(user_text);
    let has = |needle: &str| words.contains(needle);
    if has(" note ") || has(" notes ") {
        Some("note")
    } else if has(" reminder ")
        || has(" reminders ")
        || has(" task ")
        || has(" tasks ")
        || has(" todo ")
        || has(" to do ")
    {
        Some("task")
    } else if has(" event ")
        || has(" events ")
        || has(" meeting ")
        || has(" meetings ")
        || has(" appointment ")
        || has(" appointments ")
    {
        Some("event")
    } else if has(" person ") || has(" people ") || has(" contact ") || has(" contacts ") {
        Some("person")
    } else if has(" document ") || has(" documents ") || has(" doc ") || has(" docs ") {
        Some("document")
    } else if has(" photo ") || has(" photos ") || has(" picture ") || has(" pictures ") {
        Some("photo")
    } else if has(" workout ") || has(" workouts ") || has(" run ") || has(" runs ") {
        Some("workout")
    } else if has(" account ") || has(" accounts ") {
        Some("account")
    } else if has(" transaction ") || has(" transactions ") {
        Some("transaction")
    } else {
        None
    }
}

fn eval_expr_needs_scalar_guard(expr: &EvalExpr) -> bool {
    match expr {
        EvalExpr::Percent(_)
        | EvalExpr::WithUnit { .. }
        | EvalExpr::DateOf(_)
        | EvalExpr::DaysIn(_)
        | EvalExpr::Weekday(_)
        | EvalExpr::InUnit { .. } => true,
        EvalExpr::Reg(_) | EvalExpr::Number(_) | EvalExpr::Today => false,
        EvalExpr::Neg(inner) => eval_expr_needs_scalar_guard(inner),
        EvalExpr::Binary { left, right, .. } => {
            eval_expr_needs_scalar_guard(left) || eval_expr_needs_scalar_guard(right)
        }
    }
}

fn eval_expr_is_date_math(expr: &EvalExpr) -> bool {
    match expr {
        EvalExpr::Today | EvalExpr::DateOf(_) | EvalExpr::Weekday(_) => true,
        EvalExpr::Reg(_)
        | EvalExpr::Number(_)
        | EvalExpr::Percent(_)
        | EvalExpr::WithUnit { .. }
        | EvalExpr::DaysIn(_) => false,
        EvalExpr::Neg(inner) | EvalExpr::InUnit { expr: inner, .. } => {
            eval_expr_is_date_math(inner)
        }
        EvalExpr::Binary { left, right, .. } => {
            eval_expr_is_date_math(left) || eval_expr_is_date_math(right)
        }
    }
}

fn eval_eval_expr(
    expr: &EvalExpr,
    regs: &[Quantity],
    now: &Zoned,
    roll_future_month_day: bool,
) -> Result<Quantity, String> {
    match expr {
        EvalExpr::Reg(idx) => regs
            .get(usize::from(idx.saturating_sub(1)))
            .cloned()
            .ok_or_else(|| format!("Missing binding ${idx}.")),
        EvalExpr::Number(raw) => Decimal::parse(raw)
            .map(Quantity::Number)
            .ok_or_else(|| format!("I couldn't read `{raw}` as a number.")),
        EvalExpr::Percent(raw) => Decimal::parse(raw)
            .map(Quantity::Percent)
            .ok_or_else(|| format!("I couldn't read `{raw}` as a percentage.")),
        EvalExpr::WithUnit { value, unit } => Decimal::parse(value)
            .map(|v| Quantity::Physical {
                value: v,
                unit: *unit,
            })
            .ok_or_else(|| format!("I couldn't read `{value}` as a number.")),
        EvalExpr::Today => Ok(Quantity::Date(now.date())),
        EvalExpr::DateOf(raw) => {
            let eval = eval_temporal_zoned(raw, now)?;
            let raw_iso = temporal_start_str(&eval);
            let short = raw_iso.get(..10).unwrap_or(raw_iso);
            let mut target = short
                .parse::<jiff::civil::Date>()
                .map_err(|_| format!("I couldn't read `{raw}` as a calendar date."))?;
            let has_year = raw
                .split(|c: char| !c.is_ascii_digit())
                .any(|w| w.len() == 4);
            let is_new_year = matches!(
                TemporalSpec::parse(raw),
                Ok(TemporalSpec::Holiday {
                    kind: HolidayKind::NewYear,
                    year: None
                })
            );
            if !has_year
                && target < now.date()
                && (roll_future_month_day || is_new_year)
                && let Ok(next_y) =
                    jiff::civil::Date::new(target.year() + 1, target.month(), target.day())
            {
                target = next_y;
            }
            Ok(Quantity::Date(target))
        }
        EvalExpr::DaysIn(raw) => {
            let eval = eval_temporal_zoned(raw, now)?;
            let days = match &eval {
                EvaluatedTemporal::DateRange { start, end }
                | EvaluatedTemporal::DateTimeRange { start, end } => {
                    let s = start
                        .get(..10)
                        .and_then(|d| d.parse::<jiff::civil::Date>().ok())
                        .ok_or_else(|| format!("I couldn't read range start `{start}`."))?;
                    let mut e = end
                        .get(..10)
                        .and_then(|d| d.parse::<jiff::civil::Date>().ok())
                        .ok_or_else(|| format!("I couldn't read range end `{end}`."))?;
                    if s <= now.date() && e > now.date() {
                        e = now.date();
                    }
                    i64::from(s.until(e).map(|sp| sp.get_days()).unwrap_or(0))
                        .saturating_add(1)
                        .max(1)
                }
                EvaluatedTemporal::Date(_)
                | EvaluatedTemporal::Instant(_)
                | EvaluatedTemporal::BeforeDate(_) => 1,
            };
            Ok(Quantity::Physical {
                value: Decimal::from_i64(days),
                unit: DimUnit::Day,
            })
        }
        EvalExpr::Weekday(inner) => {
            eval_eval_expr(inner, regs, now, roll_future_month_day)?.weekday()
        }
        EvalExpr::Neg(inner) => eval_eval_expr(inner, regs, now, roll_future_month_day)?.negate(),
        EvalExpr::InUnit { expr: inner, unit } => {
            eval_eval_expr(inner, regs, now, roll_future_month_day)?.in_unit(*unit)
        }
        EvalExpr::Binary { op, left, right } => {
            let roll_left = roll_future_month_day
                || (*op == ArithOp::Sub && matches!(right.as_ref(), EvalExpr::Today));
            let lhs = eval_eval_expr(left, regs, now, roll_left)?;
            let rhs = eval_eval_expr(right, regs, now, false)?;
            Quantity::apply_binary(*op, lhs, rhs)
        }
    }
}

fn extract_eval_result_from_mock_query(
    door: &dyn VaultDoor,
    query: &QueryCall,
    state: &SessionState,
    tz: &str,
) -> Result<Option<(Quantity, String)>, String> {
    let res = door.execute_scoped_query(query, state, tz)?;
    if res.working_set.total_count == 0 {
        return Ok(None);
    }
    let summary = res.summary.as_deref().unwrap_or("");
    if summary.contains(NOTHING_FOUND) {
        return Ok(None);
    }
    let chars: Vec<(usize, char)> = summary.char_indices().collect();
    let parsed = chars
        .iter()
        .position(|(_, c)| c.is_ascii_digit())
        .and_then(|digit_pos| {
            let digit_byte = chars[digit_pos].0;
            let currency = if digit_pos > 0 {
                match chars[digit_pos - 1].1 {
                    '₹' => Some("INR"),
                    '$' => Some("USD"),
                    '€' => Some("EUR"),
                    '£' => Some("GBP"),
                    '¥' => Some("JPY"),
                    _ => None,
                }
            } else {
                None
            };
            let mut end_byte = digit_byte;
            let mut num_clean = String::new();
            let mut seen_dot = false;
            for &(b, c) in &chars[digit_pos..] {
                if c.is_ascii_digit() {
                    num_clean.push(c);
                    end_byte = b + c.len_utf8();
                } else if c == '.' && !seen_dot {
                    num_clean.push('.');
                    seen_dot = true;
                    end_byte = b + c.len_utf8();
                } else if c == ',' && !seen_dot {
                    end_byte = b + c.len_utf8();
                } else {
                    break;
                }
            }
            let val = Decimal::parse(&num_clean)?;
            let disp = if currency.is_some() {
                summary[chars[digit_pos - 1].0..end_byte].to_owned()
            } else {
                summary[digit_byte..end_byte].to_owned()
            };
            Some((currency, val, disp))
        });
    let (currency, val, disp) = match parsed {
        Some(p) => p,
        None if query.aggregate.as_deref() == Some("count") => {
            let n = res.working_set.total_count;
            (None, Decimal::from_i64(n as i64), n.to_string())
        }
        None => return Ok(None),
    };
    let field = query.filters.get("field").and_then(|v| match v {
        SlotValue::Enum(s) | SlotValue::Text(s) => Some(s.as_str()),
        _ => None,
    });
    let qty = if let Some(code) = currency {
        Quantity::Money {
            amount: val,
            currency: code.to_owned(),
        }
    } else if query.kind == "daily_figure" {
        match field {
            Some("sleep_min") => Quantity::Physical {
                value: val,
                unit: DimUnit::Min,
            },
            Some("weight_kg") => Quantity::Physical {
                value: val,
                unit: DimUnit::Kg,
            },
            Some("steps") => Quantity::Count {
                value: val,
                noun: "steps".to_owned(),
            },
            Some("active_cal") => Quantity::Count {
                value: val,
                noun: "kcal".to_owned(),
            },
            Some("resting_hr_bpm") => Quantity::Count {
                value: val,
                noun: "bpm".to_owned(),
            },
            _ => Quantity::Number(val),
        }
    } else if query.kind == "workout" {
        match field {
            Some("distance_m") => Quantity::Physical {
                value: val,
                unit: DimUnit::M,
            },
            Some("moving_s") => Quantity::Physical {
                value: val,
                unit: DimUnit::S,
            },
            _ => Quantity::Number(val),
        }
    } else if query.aggregate.as_deref() == Some("count") {
        Quantity::Count {
            value: val,
            noun: kind_label(&query.kind, res.working_set.total_count).to_owned(),
        }
    } else {
        Quantity::Number(val)
    };
    Ok(Some((qty, disp)))
}

fn zero_quantity_like(first: &Quantity, query: &QueryCall) -> Quantity {
    match first {
        Quantity::Money { currency, .. } if query.kind == "transaction" => Quantity::Money {
            amount: Decimal::ZERO,
            currency: currency.clone(),
        },
        Quantity::Physical { unit, .. } => Quantity::Physical {
            value: Decimal::ZERO,
            unit: *unit,
        },
        Quantity::Count { noun, .. } => Quantity::Count {
            value: Decimal::ZERO,
            noun: noun.clone(),
        },
        _ => Quantity::Number(Decimal::ZERO),
    }
}

fn resolve_now(now_iso: Option<&str>, tz: &str) -> Zoned {
    let zone = if tz.is_empty() {
        TimeZone::UTC
    } else {
        TimeZone::get(tz).unwrap_or(TimeZone::UTC)
    };
    if let Some(raw) = now_iso {
        if let Ok(ts) = raw.parse::<Timestamp>() {
            return ts.to_zoned(zone);
        }
        if let Ok(dt) = raw.parse::<jiff::civil::DateTime>()
            && let Ok(z) = zone.to_zoned(dt)
        {
            return z;
        }
    }
    Timestamp::now().to_zoned(zone)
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
    if query.kind == "page" && !cards.is_empty() {
        let page_label = kind_label(kind, cards.len() as u64);
        return format!("Showing {} more {page_label} ({total} total).", cards.len());
    }
    if cards.is_empty() {
        return format!("Found {total} {label}.");
    }
    if total == 1 && cards[0].entity == "note" && cards[0].subtitle.contains('\n') {
        let body = strip_wiki_links(&cards[0].subtitle);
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

fn format_checklist_summary(title: &str, body: &str) -> Option<String> {
    let mut unchecked = Vec::new();
    let mut has_checklist = false;
    for raw in body.lines() {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
            has_checklist = true;
            let item = rest.trim();
            if !item.is_empty() {
                unchecked.push(item.to_owned());
            }
        } else if trimmed.starts_with("- [x] ") || trimmed.starts_with("- [X] ") {
            has_checklist = true;
        }
    }
    if !has_checklist {
        return None;
    }
    if unchecked.is_empty() {
        Some(format!("Everything in {title} is checked off."))
    } else {
        Some(format!(
            "Still unchecked in {title}: {}.",
            unchecked.join(", ")
        ))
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

fn strip_thinking(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("<think>") {
        out.push_str(&rest[..open]);
        let after = &rest[open + "<think>".len()..];
        if let Some(close) = after.find("</think>") {
            rest = &after[close + "</think>".len()..];
        } else {
            return out;
        }
    }
    out.push_str(&rest.replace("</think>", ""));
    out
}

fn is_bare_weekday(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday" | "sunday"
    )
}

fn is_past_tense_question(text: &str) -> bool {
    let words = normalize_spaced_words(text);
    words.contains(" did i ")
        || words.contains(" walked ")
        || words.contains(" slept ")
        || words.contains(" was my ")
        || words.contains(" were my ")
        || words.contains(" how much did ")
        || words.contains(" how many did ")
}

fn is_date_diff_question(text: &str) -> bool {
    let words = normalize_spaced_words(text);
    words.contains(" days until ")
        || words.contains(" how many days until ")
        || words.contains(" how many days till ")
        || words.contains(" days left until ")
        || words.contains(" days to christmas ")
}

fn user_asks_all_time(text: &str) -> bool {
    let words = normalize_spaced_words(text);
    words.contains(" in total ")
        || words.contains(" all time ")
        || words.contains(" overall ")
        || words.contains(" so far ")
        || words.contains(" ever ")
}

fn user_mentions_explicit_date(text: &str) -> bool {
    let words = normalize_spaced_words(text);
    const DATE_WORDS: &[&str] = &[
        " today ",
        " tonight ",
        " tomorrow ",
        " yesterday ",
        " monday ",
        " tuesday ",
        " wednesday ",
        " thursday ",
        " friday ",
        " saturday ",
        " sunday ",
        " next week ",
        " this week ",
        " weekend ",
    ];
    DATE_WORDS.iter().any(|w| words.contains(w))
}

fn is_bare_hhmm(raw: &str) -> bool {
    let Some((h, m)) = raw.split_once(':') else {
        return false;
    };
    (1..=2).contains(&h.len())
        && m.len() == 2
        && h.bytes().all(|b| b.is_ascii_digit())
        && m.bytes().all(|b| b.is_ascii_digit())
}

fn parse_human_amount_to_minor(raw: &str) -> Option<i64> {
    let mut num = String::new();
    let mut seen_dot = false;
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else if ch == '.' && !seen_dot && !num.is_empty() {
            num.push('.');
            seen_dot = true;
        } else if ch == ',' && !num.is_empty() && !seen_dot {
            continue;
        } else if !num.is_empty() {
            break;
        }
    }
    if num.is_empty() {
        return None;
    }
    let val = Decimal::parse(&num)?;
    let hundred = Decimal::parse("100")?;
    let scaled = val.checked_mul(hundred)?;
    let s = scaled.format_human().replace(',', "");
    let int_part = s.split('.').next()?;
    int_part.parse::<i64>().ok()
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

fn kind_label(kind: &str, count: u64) -> &str {
    KINDS
        .iter()
        .find(|k| k.id == kind || k.entity == kind)
        .map_or(if count == 1 { "item" } else { "items" }, |k| {
            if count == 1 { k.name } else { k.plural }
        })
}

#[must_use]
pub fn active_page_set(state: &SessionState) -> Option<&WorkingSet> {
    let active = state.active_page.as_ref()?;
    let set = state.working_sets.last()?;
    set.cursor.as_ref()?;
    (page_chip_id(set) == *active).then_some(set)
}

#[must_use]
pub fn page_chip_id(set: &WorkingSet) -> String {
    let cursor_hash = blake3::hash(set.cursor.as_deref().unwrap_or_default().as_bytes()).to_hex();
    format!("show_more_{}_{}", set.handle, &cursor_hash[..16])
}

fn offered_page(chips: &[Chip]) -> Option<String> {
    chips
        .iter()
        .find(|c| c.kind == ChipKind::ShowMore)
        .map(|c| c.id.clone())
}

fn prob_to_bps(p: f32) -> u16 {
    (p.clamp(0.0, 1.0) * 10_000.0).round() as u16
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

fn classify_locker_secret_request(user_text: &str) -> Option<&'static str> {
    let words = normalize_spaced_words(user_text);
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
    Some(if is_create {
        "locker.create"
    } else {
        "locker.wall"
    })
}

fn expr_has_ungrounded_temporal(expr: &BoolExpr, user_lower: &str, user_words: &str) -> bool {
    match expr {
        BoolExpr::During(t) => temporal_str_is_ungrounded(t, user_lower, user_words),
        BoolExpr::Cmp {
            value: PredValue::At(t),
            ..
        } => temporal_str_is_ungrounded(t, user_lower, user_words),
        BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
            expr_has_ungrounded_temporal(l, user_lower, user_words)
                || expr_has_ungrounded_temporal(r, user_lower, user_words)
        }
        BoolExpr::About(_) | BoolExpr::Ref(_) | BoolExpr::Cmp { .. } => false,
    }
}

fn temporal_str_is_ungrounded(raw: &str, user_lower: &str, user_words: &str) -> bool {
    let t = raw.trim().to_ascii_lowercase();
    if t.contains("year") && !user_words.contains(" year ") && !user_words.contains(" annual ") {
        return true;
    }
    if t.contains("month") && !user_words.contains(" month ") {
        return true;
    }
    if t.contains("week") && !user_words.contains(" week ") && !user_words.contains(" weekend ") {
        return true;
    }
    if t.contains("yesterday") && !user_words.contains(" yesterday ") {
        return true;
    }
    if t.contains("tomorrow") && !user_words.contains(" tomorrow ") {
        return true;
    }
    if t.contains("today")
        && !user_words.contains(" today ")
        && !user_words.contains(" tonight ")
        && !user_words.contains(" now ")
    {
        return true;
    }
    for (full, abbr) in [
        ("january", "jan"),
        ("february", "feb"),
        ("march", "mar"),
        ("april", "apr"),
        ("may", "may"),
        ("june", "jun"),
        ("july", "jul"),
        ("august", "aug"),
        ("september", "sep"),
        ("october", "oct"),
        ("november", "nov"),
        ("december", "dec"),
    ] {
        if t.contains(full)
            && !user_lower.contains(full)
            && !user_words.contains(&format!(" {abbr} "))
        {
            return true;
        }
    }
    for wd in [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ] {
        if t.contains(wd) && !user_lower.contains(wd) {
            return true;
        }
    }
    false
}

fn select_has_ungrounded_temporal(sel: &TableSelect, user_text: &str) -> bool {
    let Some(filter) = sel.filter.as_ref() else {
        return false;
    };
    let user_lower = user_text.to_ascii_lowercase();
    let user_words = normalize_spaced_words(user_text);
    expr_has_ungrounded_temporal(filter, &user_lower, &user_words)
}

fn extract_who_is_query(user_text: &str) -> Option<String> {
    let trimmed = user_text.trim().trim_end_matches(['?', '.', '!']).trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest_len = if lower.starts_with("who is ") {
        "who is ".len()
    } else if lower.starts_with("who's ") {
        "who's ".len()
    } else if lower.starts_with("whos ") {
        "whos ".len()
    } else if lower.starts_with("who are ") {
        "who are ".len()
    } else {
        return None;
    };
    let mut rest = trimmed[rest_len..].trim();
    let rest_lower = rest.to_ascii_lowercase();
    for prefix in ["my ", "the ", "our ", "an ", "a "] {
        if rest_lower.starts_with(prefix) {
            rest = rest[prefix.len()..].trim();
            break;
        }
    }
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_owned())
    }
}

fn strip_false_live_lookup(text: &str) -> String {
    let mut kept = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in text.char_indices() {
        if matches!(ch, '.' | '!' | '?') {
            let end = idx + ch.len_utf8();
            let sentence = text[start..end].trim();
            if !sentence.is_empty() && !sentence_claims_false_live_lookup(sentence) {
                kept.push(sentence);
            }
            start = end;
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() && !sentence_claims_false_live_lookup(tail) {
        kept.push(tail);
    }
    kept.join(" ")
}

fn sentence_claims_false_live_lookup(sentence: &str) -> bool {
    let lower = sentence.to_ascii_lowercase();
    let offers = lower.contains("i can ")
        || lower.contains("i could ")
        || lower.contains("let me ")
        || lower.contains("would you like me to ")
        || lower.contains("want me to ")
        || lower.contains("i'd be happy to ")
        || lower.contains("i am able to ");
    let live_action = lower.contains("look up the current")
        || lower.contains("look up current")
        || lower.contains("look up live")
        || lower.contains("check the current")
        || lower.contains("check live")
        || lower.contains("browse the web")
        || lower.contains("search the web")
        || lower.contains("search the internet");
    if live_action {
        return true;
    }
    offers
        && (lower.contains("look up")
            || lower.contains("check the weather")
            || lower.contains("search online")
            || lower.contains("draft an email")
            || lower.contains("send an email")
            || lower.contains("plan a route"))
}

fn user_mentions_day_number(user_text: &str, day: i8) -> bool {
    user_text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|tok| !tok.is_empty())
        .filter_map(|tok| tok.parse::<i16>().ok())
        .any(|num| num == i16::from(day))
}

fn month_name_for_num(month: i8) -> &'static str {
    match month {
        1 => "january",
        2 => "february",
        3 => "march",
        4 => "april",
        5 => "may",
        6 => "june",
        7 => "july",
        8 => "august",
        9 => "september",
        10 => "october",
        11 => "november",
        12 => "december",
        _ => "january",
    }
}

fn user_asks_for_repeat(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    words.iter().any(|w| {
        matches!(
            w.as_str(),
            "every"
                | "daily"
                | "weekly"
                | "monthly"
                | "yearly"
                | "annually"
                | "repeat"
                | "repeats"
                | "repeating"
                | "recurring"
                | "recurrence"
        )
    })
}

fn user_mentions_income(user_text: &str) -> bool {
    let words = normalized_words(user_text);
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "income"
                | "salary"
                | "paycheck"
                | "wage"
                | "wages"
                | "earned"
                | "received"
                | "refund"
                | "refunded"
                | "reimbursement"
                | "reimbursed"
                | "deposit"
                | "deposited"
                | "credited"
                | "bonus"
                | "dividend"
                | "cashback"
        )
    }) {
        return true;
    }
    normalize_spaced_words(user_text).contains(" got paid ")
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
    let tells_person = words.first().map(String::as_str) == Some("tell")
        && words.len() >= 3
        && !matches!(
            words.get(1).map(String::as_str),
            Some(
                "me" | "us"
                    | "about"
                    | "the"
                    | "a"
                    | "an"
                    | "what"
                    | "how"
                    | "why"
                    | "when"
                    | "where"
                    | "which"
                    | "if"
                    | "yourself"
            )
        );
    words
        .iter()
        .any(|w| matches!(w.as_str(), "send" | "email" | "dm" | "whatsapp" | "sms"))
        || matches!(
            words.first().map(String::as_str),
            Some("text" | "message" | "mail" | "reply")
        )
        || tells_person
        || lower.contains("send a message")
        || (lower.contains("text ") && words.iter().any(|w| w == "saying" || w == "that"))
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

fn is_capability_question(user_text: &str) -> bool {
    let words = normalize_spaced_words(user_text);
    words.contains(" what can you help ")
        || words.contains(" what can you do ")
        || words.contains(" how can you help ")
        || words.contains(" what do you do ")
        || words.contains(" what apps can ")
}

fn capability_summary(catalog: &CatalogManifest) -> String {
    let mut apps = Vec::new();
    for g in &catalog.guides {
        if !g.app.is_empty() && g.app != "locker" && !apps.contains(&g.app) {
            apps.push(g.app.clone());
        }
    }
    let list = if apps.is_empty() {
        "Calendar, Reminders, Notes, Documents, People, Photos, Money, and Health".to_owned()
    } else {
        apps.join(", ")
    };
    format!(
        "I work on-device with your vault apps ({list}). I work offline, so I can't send external messages, upload files, or search the live web."
    )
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

fn normalized_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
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
