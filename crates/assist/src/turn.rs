use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::action::slot_prompt;
use centraid_domain::chat::{KINDS, ReadScope};
use jiff::Zoned;

use crate::ast::{
    AggFunc, ArithOp, BoolExpr, CmpOp, DoStep, DoValue, EvalExpr, EvalProgram, PredValue,
    RefTarget, SelectItem, SelectStmt, SortDir, Statement, TableSelect,
};
use crate::escape;
use crate::exec::{
    ActCall, Handle, ReadPlan, SlotValue, build_proposal_fields_with_titles, editor_route_for_op,
    reference_accepts,
};
use crate::gbnf::compile_gbnf_with_prev;
use crate::ground::{AmbiguousGroup, CeixHit, ScreenFocus};
use crate::lex::{LexedTurn, detect_explicit_currency};
use crate::manifest::{CatalogManifest, FieldType};
use crate::math::{Decimal, DimUnit, Quantity};
use crate::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError, VisionInput,
};
use crate::parse::{VaultFilter, parse_statement, validate_statement, vault_filter};
use crate::prompt::{
    OPEN_CHAT_PREFIX, PromptContext, canonicalize_router_input, render_dynamic_prompt_with_head,
    render_static_prefix,
};
use crate::result::{CARD_CAP, Card, Chip, ChipKind, Guide, Ran, Reduced};
use crate::schema::{AssistSchema, TableDef};
use crate::state::{EntityHandle, Proposal, SessionState, TurnTrace, WorkingSet};
use crate::temporal::{EvaluatedTemporal, IntervalSpec, TemporalSpec, apply_interval_shift};
use crate::turn_eval::{
    check_number_provenance, eval_eval_expr_with_prev, eval_expr_is_date_math,
    eval_expr_needs_scalar_guard, eval_temporal_filter, eval_temporal_spec_zoned,
    eval_temporal_spec_zoned_future, eval_temporal_zoned, parse_prev_scalar, resolve_now,
    temporal_start_str, zero_quantity_like,
};
pub use crate::turn_guards::strip_wiki_links;
use crate::turn_guards::{
    asks_to_restore, capability_summary, classify_locker_secret_request, explicit_kind_in_text,
    fuzzy_word_eq, has_number_with_unit, has_recurrence_cue, has_recurrence_exclusion,
    has_slot_type_mismatch, is_bare_hhmm, is_between_date_question, is_capability_question,
    is_closed_book_trivia_question, is_compose_request, is_destructive_op,
    is_external_send_request, is_general_knowledge_question, is_information_seeking_question,
    is_live_internet_question, is_pure_additive_note_request,
    is_pure_lookup_or_add_without_destructive_cue, is_unambiguous_secret_pin_cvv_expiry,
    month_name_for_num, names_a_secret, normalized_words, open_guide_is_grounded, said_phrase,
    strip_markdown_noise, strip_thinking, touch_should_be_event, ungrounded_temporal, unused_month,
    user_asks_all_time, user_asks_budget_remaining, user_asks_diary, user_asks_for_destructive,
    user_asks_free_text_detail, user_asks_month_before, user_asks_monthly_cost,
    user_asks_to_remove, user_asks_urgent, user_mentions_cash, user_mentions_explicit_date,
    write_is_grounded,
};
use crate::turn_input::{Ordinal, ordinal_reference, pointed_ordinal, time_in_digits};
use crate::turn_plan::ReadSniffer;
use crate::turn_render::{
    capitalised, clean_excerpt, finalize_trace, format_checklist_summary, format_query_summary,
    kind_label, plain_date_label, prob_to_bps, record_trace, requested_person_details,
    singular_count, spoken_date, summarize_card, with_header,
};
use centraid_domain::fold_like_index;

pub const NOTHING_FOUND: &str = "Nothing in your vault answers that.";
const ROUTER_MAX_TOKENS: u32 = 160;
pub const FREE_TIME: &str = "free_time";
const UNASKED_RESTORE: &str =
    "I only take something out of Trash when you ask me to restore it, so nothing changed.";
const LOW_MARGIN_WRITE_PROB: f32 = 0.65;
const LOW_MARGIN_DESTRUCTIVE_PROB: f32 = 0.80;
const LOW_MARGIN_READ_PROB: f32 = 0.80;
const LOW_MARGIN_READ_FLOOR: f32 = 0.65;
const LOW_MARGIN_RESULT_AGREED_FLOOR: f32 = 0.45;
const LOW_MARGIN_SCALAR_PROB: f32 = 0.70;
const CLARIFY_COMPETE_READ_PROB: f32 = 0.25;
const CLARIFY_COMPETE_WRITE_PROB: f32 = 0.20;
const MAX_OR_BRANCHES: usize = 4;
const MAX_COMBINED_DAYS: usize = 14;
const TOO_MANY_ALTERNATIVES: &str =
    "That combines too many alternatives for one lookup. Could you ask for one part at a time?";
const FILTER_CONFLICT: &str =
    "Those conditions don't fit together in one lookup. Could you rephrase?";
const WHICH_RECORD: &str = "Which record do you mean? Tell me its name and I'll look it up.";
const VAULT_FILTERS_UNSUPPORTED: &str =
    "I can search for a name or topic, or show a summary for a date. Which would you like?";
const BULK_ALTERNATIVES: &str =
    "I can't change alternatives in one go. Could you ask for one part at a time?";

fn has_past_tense_event_cue(user_text: &str) -> bool {
    let lower = format!(" {} ", user_text.to_ascii_lowercase());
    !lower.contains(" next ")
        && [
            " did i ",
            " what did ",
            " what was ",
            " who did ",
            " who was ",
            " where did ",
            " where was ",
            " was i ",
            " were we ",
            " were you ",
            " i had ",
            " we had ",
            " had on ",
            " was on ",
            " were on ",
            " went ",
            " last ",
            " ago ",
            " earlier ",
        ]
        .iter()
        .any(|cue| lower.contains(cue))
}

fn normalize_past_weekday(raw: &str, user_text: &str) -> String {
    if has_past_tense_event_cue(user_text)
        && matches!(
            TemporalSpec::parse(raw),
            Ok(TemporalSpec::Weekday { shift: None, .. })
        )
    {
        format!("last {}", raw.trim().to_ascii_lowercase())
    } else {
        raw.to_owned()
    }
}

fn with_inserted_year(raw: &str, year: i16) -> String {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if let Some((last, rest)) = parts.split_last()
        && !rest.is_empty()
        && (matches!(
            last.to_ascii_lowercase().as_str(),
            "morning" | "afternoon" | "evening" | "night"
        ) || (last.len() == 5 && last.as_bytes()[2] == b':'))
    {
        format!("{} {year} {last}", rest.join(" "))
    } else {
        format!("{raw} {year}")
    }
}

fn has_past_tense_weekday_cue(user_text: &str) -> bool {
    let lower = format!(" {} ", user_text.to_ascii_lowercase());
    [" was ", " were ", " last ", " ago ", " earlier "]
        .iter()
        .any(|cue| lower.contains(cue))
}
const TALK_MAX_TOKENS: u32 = 160;
const ABOUT_ATTACHED_MAX_TOKENS: u32 = 256;
const EXTERNAL_SEND_BOUNDARY: &str = "Centraid runs privately on your phone and cannot send texts, emails, or external messages. I can help you draft the message or log a note of the conversation instead.";

pub use crate::state::TurnTrace as AssistTurnTrace;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEvent {
    Planned { app: String },
    Activity { app: String, op: String },
    Cards(Vec<Card>),
    Token(String),
    Pending(Proposal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnOutcome {
    Answered {
        /// The engine's own words; empty after a read, whose answer is said from `ran`.
        text: String,
        cards: Vec<Card>,
        ran: Ran,
        chips: Vec<Chip>,
        guide: Option<Guide>,
        pending: Option<Box<Proposal>>,
    },
    Refused {
        reason: String,
        detail: String,
    },
}

impl TurnOutcome {
    fn proposed(text: String, chips: Vec<Chip>, proposal: Proposal) -> Self {
        Self::Answered {
            text,
            cards: Vec::new(),
            ran: Ran::Told,
            chips,
            guide: None,
            pending: Some(Box::new(proposal)),
        }
    }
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
    pub next_page_count: Option<usize>,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnSource {
    Text,
    Attachment,
    Starter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StarterRead {
    Query(Box<ReadPlan>),
    Summary { app: String, text: String },
}

pub trait VaultDoor: Send + Sync {
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        tz: &str,
    ) -> Result<SavepointPreview, crate::check::CheckError>;

    fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String>;

    fn execute_query(&self, query: &ReadPlan, tz: &str) -> Result<QueryResult, String>;

    fn execute_scoped_query(
        &self,
        query: &ReadPlan,
        _state: &SessionState,
        tz: &str,
    ) -> Result<QueryResult, String> {
        self.execute_query(query, tz)
    }

    fn peek_scoped_query(
        &self,
        _query: &ReadPlan,
        _state: &SessionState,
        _tz: &str,
    ) -> Result<Option<QueryResult>, String> {
        Ok(None)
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

    fn screen_focus(&self, _state: &SessionState) -> Option<ScreenFocus> {
        None
    }

    fn lookup_entity(&self, _id: &str) -> Option<EntityHandle> {
        None
    }

    fn resolve_mention(
        &self,
        _surface: &str,
        _allowed_kinds: &[&str],
        _state: &SessionState,
    ) -> Vec<CeixHit> {
        Vec::new()
    }

    fn resolve_trashed_mention(&self, _surface: &str, _allowed_kinds: &[&str]) -> Vec<CeixHit> {
        Vec::new()
    }

    fn ground_matches(
        &self,
        _user_text: &str,
        _state: &SessionState,
        _tz: &str,
    ) -> Vec<crate::ground::VaultMatch> {
        Vec::new()
    }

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

    fn vault_now_iso(&self, _tz: &str) -> Option<String> {
        None
    }

    fn read_scalar_time(&self, _kind: &str, _id: &str) -> Option<String> {
        None
    }

    fn eval_binding(
        &self,
        _query: &ReadPlan,
        _select_col: Option<&str>,
        _state: &SessionState,
        _tz: &str,
    ) -> Result<Option<(Quantity, String)>, String> {
        Ok(None)
    }

    fn account_currencies(&self) -> Vec<(String, String, bool)> {
        Vec::new()
    }
}

type Alternate<'a> = dyn FnMut() -> Result<Option<(Statement, Option<f32>)>, ModelError> + 'a;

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
            &time_in_digits(user_text),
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
            TurnOutcome::Answered { text, .. } => {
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
                        ran: Ran::Told,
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

        if vision.is_none() && ocr_lines.is_empty() && is_capability_question(user_text) {
            trace.guard_status = Some("capability".to_owned());
            let text = capability_summary(&self.catalog);
            on_event(TurnEvent::Token(text.clone()));
            let outcome = plain_answer(&text);
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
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
                let vault_now = resolve_now(door.vault_now_iso(tz).as_deref(), tz);
                let mut executed = None;
                let outcome = self.run_eval_program(
                    &prog,
                    user_text,
                    &[],
                    &vault_now,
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
        if vision.is_none()
            && ocr_lines.is_empty()
            && state.pending_proposal.is_none()
            && let Some(chip) = pick_followup_chip(user_text, &state.proposal_choices)
        {
            trace.guard_status = Some("chip_followup".to_owned());
            let outcome = self.handle_chip_tap(&chip, door, state, tz, on_event);
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        door.revalidate_entities(&mut state.salience_ring);
        door.revalidate_entities(&mut state.last_results);
        state
            .last_results
            .retain(|e| !e.deleted && !e.kind.starts_with("locker"));
        state.last_results.truncate(5);
        for (idx, ent) in state.last_results.iter_mut().enumerate() {
            ent.handle = format!("@r{}", idx + 1);
        }
        let focus = door.screen_focus(state);
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }

        let now = resolve_now(door.vault_now_iso(tz).as_deref(), tz);
        let today_line = crate::prompt::format_today_line(now.date());

        let ocr_active = state.active_ocr_lines();
        let lex_lines: Vec<String> = ocr_active
            .iter()
            .chain(state.prev_money.iter())
            .cloned()
            .collect();
        let lexed = LexedTurn::extract(user_text, &lex_lines, state.prev_stmt.as_deref());
        trace.grounded_values = lexed
            .numbers
            .iter()
            .map(|n| format!("num:{n}"))
            .chain(lexed.money.iter().map(|m| format!("money:{m}")))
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

        let mut ground_matches = door.ground_matches(user_text, state, tz);
        append_recent_entities(&mut ground_matches, user_text, state);
        trace.grounded_entities = ground_matches
            .iter()
            .map(|m| format!("{}:{}:{}", m.handle, m.kind, m.title))
            .collect();
        let prev_results: Vec<crate::ground::VaultMatch> = state
            .last_results
            .iter()
            .enumerate()
            .map(|(i, e)| crate::ground::VaultMatch {
                handle: format!("@r{}", i + 1),
                kind: e.kind.clone(),
                entity_id: e.entity_id.clone(),
                title: e.title.clone(),
                detail: String::new(),
                overlap_words: Vec::new(),
            })
            .collect();
        let extra_actions = self.runtime_extra_actions();
        let pending_summary = state
            .pending_ir
            .as_deref()
            .or_else(|| {
                state
                    .pending_proposal
                    .as_ref()
                    .and(state.last_proposal_summary.as_deref())
            })
            .or_else(|| state.pending_proposal.as_ref().map(|p| p.op.as_str()));
        let router_user_text = canonicalize_router_input(user_text);
        let prev_ask = state.recent_turns.last().map(|t| t.user.as_str());
        let ctx = PromptContext {
            today_line: &today_line,
            prev_ask,
            prev_stmt: state.prev_stmt.as_deref(),
            prev_results: &prev_results,
            prev_val: state.last_scalar.as_deref(),
            focus: active_focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
            pending: pending_summary,
            undo: state.last_undo_summary.as_deref(),
            extra_actions: &extra_actions,
            matches: &ground_matches,
            ocr_lines: &ocr_active,
            user_text: &router_user_text,
            image: vision.is_some(),
        };

        let static_prefix = render_static_prefix();
        let (dynamic_prompt, prompt_head) = render_dynamic_prompt_with_head(&ctx);
        let gbnf_focus_kind = active_focus.as_ref().map(|(k, _)| k.as_str()).or_else(|| {
            state
                .pending_proposal
                .as_ref()
                .filter(|p| p.ready)
                .and_then(|p| p.op.split('.').next())
        });
        let grammar = compile_gbnf_with_prev(
            &self.schema,
            &lexed,
            &extra_actions,
            gbnf_focus_kind,
            &ground_matches,
            &prev_results,
            state.last_scalar.is_some(),
        );
        let lora_mode = if model.has_adapter() {
            LoraMode::On
        } else {
            LoraMode::Off
        };
        let has_vision = vision.is_some();
        let request = GenerateRequest {
            static_prefix: static_prefix.to_owned(),
            dynamic_prompt,
            prompt_head,
            gbnf_grammar: Some(grammar),
            lora_mode,
            kv_cartridge: model.cartridge_key(static_prefix, lora_mode),
            vision: vision.clone(),
            max_tokens: ROUTER_MAX_TOKENS,
            stop: vec!["<|im_end|>".to_owned()],
            cancel: cancel.clone(),
        };

        let mut sniffer = ReadSniffer::default();
        let first = model.generate(&request, &mut |token| {
            if let Some(app) = sniffer
                .push(token)
                .and_then(|table| self.planned_app(table))
            {
                on_event(TurnEvent::Planned { app });
            }
        })?;
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }

        trace.raw_primary_ir = Some(first.text.trim().to_owned());
        trace.primary_prob_bps = first.decision_prob.map(prob_to_bps);
        trace.primary_clarify_bps = first.clarify_prob.map(prob_to_bps);
        let clarify_prob = first.clarify_prob;

        let (stmt, prob) = match Self::parse_generation(first) {
            Ok((stmt, prob)) => (stmt, prob),
            Err(err) => {
                trace.guard_status = Some("parse_error".to_owned());
                let outcome = TurnOutcome::Refused {
                    reason: "parse_error".to_owned(),
                    detail: "I didn’t understand that. Try asking another way.".to_owned(),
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
                text: if matches!(&stmt, Statement::Select(SelectStmt::Table(select)) if select.table == "vault")
                {
                    VAULT_FILTERS_UNSUPPORTED.to_owned()
                } else if matches!(&stmt, Statement::Select(SelectStmt::Table(select)) if select.group_by.is_some() || select.order_by.is_some() || select.columns.iter().any(|item| item.aggregate().is_some()))
                {
                    "I can’t run that grouping, calculation or sort on these records.".to_owned()
                } else {
                    "I couldn't run that lookup directly. Could you rephrase it?".to_owned()
                },
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            let mut err_trace = trace;
            err_trace.failure_detail = Some(err.to_string());
            finalize_trace(&mut err_trace, &outcome, None);
            record_trace(state, err_trace);
            return Ok(outcome);
        }

        if let Some(bad_handle) = find_out_of_bounds_match(&stmt, ground_matches.len()) {
            trace.selected_ir = Some(stmt.to_string());
            trace.guard_status = Some("ungrounded_match_handle".to_owned());
            let outcome = TurnOutcome::Answered {
                text: "I couldn't match that reference cleanly. Could you name the item?"
                    .to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            let mut err_trace = trace;
            err_trace.failure_detail = Some(format!("out-of-bounds match handle @{bad_handle}"));
            finalize_trace(&mut err_trace, &outcome, None);
            record_trace(state, err_trace);
            return Ok(outcome);
        }

        if let Some(bad_handle) = find_out_of_bounds_result(&stmt, state.last_results.len()) {
            trace.selected_ir = Some(stmt.to_string());
            trace.guard_status = Some("ungrounded_result_handle".to_owned());
            let outcome = TurnOutcome::Answered {
                text: "I couldn't match that previous result cleanly. Could you name the item?"
                    .to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            let mut err_trace = trace;
            err_trace.failure_detail = Some(format!("out-of-bounds result handle @r{bad_handle}"));
            finalize_trace(&mut err_trace, &outcome, None);
            record_trace(state, err_trace);
            return Ok(outcome);
        }

        let exempt_from_send = matches!(
            &stmt,
            Statement::Do(steps) if exempt_from_send_boundary(steps)
        );
        if matches!(stmt, Statement::Do(_) | Statement::Clarify)
            && !exempt_from_send
            && !is_compose_request(user_text)
            && is_external_send_request(user_text)
        {
            trace.selected_ir = Some(stmt.to_string());
            trace.guard_status = Some("external_send_boundary".to_owned());
            let outcome = TurnOutcome::Answered {
                text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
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
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        if let Some(month) = unused_month(&stmt, &lexed.months, now.date()) {
            trace.selected_ir = Some(stmt.to_string());
            trace.guard_status = Some("month_unused".to_owned());
            let name = month_name_for_num(month);
            let (initial, rest) = name.split_at(1);
            let outcome = TurnOutcome::Answered {
                text: format!(
                    "I couldn't work {}{rest} into that lookup. Could you rephrase?",
                    initial.to_ascii_uppercase()
                ),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        let prev_stmt_before = state.prev_stmt.clone();
        if matches!(
            stmt,
            Statement::Select(SelectStmt::FreeAt(_) | SelectStmt::ClashesAt(_))
                | Statement::Eval(_)
        ) && ungrounded_temporal(
            &stmt,
            user_text,
            ocr_lines,
            prev_stmt_before.as_deref(),
            &now,
        )
        .is_some()
        {
            trace.selected_ir = Some(stmt.to_string());
            trace.guard_status = Some("temporal_ungrounded".to_owned());
            let outcome = TurnOutcome::Answered {
                text: "I wasn't sure which date or time range to use for that. Could you specify the date or period?".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
            finalize_trace(&mut trace, &outcome, None);
            record_trace(state, trace);
            return Ok(outcome);
        }

        let canonical_stmt = canonicalize_stmt_for_history(
            &stmt,
            &ground_matches,
            &state.last_results,
            active_focus.as_ref(),
        );
        let canonical_ir = canonical_stmt.to_string();
        trace.selected_ir = Some(stmt.to_string());

        let mut guard_status = Some("passed".to_owned());
        let mut executed_query = None;
        let mut alternate_raw = None;
        let mut alternate = || -> Result<Option<(Statement, Option<f32>)>, ModelError> {
            if request.cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            let generated = model.alternate(&request)?;
            if request.cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            let Some(generated) = generated else {
                return Ok(None);
            };
            alternate_raw = Some(generated.text.trim().to_owned());
            Ok(Self::parse_generation(generated)
                .ok()
                .filter(|(stmt, _)| unused_month(stmt, &lexed.months, now.date()).is_none()))
        };

        let is_clarify_or_cancel = matches!(stmt, Statement::Clarify | Statement::Cancel);
        let is_do = matches!(stmt, Statement::Do(_));
        let prev_was_compose = state.last_was_compose;
        state.last_was_compose = false;
        let outcome = match stmt {
            Statement::Open(id) => {
                let restore_item = id == "vault.restore"
                    && ground_matches.iter().any(|m| {
                        m.detail == "in Trash"
                            && !m.title.is_empty()
                            && said_phrase(user_text, &m.title)
                    });
                if restore_item
                    || ((id == "vault.restore" || (vision.is_none() && ocr_lines.is_empty()))
                        && !open_guide_is_grounded(&id, user_text))
                {
                    guard_status = Some("open_ungrounded".to_owned());
                    self.run_chat(
                        model,
                        door,
                        state,
                        tz,
                        user_text,
                        ocr_lines,
                        &ground_matches,
                        vision,
                        cancel,
                        &mut guard_status,
                        on_event,
                    )?
                } else {
                    self.handle_open(&id)
                }
            }
            Statement::More => {
                if let Some(set) = state.working_sets.last().filter(|s| s.cursor.is_some()) {
                    let set_handle = set.handle.clone();
                    let mut filters = BTreeMap::new();
                    filters.insert("dir".to_owned(), SlotValue::Enum("next".to_owned()));
                    let query = ReadPlan {
                        kind: "page".to_owned(),
                        within: Some(Handle::Set(set_handle.clone())),
                        exclude: Vec::new(),
                        filters,
                        aggregate: None,
                        page: Some(CARD_CAP as u32),
                        ..Default::default()
                    };
                    executed_query = Some(format!("MORE({set_handle})"));
                    self.run_query(&query, door, state, tz, None, on_event)
                } else {
                    self.run_chat(
                        model,
                        door,
                        state,
                        tz,
                        user_text,
                        ocr_lines,
                        &ground_matches,
                        vision,
                        cancel,
                        &mut guard_status,
                        on_event,
                    )?
                }
            }
            Statement::Cancel => {
                state.last_proposal_summary = None;
                if state.retract_pending() {
                    TurnOutcome::Answered {
                        text: "Cancelled the pending change.".to_owned(),
                        cards: Vec::new(),
                        ran: Ran::Told,
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    }
                } else {
                    TurnOutcome::Answered {
                        text: "There is no pending change to cancel.".to_owned(),
                        cards: Vec::new(),
                        ran: Ran::Told,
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
            Statement::Chat => {
                state.last_was_compose = prev_was_compose;
                self.run_chat(
                    model,
                    door,
                    state,
                    tz,
                    user_text,
                    ocr_lines,
                    &ground_matches,
                    vision,
                    cancel,
                    &mut guard_status,
                    on_event,
                )?
            }
            Statement::Clarify => {
                if let Some(patched) = state
                    .pending_proposal
                    .as_ref()
                    .and_then(|p| try_patch_pending_proposal(p, None, user_text, &now))
                {
                    guard_status = Some("passed".to_owned());
                    self.preview_write(patched, door, state, tz, on_event)
                } else if prev_stmt_before.as_deref() == Some("CHAT()")
                    && (ground_matches.is_empty() || prev_was_compose)
                    && !state.recent_turns.is_empty()
                {
                    guard_status = Some("chat_followup".to_owned());
                    state.last_was_compose = prev_was_compose;
                    self.run_chat(
                        model,
                        door,
                        state,
                        tz,
                        user_text,
                        ocr_lines,
                        &ground_matches,
                        vision,
                        cancel,
                        &mut guard_status,
                        on_event,
                    )?
                } else {
                    guard_status = Some("model_clarify".to_owned());
                    TurnOutcome::Answered {
                        text: "Could you clarify what you'd like me to look up or change? Name the app (such as Money, Calendar, Reminders, Notes, Documents, People, Photos, or Health) and any specific item or date.".to_owned(),
                        cards: Vec::new(),
                        ran: Ran::Told,
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    }
                }
            }
            Statement::Select(SelectStmt::FreeAt(t)) => Self::run_free_at(
                &t,
                &now,
                door,
                state,
                tz,
                &mut guard_status,
                &mut executed_query,
            ),
            Statement::Select(SelectStmt::ClashesAt(t)) => Self::run_clashes_at(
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
                &ground_matches,
                &now,
                prob,
                door,
                state,
                tz,
                &mut guard_status,
                &mut executed_query,
            ),
            Statement::Select(SelectStmt::Table(table_sel)) => {
                if matches!(table_sel.table.as_str(), "account" | "task")
                    && names_a_secret(user_text)
                    && is_unambiguous_secret_pin_cvv_expiry(user_text)
                {
                    guard_status = Some("locker_boundary".to_owned());
                    self.handle_open("locker.wall")
                } else {
                    let clarify_competes =
                        clarify_prob.is_some_and(|p| p >= CLARIFY_COMPETE_READ_PROB);
                    let low_margin =
                        prob.is_some_and(|p| p < LOW_MARGIN_READ_PROB) || clarify_competes;
                    if low_margin {
                        let (alt_raw, alt_prob, alt_failed) = match alternate() {
                            Ok(Some((stmt, p2))) => (Some(stmt), p2, false),
                            Ok(None) => (None, None, false),
                            Err(ModelError::Cancelled) => return Err(ModelError::Cancelled),
                            Err(_) => (None, None, true),
                        };
                        let other = match alt_raw.as_ref() {
                            Some(Statement::Select(SelectStmt::Table(other))) => {
                                let alt_stmt = Statement::Select(SelectStmt::Table(Box::new(
                                    (**other).clone(),
                                )));
                                if validate_statement(&alt_stmt, &self.schema).is_ok()
                                    && find_out_of_bounds_match(&alt_stmt, ground_matches.len())
                                        .is_none()
                                    && find_out_of_bounds_result(
                                        &alt_stmt,
                                        state.last_results.len(),
                                    )
                                    .is_none()
                                    && unused_month(&alt_stmt, &lexed.months, now.date()).is_none()
                                    && ungrounded_temporal(
                                        &alt_stmt,
                                        user_text,
                                        ocr_lines,
                                        prev_stmt_before.as_deref(),
                                        &now,
                                    )
                                    .is_none()
                                {
                                    Some(other.as_ref())
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        };
                        let c_primary = canonicalize_table_select(
                            &table_sel,
                            &ground_matches,
                            &state.last_results,
                            active_focus.as_ref(),
                        );
                        let agreed_tag = if let Some(alt_sel) = other {
                            let c_alt = canonicalize_table_select(
                                alt_sel,
                                &ground_matches,
                                &state.last_results,
                                active_focus.as_ref(),
                            );
                            if c_alt == c_primary {
                                Some("margin_agreed")
                            } else if let Some(t1) = self.schema.table(&table_sel.table)
                                && let Some(t2) = self.schema.table(&alt_sel.table)
                            {
                                let comp1 = compile_table_select(
                                    &table_sel,
                                    t1,
                                    user_text,
                                    &ground_matches,
                                    &now,
                                    door,
                                    state,
                                );
                                let comp2 = compile_table_select(
                                    alt_sel,
                                    t2,
                                    user_text,
                                    &ground_matches,
                                    &now,
                                    door,
                                    state,
                                );
                                match (comp1, comp2) {
                                    (
                                        CompiledSelect::Single(mut q1, mut h1),
                                        CompiledSelect::Single(mut q2, mut h2),
                                    ) => {
                                        conserve_txn_qualifier(
                                            &mut q1,
                                            &mut h1,
                                            user_text,
                                            &ground_matches,
                                        );
                                        apply_structural_read_upgrades(
                                            &mut q1,
                                            &mut h1,
                                            user_text,
                                            &ground_matches,
                                            &now,
                                        );
                                        conserve_txn_qualifier(
                                            &mut q2,
                                            &mut h2,
                                            user_text,
                                            &ground_matches,
                                        );
                                        apply_structural_read_upgrades(
                                            &mut q2,
                                            &mut h2,
                                            user_text,
                                            &ground_matches,
                                            &now,
                                        );
                                        if plans_equivalent(&q1, &q2, &ground_matches) {
                                            Some("margin_agreed")
                                        } else if prob
                                            .is_some_and(|p| p >= LOW_MARGIN_RESULT_AGREED_FLOOR)
                                            && let Ok(Some(r1)) =
                                                door.peek_scoped_query(&q1, state, tz)
                                            && let Ok(Some(r2)) =
                                                door.peek_scoped_query(&q2, state, tz)
                                        {
                                            if query_results_equivalent(&q1, &r1, &q2, &r2) {
                                                Some("margin_result_agreed")
                                            } else if is_margin_dominant(
                                                &q1, &r1, &q2, &r2, prob, alt_prob,
                                            ) {
                                                Some("margin_dominant")
                                            } else {
                                                None
                                            }
                                        } else {
                                            None
                                        }
                                    }
                                    (
                                        CompiledSelect::Compare(mut b1, _),
                                        CompiledSelect::Compare(mut b2, _),
                                    ) if b1.len() == b2.len() => {
                                        for (_, q) in &mut b1 {
                                            let mut h = String::new();
                                            conserve_txn_qualifier(
                                                q,
                                                &mut h,
                                                user_text,
                                                &ground_matches,
                                            );
                                            apply_structural_read_upgrades(
                                                q,
                                                &mut h,
                                                user_text,
                                                &ground_matches,
                                                &now,
                                            );
                                        }
                                        for (_, q) in &mut b2 {
                                            let mut h = String::new();
                                            conserve_txn_qualifier(
                                                q,
                                                &mut h,
                                                user_text,
                                                &ground_matches,
                                            );
                                            apply_structural_read_upgrades(
                                                q,
                                                &mut h,
                                                user_text,
                                                &ground_matches,
                                                &now,
                                            );
                                        }
                                        let mut used = vec![false; b2.len()];
                                        let all_match = b1.iter().all(|(_, q1)| {
                                            if let Some(pos) =
                                                b2.iter().enumerate().position(|(i, (_, q2))| {
                                                    !used[i]
                                                        && plans_equivalent(q1, q2, &ground_matches)
                                                })
                                            {
                                                used[pos] = true;
                                                true
                                            } else {
                                                false
                                            }
                                        });
                                        all_match.then_some("margin_agreed")
                                    }
                                    _ => None,
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if let Some(tag) = agreed_tag {
                            guard_status = Some(tag.to_owned());
                            self.run_table_select(
                                &table_sel,
                                user_text,
                                ocr_lines,
                                prev_stmt_before.as_deref(),
                                &ground_matches,
                                &now,
                                model,
                                cancel,
                                door,
                                state,
                                tz,
                                &mut guard_status,
                                &mut executed_query,
                                on_event,
                            )?
                        } else if !alt_failed
                            && !clarify_competes
                            && prob.is_some_and(|p| p >= LOW_MARGIN_READ_FLOOR)
                            && (alt_raw.is_none()
                                || (other.is_none()
                                    && matches!(
                                        alt_raw,
                                        Some(Statement::Select(SelectStmt::Table(_)))
                                    )))
                        {
                            guard_status = Some("passed".to_owned());
                            self.run_table_select(
                                &table_sel,
                                user_text,
                                ocr_lines,
                                prev_stmt_before.as_deref(),
                                &ground_matches,
                                &now,
                                model,
                                cancel,
                                door,
                                state,
                                tz,
                                &mut guard_status,
                                &mut executed_query,
                                on_event,
                            )?
                        } else {
                            guard_status = Some("low_margin_read".to_owned());
                            self.clarify_low_margin_read(
                                &table_sel,
                                other,
                                user_text,
                                &ground_matches,
                                &now,
                                prob,
                                alt_failed,
                                door,
                                state,
                            )
                        }
                    } else {
                        self.run_table_select(
                            &table_sel,
                            user_text,
                            ocr_lines,
                            prev_stmt_before.as_deref(),
                            &ground_matches,
                            &now,
                            model,
                            cancel,
                            door,
                            state,
                            tz,
                            &mut guard_status,
                            &mut executed_query,
                            on_event,
                        )?
                    }
                }
            }
            Statement::Do(steps) => self.run_do(
                steps,
                user_text,
                ocr_lines,
                prev_stmt_before.as_deref(),
                &ground_matches,
                has_vision,
                &lexed,
                &now,
                prob,
                clarify_prob,
                &mut alternate,
                door,
                state,
                tz,
                &mut guard_status,
                on_event,
            )?,
        };

        let guard_rejected = matches!(
            guard_status.as_deref(),
            Some(
                "model_clarify"
                    | "low_margin_read"
                    | "low_margin_write"
                    | "write_ungrounded"
                    | "temporal_ungrounded"
                    | "do_lowering_error"
                    | "target_not_found"
                    | "choice_clarify"
                    | "query_failed"
                    | "unexpected_restore"
                    | "unexpected_remove"
                    | "unexpected_destructive"
                    | "slot_type_mismatch"
                    | "duplicate_title_clarify"
                    | "unit_mismatch"
                    | "math_failed"
                    | "compile_error"
            )
        );
        if !is_clarify_or_cancel && !guard_rejected {
            state.prev_stmt = Some(canonical_ir.clone());
            if let TurnOutcome::Answered { cards, pending, .. } = &outcome {
                let mut next_results: Vec<EntityHandle> = cards
                    .iter()
                    .filter(|c| !c.entity.starts_with("locker") && c.entity != "measurement")
                    .take(5)
                    .enumerate()
                    .map(|(i, c)| EntityHandle {
                        handle: format!("@r{}", i + 1),
                        kind: c.entity.clone(),
                        entity_id: c.id.clone(),
                        title: c.title.clone(),
                        exact: false,
                        last_committed: false,
                        deleted: false,
                    })
                    .collect();
                if next_results.is_empty()
                    && let Some(prop) = pending
                {
                    let mut seen_ids = BTreeSet::new();
                    for call in &prop.calls {
                        for val in call.slots.values() {
                            if next_results.len() >= 5 {
                                break;
                            }
                            if let SlotValue::Handle(Handle::Entity(id)) = val
                                && seen_ids.insert(id.clone())
                            {
                                let found = ground_matches
                                    .iter()
                                    .find(|m| m.entity_id == *id)
                                    .map(|m| (m.kind.clone(), m.title.clone()))
                                    .or_else(|| {
                                        state
                                            .salience_ring
                                            .iter()
                                            .find(|e| e.entity_id == *id)
                                            .map(|e| (e.kind.clone(), e.title.clone()))
                                    })
                                    .or_else(|| {
                                        state
                                            .last_results
                                            .iter()
                                            .find(|e| e.entity_id == *id)
                                            .map(|e| (e.kind.clone(), e.title.clone()))
                                    });
                                if let Some((kind, title)) = found
                                    && !kind.starts_with("locker")
                                    && kind != "measurement"
                                {
                                    next_results.push(EntityHandle {
                                        handle: format!("@r{}", next_results.len() + 1),
                                        kind,
                                        entity_id: id.clone(),
                                        title,
                                        exact: false,
                                        last_committed: false,
                                        deleted: false,
                                    });
                                }
                            }
                        }
                    }
                }
                if !next_results.is_empty() {
                    state.last_results = next_results;
                }
            }
        }
        if is_do {
            if let TurnOutcome::Answered {
                pending: Some(ref p),
                ..
            } = outcome
                && p.ready
            {
                state.pending_ir = Some(canonical_ir);
            } else if !matches!(
                outcome,
                TurnOutcome::Answered {
                    pending: Some(_),
                    ..
                }
            ) {
                state.pending_ir = None;
            }
        }

        let mut outcome = outcome;
        sanitize_turn_outcome(&mut outcome, &ground_matches);
        trace.raw_alternate_ir = alternate_raw;
        trace.guard_status = guard_status;
        finalize_trace(&mut trace, &outcome, executed_query);
        record_trace(state, trace);
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    fn clarify_low_margin_read(
        &self,
        primary: &TableSelect,
        alternate: Option<&TableSelect>,
        user_text: &str,
        ground_matches: &[crate::ground::VaultMatch],
        now: &Zoned,
        prob: Option<f32>,
        alt_failed: bool,
        door: &dyn VaultDoor,
        state: &mut SessionState,
    ) -> TurnOutcome {
        let mut chips = if let Some(alt_sel) = alternate
            && let Some(t1) = self.schema.table(&primary.table)
            && let Some(t2) = self.schema.table(&alt_sel.table)
            && let CompiledSelect::Single(q1, h1) =
                compile_table_select(primary, t1, user_text, ground_matches, now, door, state)
            && let CompiledSelect::Single(q2, h2) =
                compile_table_select(alt_sel, t2, user_text, ground_matches, now, door, state)
            && q1 != q2
            && let (Ok(p1), Ok(p2)) = (serde_json::to_string(&q1), serde_json::to_string(&q2))
        {
            let (mut l1, mut l2) = if t1.name == t2.name {
                (
                    alt_read_chip_label(kind_label(&t1.name, 2), &q2, &q1, &h2, &h1),
                    alt_read_chip_label(kind_label(&t1.name, 2), &q1, &q2, &h1, &h2),
                )
            } else {
                (
                    Some(format_cross_table_chip(&t1.name, &h1)),
                    Some(format_cross_table_chip(&t2.name, &h2)),
                )
            };
            if l1.is_none() || l2.is_none() || l1 == l2 {
                let d1 = plan_qualifier(&q1);
                let d2 = plan_qualifier(&q2);
                if d1 != d2 {
                    l1 = Some(format!("{} ({d1})", format_cross_table_chip(&t1.name, &h1)));
                    l2 = Some(format!("{} ({d2})", format_cross_table_chip(&t2.name, &h2)));
                }
            }
            if let (Some(l1), Some(l2)) = (l1, l2)
                && l1 != l2
            {
                vec![
                    Chip {
                        id: "low_margin_primary".to_owned(),
                        label: l1,
                        kind: ChipKind::ResolveSlot,
                        payload: format!("run_query={p1}"),
                    },
                    Chip {
                        id: "low_margin_alt".to_owned(),
                        label: l2,
                        kind: ChipKind::ResolveSlot,
                        payload: format!("run_query={p2}"),
                    },
                ]
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        if chips.is_empty()
            && !alt_failed
            && prob.is_some_and(|p| p >= 0.55)
            && let Some(t1) = self.schema.table(&primary.table)
            && let CompiledSelect::Single(mut q1, mut h1) =
                compile_table_select(primary, t1, user_text, ground_matches, now, door, state)
        {
            conserve_txn_qualifier(&mut q1, &mut h1, user_text, ground_matches);
            apply_structural_read_upgrades(&mut q1, &mut h1, user_text, ground_matches, now);
            if let Ok(p1) = serde_json::to_string(&q1) {
                chips.push(Chip {
                    id: "low_margin_primary".to_owned(),
                    label: format!("Check {}", format_cross_table_chip(&t1.name, &h1)),
                    kind: ChipKind::ResolveSlot,
                    payload: format!("run_query={p1}"),
                });
            }
        }
        offer_query_chips(state, &chips);
        let text = match chips.len() {
            0 => "I'm not sure whether you're asking about your vault records or something general. Could you clarify?".to_owned(),
            1 => "I'm not sure whether you're asking about your vault records or something general. Pick below or clarify:".to_owned(),
            _ => "I'm not completely sure which lookup you meant. Pick one or rephrase:".to_owned(),
        };
        TurnOutcome::Answered {
            text,
            cards: Vec::new(),
            ran: Ran::Told,
            chips,
            guide: None,
            pending: None,
        }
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
            ran: Ran::Told,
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
            ran: Ran::Told,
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
                    && let Ok(query) = serde_json::from_str::<ReadPlan>(raw_val)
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
                    ran: Ran::Told,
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
        if raw_val.is_empty() {
            slots.remove(&slot_name);
        } else if let Some((name, index)) =
            slot_name.strip_suffix(']').and_then(|s| s.split_once('['))
        {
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
            proposal.fields = build_proposal_fields_with_titles(
                &proposal.calls,
                &[],
                state,
                &self.catalog,
                |id| {
                    door.lookup_entity(id)
                        .map(|e| e.title)
                        .filter(|t| !t.is_empty())
                },
            );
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
            TurnOutcome::proposed(next_question, state.proposal_choices.clone(), proposal)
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
            let results: Vec<EntityHandle> = committed_entities
                .iter()
                .filter(|e| !e.deleted && !e.kind.starts_with("locker") && e.kind != "measurement")
                .take(5)
                .enumerate()
                .map(|(i, e)| {
                    let mut h = e.clone();
                    h.handle = format!("@r{}", i + 1);
                    h
                })
                .collect();
            if !results.is_empty() {
                state.last_results = results;
            }
            state.promote_committed(committed_entities.clone(), line.clone());
        }
        Ok(outcome)
    }

    pub(crate) fn preview_write(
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
                    proposal.fields = build_proposal_fields_with_titles(
                        &proposal.calls,
                        &[],
                        state,
                        &self.catalog,
                        |id| {
                            door.lookup_entity(id)
                                .map(|e| e.title)
                                .filter(|t| !t.is_empty())
                        },
                    );
                }
                if proposal.editor_route.is_none() {
                    proposal.editor_route = editor_route_for_op(&proposal.op, &self.catalog);
                }
                if proposal.summary_lines.is_empty() {
                    proposal.summary_lines = preview.summary_lines;
                }
                state.proposal_choices.clear();
                state.last_proposal_summary = Some(text.clone());
                state.pending_proposal = Some(proposal.clone());
                on_event(TurnEvent::Pending(proposal.clone()));
                TurnOutcome::proposed(text, Vec::new(), proposal)
            }
            Err(err) => TurnOutcome::Answered {
                text: err.member_message(),
                cards: Vec::new(),
                ran: Ran::Told,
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
        match eval_forward_temporal(t, now) {
            Ok(eval) => {
                let window_label = plain_date_label(t, &eval, now.date());
                let filter_val = match &eval {
                    EvaluatedTemporal::Instant(s) => {
                        let end = s
                            .parse::<jiff::civil::DateTime>()
                            .ok()
                            .and_then(|dt| dt.checked_add(jiff::Span::new().minutes(1)).ok())
                            .map(|dt| dt.strftime("%Y-%m-%dT%H:%M").to_string())
                            .unwrap_or_else(|| s.clone());
                        format!("{s}..{end}")
                    }
                    EvaluatedTemporal::DateTimeRange { start, end }
                    | EvaluatedTemporal::DateRange { start, end } => format!("{start}..{end}"),
                    EvaluatedTemporal::Date(d) | EvaluatedTemporal::BeforeDate(d) => d.clone(),
                };
                let mut filters = BTreeMap::new();
                filters.insert("starts".to_owned(), SlotValue::Text(filter_val.clone()));
                let query = ReadPlan {
                    kind: "event".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters,
                    aggregate: None,
                    page: Some(CARD_CAP as u32),
                    marks_free_time: true,
                    ..Default::default()
                };
                *executed_query = Some(format!("free_at({filter_val})"));
                match door.execute_scoped_query(&query, state, tz) {
                    Ok(mut res) => {
                        let (open, busy): (Vec<&Card>, Vec<&Card>) =
                            res.cards.iter().partition(|c| c.qualifier == FREE_TIME);
                        let body = if !busy.is_empty() {
                            if let Some(summary) = free_gaps_summary(&eval, &busy) {
                                summary
                            } else {
                                let conflicts: Vec<String> =
                                    busy.iter().map(|c| summarize_card(c)).collect();
                                format!("No, you're busy then: {}.", conflicts.join(", "))
                            }
                        } else if open.is_empty() {
                            "Yes, you're free then.".to_owned()
                        } else {
                            let also: Vec<&str> = open.iter().map(|c| c.title.as_str()).collect();
                            format!("Yes, you're free then. Also that day: {}.", also.join(", "))
                        };
                        for card in &mut res.cards {
                            card.qualifier.clear();
                        }
                        TurnOutcome::Answered {
                            text: with_header(&window_label, &body),
                            cards: res.cards,
                            ran: Ran::Told,
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        }
                    }
                    Err(_detail) => {
                        *guard_status = Some("query_failed".to_owned());
                        TurnOutcome::Answered {
                            text:
                                "I couldn't run that lookup cleanly. Could you try rephrasing it?"
                                    .to_owned(),
                            cards: Vec::new(),
                            ran: Ran::Told,
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        }
                    }
                }
            }
            Err(e) => {
                *guard_status = Some("temporal_parse_error".to_owned());
                TurnOutcome::Answered {
                    text: format!("I couldn't resolve that time ({e})."),
                    cards: Vec::new(),
                    ran: Ran::Told,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_clashes_at(
        t: &str,
        now: &Zoned,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        guard_status: &mut Option<String>,
        executed_query: &mut Option<String>,
    ) -> TurnOutcome {
        match eval_forward_temporal(t, now) {
            Ok(eval) => {
                let window_label = plain_date_label(t, &eval, now.date());
                let filter_val = match &eval {
                    EvaluatedTemporal::Instant(s) => {
                        let end = s
                            .parse::<jiff::civil::DateTime>()
                            .ok()
                            .and_then(|dt| dt.checked_add(jiff::Span::new().minutes(1)).ok())
                            .map(|dt| dt.strftime("%Y-%m-%dT%H:%M").to_string())
                            .unwrap_or_else(|| s.clone());
                        format!("{s}..{end}")
                    }
                    EvaluatedTemporal::DateTimeRange { start, end }
                    | EvaluatedTemporal::DateRange { start, end } => format!("{start}..{end}"),
                    EvaluatedTemporal::Date(d) | EvaluatedTemporal::BeforeDate(d) => d.clone(),
                };
                let mut filters = BTreeMap::new();
                filters.insert("starts".to_owned(), SlotValue::Text(filter_val.clone()));
                let query = ReadPlan {
                    kind: "event".to_owned(),
                    within: None,
                    exclude: Vec::new(),
                    filters,
                    aggregate: None,
                    page: Some(50),
                    marks_free_time: true,
                    ..Default::default()
                };
                *executed_query = Some(format!("clashes_at({filter_val})"));
                match door.execute_scoped_query(&query, state, tz) {
                    Ok(res) => {
                        let timed: Vec<(&Card, (jiff::civil::DateTime, jiff::civil::DateTime))> =
                            res.cards
                                .iter()
                                .filter(|c| {
                                    c.qualifier != FREE_TIME
                                        && !c.subtitle.to_ascii_lowercase().contains(" cancelled")
                                })
                                .filter_map(|c| Some((c, parse_event_span(&c.subtitle)?)))
                                .collect();
                        let mut clashes: Vec<String> = Vec::new();
                        let mut clash_ids: BTreeSet<String> = BTreeSet::new();
                        for i in 0..timed.len() {
                            for j in (i + 1)..timed.len() {
                                let (ca, (sa, ea)) = timed[i];
                                let (cb, (sb, eb)) = timed[j];
                                if sa < eb && sb < ea {
                                    clashes.push(format!(
                                        "{} overlaps {}",
                                        summarize_card(ca),
                                        summarize_card(cb)
                                    ));
                                    clash_ids.insert(ca.id.clone());
                                    clash_ids.insert(cb.id.clone());
                                }
                            }
                        }
                        let mut cards: Vec<Card> = res
                            .cards
                            .into_iter()
                            .filter(|c| clash_ids.contains(&c.id))
                            .collect();
                        for card in &mut cards {
                            card.qualifier.clear();
                        }
                        let body = if clashes.is_empty() {
                            "No clashes.".to_owned()
                        } else {
                            format!("Yes, you have a clash: {}.", clashes.join("; "))
                        };
                        TurnOutcome::Answered {
                            text: with_header(&window_label, &body),
                            cards,
                            ran: Ran::Told,
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        }
                    }
                    Err(_detail) => {
                        *guard_status = Some("query_failed".to_owned());
                        TurnOutcome::Answered {
                            text:
                                "I couldn't run that lookup cleanly. Could you try rephrasing it?"
                                    .to_owned(),
                            cards: Vec::new(),
                            ran: Ran::Told,
                            chips: Vec::new(),
                            guide: None,
                            pending: None,
                        }
                    }
                }
            }
            Err(e) => {
                *guard_status = Some("temporal_parse_error".to_owned());
                TurnOutcome::Answered {
                    text: format!("I couldn't resolve that time ({e})."),
                    cards: Vec::new(),
                    ran: Ran::Told,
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
        ground_matches: &[crate::ground::VaultMatch],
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
            let text = if eval_expr_is_date_math(&prog.expr) {
                "I'm not sure I read the exact date for that calculation. Could you rephrase?"
            } else {
                "I'm not sure I read those numbers clearly. Could you rephrase?"
            };
            return TurnOutcome::Answered {
                text: text.to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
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
                    detail: "I couldn't run that lookup directly. Could you rephrase it?"
                        .to_owned(),
                };
            };
            let query_and_header =
                match compile_table_select(sel, table, user_text, ground_matches, now, door, state)
                {
                    CompiledSelect::Single(q, header) => (*q, header),
                    CompiledSelect::Error(detail) => {
                        *guard_status = Some("schema_rejected".to_owned());
                        return TurnOutcome::Answered {
                            text: detail,
                            cards: Vec::new(),
                            ran: Ran::Told,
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
                Ok(found) => found,
                Err(_detail) => {
                    *guard_status = Some("query_failed".to_owned());
                    return TurnOutcome::Answered {
                        text: "I couldn't run that lookup cleanly. Could you try rephrasing it?"
                            .to_owned(),
                        cards: Vec::new(),
                        ran: Ran::Told,
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    };
                }
            };
            if let Some((qty, desc)) = bound {
                let note = if desc.trim().is_empty() {
                    qty.format_human()
                } else {
                    desc
                };
                regs.push(qty);
                headers.push(header);
                receipts.push(note);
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
                receipts.push(zero.format_human());
                regs.push(zero);
                headers.push(header);
            } else {
                *executed_query = Some(prog.to_string());
                return TurnOutcome::Answered {
                    text: with_header(&header, NOTHING_FOUND),
                    cards: Vec::new(),
                    ran: Ran::Told,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                };
            }
        }

        let roll_future =
            matches!(prog.expr, EvalExpr::Weekday(_)) && !has_past_tense_weekday_cue(user_text);
        let prev_qty = state.last_scalar.as_deref().and_then(parse_prev_scalar);
        match eval_eval_expr_with_prev(&prog.expr, &regs, prev_qty.as_ref(), now, roll_future) {
            Ok(mut result) => {
                if is_between_date_question(user_text)
                    && let Quantity::Physical {
                        value,
                        unit: DimUnit::Day,
                    } = &mut result
                    && value.format_human().starts_with('-')
                    && let Some(abs_val) = value.negate()
                {
                    *value = abs_val;
                }
                if let Some(scalar) = numeric_scalar_from_quantity(&result) {
                    state.last_scalar = Some(scalar);
                }
                *executed_query = Some(prog.to_string());
                let text = if prog.bindings.is_empty() {
                    let shown = result.format_human();
                    match &prog.expr {
                        EvalExpr::Today => format!("Today\n\n{shown}"),
                        EvalExpr::Weekday(_) => match &result {
                            Quantity::WeekdayName { date, weekday } => {
                                format!("{} is a {weekday}.", spoken_date(*date))
                            }
                            _ => shown,
                        },
                        expr => with_header(&plain_expression(expr).unwrap_or_default(), &shown),
                    }
                } else {
                    headers.retain(|h| !h.is_empty());
                    with_header(
                        &headers.join(" · "),
                        &format!("{} ({})", result.format_human(), receipts.join("; ")),
                    )
                };
                TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    ran: Ran::Told,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
            Err(msg) => {
                *guard_status = Some(
                    if msg.starts_with("I couldn't combine a calendar date") {
                        "unit_mismatch"
                    } else {
                        "math_failed"
                    }
                    .to_owned(),
                );
                TurnOutcome::Answered {
                    text: msg,
                    cards: Vec::new(),
                    ran: Ran::Told,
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
        ocr_lines: &[String],
        prev_stmt: Option<&str>,
        ground_matches: &[crate::ground::VaultMatch],
        now: &Zoned,
        _model: &dyn Model,
        _cancel: CancelFlag,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        guard_status: &mut Option<String>,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        let mut effective_sel = sel.clone();
        if user_asks_monthly_cost(user_text) {
            effective_sel.filter = effective_sel
                .filter
                .take()
                .and_then(|f| strip_during_phrase(f, "month after next"));
        }
        if user_asks_month_before(user_text)
            && let Some(prev_month) =
                prev_stmt.and_then(|p| resolve_month_before_from_prev(p, now.date()))
        {
            let prev_is_specific = prev_stmt
                .map(str::to_ascii_lowercase)
                .is_some_and(|p| p.contains("during(") && !p.contains("during('this month')"));
            let mut replaced = false;
            effective_sel.filter = effective_sel.filter.take().map(|f| {
                rewrite_month_before_filter(f, &prev_month, prev_is_specific, &mut replaced)
            });
            if !replaced {
                let d = BoolExpr::During(prev_month);
                effective_sel.filter = Some(match effective_sel.filter.take() {
                    Some(existing) => BoolExpr::And(Box::new(existing), Box::new(d)),
                    None => d,
                });
            }
        }
        let sel = &effective_sel;
        if let Some(outcome) =
            self.run_pointed_item(sel, user_text, door, state, tz, executed_query, on_event)
        {
            return Ok(outcome);
        }
        if let Some(outcome) = self.run_container_read(
            sel,
            ground_matches,
            door,
            state,
            tz,
            executed_query,
            on_event,
        ) {
            return Ok(outcome);
        }
        if sel.table == "vault" {
            return Ok(self.run_vault_select(
                sel,
                user_text,
                ocr_lines,
                prev_stmt,
                now,
                door,
                state,
                tz,
                guard_status,
                executed_query,
                on_event,
            ));
        }
        let Some(table) = self.schema.table(&sel.table) else {
            return Ok(TurnOutcome::Refused {
                reason: "unknown_table".to_owned(),
                detail: "I couldn't run that lookup directly. Could you rephrase it?".to_owned(),
            });
        };

        let compiled =
            compile_table_select(sel, table, user_text, ground_matches, now, door, state);
        if !matches!(compiled, CompiledSelect::Error(_)) {
            let sel_stmt = Statement::Select(SelectStmt::Table(Box::new(sel.clone())));
            if ungrounded_temporal(&sel_stmt, user_text, ocr_lines, prev_stmt, now).is_some() {
                *guard_status = Some("temporal_ungrounded".to_owned());
                return Ok(TurnOutcome::Answered {
                    text: "I wasn't sure which date or time range to use for that. Could you specify the date or period?".to_owned(),
                    cards: Vec::new(),
                    ran: Ran::Told,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                });
            }
        }
        Ok(match compiled {
            CompiledSelect::Single(mut query, mut header) => {
                conserve_txn_qualifier(&mut query, &mut header, user_text, ground_matches);
                apply_structural_read_upgrades(
                    &mut query,
                    &mut header,
                    user_text,
                    ground_matches,
                    now,
                );
                *executed_query = Some(if query.kind != table.name {
                    centraid_domain::chat_dialect::select_cols("*", &query.kind)
                } else {
                    sel.to_string()
                });
                let mut outcome = self.run_query(&query, door, state, tz, Some(&header), on_event);
                if let TurnOutcome::Answered { ref cards, .. } = outcome
                    && let Some(doc_match) =
                        exclusive_body_match(user_text, &query, cards, ground_matches)
                {
                    let mut doc_filters = BTreeMap::new();
                    doc_filters.insert(
                        "id".to_owned(),
                        SlotValue::Text(doc_match.entity_id.clone()),
                    );
                    let doc_plan = ReadPlan {
                        kind: doc_match.kind.clone(),
                        filters: doc_filters,
                        page: Some(1),
                        ..Default::default()
                    };
                    let doc_out = self.run_query(
                        &doc_plan,
                        door,
                        state,
                        tz,
                        Some(&doc_match.title),
                        on_event,
                    );
                    if let TurnOutcome::Answered {
                        text: mut doc_text,
                        cards: doc_cards,
                        chips,
                        guide,
                        pending,
                        ..
                    } = doc_out
                        && !doc_cards.is_empty()
                    {
                        if let Some(quoted) = extract_document_quotes(door, &doc_cards, user_text) {
                            doc_text = format!("{quoted}\n\n{doc_text}");
                        }
                        *executed_query = Some(centraid_domain::chat_dialect::select_cols(
                            "*",
                            &doc_match.kind,
                        ));
                        return Ok(TurnOutcome::Answered {
                            text: doc_text,
                            cards: doc_cards,
                            ran: Ran::Told,
                            chips,
                            guide,
                            pending,
                        });
                    }
                }
                if sel.table == "event"
                    && query.kind == "event"
                    && query.aggregate.is_none()
                    && matches!(&outcome, TurnOutcome::Answered { cards, .. } if cards.is_empty())
                    && asks_about_birthday(user_text)
                    && let Some(person_plan) = birthday_person_plan(&query, ground_matches, state)
                {
                    let mut p_out = self.run_query(&person_plan, door, state, tz, None, on_event);
                    if let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = p_out
                        && !cards.is_empty()
                    {
                        let details: Vec<String> = cards
                            .iter()
                            .filter_map(|c| requested_person_details(c, user_text, &[]))
                            .collect();
                        if !details.is_empty() {
                            *text = details.join("\n");
                            outcome = p_out;
                        }
                    }
                }
                if query.kind == "person"
                    && query.aggregate.is_none()
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                    && (1..=CARD_CAP).contains(&cards.len())
                    && cards.iter().all(|c| c.entity == "person")
                {
                    let details: Vec<String> = cards
                        .iter()
                        .filter_map(|c| requested_person_details(c, user_text, &sel.columns))
                        .collect();
                    if !details.is_empty() {
                        let joined = details.join("\n");
                        *text = if details.len() == 1 && joined.starts_with(&header) {
                            joined
                        } else {
                            with_header(&header, &joined)
                        };
                    }
                    if cards.len() <= 3 {
                        let mut extra_lines = Vec::new();
                        for c in cards {
                            if let Some(body) = door.full_record_text("person", &c.id) {
                                let qwords: BTreeSet<String> = normalized_words(user_text)
                                    .into_iter()
                                    .filter(|w| w.chars().count() >= 4)
                                    .collect();
                                let spaced_q =
                                    crate::turn_guards::normalize_spaced_words(user_text);
                                let asks_detail = [
                                    " what ",
                                    " who ",
                                    " where ",
                                    " when ",
                                    " allergic ",
                                    " mentor ",
                                    " can't ",
                                    " cant ",
                                    " eat ",
                                    " drink ",
                                    " note ",
                                    " met ",
                                    " know ",
                                ]
                                .iter()
                                .any(|k| spaced_q.contains(k));
                                for raw_line in body.lines() {
                                    let line = raw_line.trim();
                                    let is_fact_line = line.starts_with("Notes:")
                                        || line.starts_with("Linked notes:")
                                        || line.starts_with("Relationships:")
                                        || line.starts_with("Met:");
                                    if !is_fact_line {
                                        continue;
                                    }
                                    let lw = normalized_words(line);
                                    let matches_q = lw.iter().any(|w| qwords.contains(w));
                                    if (matches_q || asks_detail) && !text.contains(line) {
                                        extra_lines.push(if cards.len() == 1 {
                                            line.to_owned()
                                        } else {
                                            format!("{} — {line}", c.title)
                                        });
                                    }
                                }
                            }
                        }
                        if !extra_lines.is_empty() {
                            text.push('\n');
                            text.push_str(&extra_lines.join("\n"));
                        }
                    }
                }
                if query.kind == "task"
                    && query.aggregate.is_none()
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                    && cards.len() == 1
                    && cards[0].entity == "task"
                    && cards[0].subtitle.trim().is_empty()
                {
                    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
                    let asks_done = (spaced.starts_with(" have i ")
                        || spaced.starts_with(" did i ")
                        || spaced.starts_with(" is "))
                        && (spaced.contains(" done ")
                            || spaced.contains(" ticked ")
                            || spaced.contains(" checked ")
                            || spaced.contains(" finished ")
                            || spaced.contains(" packed "));
                    let lower_text = text.to_ascii_lowercase();
                    if asks_done
                        && !lower_text.contains("done")
                        && !lower_text.contains("open")
                        && !lower_text.contains("completed")
                    {
                        if let Some(stripped) = text.strip_suffix('.') {
                            *text = format!("{stripped} (still open).");
                        } else {
                            text.push_str(" (still open)");
                        }
                    }
                }
                if query.kind == "event"
                    && query.aggregate.is_none()
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                {
                    enrich_repeating_events_text(door, cards, text);
                }
                if query.kind == "event"
                    && query.aggregate.is_none()
                    && user_asks_days_until(user_text)
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                    && cards.len() == 1
                    && cards[0].entity == "event"
                    && let Some(event_date) = first_iso_date(&cards[0].subtitle).or_else(|| {
                        door.read_scalar_time("event", &cards[0].id)
                            .and_then(|iso| first_iso_date(&iso))
                    })
                {
                    let days = (event_date - now.date()).get_days();
                    let prefix = match days {
                        0 => "Today".to_owned(),
                        1 => "In 1 day".to_owned(),
                        -1 => "1 day ago".to_owned(),
                        d if d > 1 => format!("In {d} days"),
                        d => format!("{} days ago", -d),
                    };
                    if !text
                        .to_ascii_lowercase()
                        .starts_with(&prefix.to_ascii_lowercase())
                    {
                        *text = format!("{prefix}\n\n{text}");
                    }
                }
                let mut formatted_checklist = false;
                if query.kind == "note"
                    && query.aggregate.is_none()
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                    && cards.len() == 1
                    && cards[0].entity == "note"
                    && let Some(full) = door.note_body(&cards[0].id)
                    && let Some(checklist) =
                        format_checklist_for_query(&cards[0].title, &full, user_text)
                {
                    *text = with_header(&header, &checklist);
                    formatted_checklist = true;
                }
                let is_short_note = matches!(
                    &outcome,
                    TurnOutcome::Answered { cards, .. }
                        if cards.len() == 1
                            && cards[0].entity == "note"
                            && !cards[0].subtitle.trim().is_empty()
                            && cards[0].subtitle.trim().chars().count() <= 160
                            && door
                                .full_record_text("note", &cards[0].id)
                                .is_none_or(|body| body.trim().chars().count() <= 200)
                );
                if !formatted_checklist
                    && !is_short_note
                    && query.aggregate.is_none()
                    && user_asks_free_text_detail(user_text)
                    && let TurnOutcome::Answered {
                        ref mut text,
                        ref cards,
                        ..
                    } = outcome
                    && cards
                        .iter()
                        .any(|c| matches!(c.entity.as_str(), "note" | "document"))
                    && let Some(quoted) = extract_document_quotes(door, cards, user_text)
                {
                    *text = format!("{quoted}\n\n{text}");
                }
                outcome
            }
            CompiledSelect::Compare(branches, header) => {
                *executed_query = Some(sel.to_string());
                let mut all_cards = Vec::new();
                let mut parts = Vec::new();
                for (label, q) in branches {
                    let res = match door.execute_scoped_query(&q, state, tz) {
                        Ok(res) => res,
                        Err(_detail) => {
                            *guard_status = Some("query_failed".to_owned());
                            return Ok(TurnOutcome::Answered {
                                text: "I couldn't run that lookup cleanly. Could you try rephrasing it?".to_owned(),
                                cards: Vec::new(),
                                ran: Ran::Told,
                                chips: Vec::new(),
                                guide: None,
                                pending: None,
                            });
                        }
                    };
                    let summary = res.summary.unwrap_or_else(|| {
                        if res.working_set.total_count == 0 {
                            "0".to_owned()
                        } else {
                            format!("{} matching", res.working_set.total_count)
                        }
                    });
                    parts.push(format!("{label}: {summary}"));
                    for c in res.cards {
                        if all_cards.len() < CARD_CAP
                            && !all_cards.iter().any(|seen: &Card| seen.id == c.id)
                        {
                            all_cards.push(c);
                        }
                    }
                }
                if !all_cards.is_empty() {
                    on_event(TurnEvent::Cards(all_cards.clone()));
                }
                TurnOutcome::Answered {
                    text: with_header(&header, &parts.join("\n")),
                    cards: all_cards,
                    ran: Ran::Told,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
            CompiledSelect::Error(detail) => {
                *guard_status = Some("schema_rejected".to_owned());
                TurnOutcome::Answered {
                    text: detail,
                    cards: Vec::new(),
                    ran: Ran::Told,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn run_vault_select(
        &self,
        sel: &TableSelect,
        user_text: &str,
        ocr_lines: &[String],
        prev_stmt: Option<&str>,
        now: &Zoned,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        guard_status: &mut Option<String>,
        executed_query: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let (Some(filter), Some(ReadScope::Search(kinds))) = (
            vault_filter(sel),
            self.schema.table(&sel.table).map(|t| &t.scope),
        ) else {
            return TurnOutcome::Answered {
                text: VAULT_FILTERS_UNSUPPORTED.to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
        };
        if ungrounded_temporal(
            &Statement::Select(SelectStmt::Table(Box::new(sel.clone()))),
            user_text,
            ocr_lines,
            prev_stmt,
            now,
        )
        .is_some()
        {
            *guard_status = Some("temporal_ungrounded".to_owned());
            return TurnOutcome::Answered {
                text: "I wasn't sure which date or time range to use for that. Could you specify the date or period?".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
        }
        *executed_query = Some(sel.to_string());
        let (about_term, kind_filter) = match filter {
            VaultFilter::During(raw) => {
                let normalized = normalize_past_weekday(raw, user_text);
                return self.run_vault_digest(&normalized, now, door, state, tz, on_event);
            }
            VaultFilter::Named { term, kind } => (term, kind),
        };
        let allowed = kind_filter
            .as_ref()
            .map_or(kinds.as_slice(), std::slice::from_ref);
        let hits = door.resolve_mention(about_term, allowed, state);
        let mut by_kind: BTreeMap<String, Vec<CeixHit>> = BTreeMap::new();
        let mut inside = Vec::new();
        for hit in hits {
            if hit.kind == "locker_item" || !allowed.contains(&hit.kind.as_str()) {
                continue;
            }
            if let Some(line) = &hit.line {
                inside.push(format!("{}: {}", hit.title, strip_wiki_links(line)));
            }
            by_kind.entry(hit.kind.clone()).or_default().push(hit);
        }
        let mut cards = Vec::new();
        let mut lines = Vec::new();
        for (kind, items) in &by_kind {
            let named: Vec<&str> = items
                .iter()
                .filter(|h| h.line.is_none())
                .map(|h| h.title.as_str())
                .collect();
            if !named.is_empty() {
                let label = kind_label(kind, named.len() as u64);
                let titles: Vec<&str> = named.iter().take(4).copied().collect();
                lines.push(format!("{} {label}: {}", named.len(), titles.join(", ")));
            }
        }
        lines.extend(inside.iter().take(4).cloned());
        for items in by_kind.values() {
            for h in items
                .iter()
                .filter(|h| h.line.is_none())
                .chain(items.iter().filter(|h| h.line.is_some()))
            {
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
        let header = capitalised(about_term);
        let body = if lines.is_empty() {
            "I found no matches in the records I can search.".to_owned()
        } else {
            lines.join("\n")
        };
        TurnOutcome::Answered {
            text: with_header(&header, &body),
            cards,
            ran: Ran::Told,
            chips: Vec::new(),
            guide: None,
            pending: None,
        }
    }

    fn run_vault_digest(
        &self,
        raw_during: &str,
        now: &Zoned,
        door: &dyn VaultDoor,
        state: &SessionState,
        tz: &str,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let Ok((range, label)) = eval_temporal_filter(raw_during, now) else {
            return TurnOutcome::Answered {
                text: "I couldn’t tell which dates to use for the summary.".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            };
        };
        on_event(TurnEvent::Activity {
            app: "vault".to_owned(),
            op: "vault.digest".to_owned(),
        });
        let mut sections = Vec::new();
        let mut cards = Vec::new();

        let events_plan = ReadPlan {
            kind: "event".to_owned(),
            filters: BTreeMap::from([("starts".to_owned(), SlotValue::Text(range.clone()))]),
            sort: Some("starts_asc".to_owned()),
            page: Some(3),
            ..Default::default()
        };
        if let Ok(res) = door.execute_scoped_query(&events_plan, state, tz)
            && res.working_set.total_count > 0
        {
            let names: Vec<String> = res.cards.iter().take(3).map(summarize_card).collect();
            sections.push(format!(
                "Calendar ({}): {}",
                res.working_set.total_count,
                names.join(", ")
            ));
            for c in res.cards.into_iter().take(3) {
                cards.push(c);
            }
        }

        let tasks_plan = ReadPlan {
            kind: "task".to_owned(),
            filters: BTreeMap::from([
                ("status".to_owned(), SlotValue::Enum("open".to_owned())),
                ("due".to_owned(), SlotValue::Text(range.clone())),
            ]),
            sort: Some("due_asc".to_owned()),
            page: Some(3),
            ..Default::default()
        };
        if let Ok(res) = door.execute_scoped_query(&tasks_plan, state, tz)
            && res.working_set.total_count > 0
        {
            let names: Vec<String> = res.cards.iter().take(3).map(summarize_card).collect();
            sections.push(format!(
                "Reminders ({} due): {}",
                res.working_set.total_count,
                names.join(", ")
            ));
            for c in res.cards.into_iter().take(3) {
                if cards.len() < CARD_CAP {
                    cards.push(c);
                }
            }
        }

        let spend_plan = ReadPlan {
            kind: "txn".to_owned(),
            filters: BTreeMap::from([
                ("flow".to_owned(), SlotValue::Enum("out".to_owned())),
                ("posted_on".to_owned(), SlotValue::Text(range.clone())),
            ]),
            aggregate: Some("sum".to_owned()),
            agg_field: Some("amount".to_owned()),
            ..Default::default()
        };
        if let Ok(res) = door.execute_scoped_query(&spend_plan, state, tz)
            && res.working_set.total_count > 0
            && let Some(sum) = res.summary
        {
            sections.push(format!("Spending: {sum}"));
        }

        let steps_plan = ReadPlan {
            kind: "measurement".to_owned(),
            filters: BTreeMap::from([
                ("metric".to_owned(), SlotValue::Text("steps".to_owned())),
                ("day".to_owned(), SlotValue::Text(range)),
            ]),
            aggregate: Some("sum".to_owned()),
            agg_field: Some("value".to_owned()),
            ..Default::default()
        };
        if let Ok(res) = door.execute_scoped_query(&steps_plan, state, tz)
            && res.working_set.total_count > 0
            && let Some(sum) = res.summary
        {
            sections.push(format!("Steps: {sum}"));
        }

        if !cards.is_empty() {
            on_event(TurnEvent::Cards(cards.clone()));
        }
        let body = if sections.is_empty() {
            "I found no events, due reminders, spending or steps for that period.".to_owned()
        } else {
            sections.join("\n")
        };
        TurnOutcome::Answered {
            text: with_header(&label, &body),
            cards,
            ran: Ran::Told,
            chips: Vec::new(),
            guide: None,
            pending: None,
        }
    }

    fn read_app(&self, kind: &str) -> String {
        self.catalog
            .read(kind)
            .map_or_else(|| "vault".to_owned(), |r| r.app.clone())
    }

    fn planned_app(&self, table: &str) -> Option<String> {
        if table == "vault" {
            return None;
        }
        let table = self.schema.table(table)?;
        (table.app != "locker").then(|| self.read_app(&table.name))
    }

    pub(crate) fn run_query(
        &self,
        query: &ReadPlan,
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
        let app = self.read_app(effective_kind);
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
                        ran: Ran::Told,
                        chips: Vec::new(),
                        guide: None,
                        pending: None,
                    };
                }

                let set_for_ran = result.working_set.clone();
                let _set_handle = state.register_working_set(result.working_set);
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
                            .filter(|e| e.kind != "measurement" && !e.title.trim().is_empty())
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
                if query.group_by.is_none()
                    && matches!(
                        query.aggregate.as_deref(),
                        Some("sum" | "avg" | "count" | "min" | "max")
                    )
                    && let Some(scalar) = result
                        .summary
                        .as_deref()
                        .and_then(extract_scalar_number_string)
                {
                    state.last_scalar = Some(scalar);
                }
                let note = (query.aggregate.is_none() && !result.cards.is_empty())
                    .then(|| result.summary.take())
                    .flatten();
                let body = if total == 1
                    && result.cards.len() == 1
                    && result.cards[0].entity == "note"
                    && let Some(full) = door.note_body(&result.cards[0].id)
                    && let Some(checklist) = format_checklist_summary(&result.cards[0].title, &full)
                {
                    checklist
                } else {
                    let mut base = result.summary.take().unwrap_or_else(|| {
                        format_query_summary(query, &kind, total, &result.cards)
                    });
                    if (total == 1 || query.limit == Some(1))
                        && result.cards.len() == 1
                        && result.cards[0].entity == "document"
                        && !result.cards[0].subtitle.trim().is_empty()
                    {
                        let excerpt = clean_excerpt(&result.cards[0].subtitle, 160);
                        let folder = result.cards[0]
                            .said
                            .split(" · ")
                            .map(str::trim)
                            .find(|s| s.starts_with("in "));
                        if !excerpt.is_empty() {
                            base = if total == 1 {
                                match folder {
                                    Some(seg) => format!(
                                        "Found 1 document: {} ({seg}) — {excerpt}",
                                        result.cards[0].title
                                    ),
                                    None => format!(
                                        "Found 1 document: {} — {excerpt}",
                                        result.cards[0].title
                                    ),
                                }
                            } else {
                                match folder {
                                    Some(seg) => {
                                        format!("{} ({seg}) — {excerpt}", result.cards[0].title)
                                    }
                                    None => format!("{} — {excerpt}", result.cards[0].title),
                                }
                            };
                        }
                    } else if query.kind == "txn"
                        && query.aggregate.is_none()
                        && query.limit.is_none()
                        && total > 1
                        && query.filters.get("flow") == Some(&SlotValue::Enum("out".to_owned()))
                    {
                        let mut sum_plan = query.clone();
                        sum_plan.sort = None;
                        sum_plan.aggregate = Some("sum".to_owned());
                        sum_plan.agg_field = Some("amount".to_owned());
                        sum_plan
                            .filters
                            .entry("posted_on".to_owned())
                            .or_insert_with(all_time_window);
                        if let Ok(sum_res) = door.execute_scoped_query(&sum_plan, state, tz)
                            && let Some(total_str) = sum_res
                                .summary
                                .as_deref()
                                .and_then(|summary| summary.lines().next())
                        {
                            base = format!("Total: {total_str}\n{base}");
                        }
                    }
                    if query.aggregate.as_deref() == Some("count") {
                        base = singular_count(&kind, base);
                    }
                    base
                };
                let body = match note {
                    Some(note) => format!("{note}\n{body}"),
                    None => body,
                };
                let text = match header {
                    Some(h) if !h.is_empty() && !body.starts_with(h) => format!("{h}\n\n{body}"),
                    _ => body,
                };
                let ran = if query.group_by.is_some()
                    || query.marks_free_time
                    || query.kind == "page"
                {
                    Ran::Told
                } else {
                    let reduced = query.aggregate.clone().map(|op| Reduced {
                        op,
                        field: match query.filters.get("field") {
                            Some(SlotValue::Enum(field) | SlotValue::Text(field)) => field.clone(),
                            _ => String::new(),
                        },
                    });
                    Ran::Read {
                        set: Box::new(set_for_ran),
                        reduced,
                        shared_name: None,
                    }
                };
                TurnOutcome::Answered {
                    text,
                    cards: result.cards,
                    ran,
                    chips: Vec::new(),
                    guide: None,
                    pending: None,
                }
            }
            Err(_detail) => TurnOutcome::Answered {
                text: "I couldn't run that lookup cleanly. Could you try rephrasing it?".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            },
        }
    }

    fn dedup_steps(steps: Vec<DoStep>) -> Vec<DoStep> {
        if steps.iter().any(|s| {
            s.args
                .iter()
                .any(|(_, v)| matches!(v, DoValue::Ref(RefTarget::Step(_))))
        }) {
            return steps;
        }
        let mut out = Vec::with_capacity(steps.len());
        for step in steps {
            if !out.contains(&step) {
                out.push(step);
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn run_do(
        &self,
        steps: Vec<DoStep>,
        user_text: &str,
        ocr_lines: &[String],
        prev_stmt: Option<&str>,
        ground_matches: &[crate::ground::VaultMatch],
        has_vision: bool,
        lexed: &LexedTurn,
        now: &Zoned,
        prob: Option<f32>,
        clarify_prob: Option<f32>,
        alternate: &mut Alternate<'_>,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        guard_status: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        if !exempt_from_send_boundary(&steps)
            && !is_compose_request(user_text)
            && is_external_send_request(user_text)
        {
            *guard_status = Some("external_send_boundary".to_owned());
            return Ok(TurnOutcome::Answered {
                text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }

        let steps = Self::dedup_steps(steps);
        if restores_unasked(&steps, user_text) {
            *guard_status = Some("unexpected_restore".to_owned());
            return Ok(plain_answer(UNASKED_RESTORE));
        }
        const HIGH_CONF_EXEMPT_OPS: &[&str] = &[
            "entity.trash",
            "category.delete",
            "event.cancel",
            "tag.remove",
            "note.remove_item",
        ];
        let high_conf = prob.is_some_and(|p| p >= LOW_MARGIN_DESTRUCTIVE_PROB);
        let only_exempt_destructive = steps
            .iter()
            .filter(|s| is_destructive_op(&s.op))
            .all(|s| HIGH_CONF_EXEMPT_OPS.contains(&s.op.as_str()));
        let target_is_named = |step: &DoStep| {
            step.args.iter().any(|(_, value)| match value {
                DoValue::Ref(RefTarget::Name(name)) => {
                    !name.is_empty() && said_phrase(user_text, name)
                }
                DoValue::Ref(RefTarget::Match(n)) => usize::from(*n)
                    .checked_sub(1)
                    .and_then(|idx| ground_matches.get(idx))
                    .is_some_and(|item| {
                        !item.overlap_words.is_empty() || said_phrase(user_text, &item.title)
                    }),
                DoValue::Ref(RefTarget::It) => state.focus_entity.is_some(),
                DoValue::Ref(RefTarget::Result(n)) => usize::from(*n)
                    .checked_sub(1)
                    .is_some_and(|idx| idx < state.last_results.len()),
                _ => false,
            })
        };
        let denied = steps
            .iter()
            .any(|s| is_destructive_op(&s.op) || s.op == "note.remove_item")
            && crate::turn_guards::denies_destructive_change(user_text);
        let destructive_blocked = denied
            || (steps.iter().any(|s| is_destructive_op(&s.op))
                && if high_conf
                    && only_exempt_destructive
                    && steps
                        .iter()
                        .filter(|s| is_destructive_op(&s.op))
                        .all(target_is_named)
                {
                    is_information_seeking_question(user_text)
                        || is_pure_lookup_or_add_without_destructive_cue(user_text)
                } else {
                    !user_asks_for_destructive(user_text)
                });
        if destructive_blocked {
            *guard_status = Some("unexpected_destructive".to_owned());
            let chips = if !denied && write_is_grounded(&steps, user_text) {
                self.try_soft_write_preview_chip(
                    &steps,
                    user_text,
                    ocr_lines,
                    prev_stmt,
                    ground_matches,
                    now,
                    prob,
                    LOW_MARGIN_DESTRUCTIVE_PROB,
                    door,
                    state,
                )
            } else {
                Vec::new()
            };
            let text = if chips.is_empty() {
                "I wasn't sure you wanted to delete or cancel anything. Could you confirm what you'd like to change?".to_owned()
            } else {
                "I wasn't sure you wanted to delete or cancel anything. Pick below to preview it, or clarify:".to_owned()
            };
            return Ok(TurnOutcome::Answered {
                text,
                cards: Vec::new(),
                ran: Ran::Told,
                chips,
                guide: None,
                pending: None,
            });
        }
        if !has_vision
            && ocr_lines.is_empty()
            && state.pending_proposal.is_none()
            && !write_is_grounded(&steps, user_text)
        {
            *guard_status = Some("write_ungrounded".to_owned());
            let chips = self.try_soft_write_preview_chip(
                &steps,
                user_text,
                ocr_lines,
                prev_stmt,
                ground_matches,
                now,
                prob,
                0.55,
                door,
                state,
            );
            let text = if chips.is_empty() {
                "It sounds like you might be asking to look something up rather than make a change. Did you want me to search your vault or save a new entry?".to_owned()
            } else {
                "It sounds like you might be asking to look something up rather than make a change. Pick below to preview this change, or ask to search instead:".to_owned()
            };
            return Ok(TurnOutcome::Answered {
                text,
                cards: Vec::new(),
                ran: Ran::Told,
                chips,
                guide: None,
                pending: None,
            });
        }
        let remove_blocked = steps.iter().any(|s| s.op == "note.remove_item")
            && if high_conf
                && steps
                    .iter()
                    .filter(|s| s.op == "note.remove_item")
                    .all(target_is_named)
            {
                is_information_seeking_question(user_text)
                    || is_pure_additive_note_request(user_text)
            } else {
                !user_asks_to_remove(user_text)
            };
        if remove_blocked {
            *guard_status = Some("unexpected_remove".to_owned());
            let chips = self.try_soft_write_preview_chip(
                &steps,
                user_text,
                ocr_lines,
                prev_stmt,
                ground_matches,
                now,
                prob,
                0.55,
                door,
                state,
            );
            let text = if chips.is_empty() {
                "It sounds like you wanted to add items rather than remove them. Could you rephrase?".to_owned()
            } else {
                "It sounds like you wanted to add items rather than remove them. Pick below to preview the removal anyway, or rephrase:".to_owned()
            };
            return Ok(TurnOutcome::Answered {
                text,
                cards: Vec::new(),
                ran: Ran::Told,
                chips,
                guide: None,
                pending: None,
            });
        }
        if has_slot_type_mismatch(&steps, user_text, lexed) {
            *guard_status = Some("slot_type_mismatch".to_owned());
            return Ok(TurnOutcome::Answered {
                text: "I wasn't sure how to save that contact detail cleanly. Could you rephrase or add it directly in People?".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }

        if let Some(dup_outcome) = maybe_duplicate_note_choice(&steps, door, state) {
            *guard_status = Some("duplicate_title_clarify".to_owned());
            let (proposal, chips, text) = dup_outcome;
            state.proposal_choices = chips.clone();
            state.pending_proposal = Some(proposal.clone());
            on_event(TurnEvent::Pending(proposal.clone()));
            return Ok(TurnOutcome::Answered {
                text,
                cards: Vec::new(),
                ran: Ran::Told,
                chips,
                guide: None,
                pending: Some(Box::new(proposal)),
            });
        }

        let Some(steps) = steps
            .into_iter()
            .map(|step| rewrite_future_touch_to_event(step, user_text, ground_matches, now))
            .collect::<Option<Vec<_>>>()
        else {
            *guard_status = Some("do_lowering_error".to_owned());
            return Ok(plain_answer(
                "Should I log a past catch-up in People or schedule a new event in Calendar?",
            ));
        };

        if let Some(patched) = state
            .pending_proposal
            .as_ref()
            .and_then(|p| try_patch_pending_proposal(p, Some(&steps), user_text, now))
        {
            *guard_status = Some("passed".to_owned());
            return Ok(self.preview_write(patched, door, state, tz, on_event));
        }

        let mut calls = Vec::new();
        let mut ambiguous_groups = Vec::new();
        let mut missing_slots = Vec::new();

        for (step_idx, step) in steps.iter().enumerate() {
            match lower_do_step(
                step,
                step_idx,
                user_text,
                ocr_lines,
                prev_stmt,
                ground_matches,
                now,
                door,
                state,
                &mut ambiguous_groups,
                &mut missing_slots,
            ) {
                Ok(mut lowered) => calls.append(&mut lowered),
                Err(msg) => {
                    *guard_status = Some("do_lowering_error".to_owned());
                    return Ok(plain_answer(&msg));
                }
            }
        }

        if let Some(empty_group) = ambiguous_groups.iter().find(|g| g.candidates.is_empty()) {
            *guard_status = Some("target_not_found".to_owned());
            return Ok(plain_answer(&format!(
                "I couldn't find anything matching \"{}\" in your vault.",
                empty_group.surface
            )));
        }

        let ground_due = |calls: &mut [ActCall]| {
            for (step, call) in steps
                .iter()
                .filter(|s| s.op == "task.add")
                .zip(calls.iter_mut().filter(|c| c.op == "task.add"))
            {
                let Some(SlotValue::Text(due)) = call.slots.get_mut("due") else {
                    continue;
                };
                let grounded = match step.args.iter().find(|(k, _)| k == "due") {
                    Some((_, DoValue::At(raw))) => {
                        keep_grounded_time(due, raw, user_text, ocr_lines, now)
                    }
                    _ => std::iter::once(user_text)
                        .chain(ocr_lines.iter().map(String::as_str))
                        .any(|line| line.contains(due.as_str())),
                };
                if !grounded {
                    call.slots.remove("due");
                }
            }
        };
        if !missing_slots.is_empty() || !ambiguous_groups.is_empty() {
            ground_due(&mut calls);
            *guard_status = Some("choice_clarify".to_owned());
            return Ok(self.offer_choice(
                calls,
                &ambiguous_groups,
                missing_slots,
                door,
                state,
                on_event,
            ));
        }

        if ungrounded_temporal(
            &Statement::Do(steps.clone()),
            user_text,
            ocr_lines,
            prev_stmt,
            now,
        )
        .is_some()
        {
            *guard_status = Some("temporal_ungrounded".to_owned());
            return Ok(TurnOutcome::Answered {
                text: "I wasn't sure which date or time range to use for that. Could you specify the date or period?".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }

        let destructive = calls.iter().any(|c| is_destructive_op(&c.op));
        let threshold = if destructive {
            LOW_MARGIN_DESTRUCTIVE_PROB
        } else {
            LOW_MARGIN_WRITE_PROB
        };
        let clarify_competes = clarify_prob.is_some_and(|p| p >= CLARIFY_COMPETE_WRITE_PROB);
        if prob.is_some_and(|p| p < threshold) || clarify_competes {
            let (raw_other, alt_read, reads_instead) = match alternate()?.map(|(stmt, _)| stmt) {
                Some(Statement::Do(alt_steps)) => (
                    Some(Self::dedup_steps(alt_steps))
                        .filter(|s| !s.is_empty() && !restores_unasked(s, user_text)),
                    None,
                    false,
                ),
                Some(Statement::Select(SelectStmt::Table(alt_sel))) => (None, Some(alt_sel), true),
                Some(Statement::Cancel) if state.pending_proposal.is_none() => (None, None, false),
                Some(Statement::Clarify) => (None, None, false),
                Some(_) => (None, None, true),
                None => (None, None, false),
            };
            let validated_other = raw_other.and_then(|alt_steps| {
                let alt_stmt = Statement::Do(alt_steps.clone());
                if validate_statement(&alt_stmt, &self.schema).is_err()
                    || find_out_of_bounds_match(&alt_stmt, ground_matches.len()).is_some()
                    || find_out_of_bounds_result(&alt_stmt, state.last_results.len()).is_some()
                    || check_number_provenance(&alt_stmt, lexed).is_some()
                    || has_slot_type_mismatch(&alt_steps, user_text, lexed)
                    || ungrounded_temporal(&alt_stmt, user_text, ocr_lines, prev_stmt, now)
                        .is_some()
                {
                    return None;
                }
                let mut alt_calls = Vec::new();
                let mut alt_amb = Vec::new();
                let mut alt_missing = Vec::new();
                for (idx, step) in alt_steps.iter().enumerate() {
                    match lower_do_step(
                        step,
                        idx,
                        user_text,
                        ocr_lines,
                        prev_stmt,
                        ground_matches,
                        now,
                        door,
                        state,
                        &mut alt_amb,
                        &mut alt_missing,
                    ) {
                        Ok(mut lowered) => alt_calls.append(&mut lowered),
                        Err(_) => return None,
                    }
                }
                if alt_calls.is_empty() || alt_amb.iter().any(|g| g.candidates.is_empty()) {
                    return None;
                }
                Some((alt_steps, alt_calls, alt_amb, alt_missing))
            });
            let min_write_floor = if destructive { 0.52 } else { 0.50 };
            if let Some((_, ref alt_calls, _, _)) = validated_other
                && *alt_calls == calls
            {
                *guard_status = Some("passed".to_owned());
                ground_due(&mut calls);
                return Ok(self.preview_write(calls, door, state, tz, on_event));
            }
            if prob.is_some_and(|p| p < min_write_floor)
                || clarify_competes
                || validated_other.is_some()
                || reads_instead
            {
                *guard_status = Some("low_margin_write".to_owned());
                if let Some((alt_steps, alt_calls, alt_amb, alt_missing)) = validated_other
                    && alt_amb.is_empty()
                    && alt_missing.is_empty()
                    && let (Ok(primary_json), Ok(alt_json)) = (
                        serde_json::to_string(&calls),
                        serde_json::to_string(&alt_calls),
                    )
                {
                    let (primary_label, alt_label) =
                        diff_do_choice_labels(&steps, &calls, &alt_steps, &alt_calls);
                    if primary_label != alt_label {
                        let chips = vec![
                            Chip {
                                id: "low_margin_primary".to_owned(),
                                label: primary_label.clone(),
                                kind: ChipKind::ResolveSlot,
                                payload: format!("preview_calls={primary_json}"),
                            },
                            Chip {
                                id: "low_margin_alt".to_owned(),
                                label: alt_label.clone(),
                                kind: ChipKind::ResolveSlot,
                                payload: format!("preview_calls={alt_json}"),
                            },
                        ];
                        offer_query_chips(state, &chips);
                        return Ok(TurnOutcome::Answered {
                            text: format!("Did you mean {primary_label} or {alt_label}?"),
                            cards: Vec::new(),
                            ran: Ran::Told,
                            chips,
                            guide: None,
                            pending: None,
                        });
                    }
                }
                let mut chips = Vec::new();
                if prob.is_some_and(|p| p >= min_write_floor)
                    && let Ok(primary_json) = serde_json::to_string(&calls)
                {
                    chips.push(Chip {
                        id: "low_margin_primary".to_owned(),
                        label: single_do_chip_label(&steps, &calls),
                        kind: ChipKind::ResolveSlot,
                        payload: format!("preview_calls={primary_json}"),
                    });
                    if let Some(alt_sel) = alt_read
                        && let Some(t2) = self.schema.table(&alt_sel.table)
                        && let CompiledSelect::Single(mut q2, mut h2) = compile_table_select(
                            &alt_sel,
                            t2,
                            user_text,
                            ground_matches,
                            now,
                            door,
                            state,
                        )
                    {
                        conserve_txn_qualifier(&mut q2, &mut h2, user_text, ground_matches);
                        apply_structural_read_upgrades(
                            &mut q2,
                            &mut h2,
                            user_text,
                            ground_matches,
                            now,
                        );
                        if let Ok(read_json) = serde_json::to_string(&q2) {
                            chips.push(Chip {
                                id: "low_margin_alt_read".to_owned(),
                                label: format!(
                                    "Look up {}",
                                    format_cross_table_chip(&t2.name, &h2)
                                ),
                                kind: ChipKind::ResolveSlot,
                                payload: format!("run_query={read_json}"),
                            });
                        }
                    }
                }
                offer_query_chips(state, &chips);
                let text = if chips.is_empty() {
                    "I wasn't confident about the exact change you wanted. Could you rephrase with the item or time?".to_owned()
                } else {
                    "I wasn't completely sure about that change. Pick below to preview or rephrase:"
                        .to_owned()
                };
                return Ok(TurnOutcome::Answered {
                    text,
                    cards: Vec::new(),
                    ran: Ran::Told,
                    chips,
                    guide: None,
                    pending: None,
                });
            }
        }

        ground_due(&mut calls);
        let mut outcome = self.preview_write(calls, door, state, tz, on_event);
        if let TurnOutcome::Answered {
            ref mut text,
            pending: Some(ref proposal),
            ..
        } = outcome
            && matches!(proposal.op.as_str(), "task.add" | "event.add")
            && has_recurrence_cue(
                user_text,
                proposal
                    .calls
                    .iter()
                    .find_map(|c| match c.slots.get("title") {
                        Some(SlotValue::Text(t)) => Some(t.as_str()),
                        _ => None,
                    }),
            )
            && !proposal.calls.iter().any(|c| c.slots.contains_key("rule"))
        {
            text.push_str("\nNote: one-off (repeat wasn't applied — set repeat after saving).");
        }
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    fn try_soft_write_preview_chip(
        &self,
        steps: &[DoStep],
        user_text: &str,
        ocr_lines: &[String],
        prev_stmt: Option<&str>,
        ground_matches: &[crate::ground::VaultMatch],
        now: &Zoned,
        prob: Option<f32>,
        min_chip_prob: f32,
        door: &dyn VaultDoor,
        state: &mut SessionState,
    ) -> Vec<Chip> {
        if !prob.is_some_and(|p| p >= min_chip_prob) {
            return Vec::new();
        }
        let Some(rewritten) = steps
            .iter()
            .cloned()
            .map(|step| rewrite_future_touch_to_event(step, user_text, ground_matches, now))
            .collect::<Option<Vec<_>>>()
        else {
            return Vec::new();
        };
        let mut calls = Vec::new();
        let mut amb = Vec::new();
        let mut missing = Vec::new();
        for (idx, step) in rewritten.iter().enumerate() {
            match lower_do_step(
                step,
                idx,
                user_text,
                ocr_lines,
                prev_stmt,
                ground_matches,
                now,
                door,
                state,
                &mut amb,
                &mut missing,
            ) {
                Ok(mut lowered) => calls.append(&mut lowered),
                Err(_) => return Vec::new(),
            }
        }
        if calls.is_empty()
            || !amb.is_empty()
            || !missing.is_empty()
            || ungrounded_temporal(
                &Statement::Do(rewritten.clone()),
                user_text,
                ocr_lines,
                prev_stmt,
                now,
            )
            .is_some()
        {
            return Vec::new();
        }
        let Ok(json) = serde_json::to_string(&calls) else {
            return Vec::new();
        };
        let label = single_do_chip_label(&rewritten, &calls);
        let chips = vec![Chip {
            id: "soft_write_preview".to_owned(),
            label,
            kind: ChipKind::ResolveSlot,
            payload: format!("preview_calls={json}"),
        }];
        offer_query_chips(state, &chips);
        chips
    }

    pub(crate) fn offer_choice(
        &self,
        calls: Vec<ActCall>,
        ambiguous: &[AmbiguousGroup],
        missing_slots: Vec<String>,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> TurnOutcome {
        let fields = build_proposal_fields_with_titles(
            &calls,
            ambiguous,
            state,
            &self.catalog,
            |id| {
                door.lookup_entity(id)
                    .map(|e| e.title)
                    .filter(|t| !t.is_empty())
            },
        );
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
        TurnOutcome::Answered {
            text: question,
            cards: Vec::new(),
            ran: Ran::Told,
            chips: choices,
            guide: None,
            pending: Some(Box::new(proposal)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_chat(
        &self,
        model: &dyn Model,
        door: &dyn VaultDoor,
        state: &mut SessionState,
        tz: &str,
        user_text: &str,
        ocr_lines: &[String],
        ground_matches: &[crate::ground::VaultMatch],
        vision: Option<VisionInput>,
        cancel: CancelFlag,
        guard_status: &mut Option<String>,
        on_event: &mut dyn FnMut(TurnEvent),
    ) -> Result<TurnOutcome, ModelError> {
        const COMPOSE_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. When the member asks you to draft, compose, rewrite, or translate text, produce the requested text directly and ready to use. Never claim you saved or sent it, and answer concisely with no preamble unless asked.\n<|im_end|>\n";

        let compose_turn = is_compose_request(user_text)
            || (state.prev_stmt.as_deref() == Some("CHAT()")
                && (state.last_was_compose
                    || state
                        .recent_turns
                        .last()
                        .is_some_and(|t| is_compose_request(&t.user))));
        if vision.is_none() && !compose_turn && is_external_send_request(user_text) {
            return Ok(TurnOutcome::Answered {
                text: EXTERNAL_SEND_BOUNDARY.to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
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
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }
        if guard_status.as_deref() != Some("open_ungrounded")
            && vision.is_none()
            && !compose_turn
            && is_live_internet_question(user_text)
        {
            *guard_status = Some("chat_live_boundary".to_owned());
            return Ok(TurnOutcome::Answered {
                text: "Centraid runs offline with no live internet access, so I cannot check live weather, news, scores, or current market prices.".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }
        state.last_was_compose = compose_turn;
        if !compose_turn
            && vision.is_none()
            && ocr_lines.is_empty()
            && let Some(query) = summary_of_last_read(user_text, state, &self.schema)
        {
            return Ok(self.run_query(&query, door, state, tz, None, on_event));
        }

        let mut context_facts = Vec::new();
        let mut grounded_cards = Vec::new();
        if let Some(focus) = state.focus_entity.as_ref().filter(|f| !f.deleted)
            && let Some(body) = door.full_record_text(&focus.kind, &focus.entity_id)
        {
            let clean = strip_wiki_links(&body);
            context_facts.push(format!("[{}: {}]\n{}", focus.kind, focus.title, clean));
        }
        if context_facts.is_empty() && vision.is_none() && !compose_turn {
            const GENERIC_DOC_WORDS: &[&str] = &[
                "note", "notes", "design", "plan", "plans", "list", "work", "guide", "info",
                "ideas", "log", "page", "file", "document", "entry",
            ];
            let general_q = is_general_knowledge_question(user_text);
            let norm_user = normalized_words(&fold_like_index(user_text)).join(" ");
            for m in ground_matches
                .iter()
                .filter(|m| {
                    if !matches!(m.kind.as_str(), "note" | "document") || m.entity_id.is_empty() {
                        return false;
                    }
                    let specific_title_hits: BTreeSet<String> = title_overlap_words(m)
                        .into_iter()
                        .map(|w| w.to_ascii_lowercase())
                        .filter(|w| {
                            w.chars().count() >= 4 && !GENERIC_DOC_WORDS.contains(&w.as_str())
                        })
                        .collect();
                    if general_q {
                        return specific_title_hits.len() >= 2;
                    }
                    let norm_title = normalized_words(&fold_like_index(&m.title)).join(" ");
                    let exact_specific_title = !norm_title.is_empty()
                        && norm_user.contains(&norm_title)
                        && !specific_title_hits.is_empty();
                    let strong_title = !specific_title_hits.is_empty()
                        && (exact_specific_title
                            || m.overlap_words.len() >= 2
                            || specific_title_hits.iter().any(|w| w.chars().count() >= 5));
                    if strong_title {
                        return true;
                    }
                    let specific_body_hits: BTreeSet<String> = m
                        .overlap_words
                        .iter()
                        .map(|w| w.to_ascii_lowercase())
                        .filter(|w| {
                            w.chars().count() >= 4 && !GENERIC_DOC_WORDS.contains(&w.as_str())
                        })
                        .collect();
                    specific_body_hits.len() >= 2
                })
                .take(2)
            {
                if let Some(body) = door.full_record_text(&m.kind, &m.entity_id) {
                    let clean = strip_wiki_links(&body);
                    context_facts.push(format!("[{}: {}]\n{}", m.kind, m.title, clean));
                    let card_plan = ReadPlan {
                        kind: m.kind.clone(),
                        filters: BTreeMap::from([(
                            "id".to_owned(),
                            SlotValue::Text(m.entity_id.clone()),
                        )]),
                        page: Some(1),
                        ..Default::default()
                    };
                    if let Ok(res) = door.execute_scoped_query(&card_plan, state, tz)
                        && let Some(card) = res.cards.into_iter().next()
                        && !grounded_cards.iter().any(|c: &Card| c.id == card.id)
                    {
                        grounded_cards.push(card);
                    }
                }
            }
        }

        if vision.is_none()
            && ocr_lines.is_empty()
            && context_facts.is_empty()
            && !compose_turn
            && is_closed_book_trivia_question(user_text)
        {
            if matches!(guard_status.as_deref(), None | Some("passed")) {
                *guard_status = Some("chat_offline_scope".to_owned());
            }
            return Ok(TurnOutcome::Answered {
                text: "I work offline over your vault and can help look up your records, draft or rewrite text, or run calculations — I don't keep general-knowledge facts.".to_owned(),
                cards: Vec::new(),
                ran: Ran::Told,
                chips: Vec::new(),
                guide: None,
                pending: None,
            });
        }

        let static_prefix = if compose_turn {
            COMPOSE_CHAT_PREFIX
        } else if !context_facts.is_empty() || vision.is_some() || !ocr_lines.is_empty() {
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
        if !ocr_lines.is_empty() {
            dynamic.push_str("ATTACHMENT TEXT:\n");
            for line in ocr_lines {
                dynamic.push_str(&escape::vault_text(line));
                dynamic.push('\n');
            }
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

        let about_attached = vision.is_some() || !ocr_lines.is_empty();
        let req = GenerateRequest {
            static_prefix: static_prefix.to_owned(),
            dynamic_prompt: dynamic,
            prompt_head: 0,
            gbnf_grammar: None,
            lora_mode: LoraMode::Off,
            kv_cartridge: model.cartridge_key(static_prefix, LoraMode::Off),
            vision,
            max_tokens: if about_attached {
                ABOUT_ATTACHED_MAX_TOKENS
            } else {
                TALK_MAX_TOKENS
            },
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
        let mut reply =
            strip_markdown_noise(&strip_wiki_links(strip_thinking(out.text.trim()).trim()));
        if out.tokens_generated >= req.max_tokens {
            reply = trim_incomplete_sentence(&reply);
        }
        if !grounded_cards.is_empty() {
            on_event(TurnEvent::Cards(grounded_cards.clone()));
        }
        Ok(TurnOutcome::Answered {
            text: if reply.is_empty() {
                "I'm here offline on your device and ready to help with your vault.".to_owned()
            } else {
                reply
            },
            cards: grounded_cards,
            ran: Ran::Talked {
                attached: about_attached,
            },
            chips: Vec::new(),
            guide: None,
            pending: None,
        })
    }
}

fn plain_expression(expr: &EvalExpr) -> Option<String> {
    let grouped = |raw: &str| Decimal::parse(raw).map(Decimal::format_human);
    match expr {
        EvalExpr::Number(n) => grouped(n),
        EvalExpr::Percent(p) => Some(format!("{}%", grouped(p)?)),
        EvalExpr::InUnit { expr, unit } => match expr.as_ref() {
            EvalExpr::WithUnit { value, unit: from } => Some(format!(
                "{} {} → {}",
                grouped(value)?,
                from.as_str(),
                unit.as_str()
            )),
            _ => None,
        },
        EvalExpr::Binary { op, left, right } => {
            let sign = match op {
                ArithOp::Add => "+",
                ArithOp::Sub => "−",
                ArithOp::Mul => "×",
                ArithOp::Div => "÷",
            };
            let tight = matches!(op, ArithOp::Mul | ArithOp::Div);
            let side = |e: &EvalExpr| {
                let text = plain_expression(e)?;
                let loose = matches!(
                    e,
                    EvalExpr::Binary {
                        op: ArithOp::Add | ArithOp::Sub,
                        ..
                    }
                );
                Some(if tight && loose {
                    format!("({text})")
                } else {
                    text
                })
            };
            Some(format!("{} {sign} {}", side(left)?, side(right)?))
        }
        _ => None,
    }
}

enum CompiledSelect {
    Single(Box<ReadPlan>, String),
    Compare(Vec<(String, ReadPlan)>, String),
    Error(String),
}

fn compile_table_select(
    sel: &TableSelect,
    table: &TableDef,
    user_text: &str,
    matches: &[crate::ground::VaultMatch],
    now: &Zoned,
    door: &dyn VaultDoor,
    state: &SessionState,
) -> CompiledSelect {
    let mut header_parts: Vec<String> = Vec::new();
    if crate::parse::validate_operations(sel, table).is_err() {
        return CompiledSelect::Error(
            "I can’t run that grouping, calculation or sort on these records.".to_owned(),
        );
    }
    let sort_val_opt = sel.order_by.as_ref().map(|order| {
        let direction = match order.dir {
            SortDir::Asc => "asc",
            SortDir::Desc => "desc",
        };
        format!("{}_{direction}", order.column)
    });
    let limit = sel.limit;
    let group_by = sel.group_by.clone();
    let (agg, agg_field) = sel
        .columns
        .iter()
        .find_map(SelectItem::aggregate)
        .map_or((None, None), |(op, field)| {
            (Some(op.to_owned()), field.map(str::to_owned))
        });
    let plan = |filters: BTreeMap<String, SlotValue>,
                exclude_queries: Vec<String>,
                exclude_ids: Vec<String>| ReadPlan {
        kind: table.name.clone(),
        within: None,
        exclude: Vec::new(),
        exclude_queries,
        exclude_ids,
        filters,
        sort: sort_val_opt.clone(),
        limit,
        group_by: group_by.clone(),
        aggregate: agg.clone(),
        agg_field: agg_field.clone(),
        page: Some(limit.unwrap_or(CARD_CAP as u32)),
        marks_free_time: false,
    };
    let ctx = FilterContext {
        user_text,
        table,
        now,
        door,
        state,
        matches,
    };
    let all_time = table.name == "txn" && agg.is_some() && user_asks_all_time(user_text);

    let mut conjuncts = Vec::new();
    if let Some(filter) = &sel.filter {
        conjuncts_of(filter, &mut conjuncts);
    }
    keep_the_said_date(&mut conjuncts, user_text);
    let or_groups: Vec<usize> = conjuncts
        .iter()
        .enumerate()
        .filter_map(|(at, e)| matches!(e, BoolExpr::Or(_, _)).then_some(at))
        .collect();

    let compiled = (|| -> Result<CompiledSelect, String> {
        let mut filters = BTreeMap::new();
        let mut exclude_queries = Vec::new();
        let mut exclude_ids = Vec::new();
        match or_groups.as_slice() {
            [] => {
                let durings: Vec<&BoolExpr> = conjuncts
                    .iter()
                    .copied()
                    .filter(|e| matches!(e, BoolExpr::During(_)))
                    .collect();
                if durings.len() >= 2
                    && let Some((days, label)) = ctx.combined_days(&durings)
                {
                    ctx.insert(&mut filters, "day", SlotValue::Text(days))?;
                    header_parts.push(label);
                    for expr in &conjuncts {
                        if !matches!(expr, BoolExpr::During(_)) {
                            ctx.apply(
                                expr,
                                &mut filters,
                                &mut exclude_queries,
                                &mut exclude_ids,
                                &mut header_parts,
                            )?;
                        }
                    }
                } else {
                    for expr in &conjuncts {
                        ctx.apply(
                            expr,
                            &mut filters,
                            &mut exclude_queries,
                            &mut exclude_ids,
                            &mut header_parts,
                        )?;
                    }
                }
            }
            [at] => {
                let mut disjuncts = Vec::new();
                disjuncts_of(conjuncts[*at], &mut disjuncts);
                if let Some((days, label)) = ctx.combined_days(&disjuncts) {
                    for (idx, expr) in conjuncts.iter().enumerate() {
                        if idx == *at {
                            ctx.insert(&mut filters, "day", SlotValue::Text(days.clone()))?;
                            header_parts.push(label.clone());
                        } else {
                            ctx.apply(
                                expr,
                                &mut filters,
                                &mut exclude_queries,
                                &mut exclude_ids,
                                &mut header_parts,
                            )?;
                        }
                    }
                } else {
                    if disjuncts.len() > MAX_OR_BRANCHES {
                        return Err(TOO_MANY_ALTERNATIVES.to_owned());
                    }
                    let mut branches = Vec::new();
                    for disjunct in disjuncts {
                        let mut f = BTreeMap::new();
                        let mut b_eq = Vec::new();
                        let mut b_ei = Vec::new();
                        for (idx, expr) in conjuncts.iter().enumerate() {
                            let expr = if idx == *at { disjunct } else { expr };
                            ctx.apply(expr, &mut f, &mut b_eq, &mut b_ei, &mut Vec::new())?;
                        }
                        if all_time && !f.contains_key("posted_on") {
                            f.insert("posted_on".to_owned(), all_time_window());
                        }
                        branches.push((ctx.branch_label(disjunct)?, plan(f, b_eq, b_ei)));
                    }
                    let undated = all_time
                        && branches
                            .iter()
                            .all(|(_, q)| q.filters.get("posted_on") == Some(&all_time_window()));
                    for (idx, expr) in conjuncts.iter().enumerate() {
                        if idx != *at {
                            ctx.apply(
                                expr,
                                &mut filters,
                                &mut exclude_queries,
                                &mut exclude_ids,
                                &mut header_parts,
                            )?;
                        }
                    }
                    if undated {
                        header_parts.push("All time".to_owned());
                    }
                    return Ok(CompiledSelect::Compare(branches, header_parts.join(" · ")));
                }
            }
            _ => return Err(TOO_MANY_ALTERNATIVES.to_owned()),
        }
        if all_time && !filters.contains_key("posted_on") {
            filters.insert("posted_on".to_owned(), all_time_window());
            header_parts.push("All time".to_owned());
        }
        if table.name == "budget"
            && !filters
                .keys()
                .any(|key| key == "month" || key.starts_with("month_"))
            && !user_asks_all_time(user_text)
        {
            filters.insert(
                "month".to_owned(),
                SlotValue::Text(format!("{}", now.date().strftime("%Y-%m"))),
            );
            header_parts.push(format!("{}", now.date().strftime("%B")));
        }
        Ok(CompiledSelect::Single(
            Box::new(plan(filters, exclude_queries, exclude_ids)),
            header_parts.join(" · "),
        ))
    })();
    compiled.unwrap_or_else(CompiledSelect::Error)
}

fn keep_the_said_date(conjuncts: &mut Vec<&BoolExpr>, user_text: &str) {
    let phrase = |expr: &BoolExpr| match expr {
        BoolExpr::During(t) if !t.eq_ignore_ascii_case("overdue") => Some(t.to_ascii_lowercase()),
        _ => None,
    };
    let dates: BTreeSet<String> = conjuncts.iter().filter_map(|e| phrase(e)).collect();
    if dates.len() < 2 {
        return;
    }
    let said: Vec<&String> = dates.iter().filter(|t| said_phrase(user_text, t)).collect();
    if let [only] = said.as_slice() {
        conjuncts.retain(|e| phrase(e).is_none_or(|t| t == **only));
    }
}

fn summary_of_last_read(
    user_text: &str,
    state: &SessionState,
    schema: &AssistSchema,
) -> Option<ReadPlan> {
    use crate::turn_guards::{asks_to_summarize, normalize_spaced_words};

    fn topic(filter: &BoolExpr) -> Option<&str> {
        match filter {
            BoolExpr::About(s) => Some(s),
            BoolExpr::And(a, b) => topic(a).or_else(|| topic(b)),
            _ => None,
        }
    }
    if !asks_to_summarize(&normalized_words(user_text)) || user_mentions_explicit_date(user_text) {
        return None;
    }
    let previous = state.last_trace.as_ref()?.executed_query.as_deref()?;
    let Statement::Select(SelectStmt::Table(select)) = parse_statement(previous).ok()? else {
        return None;
    };
    let set = state.working_sets.last()?;
    let subject = normalize_spaced_words(topic(select.filter.as_ref()?)?);
    if set.total_count == 0
        || set.kind != schema.table(&select.table)?.name
        || explicit_kind_in_text(user_text).is_some_and(|kind| kind != set.kind)
        || select.group_by.is_some()
        || !select.columns.iter().any(|item| item.aggregate().is_some())
        || subject.trim().is_empty()
        || !normalize_spaced_words(user_text).contains(&subject)
        || !normalize_spaced_words(&state.recent_turns.last()?.user).contains(&subject)
    {
        return None;
    }
    Some(ReadPlan {
        kind: set.kind.clone(),
        within: Some(Handle::Set(set.handle.clone())),
        ..Default::default()
    })
}

fn all_time_window() -> SlotValue {
    SlotValue::Text("1970-01-01..2099-12-31".to_owned())
}

fn conjuncts_of<'a>(expr: &'a BoolExpr, out: &mut Vec<&'a BoolExpr>) {
    if let BoolExpr::And(l, r) = expr {
        conjuncts_of(l, out);
        conjuncts_of(r, out);
    } else {
        out.push(expr);
    }
}

fn disjuncts_of<'a>(expr: &'a BoolExpr, out: &mut Vec<&'a BoolExpr>) {
    if let BoolExpr::Or(l, r) = expr {
        disjuncts_of(l, out);
        disjuncts_of(r, out);
    } else {
        out.push(expr);
    }
}

struct FilterContext<'a> {
    user_text: &'a str,
    table: &'a TableDef,
    now: &'a Zoned,
    door: &'a dyn VaultDoor,
    state: &'a SessionState,
    matches: &'a [crate::ground::VaultMatch],
}

impl FilterContext<'_> {
    fn normalize_temporal(&self, raw: &str) -> String {
        let (table, now) = (self.table, self.now);
        if table.name == "measurement" && raw.trim().eq_ignore_ascii_case("last night") && {
            let w = crate::turn_guards::normalize_spaced_words(self.user_text);
            w.contains(" sleep ") || w.contains(" slept ")
        } {
            return "today".to_owned();
        }
        if let Ok(TemporalSpec::MonthOnly { month, year: None }) = TemporalSpec::parse(raw) {
            if matches!(table.name.as_str(), "event" | "task") && month < now.date().month() {
                return format!("{} {}", month_name_for_num(month), now.date().year() + 1);
            }
            if matches!(
                table.name.as_str(),
                "photo" | "txn" | "measurement" | "workout" | "note" | "document"
            ) && month > now.date().month()
            {
                return format!("{} {}", month_name_for_num(month), now.date().year() - 1);
            }
        }
        if matches!(table.name.as_str(), "event" | "task")
            && !has_past_tense_event_cue(self.user_text)
            && matches!(
                TemporalSpec::parse(raw),
                Ok(TemporalSpec::Holiday { year: None, .. }
                    | TemporalSpec::MonthDay { year: None, .. })
            )
            && let Ok(eval) = eval_temporal_zoned(raw, now)
            && let Some(parsed) = temporal_start_str(&eval)
                .get(..10)
                .and_then(|d| d.parse::<jiff::civil::Date>().ok())
            && parsed < now.date()
        {
            return with_inserted_year(raw, now.date().year() + 1);
        }
        if table.name == "event" {
            let past_wd = normalize_past_weekday(raw, self.user_text);
            if past_wd != raw {
                return past_wd;
            }
        }
        if matches!(
            table.name.as_str(),
            "photo" | "txn" | "measurement" | "workout" | "note" | "document"
        ) && matches!(
            TemporalSpec::parse(raw),
            Ok(TemporalSpec::Holiday { year: None, .. }
                | TemporalSpec::MonthDay { year: None, .. })
        ) && let Ok(eval) = eval_temporal_zoned(raw, now)
            && let Some(parsed) = temporal_start_str(&eval)
                .get(..10)
                .and_then(|d| d.parse::<jiff::civil::Date>().ok())
            && parsed > now.date()
        {
            return with_inserted_year(raw, now.date().year() - 1);
        }
        if matches!(
            table.name.as_str(),
            "photo" | "txn" | "measurement" | "workout" | "note" | "document"
        ) && let Ok(TemporalSpec::DayOfMonth { day, suffix }) = TemporalSpec::parse(raw)
            && let Some(date) = latest_day_of_month(now.date(), day)
        {
            return match suffix {
                None => date.to_string(),
                Some(crate::temporal::DaySuffix::Time(_)) => raw
                    .split_whitespace()
                    .last()
                    .map_or_else(|| date.to_string(), |t| format!("{date} {t}")),
                Some(crate::temporal::DaySuffix::Part(_)) => raw.to_owned(),
            };
        }
        if matches!(
            table.name.as_str(),
            "photo" | "txn" | "measurement" | "workout" | "note" | "document"
        ) && matches!(
            TemporalSpec::parse(raw),
            Ok(TemporalSpec::Weekday { shift: None, .. })
        ) {
            return format!("last {}", raw.trim().to_ascii_lowercase());
        }
        raw.to_owned()
    }

    fn live_focus(&self) -> Result<EntityHandle, String> {
        self.state
            .focus_entity
            .clone()
            .filter(|f| !f.deleted)
            .or_else(|| {
                self.door
                    .screen_focus(self.state)
                    .and_then(|sf| sf.entity)
                    .filter(|f| !f.deleted)
            })
            .ok_or_else(|| WHICH_RECORD.to_owned())
    }

    fn insert(
        &self,
        filters: &mut BTreeMap<String, SlotValue>,
        key: &str,
        value: SlotValue,
    ) -> Result<(), String> {
        let Some(held) = filters.get_mut(key) else {
            filters.insert(key.to_owned(), value);
            return Ok(());
        };
        if *held == value {
            return Ok(());
        }
        if key == "query"
            && !matches!(self.table.name.as_str(), "photo" | "measurement")
            && let (SlotValue::Text(first), SlotValue::Text(second)) = (held, &value)
        {
            let joined = format!("{first} {second}");
            if joined.split_whitespace().count() <= 4 {
                *first = joined;
                return Ok(());
            }
        }
        Err(FILTER_CONFLICT.to_owned())
    }

    fn combined_days(&self, disjuncts: &[&BoolExpr]) -> Option<(String, String)> {
        if self.table.name != "measurement" || disjuncts.len() > MAX_COMBINED_DAYS {
            return None;
        }
        let mut days = Vec::new();
        let mut labels = Vec::new();
        for expr in disjuncts {
            let BoolExpr::During(t) = expr else {
                return None;
            };
            let (day, label) = eval_temporal_filter(&self.normalize_temporal(t), self.now).ok()?;
            if day.len() != 10 {
                return None;
            }
            days.push(day);
            labels.push(label);
        }
        Some((days.join(","), labels.join(" & ")))
    }

    fn match_by_num(&self, n: u8) -> Result<&crate::ground::VaultMatch, String> {
        usize::from(n)
            .checked_sub(1)
            .and_then(|idx| self.matches.get(idx))
            .ok_or_else(|| "That matched item is no longer available.".to_owned())
    }

    fn result_by_num(&self, n: u8) -> Result<crate::ground::VaultMatch, String> {
        usize::from(n)
            .checked_sub(1)
            .and_then(|idx| self.state.last_results.get(idx))
            .filter(|e| !e.deleted && !e.kind.starts_with("locker"))
            .map(|e| crate::ground::VaultMatch {
                handle: format!("@r{n}"),
                kind: e.kind.clone(),
                entity_id: e.entity_id.clone(),
                title: e.title.clone(),
                detail: String::new(),
                overlap_words: Vec::new(),
            })
            .ok_or_else(|| "That previous result is no longer available.".to_owned())
    }

    fn homonym_persons(
        &self,
        m: &crate::ground::VaultMatch,
        user_text: &str,
    ) -> Option<(Vec<Handle>, String)> {
        if m.kind != "person" || m.entity_id.is_empty() {
            return None;
        }
        let m_title = title_overlap_words(m);
        if m_title.is_empty() {
            return None;
        }
        let user_folded = fold_like_index(user_text);
        let title_folded = fold_like_index(&m.title);
        if !title_folded.is_empty() && user_folded.contains(&title_folded) {
            return None;
        }
        let mut seen = BTreeSet::new();
        let handles: Vec<Handle> = self
            .matches
            .iter()
            .filter(|o| {
                if o.kind != "person" || o.entity_id.is_empty() {
                    return false;
                }
                let o_title = title_overlap_words(o);
                m_title.iter().all(|w| o_title.contains(w)) && seen.insert(o.entity_id.as_str())
            })
            .map(|o| Handle::Entity(o.entity_id.clone()))
            .collect();
        (handles.len() > 1).then(|| (handles, m_title[0].clone()))
    }

    fn apply_about_match(
        &self,
        m: &crate::ground::VaultMatch,
        user_text: &str,
        filters: &mut BTreeMap<String, SlotValue>,
        header_parts: &mut Vec<String>,
    ) -> Result<(), String> {
        let link_key = self.table.about_link(&m.kind);
        if let Some(key @ ("with_person" | "about_person")) = link_key
            && let Some((_, word)) = self.homonym_persons(m, user_text)
        {
            self.insert(filters, key, SlotValue::Text(word.clone()))?;
            header_parts.push(capitalised(&word));
            return Ok(());
        }
        if self.table.name == "person"
            && let Some((handles, word)) = self.homonym_persons(m, user_text)
        {
            self.insert(filters, "id", SlotValue::HandleList(handles))?;
            header_parts.push(capitalised(&word));
            return Ok(());
        }
        if let Some(key) = link_key {
            let val = if m.entity_id.is_empty() {
                m.title.clone()
            } else {
                m.entity_id.clone()
            };
            self.insert(filters, key, SlotValue::Text(val))?;
        } else if m.kind == self.table.name && !m.entity_id.is_empty() {
            self.insert(filters, "id", SlotValue::Text(m.entity_id.clone()))?;
        } else {
            self.insert(filters, "query", SlotValue::Text(m.title.clone()))?;
        }
        header_parts.push(m.title.clone());
        Ok(())
    }

    fn link_filter<'k>(
        &self,
        column: &'k str,
        targets: &[&str],
        (kind, entity_id, title): (&str, &str, &str),
    ) -> Result<(&'k str, String), String> {
        if !targets.contains(&kind) {
            return Err(WHICH_RECORD.to_owned());
        }
        if !entity_id.is_empty() {
            return Ok((column, entity_id.to_owned()));
        }
        if title.trim().is_empty() {
            return Err(WHICH_RECORD.to_owned());
        }
        Ok((column, title.to_owned()))
    }

    fn branch_label(&self, expr: &BoolExpr) -> Result<String, String> {
        Ok(match expr {
            BoolExpr::And(l, r) => {
                format!("{} & {}", self.branch_label(l)?, self.branch_label(r)?)
            }
            BoolExpr::About(term) => term.clone(),
            BoolExpr::AboutMatch(n) => self.match_by_num(*n)?.title.clone(),
            BoolExpr::AboutResult(n) => self.result_by_num(*n)?.title,
            BoolExpr::Not(inner) => format!("excluding {}", self.branch_label(inner)?),
            BoolExpr::IsNull { column, negated } => {
                if *negated {
                    format!("with {column}")
                } else {
                    format!("no {column}")
                }
            }
            BoolExpr::Cmp { column, op, value } => {
                let shown = match value {
                    PredValue::Str(s) | PredValue::Number(s) => s.clone(),
                    PredValue::Bool(b) => format!("{column} {b}"),
                    PredValue::At(t) => eval_temporal_filter(t, self.now)?.1,
                    PredValue::Ref(RefTarget::Name(n)) => n.clone(),
                    PredValue::Ref(RefTarget::It) => self.live_focus()?.title,
                    PredValue::Ref(RefTarget::Match(n)) => self.match_by_num(*n)?.title.clone(),
                    PredValue::Ref(RefTarget::Result(n)) => self.result_by_num(*n)?.title,
                    PredValue::Ref(RefTarget::Step(_)) => return Err(WHICH_RECORD.to_owned()),
                };
                match op {
                    CmpOp::Eq => shown,
                    CmpOp::Ne => format!("not {shown}"),
                    CmpOp::Lt => format!("< {shown}"),
                    CmpOp::Le => format!("<= {shown}"),
                    CmpOp::Gt => format!("> {shown}"),
                    CmpOp::Ge => format!(">= {shown}"),
                }
            }
            BoolExpr::During(_) | BoolExpr::Ref(_) | BoolExpr::Or(_, _) => {
                let mut header = Vec::new();
                self.apply(
                    expr,
                    &mut BTreeMap::new(),
                    &mut Vec::new(),
                    &mut Vec::new(),
                    &mut header,
                )?;
                header.join(" & ")
            }
        })
    }

    fn apply(
        &self,
        expr: &BoolExpr,
        filters: &mut BTreeMap<String, SlotValue>,
        exclude_queries: &mut Vec<String>,
        exclude_ids: &mut Vec<String>,
        header_parts: &mut Vec<String>,
    ) -> Result<(), String> {
        let (user_text, table, now, door, state) =
            (self.user_text, self.table, self.now, self.door, self.state);
        match expr {
            BoolExpr::And(l, r) => {
                self.apply(l, filters, exclude_queries, exclude_ids, header_parts)?;
                self.apply(r, filters, exclude_queries, exclude_ids, header_parts)?;
            }
            BoolExpr::Or(_, _) => return Err(TOO_MANY_ALTERNATIVES.to_owned()),
            BoolExpr::During(t) => {
                if t.eq_ignore_ascii_case("overdue") && table.name == "task" {
                    let today = now.date().to_string();
                    self.insert(filters, "due_before", SlotValue::Text(today))?;
                    header_parts.push("Overdue".to_owned());
                    return Ok(());
                }
                if table.name == "person" && asks_about_birthday(user_text) {
                    let (key, val, label) = compile_birthday_temporal(t, now)?;
                    self.insert(filters, key, SlotValue::Text(val))?;
                    header_parts.push(format!("Birthdays · {label}"));
                    return Ok(());
                }
                let normalized = self.normalize_temporal(t);
                if table.name == "person"
                    && TemporalSpec::parse(&normalized).is_ok_and(|spec| spec.is_subday())
                {
                    return Err(
                        "Contacts track calendar days, not times of day. Try a week, month, or asking who to reconnect with."
                            .to_owned(),
                    );
                }
                if table.name == "task" && normalized.eq_ignore_ascii_case("now") {
                    return Ok(());
                }
                let (mut val, mut label) = eval_temporal_filter(&normalized, now)?;
                if matches!(
                    table.name.as_str(),
                    "txn" | "workout" | "measurement" | "note" | "photo" | "document"
                ) && !t.trim_start().to_ascii_lowercase().starts_with("since ")
                    && crate::turn_guards::normalize_spaced_words(user_text).contains(" since ")
                {
                    let today_s = now.date().to_string();
                    let start_s = val.split_once("..").map_or(val.as_str(), |(s, _)| s);
                    if start_s.len() == 10
                        && start_s <= today_s.as_str()
                        && !val.ends_with(&today_s)
                    {
                        val = format!("{start_s}..{today_s}");
                        label = format!("Since {label}");
                    }
                }
                let date_key = table.primary_date.as_deref().ok_or(FILTER_CONFLICT)?;
                self.insert(filters, date_key, SlotValue::Text(val))?;
                header_parts.push(label);
            }
            BoolExpr::About(term) => {
                if table.name == "budget"
                    && let Some(cat) = canonical_budget_category_title(term)
                {
                    self.insert(filters, "category_id", SlotValue::Text(cat.clone()))?;
                    header_parts.push(cat);
                } else {
                    self.insert(filters, "query", SlotValue::Text(term.clone()))?;
                    header_parts.push(capitalised(term));
                }
            }
            BoolExpr::AboutMatch(n) => {
                let m = self.match_by_num(*n)?;
                self.apply_about_match(m, user_text, filters, header_parts)?;
            }
            BoolExpr::AboutResult(n) => {
                let m = self.result_by_num(*n)?;
                self.apply_about_match(&m, user_text, filters, header_parts)?;
            }
            BoolExpr::IsNull { column, negated } => {
                let base_key = column;
                self.insert(
                    filters,
                    &format!("{base_key}_null"),
                    SlotValue::Bool(!negated),
                )?;
                let label = match (column.as_str(), *negated) {
                    ("due", false) => "No due date".to_owned(),
                    ("due", true) => "With due date".to_owned(),
                    ("last_touch_at", false) => "Never contacted".to_owned(),
                    ("last_touch_at", true) => "Contacted".to_owned(),
                    ("album_id", false) => "Not in an album".to_owned(),
                    ("album_id", true) => "In an album".to_owned(),
                    ("category_id", false) => "No category".to_owned(),
                    ("category_id", true) => "Categorized".to_owned(),
                    (col, false) => format!("No {}", col.replace('_', " ")),
                    (col, true) => format!("With {}", col.replace('_', " ")),
                };
                header_parts.push(label);
            }
            BoolExpr::Not(inner) => match inner.as_ref() {
                BoolExpr::About(term) => {
                    exclude_queries.push(term.clone());
                    header_parts.push(format!("excluding {}", capitalised(term)));
                }
                BoolExpr::AboutMatch(n) | BoolExpr::Ref(RefTarget::Match(n)) => {
                    let m = self.match_by_num(*n)?;
                    if m.kind == table.name && !m.entity_id.is_empty() {
                        exclude_ids.push(m.entity_id.clone());
                    } else {
                        exclude_queries.push(m.title.clone());
                    }
                    header_parts.push(format!("excluding {}", m.title));
                }
                BoolExpr::AboutResult(n) | BoolExpr::Ref(RefTarget::Result(n)) => {
                    let m = self.result_by_num(*n)?;
                    if m.kind == table.name && !m.entity_id.is_empty() {
                        exclude_ids.push(m.entity_id);
                    } else {
                        exclude_queries.push(m.title.clone());
                    }
                    header_parts.push(format!("excluding {}", m.title));
                }
                BoolExpr::Ref(RefTarget::It) => {
                    let focus = self.live_focus()?;
                    if focus.kind == table.name {
                        exclude_ids.push(focus.entity_id);
                    } else {
                        exclude_queries.push(focus.title.clone());
                    }
                    header_parts.push(format!("excluding {}", focus.title));
                }
                BoolExpr::Ref(RefTarget::Name(name)) => {
                    exclude_queries.push(name.clone());
                    header_parts.push(format!("excluding {}", capitalised(name)));
                }
                _ => return Err("I can only exclude a named item or phrase.".to_owned()),
            },
            BoolExpr::Ref(target) => match target {
                RefTarget::It => {
                    let focus = self.live_focus()?;
                    self.insert(filters, "id", SlotValue::Text(focus.entity_id))?;
                    header_parts.push(focus.title);
                }
                RefTarget::Match(n) => {
                    let m = self.match_by_num(*n)?;
                    if table.name == "person"
                        && let Some((homonyms, word)) = self.homonym_persons(m, user_text)
                    {
                        self.insert(filters, "id", SlotValue::HandleList(homonyms))?;
                        header_parts.push(capitalised(&word));
                    } else if m.kind == table.name && !m.entity_id.is_empty() {
                        self.insert(filters, "id", SlotValue::Text(m.entity_id.clone()))?;
                        header_parts.push(m.title.clone());
                    } else {
                        self.insert(filters, "query", SlotValue::Text(m.title.clone()))?;
                        header_parts.push(m.title.clone());
                    }
                }
                RefTarget::Result(n) => {
                    let m = self.result_by_num(*n)?;
                    if m.kind == table.name && !m.entity_id.is_empty() {
                        self.insert(filters, "id", SlotValue::Text(m.entity_id))?;
                    } else {
                        self.insert(filters, "query", SlotValue::Text(m.title.clone()))?;
                    }
                    header_parts.push(m.title);
                }
                RefTarget::Name(name) => {
                    let name_folded = fold_like_index(name);
                    if let Some(hit) = state.salience_ring.iter().find(|e| {
                        !e.deleted
                            && e.kind == table.name
                            && fold_like_index(&e.title) == name_folded
                    }) {
                        self.insert(filters, "id", SlotValue::Text(hit.entity_id.clone()))?;
                        header_parts.push(hit.title.clone());
                    } else {
                        let mut word_hits = named_hits(door, state, &table.name, name);
                        if word_hits.is_empty()
                            && table.name == "person"
                            && let Some(singular) = without_plural_s(name)
                        {
                            word_hits = named_hits(door, state, &table.name, singular);
                        }
                        if word_hits.len() == 1 {
                            self.insert(
                                filters,
                                "id",
                                SlotValue::Text(word_hits[0].entity_id.clone()),
                            )?;
                            header_parts.push(word_hits[0].title.clone());
                        } else if word_hits.len() > 1 {
                            let handles = word_hits
                                .iter()
                                .map(|h| Handle::Entity(h.entity_id.clone()))
                                .collect();
                            self.insert(filters, "id", SlotValue::HandleList(handles))?;
                            header_parts.push(capitalised(name));
                        } else {
                            self.insert(filters, "query", SlotValue::Text(name.clone()))?;
                            header_parts.push(capitalised(name));
                        }
                    }
                }
                RefTarget::Step(_) => return Err(WHICH_RECORD.to_owned()),
            },
            BoolExpr::Cmp { column, op, value } => {
                let column_type = table
                    .columns
                    .iter()
                    .find(|c| c.name == *column)
                    .map(|c| c.ty);
                if let Some(crate::schema::ColType::LinkRef(targets)) = column_type {
                    if *op != CmpOp::Eq {
                        return Err(FILTER_CONFLICT.to_owned());
                    }
                    let (key, resolved, label) = match value {
                        PredValue::Ref(RefTarget::Match(n)) => {
                            let m = self.match_by_num(*n)?;
                            if targets == ["person"]
                                && let Some((_, word)) = self.homonym_persons(m, user_text)
                            {
                                (column.as_str(), word.clone(), capitalised(&word))
                            } else {
                                let (key, val) = self.link_filter(
                                    column,
                                    targets,
                                    (&m.kind, &m.entity_id, &m.title),
                                )?;
                                (key, val, m.title.clone())
                            }
                        }
                        PredValue::Ref(RefTarget::Result(n)) => {
                            let m = self.result_by_num(*n)?;
                            let (key, val) = self.link_filter(
                                column,
                                targets,
                                (&m.kind, &m.entity_id, &m.title),
                            )?;
                            (key, val, m.title)
                        }
                        PredValue::Ref(RefTarget::It) => {
                            let focus = self.live_focus()?;
                            let (key, val) = self.link_filter(
                                column,
                                targets,
                                (&focus.kind, &focus.entity_id, &focus.title),
                            )?;
                            (key, val, focus.title)
                        }
                        PredValue::Ref(RefTarget::Name(n)) => {
                            let trimmed = n.trim();
                            if trimmed.is_empty() {
                                return Err(WHICH_RECORD.to_owned());
                            }
                            let hits = named_targets(door, state, targets, trimmed);
                            if column == "parent_id" && hits.len() > 1 {
                                return Err(centraid_domain::action::slot_prompt(
                                    &table.name,
                                    column,
                                )
                                .to_owned());
                            }
                            let (val, label) = if hits.len() == 1 {
                                (hits[0].entity_id.clone(), hits[0].title.clone())
                            } else if table.name == "budget"
                                && targets == ["category"]
                                && let Some(cat) = canonical_budget_category_title(trimmed)
                            {
                                (cat.clone(), cat)
                            } else {
                                (trimmed.to_owned(), capitalised(trimmed))
                            };
                            (column.as_str(), val, label)
                        }
                        _ => return Err(WHICH_RECORD.to_owned()),
                    };
                    self.insert(filters, key, SlotValue::Text(resolved))?;
                    header_parts.push(label);
                    return Ok(());
                }
                if table.name == "person" && column == "birthday" {
                    let raw = match value {
                        PredValue::At(t) | PredValue::Str(t) => t.as_str(),
                        _ => return Err(WHICH_RECORD.to_owned()),
                    };
                    let (key, val, label) = compile_birthday_temporal(raw, now)?;
                    self.insert(filters, key, SlotValue::Text(val))?;
                    header_parts.push(format!("Birthdays · {label}"));
                    return Ok(());
                }
                let base_key = column;
                let filter_key = match op {
                    CmpOp::Eq => base_key.to_owned(),
                    CmpOp::Ne => format!("{base_key}_not"),
                    CmpOp::Lt => format!("{base_key}_before"),
                    CmpOp::Le => format!("{base_key}_through"),
                    CmpOp::Gt => format!("{base_key}_after"),
                    CmpOp::Ge => format!("{base_key}_from"),
                };
                let is_money_col = column_type == Some(crate::schema::ColType::Money);
                let slot_val = match value {
                    PredValue::Str(s) => {
                        if matches!(column_type, Some(crate::schema::ColType::Enum(_))) {
                            SlotValue::Enum(s.clone())
                        } else if is_money_col {
                            SlotValue::Text(normalize_money_filter(s, user_text))
                        } else {
                            SlotValue::Text(s.clone())
                        }
                    }
                    PredValue::Number(n) => {
                        if is_money_col {
                            SlotValue::Text(normalize_money_filter(n, user_text))
                        } else {
                            SlotValue::Text(n.clone())
                        }
                    }
                    PredValue::Bool(b) => SlotValue::Bool(*b),
                    PredValue::At(t) => {
                        let normalized = self.normalize_temporal(t);
                        let (val, _) = eval_temporal_filter(&normalized, now)?;
                        SlotValue::Text(val)
                    }
                    PredValue::Ref(RefTarget::Name(n)) => SlotValue::Text(n.clone()),
                    PredValue::Ref(RefTarget::It) => SlotValue::Text(self.live_focus()?.entity_id),
                    PredValue::Ref(RefTarget::Match(n)) => {
                        let m = self.match_by_num(*n)?;
                        if column == "id" && !m.entity_id.is_empty() {
                            SlotValue::Text(m.entity_id.clone())
                        } else {
                            SlotValue::Text(m.title.clone())
                        }
                    }
                    PredValue::Ref(RefTarget::Result(n)) => {
                        let m = self.result_by_num(*n)?;
                        if column == "id" && !m.entity_id.is_empty() {
                            SlotValue::Text(m.entity_id)
                        } else {
                            SlotValue::Text(m.title)
                        }
                    }
                    PredValue::Ref(RefTarget::Step(_)) => return Err(WHICH_RECORD.to_owned()),
                };
                self.insert(filters, &filter_key, slot_val)?;
            }
        }
        Ok(())
    }
}

fn compile_birthday_temporal(
    raw: &str,
    now: &Zoned,
) -> Result<(&'static str, String, String), String> {
    if let Ok(TemporalSpec::MonthOnly { month, .. }) = TemporalSpec::parse(raw) {
        return Ok((
            "birthday_month",
            format!("{month:02}"),
            capitalised(month_name_for_num(month)),
        ));
    }
    if let Ok(TemporalSpec::MonthDay { month, day, .. }) = TemporalSpec::parse(raw) {
        return Ok((
            "birthday_mmdd",
            format!("{month:02}-{day:02}"),
            format!("{day} {}", capitalised(month_name_for_num(month))),
        ));
    }
    let (val, label) = eval_temporal_filter(raw, now)?;
    if val.len() == 7 && val.as_bytes()[4] == b'-' {
        return Ok(("birthday_month", val[5..7].to_owned(), label));
    }
    if val.len() == 10 && val.as_bytes()[4] == b'-' && val.as_bytes()[7] == b'-' {
        return Ok(("birthday_mmdd", val[5..10].to_owned(), label));
    }
    if let Some((lo, hi)) = val.split_once("..")
        && lo.len() >= 10
        && hi.len() >= 10
    {
        return Ok((
            "birthday_range",
            format!("{}..{}", &lo[5..10], &hi[5..10]),
            label,
        ));
    }
    Err("Could not read that birthday date or month.".to_owned())
}

fn canonical_budget_category_title(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match centraid_domain::chat_related::related_to(trimmed) {
        Some(rel) => match rel.covers {
            centraid_domain::chat_related::Covers::Category(slug) => match slug {
                "category:food.dining" => Some("Eating out".to_owned()),
                "category:food.groceries" => Some("Groceries".to_owned()),
                "category:transport.fuel" => Some("Fuel".to_owned()),
                "category:transport.transit" => Some("Transport".to_owned()),
                "category:utilities.bills" => Some("Utilities".to_owned()),
                "category:utilities.phone" => Some("Phone & internet".to_owned()),
                "category:shopping.general" => Some("Shopping".to_owned()),
                "category:income.pay" => Some("Salary".to_owned()),
                "category:health.care" | "category:health" => Some("Health".to_owned()),
                "category:fun.subscriptions" => Some("Subscriptions".to_owned()),
                "category:fun.entertainment" | "category:fun" => Some("Entertainment".to_owned()),
                _ => Some(trimmed.to_owned()),
            },
            _ => Some(trimmed.to_owned()),
        },
        None => None,
    }
}

fn named_hits(door: &dyn VaultDoor, state: &SessionState, kind: &str, name: &str) -> Vec<CeixHit> {
    named_targets(door, state, &[kind], name)
}

pub(crate) fn named_targets(
    door: &dyn VaultDoor,
    state: &SessionState,
    targets: &[&str],
    name: &str,
) -> Vec<CeixHit> {
    let name_folded = fold_like_index(name);
    let hits = door.resolve_mention(name, targets, state);
    let exact: Vec<CeixHit> = hits
        .iter()
        .filter(|h| targets.contains(&h.kind.as_str()) && h.exact && h.line.is_none())
        .cloned()
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    let name_words: Vec<&str> = name_folded.split_whitespace().collect();
    hits.into_iter()
        .filter(|h| {
            if !targets.contains(&h.kind.as_str()) || name_words.is_empty() {
                return false;
            }
            let title_folded = fold_like_index(&h.title);
            name_words.iter().all(|w| {
                title_folded
                    .split_whitespace()
                    .any(|tw| tw == *w || tw.starts_with(w))
            })
        })
        .collect()
}

fn without_plural_s(name: &str) -> Option<&str> {
    name.trim()
        .strip_suffix(['s', 'S'])
        .map(|s| s.trim_end_matches(['\'', '\u{2019}']))
        .filter(|s| s.chars().count() >= 2)
}

fn latest_day_of_month(today: jiff::civil::Date, day: i8) -> Option<jiff::civil::Date> {
    let mut month = today.first_of_month();
    for _ in 0..3 {
        if let Ok(date) = jiff::civil::Date::new(month.year(), month.month(), day)
            && date <= today
        {
            return Some(date);
        }
        month = month.yesterday().ok()?.first_of_month();
    }
    None
}

fn clean_money_number(raw: &str) -> String {
    let trimmed = raw.trim();
    let neg = trimmed.starts_with('-');
    let mut num = String::new();
    let mut seen_dot = false;
    for ch in trimmed.chars() {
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
    if neg && !num.is_empty() {
        format!("-{num}")
    } else {
        num
    }
}

fn normalize_money_filter(raw: &str, user_text: &str) -> String {
    let num = clean_money_number(raw);
    if num.is_empty() {
        return raw.trim().to_owned();
    }
    if let Some(code) =
        detect_explicit_currency(raw).or_else(|| detect_explicit_currency(user_text))
    {
        format!("{num} {code}")
    } else {
        num
    }
}

fn ends_an_abbreviation(upto_dot: &str) -> bool {
    let word = upto_dot
        .trim_end_matches('.')
        .rsplit(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or_default();
    let initial = word.chars().count() == 1 && word != "I" && word.chars().all(char::is_uppercase);
    initial
        || matches!(
            word.to_ascii_lowercase().as_str(),
            "mr" | "mrs" | "ms" | "dr" | "st" | "vs" | "etc" | "e.g" | "i.e"
        )
}

fn trim_incomplete_sentence(text: &str) -> String {
    let trimmed = text.trim();
    let closes =
        |at: usize| !(trimmed[at..].starts_with('.') && ends_an_abbreviation(&trimmed[..=at]));
    if trimmed.ends_with(['!', '?', '"', '\'', ')', ':'])
        || (trimmed.ends_with('.') && closes(trimmed.len() - 1))
    {
        return trimmed.to_owned();
    }
    if let Some((pos, _)) = trimmed
        .rmatch_indices(['.', '!', '?'])
        .find(|(at, _)| closes(*at))
        && pos >= 40
    {
        return trimmed[..=pos].to_owned();
    }
    trimmed.to_owned()
}

fn alt_read_chip_label(
    plural: &str,
    query: &ReadPlan,
    alt_query: &ReadPlan,
    header: &str,
    alt_header: &str,
) -> Option<String> {
    if query == alt_query {
        return None;
    }
    let header_parts: Vec<&str> = header.split(" · ").collect();
    let alt_parts: Vec<&str> = alt_header.split(" · ").filter(|p| !p.is_empty()).collect();
    let all = if alt_header.is_empty() {
        plural
    } else {
        alt_header
    };
    let added: Vec<&str> = alt_parts
        .iter()
        .copied()
        .filter(|p| !header_parts.contains(p))
        .collect();
    if !added.is_empty() {
        return Some(format!("Try {}", added.join(" · ")));
    }
    let removed_query =
        query.filters.contains_key("query") && !alt_query.filters.contains_key("query");
    if removed_query {
        return Some(format!("Try all {all}"));
    }
    let removed_date = ["posted_on", "due", "starts", "day", "due_before"]
        .iter()
        .any(|k| query.filters.contains_key(*k) && !alt_query.filters.contains_key(*k));
    if removed_date {
        return Some("Try all time".to_owned());
    }
    (alt_header != header).then(|| {
        if alt_header.is_empty() {
            format!("Try all {plural}")
        } else {
            format!("Try {alt_header}")
        }
    })
}

fn relax_empty_query(
    query: &ReadPlan,
    door: &dyn VaultDoor,
    state: &SessionState,
    tz: &str,
) -> Option<String> {
    let time_keys = ["posted_on", "due", "starts", "day", "due_before"];
    let had_time = time_keys.iter().any(|k| query.filters.contains_key(*k));
    if !had_time {
        return None;
    }
    let mut relaxed = query.clone();
    for k in time_keys {
        relaxed.filters.remove(k);
    }
    let is_single_day_event_check = query.kind == "event"
        && query.aggregate.is_none()
        && relaxed.filters.is_empty()
        && relaxed.exclude_queries.is_empty()
        && relaxed.exclude_ids.is_empty()
        && matches!(
            query.filters.get("starts"),
            Some(SlotValue::Text(s))
                if s.len() >= 10
                    && s.split_once("..").is_none_or(|(a, b)| a.get(..10) == b.get(..10))
        );
    if is_single_day_event_check {
        return None;
    }
    let res = door.execute_scoped_query(&relaxed, state, tz).ok()?;
    if res.working_set.total_count == 0 {
        return None;
    }
    let n = res.working_set.total_count;
    let label = kind_label(&query.kind, n);
    if query.aggregate.as_deref() == Some("count") {
        let range_label = kind_label(&query.kind, 0);
        return Some(format!(
            "0 {range_label} in that date range ({n} matching {label} across your vault overall)."
        ));
    }
    Some(format!(
        "None in that date range, though I found {n} matching {label} across your vault overall."
    ))
}

fn offer_query_chips(state: &mut SessionState, chips: &[Chip]) {
    state
        .proposal_choices
        .retain(|held| !chips.iter().any(|chip| chip.id == held.id));
    state.proposal_choices.extend_from_slice(chips);
}

fn restores_unasked(steps: &[DoStep], user_text: &str) -> bool {
    steps.iter().any(|s| s.op == "entity.restore") && !asks_to_restore(user_text)
}

pub(crate) fn plain_answer(text: &str) -> TurnOutcome {
    TurnOutcome::Answered {
        text: text.to_owned(),
        cards: Vec::new(),
        ran: Ran::Told,
        chips: Vec::new(),
        guide: None,
        pending: None,
    }
}

fn diff_do_choice_labels(
    steps: &[DoStep],
    calls: &[ActCall],
    alt_steps: &[DoStep],
    alt_calls: &[ActCall],
) -> (String, String) {
    let base_p = label_do_choice(steps, calls);
    let base_a = label_do_choice(alt_steps, alt_calls);
    if base_p != base_a {
        return (base_p, base_a);
    }
    let format_step_arg = |st: &[DoStep], cl: &[ActCall]| -> Option<String> {
        let keys = [
            "due",
            "starts",
            "ends",
            "posted_on",
            "amount",
            "rule",
            "status",
        ];
        for k in keys {
            let p_val = st
                .iter()
                .find_map(|s| s.args.iter().find(|(ak, _)| ak == k).map(|(_, v)| v));
            let a_val = alt_steps
                .iter()
                .find_map(|s| s.args.iter().find(|(ak, _)| ak == k).map(|(_, v)| v));
            if st.as_ptr() == steps.as_ptr() {
                if p_val != a_val
                    && let Some(v) = p_val
                {
                    return Some(match v {
                        DoValue::At(t)
                        | DoValue::Str(t)
                        | DoValue::Interval(t)
                        | DoValue::Number(t) => t.clone(),
                        _ => v.to_string(),
                    });
                }
            } else {
                let p2 = steps
                    .iter()
                    .find_map(|s| s.args.iter().find(|(ak, _)| ak == k).map(|(_, v)| v));
                if p_val != p2
                    && let Some(v) = p_val
                {
                    return Some(match v {
                        DoValue::At(t)
                        | DoValue::Str(t)
                        | DoValue::Interval(t)
                        | DoValue::Number(t) => t.clone(),
                        _ => v.to_string(),
                    });
                }
            }
        }
        let op_p = calls.first().map_or("", |c| c.op.as_str());
        let op_a = alt_calls.first().map_or("", |c| c.op.as_str());
        if op_p != op_a {
            return cl.first().map(|c| action_words(&c.op));
        }
        None
    };
    let dp = format_step_arg(steps, calls);
    let da = format_step_arg(alt_steps, alt_calls);
    match (dp, da) {
        (Some(p_diff), Some(a_diff)) if p_diff != a_diff => (
            format!("{base_p} · {p_diff}"),
            format!("{base_a} · {a_diff}"),
        ),
        _ => (base_p, base_a),
    }
}

fn exempt_from_send_boundary(steps: &[DoStep]) -> bool {
    !steps.is_empty()
        && steps
            .iter()
            .all(|s| matches!(s.op.as_str(), "person.save_contact_point" | "event.respond"))
}

fn special_action_words(op: &str) -> Option<&'static str> {
    Some(match op {
        "entity.trash" => "Move to Trash",
        "entity.restore" => "Restore from Trash",
        "entity.move" => "Move",
        "entity.purge" => "Delete permanently",
        "entity.empty_trash" => "Empty Trash",
        "txn.unlink_transfer" => "Unlink transfer",
        "budget.set" => "Set budget",
        "album.set_cover" => "Set cover",
        "flag.set/starred" => "Star",
        "flag.clear/starred" => "Unstar",
        "flag.set/archived" => "Archive",
        "flag.clear/archived" => "Unarchive",
        "tag.add" => "Add tag",
        "tag.remove" => "Remove tag",
        _ => return None,
    })
}

fn action_words(op: &str) -> String {
    special_action_words(op).map_or_else(
        || {
            op.split_once('.')
                .map_or("change", |(_, verb)| verb)
                .replace(['_', '/'], " ")
        },
        str::to_owned,
    )
}

fn choice_noun(op: &str) -> String {
    if let Some(words) = special_action_words(op) {
        return words.to_owned();
    }
    match op.split('.').next().unwrap_or_default() {
        "task" => "Reminder".to_owned(),
        "person" => "Contact".to_owned(),
        "measurement" => "Health figure".to_owned(),
        "txn" => "Transaction".to_owned(),
        "touch" => "Catch-up".to_owned(),
        other => KINDS
            .iter()
            .find(|k| k.id == other)
            .map_or_else(|| "Change".to_owned(), |k| capitalised(k.name)),
    }
}

fn label_do_choice(steps: &[DoStep], calls: &[ActCall]) -> String {
    let kind_label = if calls.first().is_some_and(|call| {
        call.op == "budget.set"
            && call.slots.contains_key("carry")
            && !call.slots.contains_key("amount")
    }) {
        "Set rollover".to_owned()
    } else {
        choice_noun(calls.first().map_or("", |c| c.op.as_str()))
    };
    let target = steps.iter().find_map(|s| {
        s.args.iter().find_map(|(k, v)| match (k.as_str(), v) {
            ("id" | "title", DoValue::Ref(RefTarget::Name(n))) => Some(n.clone()),
            ("id" | "title", DoValue::Ref(RefTarget::Match(idx))) => Some(format!("@m{idx}")),
            ("id" | "title", DoValue::Ref(RefTarget::Result(idx))) => Some(format!("@r{idx}")),
            ("title", DoValue::Str(n)) => Some(n.clone()),
            _ => None,
        })
    });
    match target {
        Some(name) if !name.trim().is_empty() => format!("{name} ({kind_label})"),
        _ => kind_label,
    }
}

fn maybe_duplicate_note_choice(
    steps: &[DoStep],
    door: &dyn VaultDoor,
    state: &SessionState,
) -> Option<(Proposal, Vec<Chip>, String)> {
    if steps.len() != 1 || steps[0].op != "note.add" {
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
    let existing = door
        .resolve_mention(title, &["note"], state)
        .into_iter()
        .find(|h| h.kind == "note" && h.line.is_none() && h.title.eq_ignore_ascii_case(title))
        .map(|h| (h.entity_id, h.title))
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
        op: "note.append".to_owned(),
        slots: BTreeMap::from([
            (
                "id".to_owned(),
                SlotValue::Handle(Handle::Entity(existing.0)),
            ),
            (
                "items".to_owned(),
                SlotValue::Json(serde_json::json!([body])),
            ),
        ]),
    }];
    let create_calls = vec![ActCall {
        op: "note.add".to_owned(),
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
        op: "note.add".to_owned(),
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
    ocr_lines: &[String],
    prev_stmt: Option<&str>,
    ground_matches: &[crate::ground::VaultMatch],
    now: &Zoned,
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
                        &step.op,
                        "id",
                        target,
                        user_text,
                        ground_matches,
                        now.date(),
                        door,
                        state,
                        ambiguous,
                        missing,
                    ));
                }
                ("items", DoValue::StrList(list)) => items = list.clone(),
                _ => return Err("Choose a note and the items to change.".to_owned()),
            }
        }
        if step.op == "note.append" && !items.is_empty() {
            let mut source_words: BTreeSet<String> =
                normalized_words(user_text).into_iter().collect();
            for line in ocr_lines {
                source_words.extend(normalized_words(line));
            }
            if let Some(prev) = prev_stmt {
                source_words.extend(normalized_words(prev));
            }
            items.retain(|item| {
                let words = normalized_words(item);
                !words.is_empty() && words.iter().all(|word| source_words.contains(word))
            });
            if items.is_empty() {
                return Err(
                    "I couldn't verify which items to add from your message. Could you name them?"
                        .to_owned(),
                );
            }
        }
        let Some(id) = id_slot else {
            return Err("Choose the note to change.".to_owned());
        };
        if items.is_empty() {
            return Err("Choose the items to change.".to_owned());
        }
        return Ok(vec![ActCall {
            op: step.op.clone(),
            slots: BTreeMap::from([
                ("id".to_owned(), id),
                (
                    "items".to_owned(),
                    SlotValue::Json(serde_json::json!(items)),
                ),
            ]),
        }]);
    }

    let mut slots = BTreeMap::new();
    let mut pending_shift: Option<IntervalSpec> = None;
    let mut implicit_today_time_fields: Vec<String> = Vec::new();
    let mut unknown_category: Option<String> = None;

    let step_title = step.args.iter().find_map(|(k, v)| match (k.as_str(), v) {
        ("title", DoValue::Str(s)) => Some(s.as_str()),
        _ => None,
    });
    if matches!(step.op.as_str(), "task.add" | "event.add")
        && (step.args.iter().any(|(k, _)| k == "rule") || has_recurrence_cue(user_text, step_title))
        && has_recurrence_exclusion(user_text)
    {
        return Err("I can't set repeat exceptions like \"except ...\" yet — specify the exact days (for example, Monday to Saturday) or adjust the repeat in the app.".to_owned());
    }

    let arg_order: Vec<usize> = if step.op == "entity.move" {
        (0..step.args.len())
            .filter(|&i| step.args[i].0 == "id")
            .chain(
                (0..step.args.len())
                    .filter(|&i| step.args[i].0 != "id" && step.args[i].0 != "parent_id"),
            )
            .chain((0..step.args.len()).filter(|&i| step.args[i].0 == "parent_id"))
            .collect()
    } else {
        (0..step.args.len()).collect()
    };
    let parent_ref_op = |slots: &BTreeMap<String, SlotValue>| -> Option<String> {
        let child_kind = match step.op.as_str() {
            "entity.move" => step
                .args
                .iter()
                .find(|(key, _)| key == "id")
                .and_then(|(_, val)| match val {
                    DoValue::Ref(RefTarget::Match(n)) => usize::from(*n)
                        .checked_sub(1)
                        .and_then(|i| ground_matches.get(i))
                        .map(|m| m.kind.clone()),
                    DoValue::Ref(RefTarget::Result(n)) => usize::from(*n)
                        .checked_sub(1)
                        .and_then(|i| state.last_results.get(i))
                        .map(|e| e.kind.clone()),
                    DoValue::Ref(RefTarget::It) => {
                        state.focus_entity.as_ref().map(|e| e.kind.clone())
                    }
                    _ => None,
                })
                .or_else(|| match slots.get("id") {
                    Some(SlotValue::Handle(Handle::Entity(eid))) => state
                        .salience_ring
                        .iter()
                        .find(|e| e.entity_id == *eid)
                        .map(|e| e.kind.clone())
                        .or_else(|| {
                            ground_matches
                                .iter()
                                .find(|m| m.entity_id == *eid)
                                .map(|m| m.kind.clone())
                        })
                        .or_else(|| door.lookup_entity(eid).map(|e| e.kind)),
                    _ => None,
                }),
            "container.add" => step
                .args
                .iter()
                .find_map(|(key, val)| match (key.as_str(), val) {
                    ("kind", DoValue::Str(k) | DoValue::Ident(k)) if !k.is_empty() => {
                        Some(k.clone())
                    }
                    _ => None,
                }),
            _ => None,
        };
        child_kind
            .filter(|k| !k.is_empty())
            .map(|k| format!("{k}.move"))
    };

    for idx in arg_order {
        let (k, v) = &step.args[idx];
        if matches!(k.as_str(), "due" | "starts")
            && let DoValue::Interval(raw) = v
        {
            pending_shift = Some(IntervalSpec::parse(raw).map_err(|e| e.to_string())?);
            continue;
        }
        if k == "rule"
            && let DoValue::Str(raw) = v
            && (!raw.trim().to_ascii_uppercase().starts_with("FREQ=")
                || !has_recurrence_cue(user_text, step_title))
        {
            continue;
        }
        let val = match v {
            DoValue::Ref(RefTarget::Name(name)) if k == "section_id" => {
                SlotValue::Text(name.clone())
            }
            DoValue::Ref(_) if k == "section_id" => return Err("Which section?".to_owned()),
            DoValue::Ref(RefTarget::Name(surface)) if points_at_the_list(surface, user_text) => {
                visible_item(&step.op, k, user_text, state)?
            }
            DoValue::Ref(target) => {
                let held = ambiguous.len();
                let narrowed_op = if k == "parent_id" {
                    parent_ref_op(&slots)
                } else {
                    None
                };
                let ref_op = narrowed_op.as_deref().unwrap_or(&step.op);
                let bound = resolve_ref_slot(
                    step_idx,
                    ref_op,
                    k,
                    target,
                    user_text,
                    ground_matches,
                    now.date(),
                    door,
                    state,
                    ambiguous,
                    missing,
                );
                if step.op == "txn.add"
                    && k == "category_id"
                    && ambiguous.len() > held
                    && ambiguous.last().is_some_and(|g| g.candidates.is_empty())
                {
                    unknown_category = ambiguous.pop().map(|g| g.surface);
                    missing.pop();
                    continue;
                }
                bound
            }
            DoValue::SelectIds(subq) => {
                let Some(t) = AssistSchema::compiled().table(&subq.table) else {
                    return Err(format!("Unknown table `{}` in subquery.", subq.table));
                };
                match compile_table_select(subq, t, user_text, ground_matches, now, door, state) {
                    CompiledSelect::Single(q, _) => SlotValue::Find(q),
                    CompiledSelect::Compare(_, _) => return Err(BULK_ALTERNATIVES.to_owned()),
                    CompiledSelect::Error(e) => return Err(e),
                }
            }
            DoValue::At(t) => {
                let spec = TemporalSpec::parse(t).map_err(|e| e.to_string())?;
                let mut eval = if matches!(step.op.as_str(), "task.add" | "event.add")
                    && matches!(k.as_str(), "due" | "starts")
                {
                    eval_temporal_spec_zoned_future(&spec, now)?
                } else {
                    eval_temporal_spec_zoned(&spec, now)?
                };
                let is_forward_field = (step.op.starts_with("task.")
                    || step.op.starts_with("event."))
                    && matches!(k.as_str(), "due" | "starts" | "ends");
                if is_forward_field
                    && matches!(
                        spec,
                        TemporalSpec::Holiday { year: None, .. }
                            | TemporalSpec::MonthDay { year: None, .. }
                    )
                    && let Some(parsed) = temporal_start_str(&eval)
                        .get(..10)
                        .and_then(|d| d.parse::<jiff::civil::Date>().ok())
                    && parsed < now.date()
                    && let Ok(rolled) =
                        eval_temporal_spec_zoned(&spec.with_year(now.date().year() + 1), now)
                {
                    eval = rolled;
                }
                let lower_t = t.trim().to_ascii_lowercase();
                if matches!(step.op.as_str(), "event.edit" | "task.edit")
                    && (k == "starts" || k == "due")
                    && !user_mentions_explicit_date(user_text)
                    && (lower_t.starts_with("today ") || is_bare_hhmm(&lower_t))
                {
                    implicit_today_time_fields.push(k.clone());
                }
                let start = temporal_start_str(&eval);
                if step.op == "measurement.add" && k == "at" {
                    let mut when = start.to_owned();
                    if !matches!(eval, EvaluatedTemporal::Instant(_))
                        || !keep_grounded_time(&mut when, t, user_text, ocr_lines, now)
                        || when.len() <= 10
                    {
                        return Err(crate::check::CheckError::NeedsTime.member_message());
                    }
                }
                SlotValue::Text(start.to_owned())
            }
            DoValue::Interval(raw) => SlotValue::Text(raw.clone()),
            DoValue::Str(s) | DoValue::Ident(s) | DoValue::Number(s) => SlotValue::Text(s.clone()),
            DoValue::Bool(b) => SlotValue::Bool(*b),
            DoValue::StrList(list) => SlotValue::Json(serde_json::json!(list)),
            DoValue::RefList(targets) => {
                let mut handles = Vec::with_capacity(targets.len());
                for target in targets {
                    let SlotValue::Handle(handle) = resolve_ref_slot(
                        step_idx,
                        &step.op,
                        k,
                        target,
                        user_text,
                        ground_matches,
                        now.date(),
                        door,
                        state,
                        ambiguous,
                        missing,
                    ) else {
                        return Err("Choose a person for each entry.".into());
                    };
                    handles.push(handle);
                }
                SlotValue::HandleList(handles)
            }
            DoValue::Splits(parts) => {
                let mut rows = Vec::with_capacity(parts.len());
                for part in parts {
                    let SlotValue::Handle(Handle::Entity(id)) = resolve_ref_slot(
                        step_idx,
                        &step.op,
                        "category_id",
                        &part.category_id,
                        user_text,
                        ground_matches,
                        now.date(),
                        door,
                        state,
                        ambiguous,
                        missing,
                    ) else {
                        return Err(
                            "Choose one matching category for each part of the split.".into()
                        );
                    };
                    let mut row = serde_json::json!({"category_id":id,"amount":part.amount,"flow":part.flow.code()});
                    if let Some(memo) = &part.memo {
                        row["memo"] = serde_json::Value::String(memo.clone());
                    }
                    rows.push(row);
                }
                SlotValue::Json(serde_json::Value::Array(rows))
            }
        };
        slots.insert(k.clone(), val);
    }

    if step.op == "budget.set"
        && let Some(SlotValue::Text(amount)) = slots.get("amount")
        && let Some(code) =
            detect_explicit_currency(amount).or_else(|| detect_explicit_currency(user_text))
    {
        if let Some(SlotValue::Text(chosen)) = slots.get("currency")
            && !chosen.eq_ignore_ascii_case(code)
        {
            return Err("Which currency should I use for this budget?".to_owned());
        }
        if detect_explicit_currency(amount).is_some() {
            slots.insert(
                "amount".to_owned(),
                SlotValue::Text(clean_money_number(amount)),
            );
        }
        slots.insert("currency".to_owned(), SlotValue::Text(code.to_owned()));
    }
    if matches!(step.op.as_str(), "txn.add" | "txn.edit")
        && let Some(SlotValue::Text(raw_amt)) = slots.get("amount")
    {
        let explicit_code =
            detect_explicit_currency(raw_amt).or_else(|| detect_explicit_currency(user_text));
        let accts = door.account_currencies();
        if step.op == "txn.add" && user_mentions_cash(user_text) && !accts.is_empty() {
            let has_valid_cash = matches!(
                slots.get("account_id"),
                Some(SlotValue::Handle(Handle::Entity(id)))
                    if accts.iter().any(|(aid, _, is_cash)| *is_cash && aid == id)
            );
            if !has_valid_cash
                && let Some((acct_id, _, _)) = accts.iter().find(|(_, c, is_cash)| {
                    *is_cash && explicit_code.is_none_or(|code| c.eq_ignore_ascii_case(code))
                })
            {
                let prev = slots.insert(
                    "account_id".to_owned(),
                    SlotValue::Handle(Handle::Entity(acct_id.clone())),
                );
                if let Some(SlotValue::Handle(Handle::Ambiguous(amb_id))) = prev {
                    ambiguous.retain(|g| g.handle != amb_id);
                }
                let miss_key = format!("{step_idx}:account_id");
                missing.retain(|f| f != &miss_key && f != "account_id");
            }
        }
        if let Some(code) = explicit_code
            && !accts.is_empty()
        {
            if let Some((acct_id, _, _)) = accts
                .iter()
                .find(|(_, c, is_cash)| c.eq_ignore_ascii_case(code) && !is_cash)
                .or_else(|| accts.iter().find(|(_, c, _)| c.eq_ignore_ascii_case(code)))
            {
                if step.op == "txn.add" && !slots.contains_key("account_id") {
                    slots.insert(
                        "account_id".to_owned(),
                        SlotValue::Handle(Handle::Entity(acct_id.clone())),
                    );
                }
            } else {
                let mut existing: Vec<String> = accts.iter().map(|(_, c, _)| c.clone()).collect();
                existing.sort();
                existing.dedup();
                let have = existing.join("/");
                return Err(format!(
                    "Your Money accounts use {have}, so I can't log an amount in {code}. Convert it to {have} or add a {code} account in Money first."
                ));
            }
        }
    }

    if let Some(name) = unknown_category
        && let Some(SlotValue::Text(title)) = slots.get_mut("title")
    {
        name_the_shop(title, &name, user_text);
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
        let target_field = if kind == "event" { "starts" } else { "due" };
        slots.remove(target_field);
        if let Some(SlotValue::Handle(Handle::Entity(id))) = slots.get("id") {
            let Some(base_iso) = door.read_scalar_time(kind, id) else {
                return Err("I couldn't read the current time of that item to shift it.".to_owned());
            };
            let shifted = apply_interval_shift(&base_iso, interval).map_err(|e| e.to_string())?;
            slots
                .entry(target_field.to_owned())
                .or_insert_with(|| SlotValue::Text(shifted));
        }
    }

    if let Some(card) = AssistSchema::compiled().action(&step.op) {
        for f in &card.fields {
            let slot_key = format!("{step_idx}:{}", f.name);
            let satisfied = slots.contains_key(&f.name);
            if f.required && !satisfied && !missing.contains(&slot_key) {
                missing.push(slot_key);
            }
        }
    }

    let op = step.op.clone();
    if op == "measurement.add"
        && !slots.contains_key("at")
        && matches!(slots.get("metric"), Some(SlotValue::Text(code))
            if centraid_domain::chat::chat_metric(code).is_some_and(|spec| spec.timed))
        && std::iter::once(user_text)
            .chain(ocr_lines.iter().map(String::as_str))
            .any(|line| {
                let words =
                    crate::turn_guards::normalize_spaced_words(line).replace(" today ", " ");
                let lexed = LexedTurn::extract(&words, &[], None);
                lexed.other_time_words
                    || !lexed.months.is_empty()
                    || !lexed.month_years.is_empty()
                    || line
                        .split(|c: char| !c.is_ascii_digit() && c != '-')
                        .any(|part| part.len() == 10 && part.parse::<jiff::civil::Date>().is_ok())
                    || !clocks_in(line).is_empty()
                    || [
                        " morning ",
                        " afternoon ",
                        " evening ",
                        " night ",
                        " noon ",
                        " midnight ",
                    ]
                    .iter()
                    .any(|word| words.contains(word))
            })
    {
        return Err(crate::check::CheckError::NeedsTime.member_message());
    }
    if matches!(op.as_str(), "measurement.add" | "measurement.clear")
        && matches!(slots.get("metric"), Some(SlotValue::Text(metric)) if metric.starts_with("sleep_"))
        && step.args.iter().any(|(name, val)| name == "day"
            && matches!(val, DoValue::At(t) if matches!(TemporalSpec::parse(t), Ok(TemporalSpec::LastNight))))
    {
        slots.insert("day".to_owned(), SlotValue::Text(now.date().to_string()));
    }
    if matches!(op.as_str(), "measurement.add" | "measurement.clear")
        && let Some(SlotValue::Text(raw_day)) = slots.get_mut("day")
        && let Some(short) = raw_day.get(..10)
    {
        *raw_day = short.to_owned();
    }

    if step.op == "budget.set"
        && let Some(SlotValue::Text(month)) = slots.get_mut("month")
        && month.len() >= 7
        && month.as_bytes()[4] == b'-'
    {
        month.truncate(7);
    }

    if step.op == "touch.edit"
        && matches!(slots.get("notes"), Some(SlotValue::Text(s)) if !s.trim().is_empty())
        && user_asks_to_append_touch_notes(user_text)
    {
        slots.insert("append".to_owned(), SlotValue::Bool(true));
    }

    if matches!(step.op.as_str(), "person.merge" | "place.merge")
        && let (
            Some(SlotValue::Handle(Handle::Entity(from_id))),
            Some(SlotValue::Handle(Handle::Entity(into_id))),
        ) = (slots.get("from").cloned(), slots.get("into").cloned())
        && from_id != into_id
        && let Some(keep_phrase) = extract_keep_phrase(user_text)
    {
        let merge_kind = if step.op == "place.merge" {
            "place"
        } else {
            "person"
        };
        let title_for_id = |id: &str| -> Option<String> {
            ground_matches
                .iter()
                .find(|m| m.entity_id == id)
                .map(|m| m.title.clone())
                .or_else(|| {
                    state
                        .salience_ring
                        .iter()
                        .find(|e| e.entity_id == id)
                        .map(|e| e.title.clone())
                })
                .or_else(|| {
                    state
                        .last_results
                        .iter()
                        .find(|e| e.entity_id == id)
                        .map(|e| e.title.clone())
                })
                .or_else(|| {
                    door.full_record_text(merge_kind, id)
                        .and_then(|t| t.lines().next().map(str::to_owned))
                })
        };
        let kp = normalized_words(keep_phrase);
        let matches_keep = |title: &str| -> bool {
            let tw = normalized_words(title);
            !kp.is_empty()
                && !tw.is_empty()
                && (kp == tw
                    || tw.windows(kp.len()).any(|w| w == kp.as_slice())
                    || (tw.len() <= kp.len() && kp.starts_with(tw.as_slice())))
        };
        let keep_from = title_for_id(&from_id).as_deref().is_some_and(matches_keep);
        let keep_into = title_for_id(&into_id).as_deref().is_some_and(matches_keep);
        if keep_from && !keep_into {
            slots.insert(
                "from".to_owned(),
                SlotValue::Handle(Handle::Entity(into_id)),
            );
            slots.insert(
                "into".to_owned(),
                SlotValue::Handle(Handle::Entity(from_id)),
            );
        }
    }

    if matches!(step.op.as_str(), "event.cancel" | "event.edit")
        && !slots.contains_key("occurrence_date")
        && !slots.contains_key("rule")
    {
        let skip_dest = step.op == "event.edit" && slots.contains_key("starts");
        if let Some(occ_date) = extract_occurrence_date(user_text, now, skip_dest) {
            slots.insert("occurrence_date".to_owned(), SlotValue::Text(occ_date));
        }
    }

    Ok(vec![ActCall { op, slots }])
}

fn points_at_the_list(surface: &str, user_text: &str) -> bool {
    (ordinal_reference(surface).is_some() && said_phrase(user_text, surface))
        || (pointed_ordinal(user_text).is_some() && !said_phrase(user_text, surface))
}

fn visible_item(
    op: &str,
    field: &str,
    user_text: &str,
    state: &SessionState,
) -> Result<SlotValue, String> {
    let shown = state.visible_ids.len();
    let pointed = pointed_ordinal(user_text).or_else(|| {
        user_text
            .split_whitespace()
            .rev()
            .find_map(ordinal_reference)
    });
    let at = match pointed {
        Some(Ordinal::Nth(n)) => n.checked_sub(1),
        Some(Ordinal::Last) => shown.checked_sub(1),
        None => None,
    };
    if shown == 0 {
        return Err("There's no list on screen to count from. Ask to see one first.".to_owned());
    }
    let item = at.and_then(|at| state.visible_ids.get(at)).and_then(|id| {
        state
            .salience_ring
            .iter()
            .find(|e| e.entity_id == *id && !e.deleted && reference_accepts(op, field, &e.kind))
    });
    item.map(|e| SlotValue::Handle(Handle::Entity(e.entity_id.clone())))
        .ok_or_else(|| {
            let items = if shown == 1 { "item" } else { "items" };
            format!(
                "There {} only {shown} {items} in that list.",
                if shown == 1 { "is" } else { "are" }
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn resolve_ref_slot(
    step_idx: usize,
    op: &str,
    field: &str,
    target: &RefTarget,
    user_text: &str,
    ground_matches: &[crate::ground::VaultMatch],
    now_date: jiff::civil::Date,
    door: &dyn VaultDoor,
    state: &SessionState,
    ambiguous: &mut Vec<AmbiguousGroup>,
    missing: &mut Vec<String>,
) -> SlotValue {
    match target {
        RefTarget::Step(n) => SlotValue::Handle(Handle::ChainRef(*n)),
        RefTarget::Result(n) => {
            if let Some(ent) = usize::from(*n)
                .checked_sub(1)
                .and_then(|i| state.last_results.get(i))
                && !ent.deleted
                && reference_accepts(op, field, &ent.kind)
            {
                return SlotValue::Handle(Handle::Entity(ent.entity_id.clone()));
            }
            let amb_id = format!("@a{}", ambiguous.len() + 1);
            ambiguous.push(AmbiguousGroup {
                handle: amb_id.clone(),
                surface: format!("@r{n}"),
                candidates: Vec::new(),
            });
            missing.push(format!("{step_idx}:{field}"));
            SlotValue::Handle(Handle::Ambiguous(amb_id))
        }
        RefTarget::Match(n) => {
            if let Some(m) = usize::from(*n)
                .checked_sub(1)
                .and_then(|idx| ground_matches.get(idx))
            {
                if op == "entity.restore" && reference_accepts(op, field, &m.kind) {
                    let title = strip_disambig_suffix(&m.title);
                    let candidates =
                        write_candidates(title, &[m.kind.as_str()], op, field, door, state);
                    if let [only] = candidates.as_slice()
                        && (only.entity_id == m.entity_id || only.exact)
                    {
                        return SlotValue::Handle(Handle::Entity(only.entity_id.clone()));
                    }
                    let handle = format!("@a{}", ambiguous.len() + 1);
                    ambiguous.push(AmbiguousGroup {
                        handle: handle.clone(),
                        surface: title.to_owned(),
                        candidates,
                    });
                    missing.push(format!("{step_idx}:{field}"));
                    return SlotValue::Handle(Handle::Ambiguous(handle));
                }
                if !m.entity_id.is_empty() && reference_accepts(op, field, &m.kind) {
                    let base_title = strip_disambig_suffix(&m.title);
                    let base_folded = fold_like_index(base_title);
                    let user_folded = fold_like_index(user_text);
                    let title_folded = fold_like_index(&m.title);
                    let full_said = !title_folded.is_empty() && user_folded.contains(&title_folded);
                    let has_dup_base = !base_folded.is_empty()
                        && ground_matches.iter().any(|o| {
                            o.kind == m.kind
                                && !o.entity_id.is_empty()
                                && o.entity_id != m.entity_id
                                && reference_accepts(op, field, &o.kind)
                                && fold_like_index(strip_disambig_suffix(&o.title)) == base_folded
                        });
                    let m_title = title_overlap_words(m);
                    if m.kind == "photo" || has_dup_base || (!full_said && !m_title.is_empty()) {
                        let mut seen = BTreeSet::new();
                        let twins: Vec<EntityHandle> = ground_matches
                            .iter()
                            .filter(|o| {
                                if o.kind != m.kind
                                    || o.entity_id.is_empty()
                                    || !reference_accepts(op, field, &o.kind)
                                {
                                    return false;
                                }
                                let same_base = !base_folded.is_empty()
                                    && fold_like_index(strip_disambig_suffix(&o.title))
                                        == base_folded;
                                let o_title = title_overlap_words(o);
                                let overlap_match = !m_title.is_empty()
                                    && m_title.iter().all(|w| o_title.contains(w));
                                let matched = ((m.kind == "photo" || has_dup_base) && same_base)
                                    || (!full_said && overlap_match);
                                matched && seen.insert(o.entity_id.as_str())
                            })
                            .enumerate()
                            .map(|(i, o)| EntityHandle {
                                handle: format!("@h{}", i + 1),
                                kind: o.kind.clone(),
                                entity_id: o.entity_id.clone(),
                                title: o.title.clone(),
                                exact: false,
                                last_committed: false,
                                deleted: false,
                            })
                            .collect();
                        let cands = if m.kind == "photo" && !base_folded.is_empty() {
                            let photo_cands: Vec<EntityHandle> = write_candidates(
                                base_title,
                                &[m.kind.as_str()],
                                op,
                                field,
                                door,
                                state,
                            )
                            .into_iter()
                            .filter(|c| {
                                c.kind == m.kind
                                    && fold_like_index(strip_disambig_suffix(&c.title))
                                        == base_folded
                            })
                            .collect();
                            if !photo_cands.is_empty() && photo_cands.len() >= twins.len() {
                                photo_cands
                            } else {
                                twins
                            }
                        } else {
                            twins
                        };
                        if cands.len() > 1 {
                            let narrowed =
                                narrow_dated_candidates(cands, user_text, now_date, door);
                            if narrowed.len() == 1 {
                                return SlotValue::Handle(Handle::Entity(
                                    narrowed[0].entity_id.clone(),
                                ));
                            }
                            let amb_id = format!("@a{}", ambiguous.len() + 1);
                            ambiguous.push(AmbiguousGroup {
                                handle: amb_id.clone(),
                                surface: base_title.to_owned(),
                                candidates: narrowed,
                            });
                            missing.push(format!("{step_idx}:{field}"));
                            return SlotValue::Handle(Handle::Ambiguous(amb_id));
                        }
                    }
                    return SlotValue::Handle(Handle::Entity(m.entity_id.clone()));
                }
                if field == "parent_id" && !m.entity_id.is_empty() {
                    let handle = format!("@a{}", ambiguous.len() + 1);
                    missing.push(format!("{step_idx}:{field}"));
                    ambiguous.push(AmbiguousGroup {
                        handle: handle.clone(),
                        surface: m.title.clone(),
                        candidates: Vec::new(),
                    });
                    return SlotValue::Handle(Handle::Ambiguous(handle));
                }
                return resolve_ref_slot(
                    step_idx,
                    op,
                    field,
                    &RefTarget::Name(m.title.clone()),
                    user_text,
                    ground_matches,
                    now_date,
                    door,
                    state,
                    ambiguous,
                    missing,
                );
            }
            let amb_id = format!("@a{}", ambiguous.len() + 1);
            missing.push(format!("{step_idx}:{field}"));
            SlotValue::Handle(Handle::Ambiguous(amb_id))
        }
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
            if points_at_the_list(surface, user_text)
                && let Ok(val) = visible_item(op, field, user_text, state)
            {
                return val;
            }
            let allowed_kinds: Vec<&str> = KINDS
                .iter()
                .map(|k| k.id)
                .chain(["place", "touch", "calendar"])
                .filter(|k| *k != "locker_item" && reference_accepts(op, field, k))
                .collect();
            let surface_lower = surface.to_ascii_lowercase();
            let mut cands = write_candidates(surface, &allowed_kinds, op, field, door, state);
            if cands.is_empty()
                && allowed_kinds.contains(&"person")
                && let Some(singular) = without_plural_s(surface)
            {
                cands = write_candidates(singular, &["person"], op, field, door, state);
            }

            let matches_whole_words = |haystack: &str| {
                let h_words: Vec<String> = haystack
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                    .map(str::to_lowercase)
                    .collect();
                let n_words: Vec<String> = surface
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                    .map(str::to_lowercase)
                    .collect();
                !n_words.is_empty()
                    && h_words.len() >= n_words.len()
                    && h_words
                        .windows(n_words.len())
                        .any(|w| w == n_words.as_slice())
            };
            let word_title: Vec<EntityHandle> = cands
                .iter()
                .filter(|c| c.exact || matches_whole_words(&c.title))
                .cloned()
                .collect();
            if !word_title.is_empty() {
                cands = word_title;
            } else {
                let matching_title: Vec<EntityHandle> = cands
                    .iter()
                    .filter(|c| c.exact || c.title.to_ascii_lowercase().contains(&surface_lower))
                    .cloned()
                    .collect();
                if !matching_title.is_empty() {
                    cands = matching_title;
                }
            }

            if matches!(op.split('.').next(), Some("flag" | "tag" | "entity"))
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

            if cands.len() > 1
                && cands
                    .iter()
                    .all(|c| matches!(c.kind.as_str(), "txn" | "workout" | "photo"))
            {
                cands = narrow_dated_candidates(cands, user_text, now_date, door);
            }

            if cands.len() == 1
                || (cands.len() > 1
                    && cands[0].exact
                    && !cands[1].exact
                    && !(is_destructive_op(op)
                        && cands.iter().skip(1).any(|c| c.kind == cands[0].kind)))
            {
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

fn write_candidates(
    surface: &str,
    allowed_kinds: &[&str],
    op: &str,
    field: &str,
    door: &dyn VaultDoor,
    state: &SessionState,
) -> Vec<EntityHandle> {
    let fits = |kind: &str| {
        reference_accepts(op, field, kind) && (kind.is_empty() || allowed_kinds.contains(&kind))
    };
    let surface_lower = surface.to_ascii_lowercase();
    let mut cands: Vec<EntityHandle> = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let push_hits =
        |hits: Vec<CeixHit>, cands: &mut Vec<EntityHandle>, seen_ids: &mut BTreeSet<String>| {
            for h in hits {
                if h.line.is_none() && fits(&h.kind) && seen_ids.insert(h.entity_id.clone()) {
                    let exact = h.exact || h.title.eq_ignore_ascii_case(surface);
                    let handle = format!("@h{}", cands.len() + 1);
                    cands.push(EntityHandle {
                        handle,
                        kind: h.kind,
                        entity_id: h.entity_id,
                        title: h.title,
                        exact,
                        last_committed: false,
                        deleted: false,
                    });
                }
            }
        };
    if matches!(op, "entity.purge" | "entity.restore") {
        push_hits(
            door.resolve_trashed_mention(surface, allowed_kinds),
            &mut cands,
            &mut seen_ids,
        );
        if op == "entity.restore" || !cands.is_empty() {
            return cands;
        }
    }
    push_hits(
        door.resolve_mention(surface, allowed_kinds, state),
        &mut cands,
        &mut seen_ids,
    );
    for e in &state.salience_ring {
        if !e.deleted
            && fits(&e.kind)
            && e.title.to_ascii_lowercase().contains(&surface_lower)
            && seen_ids.insert(e.entity_id.clone())
        {
            let mut cloned = e.clone();
            cloned.exact = e.title.eq_ignore_ascii_case(surface);
            cands.push(cloned);
        }
    }
    cands
}

fn name_the_shop(title: &mut String, name: &str, user_text: &str) {
    let folded = fold_like_index(name);
    if folded.is_empty() || fold_like_index(title).contains(&folded) {
        return;
    }
    if let Some(preposition) = ["at", "from"]
        .iter()
        .find(|p| said_phrase(user_text, &format!("{p} {name}")))
    {
        *title = format!("{title} {preposition} {name}");
    }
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

fn find_out_of_bounds_match_in_bool(expr: &BoolExpr, match_count: usize) -> Option<u8> {
    let bad = |n: u8| (n == 0 || usize::from(n) > match_count).then_some(n);
    match expr {
        BoolExpr::AboutMatch(n) | BoolExpr::Ref(RefTarget::Match(n)) => bad(*n),
        BoolExpr::Cmp {
            value: PredValue::Ref(RefTarget::Match(n)),
            ..
        } => bad(*n),
        BoolExpr::Not(inner) => find_out_of_bounds_match_in_bool(inner, match_count),
        BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
            find_out_of_bounds_match_in_bool(l, match_count)
                .or_else(|| find_out_of_bounds_match_in_bool(r, match_count))
        }
        _ => None,
    }
}

fn find_out_of_bounds_match(stmt: &Statement, match_count: usize) -> Option<u8> {
    let bad = |n: u8| (n == 0 || usize::from(n) > match_count).then_some(n);
    match stmt {
        Statement::Select(SelectStmt::Table(t)) => t
            .filter
            .as_ref()
            .and_then(|f| find_out_of_bounds_match_in_bool(f, match_count)),
        Statement::Eval(prog) => prog.bindings.iter().find_map(|t| {
            t.filter
                .as_ref()
                .and_then(|f| find_out_of_bounds_match_in_bool(f, match_count))
        }),
        Statement::Do(steps) => steps.iter().find_map(|s| {
            s.args.iter().find_map(|(_, v)| match v {
                DoValue::Ref(RefTarget::Match(n)) => bad(*n),
                DoValue::SelectIds(subq) => subq
                    .filter
                    .as_ref()
                    .and_then(|f| find_out_of_bounds_match_in_bool(f, match_count)),
                _ => None,
            })
        }),
        _ => None,
    }
}

fn find_out_of_bounds_result_in_bool(expr: &BoolExpr, result_count: usize) -> Option<u8> {
    let bad = |n: u8| (n == 0 || usize::from(n) > result_count).then_some(n);
    match expr {
        BoolExpr::AboutResult(n) | BoolExpr::Ref(RefTarget::Result(n)) => bad(*n),
        BoolExpr::Cmp {
            value: PredValue::Ref(RefTarget::Result(n)),
            ..
        } => bad(*n),
        BoolExpr::Not(inner) => find_out_of_bounds_result_in_bool(inner, result_count),
        BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
            find_out_of_bounds_result_in_bool(l, result_count)
                .or_else(|| find_out_of_bounds_result_in_bool(r, result_count))
        }
        _ => None,
    }
}

fn find_out_of_bounds_result(stmt: &Statement, result_count: usize) -> Option<u8> {
    let bad = |n: u8| (n == 0 || usize::from(n) > result_count).then_some(n);
    match stmt {
        Statement::Select(SelectStmt::Table(t)) => t
            .filter
            .as_ref()
            .and_then(|f| find_out_of_bounds_result_in_bool(f, result_count)),
        Statement::Eval(prog) => prog.bindings.iter().find_map(|t| {
            t.filter
                .as_ref()
                .and_then(|f| find_out_of_bounds_result_in_bool(f, result_count))
        }),
        Statement::Do(steps) => steps.iter().find_map(|s| {
            s.args.iter().find_map(|(_, v)| match v {
                DoValue::Ref(RefTarget::Result(n)) => bad(*n),
                DoValue::SelectIds(subq) => subq
                    .filter
                    .as_ref()
                    .and_then(|f| find_out_of_bounds_result_in_bool(f, result_count)),
                _ => None,
            })
        }),
        _ => None,
    }
}

fn format_cross_table_chip(kind_id: &str, header: &str) -> String {
    let plural = capitalised(kind_label(kind_id, 2));
    if header.is_empty() {
        plural
    } else {
        format!("{plural} ({header})")
    }
}

fn eval_forward_temporal(raw: &str, now: &Zoned) -> Result<EvaluatedTemporal, String> {
    let spec = TemporalSpec::parse(raw).map_err(|e| e.to_string())?;
    let eval = eval_temporal_spec_zoned(&spec, now)?;
    if matches!(
        spec,
        TemporalSpec::Holiday { year: None, .. } | TemporalSpec::MonthDay { year: None, .. }
    ) && let Some(parsed) = temporal_start_str(&eval)
        .get(..10)
        .and_then(|d| d.parse::<jiff::civil::Date>().ok())
        && parsed < now.date()
        && let Ok(rolled) = eval_temporal_spec_zoned(&spec.with_year(now.date().year() + 1), now)
    {
        return Ok(rolled);
    }
    Ok(eval)
}

fn parse_pending_shift(user_text: &str) -> Option<IntervalSpec> {
    let lower = user_text
        .replace(['\u{2018}', '\u{2019}'], "'")
        .to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has_verb = tokens.iter().any(|t| {
        matches!(
            *t,
            "push" | "move" | "bump" | "shift" | "delay" | "postpone"
        )
    });
    if !has_verb {
        return None;
    }
    let has_pronoun = tokens.iter().any(|t| matches!(*t, "it" | "that" | "this"));
    if !has_pronoun {
        return None;
    }
    let negative = tokens
        .iter()
        .any(|t| matches!(*t, "earlier" | "sooner" | "forward" | "up"));
    let sign = if negative { -1i64 } else { 1i64 };
    for i in 0..tokens.len() {
        let (amount, unit_idx) = match (tokens[i], tokens.get(i + 1).copied()) {
            ("half", Some("an" | "a")) => (30i64, i + 2),
            ("an" | "a", _) => (1i64, i + 1),
            ("one", _) => (1i64, i + 1),
            ("two", _) => (2i64, i + 1),
            ("three", _) => (3i64, i + 1),
            (n, _) => match n.parse::<i64>() {
                Ok(v) if (1..=365).contains(&v) => (v, i + 1),
                _ => continue,
            },
        };
        let Some(unit_tok) = tokens.get(unit_idx).copied() else {
            continue;
        };
        if amount == 30 && matches!(unit_tok, "hour" | "hours" | "hr" | "hrs") {
            return Some(IntervalSpec {
                signed_amount: sign * 30,
                unit: crate::temporal::IntervalUnit::Minute,
            });
        }
        let unit = match unit_tok {
            "minute" | "minutes" | "min" | "mins" => crate::temporal::IntervalUnit::Minute,
            "hour" | "hours" | "hr" | "hrs" => crate::temporal::IntervalUnit::Hour,
            "day" | "days" => crate::temporal::IntervalUnit::Day,
            "week" | "weeks" => crate::temporal::IntervalUnit::Week,
            _ => continue,
        };
        return Some(IntervalSpec {
            signed_amount: sign * amount,
            unit,
        });
    }
    None
}

fn parse_pending_rename(user_text: &str) -> Option<String> {
    let trimmed = user_text.trim().trim_end_matches(['.', '!', '?']);
    let lower = trimmed.to_ascii_lowercase();
    for prefix in [
        "actually call it ",
        "call it ",
        "rename it to ",
        "rename that to ",
        "change the title to ",
        "change title to ",
    ] {
        if lower.starts_with(prefix) {
            let rest = trimmed[prefix.len()..].trim().trim_matches(['"', '\'']);
            if !rest.is_empty() {
                return Some(rest.to_owned());
            }
        }
    }
    None
}

fn parse_pending_time_override(user_text: &str) -> Option<jiff::civil::Time> {
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    let has_cue = [
        " meant ",
        " actually ",
        " sorry ",
        " make it ",
        " make that ",
        " change it to ",
        " instead ",
        " no ",
    ]
    .iter()
    .any(|cue| spaced.contains(cue));
    if !has_cue {
        return None;
    }
    let found = clocks_in(user_text);
    (found.len() == 1).then(|| found[0])
}

fn clocks_in(user_text: &str) -> Vec<jiff::civil::Time> {
    let normalized = time_in_digits(user_text);
    let toks: Vec<&str> = normalized
        .split(|c: char| !c.is_ascii_alphanumeric() && c != ':' && c != '.')
        .filter(|s| !s.is_empty())
        .collect();
    let to_24h = |h: i8, is_pm: bool| -> i8 {
        match (h, is_pm) {
            (12, false) => 0,
            (12, true) => 12,
            (x, true) => x + 12,
            (x, false) => x,
        }
    };
    let mut found = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let raw = toks[i].trim_end_matches('.').to_ascii_lowercase();
        let (core, mut mer) = if let Some(h) = raw.strip_suffix("am") {
            (h, Some(false))
        } else if let Some(h) = raw.strip_suffix("pm") {
            (h, Some(true))
        } else {
            (raw.as_str(), None)
        };
        let next_is_mer = if mer.is_none() {
            match toks
                .get(i + 1)
                .map(|s| s.trim_end_matches('.').to_ascii_lowercase())
                .as_deref()
            {
                Some("am" | "a.m") => {
                    mer = Some(false);
                    true
                }
                Some("pm" | "p.m") => {
                    mer = Some(true);
                    true
                }
                _ => false,
            }
        } else {
            false
        };
        if let Some((hh, mm)) = core.split_once(':')
            && (1..=2).contains(&hh.len())
            && mm.len() == 2
            && let (Ok(mut h), Ok(m)) = (hh.parse::<i8>(), mm.parse::<i8>())
        {
            if let Some(is_pm) = mer
                && (1..=12).contains(&h)
            {
                h = to_24h(h, is_pm);
            }
            if let Ok(t) = jiff::civil::Time::new(h, m, 0, 0) {
                found.push(t);
            }
            i += if next_is_mer { 2 } else { 1 };
            continue;
        }
        if let Some(is_pm) = mer
            && (1..=2).contains(&core.len())
            && let Ok(h) = core.parse::<i8>()
            && (1..=12).contains(&h)
            && let Ok(t) = jiff::civil::Time::new(to_24h(h, is_pm), 0, 0, 0)
        {
            found.push(t);
            i += if next_is_mer { 2 } else { 1 };
            continue;
        }
        i += 1;
    }
    found
}

fn keep_grounded_time(
    due: &mut String,
    raw: &str,
    user_text: &str,
    ocr_lines: &[String],
    now: &Zoned,
) -> bool {
    let Ok(spec) = TemporalSpec::parse(raw) else {
        return false;
    };
    let mut source = user_text.to_owned();
    for line in ocr_lines {
        source.push(' ');
        source.push_str(line);
    }
    if matches!(spec, TemporalSpec::Rolling { .. } | TemporalSpec::Now) {
        return said_phrase(&source, raw);
    }
    let time_said = due.parse::<jiff::civil::DateTime>().is_ok_and(|dt| {
        let clock = dt.time();
        clocks_in(&source).contains(&clock)
            || (clock.minute() == 0 && clock.hour() == 0 && said_phrase(&source, "midnight"))
            || (clock.minute() == 0
                && ["at", "by"]
                    .iter()
                    .any(|cue| said_phrase(&source, &format!("{cue} {}", clock.hour())))
                && !has_number_with_unit(&source, &["am", "pm"])
                && !source.contains(':'))
    });
    if !time_said {
        due.truncate(10);
    }
    crate::turn_guards::reminder_day_said(&spec, raw, &source, now.date(), time_said)
}

fn parse_pending_amount_override(user_text: &str) -> Option<String> {
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    let has_cue = [
        " meant ",
        " actually ",
        " sorry ",
        " make it ",
        " make that ",
        " change it to ",
        " instead ",
        " no ",
    ]
    .iter()
    .any(|cue| spaced.contains(cue));
    if !has_cue {
        return None;
    }
    let lexed = LexedTurn::extract(user_text, &[], None);
    if lexed.money.len() == 1 {
        return Some(lexed.money[0].clone());
    }
    (lexed.numbers.len() == 1).then(|| lexed.numbers[0].clone())
}

fn patch_pending_amount(call: &mut ActCall, user_text: &str) -> bool {
    if !matches!(call.op.as_str(), "txn.add" | "txn.edit") {
        return false;
    }
    let Some(raw) = parse_pending_amount_override(user_text) else {
        return false;
    };
    let Some(SlotValue::Text(previous)) = call.slots.get_mut("amount") else {
        return false;
    };
    if raw == *previous {
        return false;
    }
    *previous = raw;
    true
}

fn try_patch_pending_proposal(
    pending: &Proposal,
    steps: Option<&[DoStep]>,
    user_text: &str,
    now: &Zoned,
) -> Option<Vec<ActCall>> {
    if !pending.ready || pending.calls.len() != 1 {
        return None;
    }
    let mut call = pending.calls[0].clone();
    let kind = call.op.split('.').next()?.to_owned();
    let shift_slot = |c: &mut ActCall, interval: IntervalSpec| -> bool {
        let mut changed = false;
        for field in ["starts", "ends", "due"] {
            if let Some(SlotValue::Text(iso)) = c.slots.get_mut(field)
                && let Ok(shifted) = apply_interval_shift(iso, interval)
            {
                *iso = shifted;
                changed = true;
            }
        }
        changed
    };
    let patch_override_time = |c: &mut ActCall, new_t: jiff::civil::Time| -> bool {
        let field = if c.slots.contains_key("due") {
            "due"
        } else if c.slots.contains_key("starts") {
            "starts"
        } else {
            return false;
        };
        let Some(SlotValue::Text(iso)) = c.slots.get(field).cloned() else {
            return false;
        };
        let Ok(old_dt) = iso.parse::<jiff::civil::DateTime>() else {
            return false;
        };
        let new_dt = jiff::civil::DateTime::from_parts(old_dt.date(), new_t);
        if new_dt == old_dt {
            return false;
        }
        let delta_mins = (i64::from(new_t.hour()) * 60 + i64::from(new_t.minute()))
            - (i64::from(old_dt.hour()) * 60 + i64::from(old_dt.minute()));
        c.slots.insert(
            field.to_owned(),
            SlotValue::Text(new_dt.strftime("%Y-%m-%dT%H:%M").to_string()),
        );
        if field == "starts"
            && let Some(SlotValue::Text(end_iso)) = c.slots.get_mut("ends")
            && let Ok(shifted) = apply_interval_shift(
                end_iso,
                IntervalSpec {
                    signed_amount: delta_mins,
                    unit: crate::temporal::IntervalUnit::Minute,
                },
            )
        {
            *end_iso = shifted;
        }
        true
    };
    if let Some(steps) = steps {
        let [step] = steps else {
            return None;
        };
        if step.op == call.op {
            if let Some(new_t) = parse_pending_time_override(user_text) {
                let echo_matches_new = step.args.iter().any(|(k, v)| {
                    if !matches!(k.as_str(), "due" | "starts") {
                        return false;
                    }
                    let DoValue::At(raw) = v else {
                        return false;
                    };
                    eval_forward_temporal(raw, now).ok().is_some_and(|ev| {
                        temporal_start_str(&ev)
                            .parse::<jiff::civil::DateTime>()
                            .is_ok_and(|dt| dt.time() == new_t)
                    })
                });
                if !echo_matches_new && patch_override_time(&mut call, new_t) {
                    return Some(vec![call]);
                }
            }
            if patch_pending_amount(&mut call, user_text) {
                return Some(vec![call]);
            }
        }
        if step.op != format!("{kind}.edit") {
            return None;
        }
        let targets_it = step
            .args
            .iter()
            .any(|(k, v)| k == "id" && matches!(v, DoValue::Ref(RefTarget::It)));
        if !targets_it {
            return None;
        }
        let mut changed = false;
        for (k, v) in &step.args {
            match (k.as_str(), v) {
                ("id", _) => {}
                ("ends", DoValue::Interval(raw)) => {
                    call.slots.insert(k.clone(), SlotValue::Text(raw.clone()));
                    changed = true;
                }
                ("due" | "starts", DoValue::Interval(raw)) => {
                    let interval = IntervalSpec::parse(raw).ok()?;
                    changed |= shift_slot(&mut call, interval);
                }
                ("starts" | "ends" | "due", DoValue::At(raw)) => {
                    if let Ok(TemporalSpec::TimeOnly(t)) = TemporalSpec::parse(raw)
                        && matches!(k.as_str(), "starts" | "due")
                    {
                        changed |= patch_override_time(&mut call, t);
                    } else {
                        let eval = eval_forward_temporal(raw, now).ok()?;
                        call.slots.insert(
                            k.clone(),
                            SlotValue::Text(temporal_start_str(&eval).to_owned()),
                        );
                        changed = true;
                    }
                }
                ("title" | "notes", DoValue::Str(s)) => {
                    call.slots.insert(k.clone(), SlotValue::Text(s.clone()));
                    changed = true;
                }
                ("amount", DoValue::Number(raw) | DoValue::Str(raw)) => {
                    call.slots.insert(k.clone(), SlotValue::Text(raw.clone()));
                    changed = true;
                }
                ("flow", DoValue::Ident(flow) | DoValue::Str(flow))
                    if matches!(flow.as_str(), "in" | "out") =>
                {
                    call.slots.insert(k.clone(), SlotValue::Text(flow.clone()));
                    changed = true;
                }
                _ => return None,
            }
        }
        return changed.then_some(vec![call]);
    }
    if let Some(new_t) = parse_pending_time_override(user_text)
        && patch_override_time(&mut call, new_t)
    {
        return Some(vec![call]);
    }
    if patch_pending_amount(&mut call, user_text) {
        return Some(vec![call]);
    }
    if let Some(interval) = parse_pending_shift(user_text)
        && shift_slot(&mut call, interval)
    {
        return Some(vec![call]);
    }
    if let Some(title) = parse_pending_rename(user_text)
        && call.slots.contains_key("title")
    {
        call.slots
            .insert("title".to_owned(), SlotValue::Text(title));
        return Some(vec![call]);
    }
    None
}

fn rewrite_future_touch_to_event(
    step: DoStep,
    user_text: &str,
    ground_matches: &[crate::ground::VaultMatch],
    now: &Zoned,
) -> Option<DoStep> {
    if step.op != "touch.add" {
        return Some(step);
    }
    let starts_future = step.args.iter().any(|(k, v)| {
        if k != "starts" {
            return false;
        }
        let DoValue::At(raw) = v else {
            return false;
        };
        let Ok(eval) = eval_temporal_zoned(raw, now) else {
            return false;
        };
        let iso = temporal_start_str(&eval);
        if let Ok(dt) = iso.parse::<jiff::civil::DateTime>() {
            dt > now.datetime()
        } else if let Ok(d) = iso.get(..10).unwrap_or("").parse::<jiff::civil::Date>() {
            d > now.date()
        } else {
            false
        }
    });
    if !touch_should_be_event(user_text, starts_future) {
        return Some(step);
    }
    let mut person = None;
    let mut kind = None;
    let mut args = Vec::new();
    for (key, value) in step.args {
        match key.as_str() {
            "people" => {
                let DoValue::RefList(targets) = value else {
                    return None;
                };
                let name = match targets.as_slice() {
                    [RefTarget::Match(n)] => ground_matches
                        .get(usize::from(*n).checked_sub(1)?)
                        .filter(|m| m.kind == "person")?
                        .title
                        .clone(),
                    [RefTarget::Name(name)] => name.clone(),
                    _ => return None,
                };
                if name.trim().is_empty() {
                    return None;
                }
                person = Some(name);
            }
            "kind" => match value {
                DoValue::Str(raw) | DoValue::Ident(raw) if !raw.trim().is_empty() => {
                    kind = Some(raw)
                }
                _ => return None,
            },
            _ if centraid_domain::chat::write_field("event.add", &key).is_some() => {
                args.push((key, value))
            }
            _ => return None,
        }
    }
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    let noun = if spaced.contains(" call ") || kind.as_deref() == Some("call") {
        "Call"
    } else if spaced.contains(" coffee ") {
        "Coffee"
    } else if spaced.contains(" lunch ") {
        "Lunch"
    } else if spaced.contains(" dinner ") {
        "Dinner"
    } else if spaced.contains(" breakfast ") {
        "Breakfast"
    } else if spaced.contains(" brunch ") {
        "Brunch"
    } else if spaced.contains(" catch up ") || spaced.contains(" catchup ") {
        "Catch-up"
    } else {
        kind.as_deref()
            .filter(|k| !matches!(*k, "met-up" | "meeting"))
            .unwrap_or("Meeting")
    };
    let title = match person {
        Some(name) => format!("{noun} with {}", name.trim()),
        None => noun.to_owned(),
    };
    args.insert(0, ("title".to_owned(), DoValue::Str(title)));
    Some(DoStep {
        op: "event.add".to_owned(),
        args,
    })
}

fn conserve_txn_qualifier(
    query: &mut ReadPlan,
    header: &mut String,
    user_text: &str,
    ground_matches: &[crate::ground::VaultMatch],
) {
    if query.kind != "txn"
        || query.group_by.is_some()
        || (query.limit.is_none() && query.aggregate.is_none())
        || !query.exclude_queries.is_empty()
        || !query.exclude_ids.is_empty()
        || [
            "query",
            "category_id",
            "merchant",
            "id",
            "account_id",
            "tag",
        ]
        .iter()
        .any(|k| query.filters.contains_key(*k))
    {
        return;
    }
    const GENERIC_MONEY: &[&str] = &[
        "purchase",
        "purchases",
        "spend",
        "spending",
        "spent",
        "expense",
        "expenses",
        "cost",
        "costs",
        "costing",
        "bill",
        "bills",
        "payment",
        "payments",
        "paid",
        "pay",
        "buy",
        "bought",
        "money",
        "amount",
        "total",
        "transaction",
        "transactions",
        "income",
        "salary",
    ];
    let user_words: BTreeSet<String> = normalized_words(user_text).into_iter().collect();
    if let Some(m) = ground_matches.iter().find(|m| {
        matches!(m.kind.as_str(), "category" | "txn")
            && m.overlap_words.iter().any(|w| {
                let lw = w.to_ascii_lowercase();
                !GENERIC_MONEY.contains(&lw.as_str()) && user_words.contains(&lw)
            })
    }) {
        query
            .filters
            .insert("query".to_owned(), SlotValue::Text(m.title.clone()));
        if header.is_empty() {
            *header = m.title.clone();
        } else {
            *header = format!("{} · {header}", m.title);
        }
        return;
    }
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    let fallback_term =
        if spaced.contains(" getting around ") || spaced.contains(" public transport ") {
            Some("commute".to_owned())
        } else if spaced.contains(" eating out ") || spaced.contains(" dining out ") {
            Some("dining".to_owned())
        } else if spaced.contains(" shopping ") {
            Some("shopping".to_owned())
        } else {
            normalized_words(user_text).into_iter().find(|w| {
                !GENERIC_MONEY.contains(&w.as_str())
                    && centraid_domain::chat_related::related_to(w).is_some()
            })
        };
    if let Some(term) = fallback_term {
        let label = capitalised(&term);
        query
            .filters
            .insert("query".to_owned(), SlotValue::Text(term));
        if header.is_empty() {
            *header = label;
        } else {
            *header = format!("{label} · {header}");
        }
    }
}

fn parse_event_span(subtitle: &str) -> Option<(jiff::civil::DateTime, jiff::civil::DateTime)> {
    let parse_dt = |raw: &str| {
        raw.parse::<jiff::civil::DateTime>()
            .ok()
            .or_else(|| raw.get(..16)?.parse::<jiff::civil::DateTime>().ok())
    };
    let first = subtitle.split(" · ").next()?.trim();
    let (start_raw, end_raw) = first
        .split_once('–')
        .map_or((first, None), |(s, e)| (s.trim(), Some(e.trim())));
    if !start_raw.contains('T') {
        return None;
    }
    let start = parse_dt(start_raw)?;
    let end = end_raw
        .and_then(|raw| {
            if raw.contains('T') {
                parse_dt(raw)
            } else {
                let hhmm = raw.get(..5)?;
                let (h, m) = hhmm.split_once(':')?;
                let time = jiff::civil::time(h.parse().ok()?, m.parse().ok()?, 0, 0);
                Some(jiff::civil::DateTime::from_parts(start.date(), time))
            }
        })
        .or_else(|| start.checked_add(jiff::Span::new().minutes(60)).ok())?;
    (end >= start).then_some((start, end))
}

fn canonicalize_ref_target(
    target: &RefTarget,
    matches: &[crate::ground::VaultMatch],
    prev_results: &[EntityHandle],
    focus: Option<&(String, String)>,
) -> RefTarget {
    match target {
        RefTarget::Match(n) => usize::from(*n)
            .checked_sub(1)
            .and_then(|i| matches.get(i))
            .map_or_else(|| target.clone(), |m| RefTarget::Name(m.title.clone())),
        RefTarget::Result(n) => usize::from(*n)
            .checked_sub(1)
            .and_then(|i| prev_results.get(i))
            .map_or_else(|| target.clone(), |r| RefTarget::Name(r.title.clone())),
        RefTarget::It => focus.map_or_else(|| target.clone(), |(_, t)| RefTarget::Name(t.clone())),
        other => other.clone(),
    }
}

fn collect_canonical_and(
    expr: &BoolExpr,
    matches: &[crate::ground::VaultMatch],
    prev_results: &[EntityHandle],
    focus: Option<&(String, String)>,
    out: &mut Vec<BoolExpr>,
) {
    if let BoolExpr::And(l, r) = expr {
        collect_canonical_and(l, matches, prev_results, focus, out);
        collect_canonical_and(r, matches, prev_results, focus, out);
    } else {
        out.push(canonicalize_bool(expr, matches, prev_results, focus));
    }
}

fn canonicalize_bool(
    expr: &BoolExpr,
    matches: &[crate::ground::VaultMatch],
    prev_results: &[EntityHandle],
    focus: Option<&(String, String)>,
) -> BoolExpr {
    match expr {
        BoolExpr::AboutMatch(n) => usize::from(*n)
            .checked_sub(1)
            .and_then(|i| matches.get(i))
            .map_or_else(|| expr.clone(), |m| BoolExpr::About(m.title.clone())),
        BoolExpr::AboutResult(n) => usize::from(*n)
            .checked_sub(1)
            .and_then(|i| prev_results.get(i))
            .map_or_else(|| expr.clone(), |r| BoolExpr::About(r.title.clone())),
        BoolExpr::Ref(t) => BoolExpr::Ref(canonicalize_ref_target(t, matches, prev_results, focus)),
        BoolExpr::Cmp { column, op, value } => BoolExpr::Cmp {
            column: column.clone(),
            op: *op,
            value: match value {
                PredValue::Ref(t) => {
                    PredValue::Ref(canonicalize_ref_target(t, matches, prev_results, focus))
                }
                other => other.clone(),
            },
        },
        BoolExpr::Not(inner) => BoolExpr::Not(Box::new(canonicalize_bool(
            inner,
            matches,
            prev_results,
            focus,
        ))),
        BoolExpr::And(_, _) => {
            let mut items = Vec::new();
            collect_canonical_and(expr, matches, prev_results, focus, &mut items);
            items.sort_by_key(ToString::to_string);
            items.dedup();
            let mut iter = items.into_iter();
            let first = iter.next().unwrap_or_else(|| expr.clone());
            iter.fold(first, |acc, item| {
                BoolExpr::And(Box::new(acc), Box::new(item))
            })
        }
        BoolExpr::Or(l, r) => BoolExpr::Or(
            Box::new(canonicalize_bool(l, matches, prev_results, focus)),
            Box::new(canonicalize_bool(r, matches, prev_results, focus)),
        ),
        other => other.clone(),
    }
}

fn canonicalize_table_select(
    sel: &TableSelect,
    matches: &[crate::ground::VaultMatch],
    prev_results: &[EntityHandle],
    focus: Option<&(String, String)>,
) -> TableSelect {
    let mut out = sel.clone();
    out.filter = sel
        .filter
        .as_ref()
        .map(|f| canonicalize_bool(f, matches, prev_results, focus));
    out.canonicalize()
}

fn canonicalize_stmt_for_history(
    stmt: &Statement,
    matches: &[crate::ground::VaultMatch],
    prev_results: &[EntityHandle],
    focus: Option<&(String, String)>,
) -> Statement {
    match stmt {
        Statement::Select(SelectStmt::Table(t)) => Statement::Select(SelectStmt::Table(Box::new(
            canonicalize_table_select(t, matches, prev_results, focus),
        ))),
        Statement::Eval(prog) => Statement::Eval(EvalProgram {
            bindings: prog
                .bindings
                .iter()
                .map(|b| canonicalize_table_select(b, matches, prev_results, focus))
                .collect(),
            expr: prog.expr.clone(),
        }),
        Statement::Do(steps) => Statement::Do(
            steps
                .iter()
                .map(|s| DoStep {
                    op: s.op.clone(),
                    args: s
                        .args
                        .iter()
                        .map(|(k, v)| {
                            let nv = match v {
                                DoValue::Ref(t) => DoValue::Ref(canonicalize_ref_target(
                                    t,
                                    matches,
                                    prev_results,
                                    focus,
                                )),
                                DoValue::SelectIds(t) => DoValue::SelectIds(Box::new(
                                    canonicalize_table_select(t, matches, prev_results, focus),
                                )),
                                other => other.clone(),
                            };
                            (k.clone(), nv)
                        })
                        .collect(),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn canonical_plan(query: &ReadPlan) -> ReadPlan {
    let mut out = query.clone();
    for (k, v) in &mut out.filters {
        if matches!(
            k.as_str(),
            "query" | "text" | "category_id" | "merchant" | "location" | "tag"
        ) && let SlotValue::Text(s) = v
        {
            *s = s.trim().to_ascii_lowercase();
        }
    }
    out.exclude_queries = out
        .exclude_queries
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    out.exclude_queries.sort();
    out.exclude_queries.dedup();
    out.exclude_ids.sort();
    out.exclude_ids.dedup();
    if out.kind == "txn" && matches!(out.filters.get("transfer"), Some(SlotValue::Bool(false))) {
        out.filters.remove("transfer");
    }
    if out.aggregate.is_some() && out.group_by.is_none() {
        out.sort = None;
        out.limit = None;
    }
    out
}

fn canonical_summary_lines(summary: &str) -> Vec<&str> {
    summary
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Nothing matches "))
        .collect()
}

fn card_id_set(r: &QueryResult) -> BTreeSet<(&str, &str)> {
    r.cards
        .iter()
        .map(|c| (c.entity.as_str(), c.id.as_str()))
        .collect()
}

fn working_set_id_set(r: &QueryResult) -> BTreeSet<[u8; 16]> {
    r.working_set.entity_ids.iter().copied().collect()
}

fn query_result_has_hit(r: &QueryResult) -> bool {
    if !r.cards.is_empty() {
        return true;
    }
    r.summary.as_deref().is_some_and(|s| {
        canonical_summary_lines(s).first().is_some_and(|first| {
            !first.is_empty()
                && *first != NOTHING_FOUND
                && *first != "No events found."
                && !first.starts_with("No matching")
                && !first.starts_with("No category named ")
                && !first.starts_with("No tag named ")
                && !first.starts_with("0 ")
        })
    })
}

fn query_results_equivalent(
    q1: &ReadPlan,
    r1: &QueryResult,
    q2: &ReadPlan,
    r2: &QueryResult,
) -> bool {
    if q1.aggregate.is_none() && q2.aggregate.is_none() {
        if r1.cards.is_empty() || r2.cards.is_empty() {
            return false;
        }
        if q1.limit.is_none() && q2.limit.is_none() {
            if r1.working_set.total_count != r2.working_set.total_count {
                return false;
            }
            if !r1.working_set.entity_ids.is_empty()
                && !r2.working_set.entity_ids.is_empty()
                && r1.working_set.total_count <= crate::state::WORKING_SET_ID_CAP as u64
            {
                r1.working_set.kind == r2.working_set.kind
                    && r1.working_set.entity_ids.len() == r2.working_set.entity_ids.len()
                    && working_set_id_set(r1) == working_set_id_set(r2)
            } else {
                !r1.has_more
                    && !r2.has_more
                    && r1.cards.len() == r2.cards.len()
                    && card_id_set(r1) == card_id_set(r2)
            }
        } else {
            if r1.has_more || r2.has_more || r1.cards.len() != r2.cards.len() {
                return false;
            }
            if r1.cards.len() > 1 && q1.sort.is_some() && q2.sort.is_some() && q1.sort != q2.sort {
                r1.cards
                    .iter()
                    .zip(&r2.cards)
                    .all(|(a, b)| a.entity == b.entity && a.id == b.id)
            } else {
                card_id_set(r1) == card_id_set(r2)
            }
        }
    } else if q1.aggregate.is_some() && q2.aggregate.is_some() {
        if !query_result_has_hit(r1) || !query_result_has_hit(r2) {
            return false;
        }
        let (Some(s1), Some(s2)) = (r1.summary.as_deref(), r2.summary.as_deref()) else {
            return false;
        };
        let mut l1 = canonical_summary_lines(s1);
        let mut l2 = canonical_summary_lines(s2);
        if l1.is_empty() || l1.len() != l2.len() {
            return false;
        }
        if q1.group_by.is_some()
            && q2.group_by.is_some()
            && (q1.sort == q2.sort || (q1.limit.is_none() && q2.limit.is_none()))
        {
            l1.sort_unstable();
            l2.sort_unstable();
        }
        if l1 != l2 {
            return false;
        }
        let is_extreme = matches!(q1.aggregate.as_deref(), Some("min" | "max"))
            && matches!(q2.aggregate.as_deref(), Some("min" | "max"));
        if !is_extreme
            && (r1.working_set.kind != r2.working_set.kind
                || (r1.working_set.total_count > 0
                    && r2.working_set.total_count > 0
                    && r1.working_set.total_count != r2.working_set.total_count))
        {
            return false;
        }
        if q1.aggregate.as_deref() == Some("count")
            && q2.aggregate.as_deref() == Some("count")
            && !r1.working_set.entity_ids.is_empty()
            && !r2.working_set.entity_ids.is_empty()
            && r1.working_set.total_count <= crate::state::WORKING_SET_ID_CAP as u64
            && r2.working_set.total_count <= crate::state::WORKING_SET_ID_CAP as u64
        {
            return r1.working_set.entity_ids.len() == r2.working_set.entity_ids.len()
                && working_set_id_set(r1) == working_set_id_set(r2);
        }
        true
    } else {
        let is_extreme_pair =
            |agg_q: &ReadPlan, agg_r: &QueryResult, lim_q: &ReadPlan, lim_r: &QueryResult| {
                agg_q.kind == lim_q.kind
                    && matches!(agg_q.aggregate.as_deref(), Some("min" | "max"))
                    && agg_q.group_by.is_none()
                    && lim_q.aggregate.is_none()
                    && lim_q.limit == Some(1)
                    && !lim_r.has_more
                    && agg_r.cards.len() == 1
                    && lim_r.cards.len() == 1
                    && agg_r.cards[0].entity == lim_r.cards[0].entity
                    && agg_r.cards[0].id == lim_r.cards[0].id
            };
        is_extreme_pair(q1, r1, q2, r2) || is_extreme_pair(q2, r2, q1, r1)
    }
}

fn is_temporal_filter_key(key: &str) -> bool {
    let base = key
        .strip_suffix("_before")
        .or_else(|| key.strip_suffix("_through"))
        .or_else(|| key.strip_suffix("_after"))
        .or_else(|| key.strip_suffix("_from"))
        .or_else(|| key.strip_suffix("_not"))
        .unwrap_or(key);
    matches!(
        base,
        "starts"
            | "date"
            | "due"
            | "created_at"
            | "updated_at"
            | "posted_on"
            | "taken_at"
            | "day"
            | "month"
            | "upcoming"
    )
}

fn temporal_filters_conflict(q1: &ReadPlan, q2: &ReadPlan) -> bool {
    let t1: BTreeMap<&str, &SlotValue> = q1
        .filters
        .iter()
        .filter(|(k, _)| is_temporal_filter_key(k))
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    let t2: BTreeMap<&str, &SlotValue> = q2
        .filters
        .iter()
        .filter(|(k, _)| is_temporal_filter_key(k))
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    !t2.is_empty() && t1 != t2
}

fn is_safe_filter_refinement(q1: &ReadPlan, q2: &ReadPlan) -> bool {
    let c1 = canonical_plan(q1);
    let c2 = canonical_plan(q2);
    c1.kind == c2.kind
        && c1.aggregate == c2.aggregate
        && c1.agg_field == c2.agg_field
        && c1.group_by == c2.group_by
        && c1.filters.len() > c2.filters.len()
        && c2.filters.iter().all(|(k, v)| c1.filters.get(k) == Some(v))
        && c2
            .exclude_queries
            .iter()
            .all(|x| c1.exclude_queries.contains(x))
        && c2.exclude_ids.iter().all(|x| c1.exclude_ids.contains(x))
}

fn is_margin_dominant(
    q1: &ReadPlan,
    r1: &QueryResult,
    q2: &ReadPlan,
    r2: &QueryResult,
    prob: Option<f32>,
    alt_prob: Option<f32>,
) -> bool {
    let (Some(p1), Some(p2)) = (prob, alt_prob) else {
        return false;
    };
    if !query_result_has_hit(r1) {
        return false;
    }
    let r2_empty = !query_result_has_hit(r2);
    if p1 >= 0.72
        && p2 <= 0.15
        && (p1 - p2) + 1e-5 >= 0.55
        && r2_empty
        && q1.filters.len() >= q2.filters.len()
    {
        return true;
    }
    if q1.kind != q2.kind || p1 < LOW_MARGIN_READ_FLOOR || (p1 - p2) + 1e-5 < 0.35 {
        return false;
    }
    (r2_empty && q1.filters.len() >= q2.filters.len() && !temporal_filters_conflict(q1, q2))
        || is_safe_filter_refinement(q1, q2)
}

fn plans_equivalent(
    q1: &ReadPlan,
    q2: &ReadPlan,
    ground_matches: &[crate::ground::VaultMatch],
) -> bool {
    let title_for = |id: &str| {
        ground_matches
            .iter()
            .find(|m| !m.entity_id.is_empty() && m.entity_id == id)
            .map(|m| m.title.trim().to_ascii_lowercase())
    };
    let normalize = |q: &ReadPlan| {
        let mut out = canonical_plan(q);
        let mut canonical_filters = BTreeMap::new();
        for (k, v) in out.filters {
            let mut new_key = k.clone();
            let mut new_val = v;
            if matches!(
                k.as_str(),
                "id" | "query"
                    | "album_id"
                    | "place_id"
                    | "with_person"
                    | "about_person"
                    | "parent_id"
            ) && let SlotValue::Text(ref mut s) = new_val
            {
                let matched_kind = ground_matches
                    .iter()
                    .find(|m| {
                        (!m.entity_id.is_empty() && m.entity_id == *s)
                            || m.title.eq_ignore_ascii_case(s.trim())
                    })
                    .map(|m| m.kind.as_str());
                if let Some(t) = title_for(s) {
                    *s = t;
                } else {
                    *s = s.trim().to_ascii_lowercase();
                }
                if out.kind == "photo"
                    && matches!(k.as_str(), "album_id" | "place_id" | "query")
                    && matches!(matched_kind, Some("place" | "album"))
                {
                    new_key = "place_or_album".to_owned();
                } else if matches!(out.kind.as_str(), "event" | "photo" | "note" | "task")
                    && matches!(k.as_str(), "with_person" | "about_person" | "query")
                    && matched_kind == Some("person")
                {
                    new_key = "person_ref".to_owned();
                } else if k == "query"
                    && matched_kind.is_some_and(|kind| {
                        matches!(kind, "folder" | "notebook" | "task_list" | "calendar")
                            && reference_accepts(&out.kind, "parent_id", kind)
                    })
                {
                    new_key = "parent_id".to_owned();
                }
            }
            canonical_filters.insert(new_key, new_val);
        }
        out.filters = canonical_filters;
        out
    };
    let mut c1 = normalize(q1);
    let mut c2 = normalize(q2);
    if c1 == c2 {
        return true;
    }
    if c1.kind == c2.kind {
        let mut e1 = c1.clone();
        let mut e2 = c2.clone();
        if let Some(SlotValue::Text(v)) = e1.filters.remove("id") {
            e1.filters.entry("query".to_owned()).or_insert_with(|| {
                SlotValue::Text(title_for(&v).unwrap_or_else(|| v.trim().to_ascii_lowercase()))
            });
        }
        if let Some(SlotValue::Text(v)) = e2.filters.remove("id") {
            e2.filters.entry("query".to_owned()).or_insert_with(|| {
                SlotValue::Text(title_for(&v).unwrap_or_else(|| v.trim().to_ascii_lowercase()))
            });
        }
        if e1 == e2 {
            return true;
        }
        if e1.kind == e2.kind
            && e1.aggregate == e2.aggregate
            && e1.agg_field == e2.agg_field
            && e1.group_by == e2.group_by
            && e1.filters == e2.filters
            && e1.exclude_queries == e2.exclude_queries
            && e1.exclude_ids == e2.exclude_ids
        {
            return true;
        }
    }
    if c1.kind == "txn"
        && c2.kind == "txn"
        && c1.group_by.is_none()
        && c2.group_by.is_none()
        && c1.limit.is_none()
        && c2.limit.is_none()
        && c1.filters.get("flow") == Some(&SlotValue::Enum("out".to_owned()))
        && matches!(
            (c1.aggregate.as_deref(), c2.aggregate.as_deref()),
            (None, Some("sum")) | (Some("sum"), None)
        )
    {
        c1.aggregate = None;
        c1.agg_field = None;
        c1.sort = None;
        c2.aggregate = None;
        c2.agg_field = None;
        c2.sort = None;
        return c1 == c2;
    }
    false
}

const GROUNDED_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist. Answer in 1 to 2 short plain-text sentences using only the supplied vault records or image. Include concrete details when present, never invent facts, and use no markdown headings or LaTeX markup.\n<|im_end|>\n";

fn title_overlap_words(m: &crate::ground::VaultMatch) -> Vec<String> {
    let title_words: BTreeSet<String> = normalized_words(&fold_like_index(&m.title))
        .into_iter()
        .collect();
    if title_words.is_empty() {
        return Vec::new();
    }
    m.overlap_words
        .iter()
        .filter(|w| {
            let lw = w.to_ascii_lowercase();
            title_words
                .iter()
                .any(|tw| tw == &lw || fuzzy_word_eq(&lw, tw))
        })
        .cloned()
        .collect()
}

fn strip_during_phrase(expr: BoolExpr, phrase: &str) -> Option<BoolExpr> {
    match expr {
        BoolExpr::During(ref raw) if raw.trim().eq_ignore_ascii_case(phrase) => None,
        BoolExpr::And(l, r) => match (
            strip_during_phrase(*l, phrase),
            strip_during_phrase(*r, phrase),
        ) {
            (Some(a), Some(b)) => Some(BoolExpr::And(Box::new(a), Box::new(b))),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        },
        other => Some(other),
    }
}

fn resolve_month_before_from_prev(prev_stmt: &str, today: jiff::civil::Date) -> Option<String> {
    let lower = prev_stmt.to_ascii_lowercase();
    let idx = lower.find("during('")?;
    let rest = &lower[idx + "during('".len()..];
    let end = rest.find('\'')?;
    let raw = rest[..end].trim();
    let prev_ym =
        |(y, m): (i16, i8)| -> (i16, i8) { if m <= 1 { (y - 1, 12) } else { (y, m - 1) } };
    let (y, m) = if raw == "this month" {
        prev_ym((today.year(), today.month()))
    } else if raw == "last month" {
        prev_ym(prev_ym((today.year(), today.month())))
    } else {
        let mut parts = raw.split_whitespace();
        let m_tok = parts.next()?;
        let month = crate::temporal::parse_month_name(m_tok)?;
        let year = match parts.next().and_then(|s| s.parse::<i16>().ok()) {
            Some(y) => y,
            None if month > today.month() => today.year() - 1,
            None => today.year(),
        };
        prev_ym((year, month))
    };
    Some(format!("{} {y}", month_name_for_num(m)))
}

fn rewrite_month_before_filter(
    expr: BoolExpr,
    prev_month: &str,
    prev_is_specific: bool,
    replaced: &mut bool,
) -> BoolExpr {
    match expr {
        BoolExpr::During(raw) => {
            let low = raw.trim().to_ascii_lowercase();
            if low == "month after next" || (prev_is_specific && low == "last month") {
                *replaced = true;
                BoolExpr::During(prev_month.to_owned())
            } else {
                BoolExpr::During(raw)
            }
        }
        BoolExpr::And(l, r) => BoolExpr::And(
            Box::new(rewrite_month_before_filter(
                *l,
                prev_month,
                prev_is_specific,
                replaced,
            )),
            Box::new(rewrite_month_before_filter(
                *r,
                prev_month,
                prev_is_specific,
                replaced,
            )),
        ),
        other => other,
    }
}

fn apply_structural_read_upgrades(
    query: &mut ReadPlan,
    header: &mut String,
    user_text: &str,
    ground_matches: &[crate::ground::VaultMatch],
    now: &Zoned,
) {
    if (query.kind == "txn"
        && query.sort.is_none()
        && query.group_by.is_none()
        && user_asks_budget_remaining(user_text))
        || query.kind == "budget"
    {
        if query.kind == "txn" {
            query.kind = "budget".to_owned();
            query.aggregate = None;
            query.agg_field = None;
            query.group_by = None;
            query.limit = None;
            query.sort = None;
            query.filters = std::mem::take(&mut query.filters)
                .into_iter()
                .filter_map(|(key, value)| {
                    if let Some(suffix) = key.strip_prefix("posted_on") {
                        return Some((format!("month{suffix}"), value));
                    }
                    matches!(key.as_str(), "category_id" | "currency" | "query")
                        .then_some((key, value))
                })
                .collect();
        }
        if !query
            .filters
            .keys()
            .any(|name| name == "month" || name.starts_with("month_"))
        {
            let period = if user_asks_all_time(user_text) {
                all_time_window()
            } else {
                SlotValue::Text(now.date().strftime("%Y-%m").to_string())
            };
            query.filters.insert("month".into(), period);
        }
        let category = match query.filters.get("category_id") {
            Some(SlotValue::Text(id)) => ground_matches
                .iter()
                .find(|m| m.kind == "category" && &m.entity_id == id)
                .map(|m| m.title.clone())
                .or_else(|| (!id.starts_with("category:") && id.len() != 36).then(|| id.clone())),
            Some(_) => None,
            None => {
                let mut matches = ground_matches
                    .iter()
                    .filter(|m| m.kind == "category" && !m.overlap_words.is_empty());
                if let (Some(hit), None) = (matches.next(), matches.next()) {
                    query.filters.remove("query");
                    query
                        .filters
                        .insert("category_id".into(), SlotValue::Text(hit.entity_id.clone()));
                    Some(hit.title.clone())
                } else if let Some(SlotValue::Text(term)) = query.filters.remove("query") {
                    let label = canonical_budget_category_title(&term).unwrap_or(term);
                    query
                        .filters
                        .insert("category_id".into(), SlotValue::Text(label.clone()));
                    Some(label)
                } else {
                    None
                }
            }
        };
        *header = category.map_or_else(|| "Budgets".into(), |label| format!("{label} budget"));
        return;
    }
    if query.kind == "event"
        && query.sort.is_none()
        && query.group_by.is_none()
        && user_asks_diary(user_text)
    {
        query.kind = "note".to_owned();
        if let Some(start) = query.filters.remove("starts") {
            query.filters.insert("created_at".to_owned(), start);
        }
        if let Some(SlotValue::Text(q)) = query.filters.get("query") {
            let low = q.trim().to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "diary" | "journal" | "diary entry" | "journal entry"
            ) {
                query.filters.remove("query");
            }
        }
        *header = "Diary".to_owned();
        return;
    }
    if query.kind == "task" && user_asks_urgent(user_text) && query.aggregate.is_none() {
        query.sort.get_or_insert_with(|| "priority_asc".to_owned());
        query
            .filters
            .entry("status".to_owned())
            .or_insert_with(|| SlotValue::Enum("open".to_owned()));
    }
    if query.kind == "measurement" {
        let is_sleep = matches!(
            query.filters.get("metric"),
            Some(SlotValue::Text(m) | SlotValue::Enum(m)) if m.starts_with("sleep_")
        ) || {
            let w = crate::turn_guards::normalize_spaced_words(user_text);
            w.contains(" sleep ") || w.contains(" slept ")
        };
        if is_sleep && let Ok(yesterday) = now.date().checked_sub(jiff::Span::new().days(1)) {
            let y_range = format!("{yesterday}T18:00..{yesterday}T23:59");
            let y_day = yesterday.to_string();
            let asks_last_night =
                crate::turn_guards::normalize_spaced_words(user_text).contains(" last night ");
            if matches!(
                query.filters.get("day"),
                Some(SlotValue::Text(v)) if v == &y_range || (asks_last_night && v == &y_day)
            ) {
                query
                    .filters
                    .insert("day".to_owned(), SlotValue::Text(now.date().to_string()));
            }
        }
    }
    if query.kind == "event" && query.aggregate.is_none() {
        let spaced = crate::turn_guards::normalize_spaced_words(user_text);
        let asks_rest_of_today = spaced.contains(" what s left ")
            || spaced.contains(" whats left ")
            || spaced.contains(" what is left ")
            || spaced.contains(" left today ")
            || spaced.contains(" left on my calendar today ")
            || spaced.contains(" rest of today ")
            || spaced.contains(" rest of the day ")
            || spaced.contains(" remaining today ")
            || spaced.contains(" still on today ")
            || spaced.contains(" still left today ");
        let today_s = now.date().to_string();
        if asks_rest_of_today
            && matches!(query.filters.get("starts"), Some(SlotValue::Text(d)) if d == &today_s)
        {
            let now_str = format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}",
                now.year(),
                now.month(),
                now.day(),
                now.hour(),
                now.minute()
            );
            query
                .filters
                .entry("upcoming".to_owned())
                .or_insert_with(|| SlotValue::Text(now_str));
        }
    }
}

fn free_gaps_summary(eval: &EvaluatedTemporal, busy: &[&Card]) -> Option<String> {
    let (win_start, win_end) = match eval {
        EvaluatedTemporal::DateTimeRange { start, end } => (
            start.parse::<jiff::civil::DateTime>().ok()?,
            end.parse::<jiff::civil::DateTime>().ok()?,
        ),
        EvaluatedTemporal::Date(day) => {
            let d = day.parse::<jiff::civil::Date>().ok()?;
            (d.at(8, 0, 0, 0), d.at(21, 0, 0, 0))
        }
        EvaluatedTemporal::Instant(_)
        | EvaluatedTemporal::DateRange { .. }
        | EvaluatedTemporal::BeforeDate(_) => return None,
    };
    let mut intervals: Vec<(jiff::civil::DateTime, jiff::civil::DateTime)> = Vec::new();
    let mut labels = Vec::new();
    for card in busy {
        let (s, e) = parse_event_span(&card.subtitle)?;
        let cs = s.max(win_start);
        let ce = e.min(win_end);
        if ce > cs {
            intervals.push((cs, ce));
            labels.push(format!(
                "{} ({}–{})",
                card.title,
                cs.strftime("%H:%M"),
                ce.strftime("%H:%M")
            ));
        }
    }
    if intervals.is_empty() {
        return None;
    }
    intervals.sort();
    let mut merged: Vec<(jiff::civil::DateTime, jiff::civil::DateTime)> = Vec::new();
    for (s, e) in intervals {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            if e > last.1 {
                last.1 = e;
            }
        } else {
            merged.push((s, e));
        }
    }
    let to_min = |dt: jiff::civil::DateTime| i64::from(dt.hour()) * 60 + i64::from(dt.minute());
    let mut cursor = win_start;
    let mut free = Vec::new();
    for (s, e) in merged {
        if to_min(s) - to_min(cursor) >= 30 {
            free.push(format!(
                "{}–{}",
                cursor.strftime("%H:%M"),
                s.strftime("%H:%M")
            ));
        }
        if e > cursor {
            cursor = e;
        }
    }
    if to_min(win_end) - to_min(cursor) >= 30 {
        free.push(format!(
            "{}–{}",
            cursor.strftime("%H:%M"),
            win_end.strftime("%H:%M")
        ));
    }
    if free.is_empty() {
        None
    } else {
        Some(format!(
            "Partially free — free {}; busy for {}.",
            free.join(", "),
            labels.join(", ")
        ))
    }
}

fn strip_disambig_suffix(title: &str) -> &str {
    if let Some(rest) = title.strip_suffix(')')
        && let Some((base, suffix)) = rest.rsplit_once(" (")
        && !base.trim().is_empty()
        && !suffix.trim().is_empty()
    {
        return base.trim_end();
    }
    title
}

fn user_asks_to_append_touch_notes(user_text: &str) -> bool {
    let w = crate::turn_guards::normalize_spaced_words(user_text);
    let has_append = [
        " add to ",
        " append ",
        " also mention",
        " also note",
        " also talked",
        " also add",
        " include ",
        " tack on ",
        " add a note ",
        " add that ",
    ]
    .iter()
    .any(|cue| w.contains(cue))
        || w.starts_with(" add ");
    let has_overwrite = [
        " replace ",
        " overwrite ",
        " rewrite ",
        " clear ",
        " remove ",
        " delete ",
        " change the note",
        " update the note",
        " set the note",
    ]
    .iter()
    .any(|cue| w.contains(cue));
    has_append && !has_overwrite
}

fn contains_token_bounded(haystack: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(token) {
        let abs = start + pos;
        let end = abs + token.len();
        let prev_ok = !token.as_bytes()[0].is_ascii_digit()
            || haystack.as_bytes()[..abs]
                .last()
                .is_none_or(|b| !b.is_ascii_digit());
        let next_ok = !token.as_bytes()[token.len() - 1].is_ascii_digit()
            || haystack.as_bytes()[end..]
                .first()
                .is_none_or(|b| !b.is_ascii_digit());
        if prev_ok && next_ok {
            return true;
        }
        start = abs + token.len();
    }
    false
}

fn narrow_dated_candidates(
    cands: Vec<EntityHandle>,
    user_text: &str,
    now_date: jiff::civil::Date,
    door: &dyn VaultDoor,
) -> Vec<EntityHandle> {
    if cands.len() <= 1
        || !cands
            .iter()
            .all(|c| matches!(c.kind.as_str(), "txn" | "workout" | "photo"))
    {
        return cands;
    }
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    if [" last ", " latest ", " most recent ", " newest "]
        .iter()
        .any(|cue| spaced.contains(cue))
    {
        return vec![cands[0].clone()];
    }
    let mut narrowed = cands;
    let date_tokens = txn_date_cues(user_text, now_date);
    let (year_tokens, date_part_tokens): (Vec<&String>, Vec<&String>) = date_tokens
        .iter()
        .partition(|tok| tok.len() == 4 && tok.bytes().all(|b| b.is_ascii_digit()));
    let weekdays = requested_weekdays_in_text(user_text);
    if !date_part_tokens.is_empty() || !weekdays.is_empty() {
        let by_date: Vec<EntityHandle> = narrowed
            .iter()
            .filter(|c| {
                let low = c.title.to_ascii_lowercase();
                if date_part_tokens
                    .iter()
                    .any(|tok| contains_token_bounded(&low, tok))
                {
                    return true;
                }
                if let Some(iso) = door.read_scalar_time(&c.kind, &c.entity_id) {
                    let iso_low = iso.to_ascii_lowercase();
                    if date_part_tokens
                        .iter()
                        .any(|tok| contains_token_bounded(&iso_low, tok))
                    {
                        return true;
                    }
                    if let Some(wd) = crate::temporal::weekday_name_of(&iso)
                        && weekdays.contains(&wd)
                    {
                        return true;
                    }
                }
                false
            })
            .cloned()
            .collect();
        if !by_date.is_empty() {
            narrowed = by_date;
        }
    }
    if narrowed.len() > 1 && !year_tokens.is_empty() {
        let by_year: Vec<EntityHandle> = narrowed
            .iter()
            .filter(|c| {
                let low = c.title.to_ascii_lowercase();
                if year_tokens
                    .iter()
                    .any(|tok| contains_token_bounded(&low, tok))
                {
                    return true;
                }
                if let Some(iso) = door.read_scalar_time(&c.kind, &c.entity_id) {
                    let iso_low = iso.to_ascii_lowercase();
                    if year_tokens
                        .iter()
                        .any(|tok| contains_token_bounded(&iso_low, tok))
                    {
                        return true;
                    }
                }
                false
            })
            .cloned()
            .collect();
        if !by_year.is_empty() {
            narrowed = by_year;
        }
    }
    if narrowed.len() > 1 && narrowed.iter().all(|c| c.kind == "txn") {
        let nums = crate::lex::LexedTurn::extract(user_text, &[], None).numbers;
        let by_amt: Vec<EntityHandle> = narrowed
            .iter()
            .filter(|c| {
                let clean_title = c.title.replace(',', "");
                nums.iter()
                    .any(|n| n.len() >= 2 && clean_title.contains(n.as_str()))
            })
            .cloned()
            .collect();
        if by_amt.len() == 1 {
            return by_amt;
        }
    }
    narrowed
}

fn parse_day_token(w: &str) -> Option<i8> {
    let digits = w
        .strip_suffix("st")
        .or_else(|| w.strip_suffix("nd"))
        .or_else(|| w.strip_suffix("rd"))
        .or_else(|| w.strip_suffix("th"))
        .unwrap_or(w);
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i8>().ok().filter(|d| (1..=31).contains(d))
}

fn parse_month_token(w: &str) -> Option<i8> {
    if w == "sept" {
        return Some(9);
    }
    (1..=12i8).find(|&m| {
        let name = month_name_for_num(m);
        w == name || w == &name[..3]
    })
}

fn txn_date_cues(user_text: &str, now_date: jiff::civil::Date) -> Vec<String> {
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    let push_date = |out: &mut Vec<String>, d: jiff::civil::Date| {
        let m = &month_name_for_num(d.month())[..3];
        out.push(format!("{} {m}", d.day()));
        out.push(format!("{m} {}", d.day()));
        out.push(d.to_string());
    };
    let push_month_day = |out: &mut Vec<String>, m: i8, d: i8| {
        let name = month_name_for_num(m);
        let short = &name[..3];
        out.push(format!("{d} {short}"));
        out.push(format!("{short} {d}"));
        out.push(format!("-{m:02}-{d:02}"));
        out.push(format!("{d} {name}"));
        out.push(format!("{name} {d}"));
    };
    let mut out = Vec::new();
    let mut covered_months = BTreeSet::new();
    if spaced.contains(" today ") {
        push_date(&mut out, now_date);
    }
    if spaced.contains(" yesterday ")
        && let Ok(y) = now_date.checked_sub(jiff::Span::new().days(1))
    {
        push_date(&mut out, y);
    }
    let mut holiday_spaced = spaced.clone();
    if holiday_spaced.contains(" christmas eve ") {
        push_month_day(&mut out, 12, 24);
        covered_months.insert(12);
        holiday_spaced = holiday_spaced.replace(" christmas eve ", " ");
    }
    if holiday_spaced.contains(" christmas day ") || holiday_spaced.contains(" christmas ") {
        push_month_day(&mut out, 12, 25);
        covered_months.insert(12);
    }
    if holiday_spaced.contains(" new year s eve ") || holiday_spaced.contains(" new years eve ") {
        push_month_day(&mut out, 12, 31);
        covered_months.insert(12);
        holiday_spaced = holiday_spaced
            .replace(" new year s eve ", " ")
            .replace(" new years eve ", " ");
    }
    if holiday_spaced.contains(" new year s day ")
        || holiday_spaced.contains(" new years day ")
        || holiday_spaced.contains(" new year ")
    {
        push_month_day(&mut out, 1, 1);
        covered_months.insert(1);
    }
    if holiday_spaced.contains(" valentine s day ") || holiday_spaced.contains(" valentines day ") {
        push_month_day(&mut out, 2, 14);
        covered_months.insert(2);
    }
    for (wd, target) in [
        ("monday", jiff::civil::Weekday::Monday),
        ("tuesday", jiff::civil::Weekday::Tuesday),
        ("wednesday", jiff::civil::Weekday::Wednesday),
        ("thursday", jiff::civil::Weekday::Thursday),
        ("friday", jiff::civil::Weekday::Friday),
        ("saturday", jiff::civil::Weekday::Saturday),
        ("sunday", jiff::civil::Weekday::Sunday),
    ] {
        let short = &wd[..3];
        if spaced.contains(&format!(" {wd} ")) || spaced.contains(&format!(" {short} ")) {
            let today_idx = i64::from(now_date.weekday().to_monday_zero_offset());
            let target_idx = i64::from(target.to_monday_zero_offset());
            let back = (today_idx - target_idx).rem_euclid(7);
            let delta = if spaced.contains(&format!(" last {wd} ")) && back == 0 {
                -7
            } else {
                -back
            };
            if let Ok(d) = now_date.checked_add(jiff::Span::new().days(delta)) {
                push_date(&mut out, d);
            }
        }
    }
    let words: Vec<&str> = spaced.split_whitespace().collect();
    for pair in words.windows(2) {
        let parsed = parse_day_token(pair[0])
            .and_then(|d| parse_month_token(pair[1]).map(|m| (m, d)))
            .or_else(|| {
                parse_month_token(pair[0]).and_then(|m| parse_day_token(pair[1]).map(|d| (m, d)))
            });
        if let Some((m, d)) = parsed
            && jiff::civil::Date::new(2024, m, d).is_ok()
        {
            push_month_day(&mut out, m, d);
            covered_months.insert(m);
        }
    }
    for w in words {
        if w.len() == 4
            && w.bytes().all(|b| b.is_ascii_digit())
            && w.parse::<i16>().is_ok_and(|y| (1900..=2099).contains(&y))
        {
            out.push(w.to_owned());
        }
    }
    for m in 1..=12i8 {
        if covered_months.contains(&m) {
            continue;
        }
        let name = month_name_for_num(m);
        let short = &name[..3];
        if spaced.contains(&format!(" {name} ")) || spaced.contains(&format!(" {short} ")) {
            out.push(short.to_owned());
        }
    }
    out
}

fn exclusive_body_match<'a>(
    user_text: &str,
    query: &ReadPlan,
    cards: &[Card],
    ground_matches: &'a [crate::ground::VaultMatch],
) -> Option<&'a crate::ground::VaultMatch> {
    if !matches!(query.kind.as_str(), "txn" | "event" | "task" | "person") {
        return None;
    }
    let has_subject_filter = ["query", "merchant", "text", "person", "id"]
        .iter()
        .any(|k| query.filters.contains_key(*k));
    if !has_subject_filter {
        return None;
    }
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    let explicit_spend = [
        " i spend ",
        " i spent ",
        " i paid ",
        " i pay ",
        " did i spend ",
        " did i pay ",
        " total ",
        " transactions ",
        " payments ",
        " expenses ",
    ]
    .iter()
    .any(|cue| spaced.contains(cue));
    if explicit_spend {
        return None;
    }
    const SKIP: &[&str] = &[
        "the",
        "and",
        "for",
        "with",
        "from",
        "that",
        "this",
        "what",
        "when",
        "where",
        "which",
        "who",
        "whom",
        "whose",
        "why",
        "how",
        "does",
        "did",
        "would",
        "could",
        "should",
        "they",
        "them",
        "their",
        "our",
        "your",
        "mine",
        "have",
        "has",
        "had",
        "was",
        "were",
        "are",
        "is",
        "not",
        "can",
        "will",
        "about",
        "into",
        "over",
        "under",
        "after",
        "before",
        "cost",
        "costs",
        "charge",
        "charges",
        "price",
        "prices",
        "much",
        "spend",
        "spent",
        "paid",
        "pay",
        "plan",
        "plans",
        "planned",
        "booked",
        "book",
        "time",
        "set",
        "back",
        "day",
        "days",
        "week",
        "month",
        "year",
        "today",
        "tomorrow",
        "yesterday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
        "biggest",
        "largest",
        "smallest",
        "cheapest",
        "highest",
        "lowest",
        "oldest",
        "newest",
        "latest",
        "earliest",
        "most",
        "least",
        "many",
        "number",
        "average",
        "avg",
        "sum",
        "count",
        "list",
        "show",
        "find",
        "get",
        "give",
        "tell",
        "read",
        "check",
        "see",
        "look",
        "purchase",
        "purchases",
        "expense",
        "bill",
        "bills",
        "receipt",
        "receipts",
        "payment",
        "shop",
        "store",
        "place",
        "restaurant",
        "visit",
        "meeting",
        "call",
        "event",
        "events",
        "reminder",
        "reminders",
        "task",
        "tasks",
        "note",
        "notes",
        "document",
        "documents",
        "photo",
        "photos",
        "picture",
        "pictures",
        "person",
        "people",
        "contact",
        "birthday",
        "email",
        "phone",
        "address",
        "work",
        "works",
        "employer",
        "job",
        "role",
        "due",
        "open",
        "done",
        "left",
        "still",
        "available",
        "remaining",
        "budget",
        "balance",
        "money",
        "cash",
        "card",
        "account",
        "last",
        "next",
        "first",
        "recent",
        "upcoming",
        "overdue",
        "any",
        "anything",
        "something",
        "everything",
        "nothing",
        "all",
        "ever",
        "onto",
        "there",
        "here",
        "often",
        "times",
    ];
    let distinctive: BTreeSet<String> = normalized_words(user_text)
        .into_iter()
        .filter(|w| w.chars().count() >= 3 && !SKIP.contains(&w.as_str()))
        .collect();
    if distinctive.is_empty() {
        return None;
    }
    let filter_words: BTreeSet<String> = ["query", "merchant", "text"]
        .iter()
        .filter_map(|k| match query.filters.get(*k) {
            Some(SlotValue::Text(s)) => Some(s.as_str()),
            _ => None,
        })
        .flat_map(normalized_words)
        .filter(|w| w.chars().count() >= 3 && !SKIP.contains(&w.as_str()))
        .collect();
    let card_haystacks: Vec<BTreeSet<String>> = cards
        .iter()
        .map(|c| {
            normalized_words(&format!("{} {}", c.title, c.subtitle))
                .into_iter()
                .collect()
        })
        .collect();
    let best_card_cov = card_haystacks
        .iter()
        .map(|hs| distinctive.iter().filter(|w| hs.contains(*w)).count())
        .max()
        .unwrap_or(0);
    ground_matches
        .iter()
        .filter(|m| {
            matches!(m.kind.as_str(), "note" | "document")
                && !m.entity_id.is_empty()
                && !m.detail.is_empty()
        })
        .filter_map(|m| {
            let m_words: BTreeSet<String> = m
                .overlap_words
                .iter()
                .flat_map(|w| normalized_words(w))
                .collect();
            let cov = distinctive.iter().filter(|w| m_words.contains(*w)).count();
            let has_exclusive = distinctive
                .iter()
                .any(|w| m_words.contains(w) && card_haystacks.iter().all(|hs| !hs.contains(w)));
            let shares_card_subject = distinctive
                .iter()
                .any(|w| m_words.contains(w) && card_haystacks.iter().any(|hs| hs.contains(w)));
            let qualifies = if cards.is_empty() {
                query.aggregate.is_none()
                    && has_exclusive
                    && (cov >= 2 || filter_words.iter().any(|w| m_words.contains(w)))
            } else {
                cov >= 2 && cov > best_card_cov && has_exclusive && shares_card_subject
            };
            qualifies.then_some((cov, m))
        })
        .max_by_key(|(cov, _)| *cov)
        .map(|(_, m)| m)
}

fn asks_about_birthday(user_text: &str) -> bool {
    let lower = user_text.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |targets: &[&str]| words.iter().any(|w| targets.contains(w));
    has(&["birthday", "bday", "birth", "born", "turn", "turns", "age"])
        || (has(&["big"]) && has(&["day"]))
        || words.iter().any(|w| fuzzy_word_eq(w, "birthday"))
}

fn birthday_person_plan(
    query: &ReadPlan,
    matches: &[crate::ground::VaultMatch],
    _state: &SessionState,
) -> Option<ReadPlan> {
    let mut filters = BTreeMap::new();
    if let Some(person) = query
        .filters
        .get("with_person")
        .or_else(|| query.filters.get("about_person"))
    {
        filters.insert("id".to_owned(), person.clone());
        return Some(ReadPlan {
            kind: "person".to_owned(),
            filters,
            ..Default::default()
        });
    }
    if let Some(SlotValue::Text(raw)) = query.filters.get("query") {
        let lower = raw.to_ascii_lowercase();
        if let Some(m) = matches.iter().find(|m| {
            m.kind == "person"
                && !m.entity_id.is_empty()
                && lower.contains(&m.title.to_ascii_lowercase())
        }) {
            filters.insert("id".to_owned(), SlotValue::Text(m.entity_id.clone()));
        } else {
            let cleaned: String = raw
                .split_whitespace()
                .filter(|w| {
                    let wl = w
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        .to_ascii_lowercase();
                    !wl.is_empty()
                        && !matches!(wl.as_str(), "birthday" | "bday" | "birth" | "big" | "day")
                })
                .map(|w| {
                    w.strip_suffix("'s")
                        .or_else(|| w.strip_suffix("’s"))
                        .unwrap_or(w)
                })
                .collect::<Vec<_>>()
                .join(" ");
            if !cleaned.is_empty() {
                filters.insert("query".to_owned(), SlotValue::Text(cleaned));
            }
        }
        if !filters.is_empty() {
            return Some(ReadPlan {
                kind: "person".to_owned(),
                filters,
                ..Default::default()
            });
        }
    }
    let person = matches
        .iter()
        .find(|m| m.kind == "person" && !m.entity_id.is_empty())?;
    filters.insert("id".to_owned(), SlotValue::Text(person.entity_id.clone()));
    Some(ReadPlan {
        kind: "person".to_owned(),
        filters,
        ..Default::default()
    })
}

fn pick_followup_chip(user_text: &str, choices: &[Chip]) -> Option<Chip> {
    let eligible: Vec<&Chip> = choices
        .iter()
        .filter(|c| {
            matches!(c.kind, ChipKind::ResolveSlot)
                && (c.payload.starts_with("preview_calls=") || c.payload.starts_with("run_query="))
        })
        .collect();
    let norm = normalized_words(user_text).join(" ");
    if eligible.len() == 1
        && matches!(
            norm.as_str(),
            "yes"
                | "yes please"
                | "yep"
                | "yeah"
                | "do that"
                | "do it"
                | "go ahead"
                | "sure"
                | "ok"
                | "okay"
                | "that one"
        )
    {
        return Some(eligible[0].clone());
    }
    if eligible.len() >= 2 {
        return match norm.as_str() {
            "the first" | "the first one" | "first one" | "option 1" => Some(eligible[0].clone()),
            "the second" | "the second one" | "second one" | "option 2" => {
                Some(eligible[1].clone())
            }
            _ => None,
        };
    }
    None
}

fn append_recent_entities(
    ground_matches: &mut Vec<crate::ground::VaultMatch>,
    user_text: &str,
    state: &SessionState,
) {
    if ground_matches.len() >= 8 {
        return;
    }
    let has_anaphor = normalized_words(user_text).iter().any(|w| {
        matches!(
            w.as_str(),
            "it" | "that"
                | "this"
                | "them"
                | "those"
                | "him"
                | "her"
                | "his"
                | "their"
                | "there"
                | "else"
                | "same"
                | "too"
                | "also"
                | "instead"
                | "ones"
                | "one"
        )
    });
    if !has_anaphor {
        return;
    }
    let mut added = 0usize;
    for ent in state
        .focus_entity
        .iter()
        .chain(state.salience_ring.iter())
        .filter(|e| {
            !e.deleted
                && !e.entity_id.is_empty()
                && !e.title.trim().is_empty()
                && !matches!(e.kind.as_str(), "locker" | "locker_item" | "measurement")
        })
    {
        if added >= 2 || ground_matches.len() >= 8 {
            break;
        }
        let dup = ground_matches.iter().any(|m| {
            m.entity_id == ent.entity_id
                || (m.kind == ent.kind && m.title.eq_ignore_ascii_case(&ent.title))
        });
        if dup {
            continue;
        }
        let handle = format!("@m{}", ground_matches.len() + 1);
        ground_matches.push(crate::ground::VaultMatch {
            handle,
            kind: ent.kind.clone(),
            entity_id: ent.entity_id.clone(),
            title: ent.title.clone(),
            detail: "recent".to_owned(),
            overlap_words: Vec::new(),
        });
        added += 1;
    }
}

fn replace_match_handles(text: &str, ground_matches: &[crate::ground::VaultMatch]) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
        if !prev_alnum && bytes[i] == b'@' && bytes.get(i + 1) == Some(&b'm') {
            let start_digits = i + 2;
            let mut end_digits = start_digits;
            while end_digits < bytes.len() && bytes[end_digits].is_ascii_digit() {
                end_digits += 1;
            }
            let next_alnum = end_digits < bytes.len() && bytes[end_digits].is_ascii_alphanumeric();
            if end_digits > start_digits
                && !next_alnum
                && let Ok(num) = text[start_digits..end_digits].parse::<usize>()
                && (1..=ground_matches.len()).contains(&num)
            {
                out.push_str(&ground_matches[num - 1].title);
                i = end_digits;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn has_unresolved_match_handle(text: &str) -> bool {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
        if !prev_alnum && bytes[i] == b'@' && bytes[i + 1] == b'm' && bytes[i + 2].is_ascii_digit()
        {
            return true;
        }
    }
    false
}

fn trim_dangling_dots(line: &str) -> String {
    let mut s = line.trim_end().to_owned();
    while s.ends_with(" ·") {
        s.truncate(s.len() - " ·".len());
        s = s.trim_end().to_owned();
    }
    if s.ends_with('·') && s.trim() == "·" {
        return String::new();
    }
    s
}

fn sanitize_turn_outcome(outcome: &mut TurnOutcome, ground_matches: &[crate::ground::VaultMatch]) {
    if let TurnOutcome::Answered { text, chips, .. } = outcome {
        chips.retain_mut(|chip| {
            let replaced = replace_match_handles(&chip.label, ground_matches);
            let cleaned = trim_dangling_dots(&replaced);
            if has_unresolved_match_handle(&cleaned) || cleaned.is_empty() {
                false
            } else {
                chip.label = cleaned;
                true
            }
        });
        let updated = match text.split_once("\n\n") {
            Some((head, rest)) => {
                let clean_head = replace_match_handles(head, ground_matches);
                format!("{clean_head}\n\n{rest}")
            }
            None => replace_match_handles(text, ground_matches),
        };
        *text = updated
            .split('\n')
            .map(trim_dangling_dots)
            .collect::<Vec<_>>()
            .join("\n");
    }
}

fn plan_qualifier(plan: &ReadPlan) -> String {
    let mut parts = Vec::new();
    if let Some(agg) = &plan.aggregate {
        parts.push(agg.clone());
    }
    if let Some(SlotValue::Enum(s) | SlotValue::Text(s)) = plan.filters.get("status") {
        parts.push(s.clone());
    }
    if let Some(sort) = &plan.sort {
        parts.push(sort.replace('_', " "));
    }
    if let Some(limit) = plan.limit {
        parts.push(format!("top {limit}"));
    }
    if let Some(g) = &plan.group_by {
        parts.push(format!("by {g}"));
    }
    for (k, v) in &plan.filters {
        if matches!(
            k.as_str(),
            "posted_on" | "due" | "starts" | "day" | "due_before"
        ) && let SlotValue::Text(s) = v
        {
            parts.push(s.clone());
            break;
        }
    }
    if parts.is_empty() {
        "all".to_owned()
    } else {
        parts.join(", ")
    }
}

fn user_asks_days_until(user_text: &str) -> bool {
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    [
        " how long before ",
        " how long until ",
        " how many days until ",
        " how many days left ",
        " days until ",
        " days left until ",
        " how far away is ",
    ]
    .iter()
    .any(|p| spaced.contains(p))
}

fn first_iso_date(text: &str) -> Option<jiff::civil::Date> {
    let bytes = text.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    for i in 0..=bytes.len() - 10 {
        if bytes[i + 4] == b'-'
            && bytes[i + 7] == b'-'
            && bytes[i..i + 4].iter().all(u8::is_ascii_digit)
            && bytes[i + 5..i + 7].iter().all(u8::is_ascii_digit)
            && bytes[i + 8..i + 10].iter().all(u8::is_ascii_digit)
            && let Ok(date) = text[i..i + 10].parse::<jiff::civil::Date>()
        {
            return Some(date);
        }
    }
    None
}

fn single_do_chip_label(steps: &[DoStep], calls: &[ActCall]) -> String {
    let op = calls.first().map_or("", |c| c.op.as_str());
    let base = label_do_choice(steps, calls);
    if special_action_words(op).is_some() {
        format!("Preview: {base}")
    } else {
        format!("Preview: {} · {base}", capitalised(&action_words(op)))
    }
}

fn extract_document_quotes(
    door: &dyn VaultDoor,
    cards: &[Card],
    user_text: &str,
) -> Option<String> {
    const STOP: &[&str] = &[
        "the",
        "and",
        "for",
        "what",
        "whats",
        "does",
        "say",
        "says",
        "said",
        "about",
        "note",
        "notes",
        "document",
        "documents",
        "doc",
        "docs",
        "file",
        "files",
        "journal",
        "diary",
        "my",
        "in",
        "on",
        "of",
        "to",
        "is",
        "are",
        "was",
        "were",
        "a",
        "an",
        "me",
        "tell",
        "read",
        "show",
        "open",
        "from",
        "with",
        "this",
        "that",
        "it",
        "its",
        "did",
        "do",
        "how",
        "when",
        "where",
        "who",
        "which",
        "why",
        "have",
        "has",
        "had",
        "can",
        "could",
        "would",
        "please",
        "mentioned",
        "mention",
        "written",
        "write",
        "entry",
        "list",
        "page",
        "find",
        "look",
        "check",
        "give",
        "pull",
        "content",
        "contents",
    ];
    let doc_cards: Vec<&Card> = cards
        .iter()
        .filter(|c| matches!(c.entity.as_str(), "note" | "document"))
        .take(2)
        .collect();
    if doc_cards.is_empty() {
        return None;
    }
    let query_words: BTreeSet<String> = normalized_words(user_text)
        .into_iter()
        .filter(|w| w.chars().count() >= 3 && !STOP.contains(&w.as_str()))
        .collect();
    let spaced_user = crate::turn_guards::normalize_spaced_words(user_text);
    let general_ask = [
        " say ",
        " says ",
        " whats in ",
        " what s in ",
        " what is in ",
        " whats on ",
        " what s on ",
        " what is on ",
        " read ",
        " show ",
    ]
    .iter()
    .any(|p| spaced_user.contains(p));
    let is_meta_line = |line: &str| {
        line.starts_with("Folder:")
            || line.starts_with("Notebook:")
            || line.starts_with("Updated:")
            || line.starts_with("Created:")
            || line.starts_with("Tags:")
            || line.starts_with("Journal:")
            || line.starts_with("Expires:")
    };
    let is_table_row = |line: &str| line.starts_with('|') && line.contains('|');
    let is_table_sep = |line: &str| {
        line.starts_with('|')
            && line
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
    };
    let word_matches = |block_word: &str, q: &str| {
        block_word == q
            || (block_word.len() >= 4
                && q.len() >= 4
                && block_word.len().abs_diff(q.len()) <= 2
                && (block_word.starts_with(q) || q.starts_with(block_word)))
    };

    let mut per_card_quotes = Vec::new();
    for card in &doc_cards {
        let Some(raw_body) = door.full_record_text(&card.entity, &card.id) else {
            continue;
        };
        let cleaned = strip_wiki_links(&raw_body);
        let title_words: BTreeSet<String> = normalized_words(&card.title)
            .into_iter()
            .filter(|w| w.chars().count() >= 3)
            .collect();
        let specific_words: BTreeSet<&str> = query_words
            .iter()
            .filter(|w| !title_words.contains(*w))
            .map(String::as_str)
            .collect();

        struct Block {
            text: String,
            heading: Option<String>,
            table_header: Option<(String, String)>,
        }
        let mut blocks: Vec<Block> = Vec::new();
        let lines: Vec<&str> = cleaned.lines().collect();
        let mut cur_heading: Option<String> = None;
        let mut cur_table_header: Option<(String, String)> = None;
        let mut i = 0usize;
        while i < lines.len() {
            let trimmed = lines[i].trim();
            if trimmed.is_empty() || is_meta_line(trimmed) {
                if !is_table_row(trimmed) {
                    cur_table_header = None;
                }
                i += 1;
                continue;
            }
            if trimmed.starts_with('#') {
                cur_heading = Some(trimmed.to_owned());
                cur_table_header = None;
                i += 1;
                continue;
            }
            if is_table_row(trimmed) {
                if i + 1 < lines.len() && is_table_sep(lines[i + 1].trim()) {
                    cur_table_header = Some((trimmed.to_owned(), lines[i + 1].trim().to_owned()));
                    i += 2;
                    continue;
                }
                if is_table_sep(trimmed) {
                    i += 1;
                    continue;
                }
                blocks.push(Block {
                    text: trimmed.to_owned(),
                    heading: cur_heading.clone(),
                    table_header: cur_table_header.clone(),
                });
                i += 1;
                continue;
            }
            cur_table_header = None;
            let is_list_line = trimmed.starts_with("- ")
                || trimmed.starts_with("* ")
                || trimmed.starts_with("• ")
                || trimmed.split_once(". ").is_some_and(|(num, _)| {
                    !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())
                });
            if is_list_line {
                blocks.push(Block {
                    text: trimmed.to_owned(),
                    heading: cur_heading.clone(),
                    table_header: None,
                });
                i += 1;
                continue;
            }
            let mut para = vec![trimmed];
            let mut j = i + 1;
            while j < lines.len() {
                let next = lines[j].trim();
                if next.is_empty()
                    || is_meta_line(next)
                    || next.starts_with('#')
                    || is_table_row(next)
                    || next.starts_with("- ")
                    || next.starts_with("* ")
                    || next.starts_with("• ")
                {
                    break;
                }
                para.push(next);
                j += 1;
            }
            let text = para.join(" ");
            blocks.push(Block {
                text,
                heading: cur_heading.clone(),
                table_header: None,
            });
            i = j;
        }
        if blocks.is_empty() {
            continue;
        }

        let mut picked_indices: Vec<usize> = Vec::new();
        if !specific_words.is_empty() {
            let mut scored: Vec<(usize, usize)> = blocks
                .iter()
                .enumerate()
                .filter_map(|(idx, b)| {
                    let b_words = normalized_words(&b.text);
                    let h_words = b
                        .heading
                        .as_deref()
                        .map(normalized_words)
                        .unwrap_or_default();
                    let hits = specific_words
                        .iter()
                        .filter(|q| {
                            b_words.iter().any(|w| word_matches(w, q))
                                || h_words.iter().any(|w| word_matches(w, q))
                        })
                        .count();
                    (hits > 0).then_some((hits, idx))
                })
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            picked_indices = scored.into_iter().take(3).map(|(_, idx)| idx).collect();
            picked_indices.sort_unstable();
        }
        if picked_indices.is_empty() && (specific_words.is_empty() || general_ask) {
            let mut chars = 0usize;
            for (idx, b) in blocks.iter().enumerate().take(3) {
                let b_len = b.text.chars().count();
                if !picked_indices.is_empty() && chars + b_len > 360 {
                    break;
                }
                chars += b_len;
                picked_indices.push(idx);
            }
        }
        if picked_indices.is_empty() {
            continue;
        }

        let mut out_lines = Vec::new();
        let mut last_heading: Option<&str> = None;
        let mut last_table: Option<(&str, &str)> = None;
        for idx in picked_indices {
            let b = &blocks[idx];
            if let Some(h) = b.heading.as_deref()
                && last_heading != Some(h)
                && b.text != h
            {
                out_lines.push(h.to_owned());
                last_heading = Some(h);
                last_table = None;
            }
            if let Some((ref hdr, ref sep)) = b.table_header {
                let pair = (hdr.as_str(), sep.as_str());
                if last_table != Some(pair) {
                    out_lines.push(hdr.clone());
                    out_lines.push(sep.clone());
                    last_table = Some(pair);
                }
            } else {
                last_table = None;
            }
            out_lines.push(b.text.clone());
        }
        let body_quote = out_lines.join("\n");
        if doc_cards.len() > 1 {
            per_card_quotes.push(format!("{}:\n{body_quote}", card.title));
        } else {
            per_card_quotes.push(body_quote);
        }
    }
    (!per_card_quotes.is_empty()).then(|| per_card_quotes.join("\n\n"))
}

fn format_checklist_for_query(title: &str, body: &str, user_text: &str) -> Option<String> {
    let mut unchecked = Vec::new();
    let mut checked = Vec::new();
    for raw in body.lines() {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
            let item = rest.trim();
            if !item.is_empty() {
                unchecked.push(item.to_owned());
            }
        } else if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
        {
            let item = rest.trim();
            if !item.is_empty() {
                checked.push(item.to_owned());
            }
        }
    }
    if unchecked.is_empty() && checked.is_empty() {
        return None;
    }
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    let asks_remaining = [
        " left ",
        " unchecked ",
        " remaining ",
        " still to ",
        " still need ",
        " todo ",
        " to do ",
        " not done ",
        " unticked ",
        " open ",
        " incomplete ",
        " missing ",
    ]
    .iter()
    .any(|cue| spaced.contains(cue));
    if asks_remaining {
        if unchecked.is_empty() {
            Some(format!("Everything in {title} is checked off."))
        } else {
            Some(format!(
                "Still unchecked in {title}: {}.",
                unchecked.join(", ")
            ))
        }
    } else {
        let mut lines = Vec::with_capacity(1 + unchecked.len() + checked.len());
        lines.push(format!("{title}:"));
        for item in unchecked {
            lines.push(format!("- [ ] {item}"));
        }
        for item in checked {
            lines.push(format!("- [x] {item}"));
        }
        Some(lines.join("\n"))
    }
}

fn enrich_repeating_events_text(door: &dyn VaultDoor, cards: &[Card], text: &mut String) {
    let mut appended = Vec::new();
    for card in cards {
        if card.entity != "event" {
            continue;
        }
        let mentions_repeat = card.said.to_ascii_lowercase().contains("repeats")
            || card.subtitle.to_ascii_lowercase().contains("recurring");
        if !mentions_repeat {
            continue;
        }
        let Some(full) = door.full_record_text("event", &card.id) else {
            continue;
        };
        let Some(raw_line) = full.lines().find(|l| l.trim().starts_with("Repeats:")) else {
            continue;
        };
        let raw_val = raw_line.trim().trim_start_matches("Repeats:").trim();
        if raw_val.is_empty() {
            continue;
        }
        let schedule = if raw_val.len() >= 7 && raw_val[..7].eq_ignore_ascii_case("repeats") {
            let rest = raw_val[7..].trim();
            if rest.is_empty() {
                continue;
            }
            format!("Repeats {rest}")
        } else {
            format!("Repeats {raw_val}")
        };
        if text
            .to_ascii_lowercase()
            .contains(&schedule.to_ascii_lowercase())
        {
            continue;
        }
        let bare_replaced = if text.contains("repeats") && text.contains(&card.title) {
            if let Some(pos) = text.find(&card.title) {
                let tail = &text[pos..];
                let line_end = tail.find('\n').unwrap_or(tail.len());
                let slice = &tail[..line_end];
                if slice.contains("repeats") {
                    let updated = slice.replacen("repeats", &schedule, 1);
                    text.replace_range(pos..pos + line_end, &updated);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if !bare_replaced {
            appended.push(format!("{}: {schedule}", card.title));
        }
    }
    if !appended.is_empty() {
        text.push('\n');
        text.push_str(&appended.join("\n"));
    }
}

fn extract_keep_phrase(user_text: &str) -> Option<&str> {
    let lower = user_text.to_ascii_lowercase();
    let start = ["keeping ", "keep "].iter().find_map(|kw| {
        let mut offset = 0usize;
        while let Some(pos) = lower[offset..].find(kw) {
            let abs = offset + pos;
            let before_ok = abs == 0 || !lower.as_bytes()[abs - 1].is_ascii_alphanumeric();
            if before_ok {
                return Some(abs + kw.len());
            }
            offset = abs + kw.len();
        }
        None
    })?;
    let tail = user_text[start..].trim_start();
    let tail = if tail.len() >= 4 && tail[..4].eq_ignore_ascii_case("the ") {
        &tail[4..]
    } else {
        tail
    };
    let end = tail
        .find([',', '.', ';', '!', '?', ')'])
        .unwrap_or(tail.len());
    let phrase = tail[..end].trim();
    (!phrase.is_empty()).then_some(phrase)
}

fn mentions_whole_series(user_text: &str) -> bool {
    let spaced = crate::turn_guards::normalize_spaced_words(user_text);
    [" all ", " every ", " series ", " recurring ", " repeating "]
        .iter()
        .any(|cue| spaced.contains(cue))
}

fn parse_candidate_date(tokens: &[&str], now: &Zoned, prefer_future: bool) -> Option<String> {
    for len in [3usize, 2, 1] {
        for start in 0..tokens.len() {
            if start + len > tokens.len() {
                continue;
            }
            let raw = tokens[start..start + len].join(" ");
            let Ok(spec) = TemporalSpec::parse(&raw) else {
                continue;
            };
            if matches!(
                spec,
                TemporalSpec::Now
                    | TemporalSpec::Overdue
                    | TemporalSpec::Focus
                    | TemporalSpec::Period { .. }
                    | TemporalSpec::Rolling { .. }
                    | TemporalSpec::ExactMonth(_, _)
                    | TemporalSpec::MonthOnly { .. }
                    | TemporalSpec::ExactYear(_)
                    | TemporalSpec::TimeOnly(_)
                    | TemporalSpec::PartOfDayOnly(_)
                    | TemporalSpec::Since(_)
            ) {
                continue;
            }
            let lower = raw.to_ascii_lowercase();
            let eval = if prefer_future
                && !lower.starts_with("last ")
                && lower != "yesterday"
                && lower != "day before yesterday"
            {
                eval_temporal_spec_zoned_future(&spec, now).ok()
            } else {
                eval_temporal_spec_zoned(&spec, now).ok()
            };
            if let Some(ev) = eval
                && let Some(date) = temporal_start_str(&ev).get(..10)
                && date.len() == 10
                && date.as_bytes()[4] == b'-'
                && date.as_bytes()[7] == b'-'
            {
                return Some(date.to_owned());
            }
        }
    }
    None
}

fn extract_occurrence_date(
    user_text: &str,
    now: &Zoned,
    skip_destination_only: bool,
) -> Option<String> {
    if mentions_whole_series(user_text) {
        return None;
    }
    let clean_tokens = |s: &str| -> Vec<String> {
        s.replace(['\u{2018}', '\u{2019}'], "'")
            .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'')
            .filter(|w| !w.is_empty())
            .map(|w| {
                w.trim_end_matches("'s")
                    .trim_end_matches('\'')
                    .to_ascii_lowercase()
            })
            .filter(|w| !w.is_empty())
            .collect()
    };
    let lower = user_text.to_ascii_lowercase();
    if let Some(pos) = lower.find(" to ") {
        let before = clean_tokens(&user_text[..pos]);
        let refs: Vec<&str> = before.iter().map(String::as_str).collect();
        if let Some(found) = parse_candidate_date(&refs, now, true) {
            return Some(found);
        }
        if skip_destination_only {
            return None;
        }
    }
    let all = clean_tokens(user_text);
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    parse_candidate_date(&refs, now, true)
}

fn requested_weekdays_in_text(user_text: &str) -> Vec<&'static str> {
    let words = normalized_words(user_text);
    let mut out = Vec::new();
    for (w, full) in [
        (&["monday", "mondays", "mon"][..], "Monday"),
        (&["tuesday", "tuesdays", "tue", "tues"][..], "Tuesday"),
        (&["wednesday", "wednesdays", "wed"][..], "Wednesday"),
        (
            &["thursday", "thursdays", "thu", "thur", "thurs"][..],
            "Thursday",
        ),
        (&["friday", "fridays", "fri"][..], "Friday"),
        (&["saturday", "saturdays", "sat"][..], "Saturday"),
        (&["sunday", "sundays", "sun"][..], "Sunday"),
    ] {
        if words.iter().any(|word| w.contains(&word.as_str())) {
            out.push(full);
        }
    }
    out
}

fn extract_scalar_number_string(summary: &str) -> Option<String> {
    let line = summary.lines().next()?.trim();
    let trimmed = line.trim_start_matches(['₹', '$', '€', '£', '¥']).trim();
    let head = trimmed.split_whitespace().next()?;
    let cleaned = head
        .trim_end_matches(['%', ',', '.', ';', ')'])
        .replace(',', "");
    if cleaned.contains(':') || cleaned.len() >= 2 && cleaned[1..].contains('-') {
        return None;
    }
    Decimal::parse(&cleaned).map(|d| d.format_human().replace(',', ""))
}

fn numeric_scalar_from_quantity(qty: &Quantity) -> Option<String> {
    match qty {
        Quantity::Number(d)
        | Quantity::Percent(d)
        | Quantity::Money { amount: d, .. }
        | Quantity::Physical { value: d, .. }
        | Quantity::Count { value: d, .. } => Some(d.format_human().replace(',', "")),
        Quantity::Rate { numerator, .. } => numeric_scalar_from_quantity(numerator),
        Quantity::Date(_) | Quantity::WeekdayName { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::trim_incomplete_sentence;

    #[test]
    fn future_touches_require_compatible_fields_and_a_resolved_person() {
        use super::*;

        let now: Zoned = "2026-12-17T09:00:00+05:30[Asia/Kolkata]".parse().unwrap();
        let touch = DoStep {
            op: "touch.add".into(),
            args: vec![
                (
                    "people".into(),
                    DoValue::RefList(vec![RefTarget::Name("Rohan".into())]),
                ),
                ("kind".into(), DoValue::Str("met-up".into())),
                ("starts".into(), DoValue::At("tomorrow 11:00".into())),
                (
                    "place_id".into(),
                    DoValue::Ref(RefTarget::Name("Office".into())),
                ),
            ],
        };
        let rewrite =
            |step| rewrite_future_touch_to_event(step, "schedule a meeting with Rohan", &[], &now);
        let event = rewrite(touch.clone()).unwrap();
        assert_eq!(event.op, "event.add");
        assert_eq!(
            event.args[0],
            ("title".into(), DoValue::Str("Meeting with Rohan".into()))
        );
        assert_eq!(event.args[1..], touch.args[2..]);

        let mut unresolved = touch.clone();
        unresolved.args[0].1 = DoValue::Ref(RefTarget::Match(1));
        assert!(rewrite(unresolved).is_none());

        let mut with_notes = touch;
        with_notes
            .args
            .push(("notes".into(), DoValue::Str("Planning".into())));
        assert!(rewrite(with_notes.clone()).is_none());
        with_notes.args[2].1 = DoValue::At("yesterday".into());
        assert_eq!(
            rewrite_future_touch_to_event(
                with_notes.clone(),
                "log a catch-up yesterday",
                &[],
                &now
            ),
            Some(with_notes)
        );
    }

    #[test]
    fn a_dot_that_abbreviates_does_not_end_the_sentence() {
        let whole = "The plan for the offsite is to meet in the lobby first.";
        for cut in [" Then ask Mr.", " Then ask Dr. Rao about", " Then see J."] {
            assert_eq!(
                trim_incomplete_sentence(&format!("{whole}{cut}")),
                whole,
                "{cut}"
            );
        }
        for done in [
            "The plan is ready and everyone has been told about it. So did I.",
            "Call the office before you leave for the long weekend. Bye!",
        ] {
            assert_eq!(trim_incomplete_sentence(done), done);
        }
    }

    #[test]
    fn canonical_and_quotes_checklist_events_and_prev_helpers() {
        use super::*;

        struct QuoteDoor;
        impl VaultDoor for QuoteDoor {
            fn dry_run_savepoint(
                &self,
                _calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unimplemented!()
            }
            fn commit_pending(
                &self,
                _proposal: &Proposal,
                _tz: &str,
            ) -> Result<CommitOutcome, String> {
                unimplemented!()
            }
            fn execute_query(&self, _query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                unimplemented!()
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn resolve_mention(
                &self,
                _surface: &str,
                _allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                Vec::new()
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
            fn full_record_text(&self, kind: &str, _id: &str) -> Option<String> {
                match kind {
                    "document" => Some(
                        "Folder: Health\n# Coverage\n| Benefit | Limit |\n| --- | --- |\n| Dental | $500 |\n| Vision | $200 |\n"
                            .to_owned(),
                    ),
                    "event" => Some("Standup\nRepeats: Repeats weekly on Mon\n".to_owned()),
                    _ => None,
                }
            }
        }

        let a = BoolExpr::Cmp {
            column: "status".to_owned(),
            op: CmpOp::Eq,
            value: PredValue::Str("open".to_owned()),
        };
        let b = BoolExpr::During("today".to_owned());
        let c = BoolExpr::About("rent".to_owned());
        let lhs = BoolExpr::And(
            Box::new(BoolExpr::And(Box::new(c.clone()), Box::new(a.clone()))),
            Box::new(b.clone()),
        );
        let rhs = BoolExpr::And(
            Box::new(b),
            Box::new(BoolExpr::And(Box::new(a), Box::new(c))),
        );
        assert_eq!(
            canonicalize_bool(&lhs, &[], &[], None),
            canonicalize_bool(&rhs, &[], &[], None)
        );

        let door = QuoteDoor;
        let doc_card = Card::new("docs", "document", "d1", "Insurance Policy");
        let quote = extract_document_quotes(
            &door,
            &[doc_card],
            "what does insurance policy say about dental",
        )
        .unwrap();
        assert!(quote.contains("# Coverage"), "{quote}");
        assert!(quote.contains("| Benefit | Limit |"), "{quote}");
        assert!(quote.contains("| Dental | $500 |"), "{quote}");
        assert!(!quote.contains("| Vision | $200 |"), "{quote}");

        let checklist = "- [ ] Milk\n- [x] Eggs\n";
        let full =
            format_checklist_for_query("Groceries", checklist, "what's on my groceries note")
                .unwrap();
        assert!(
            full.contains("- [ ] Milk") && full.contains("- [x] Eggs"),
            "{full}"
        );
        let left =
            format_checklist_for_query("Groceries", checklist, "what's left on my groceries note")
                .unwrap();
        assert!(left.contains("Milk") && !left.contains("Eggs"), "{left}");

        let mut ev_card = Card::new("calendar", "event", "e1", "Standup");
        ev_card.said = "today at 09:00, repeats".to_owned();
        let mut ev_text = "Standup (today at 09:00, repeats)".to_owned();
        enrich_repeating_events_text(&door, &[ev_card], &mut ev_text);
        assert!(ev_text.contains("Repeats weekly on Mon"), "{ev_text}");
        assert!(!ev_text.contains(", repeats)"), "{ev_text}");

        assert_eq!(
            extract_keep_phrase("merge Ada and Ada L, keep Ada"),
            Some("Ada")
        );
        let now: Zoned = "2026-12-17T09:00:00+05:30[Asia/Kolkata]".parse().unwrap();
        assert_eq!(
            extract_occurrence_date("cancel monday's standup", &now, false).as_deref(),
            Some("2026-12-21")
        );
        assert_eq!(
            extract_occurrence_date("cancel every standup on monday", &now, false),
            None
        );
        assert_eq!(
            extract_occurrence_date("move standup to monday", &now, true),
            None
        );
        assert_eq!(
            extract_occurrence_date("move friday's standup to monday", &now, true).as_deref(),
            Some("2026-12-18")
        );

        assert_eq!(
            extract_scalar_number_string("₹1,234.50").as_deref(),
            Some("1234.5")
        );
        assert_eq!(
            extract_scalar_number_string("12 items").as_deref(),
            Some("12")
        );
        let prev = parse_prev_scalar("1234.50").unwrap();
        let expr = crate::ast::EvalExpr::Binary {
            op: ArithOp::Mul,
            left: Box::new(EvalExpr::Prev),
            right: Box::new(EvalExpr::Number("2".to_owned())),
        };
        assert_eq!(
            eval_eval_expr_with_prev(&expr, &[], Some(&prev), &now, false)
                .unwrap()
                .format_human(),
            "2,469"
        );

        struct ChatModel;
        impl Model for ChatModel {
            fn has_adapter(&self) -> bool {
                false
            }
            fn has_vision(&self) -> bool {
                false
            }
            fn generate(
                &self,
                _req: &GenerateRequest,
                _on_tok: &mut dyn FnMut(&str),
            ) -> Result<GenerateOutput, ModelError> {
                Ok(GenerateOutput {
                    text: "CHAT()".to_owned(),
                    decision_prob: Some(0.95),
                    clarify_prob: None,
                    tokens_generated: 2,
                })
            }
        }
        let engine = TurnEngine::compiled();
        let mut st = SessionState::default();
        let outcome = engine
            .run_turn(
                &ChatModel,
                &QuoteDoor,
                &mut st,
                "What is the capital of Peru?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert!(matches!(outcome, TurnOutcome::Answered { .. }));
        assert_eq!(
            st.last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("chat_offline_scope")
        );
    }

    #[test]
    fn low_margin_result_agreed_floor_0_45_keeps_uncontested_0_65_floor() {
        use super::*;

        struct MarginDoor;
        impl VaultDoor for MarginDoor {
            fn dry_run_savepoint(
                &self,
                _calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unimplemented!()
            }
            fn commit_pending(
                &self,
                _proposal: &Proposal,
                _tz: &str,
            ) -> Result<CommitOutcome, String> {
                unimplemented!()
            }
            fn execute_query(&self, _query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@w1".to_owned(),
                        kind: "note".to_owned(),
                        predicate: String::new(),
                        sort: String::new(),
                        total_count: 1,
                        cursor: None,
                        entity_ids: vec![[1u8; 16]],
                    },
                    cards: vec![Card::new("notes", "note", "n1", "Plant care")],
                    has_more: false,
                    summary: None,
                    next_page_count: None,
                })
            }
            fn peek_scoped_query(
                &self,
                query: &ReadPlan,
                _state: &SessionState,
                tz: &str,
            ) -> Result<Option<QueryResult>, String> {
                self.execute_query(query, tz).map(Some)
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn resolve_mention(
                &self,
                _surface: &str,
                _allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                Vec::new()
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
            fn vault_now_iso(&self, _tz: &str) -> Option<String> {
                Some("2026-12-23T10:00:00Z".to_owned())
            }
        }

        struct MarginModel {
            prob: f32,
            alt: Option<(&'static str, f32)>,
        }
        impl Model for MarginModel {
            fn has_adapter(&self) -> bool {
                false
            }
            fn has_vision(&self) -> bool {
                false
            }
            fn generate(
                &self,
                _req: &GenerateRequest,
                _on_tok: &mut dyn FnMut(&str),
            ) -> Result<GenerateOutput, ModelError> {
                Ok(GenerateOutput {
                    text: "SELECT * FROM note WHERE about('plant')".to_owned(),
                    decision_prob: Some(self.prob),
                    clarify_prob: None,
                    tokens_generated: 4,
                })
            }
            fn alternate(
                &self,
                _req: &GenerateRequest,
            ) -> Result<Option<GenerateOutput>, ModelError> {
                Ok(self.alt.map(|(text, p)| GenerateOutput {
                    text: text.to_owned(),
                    decision_prob: Some(p),
                    clarify_prob: None,
                    tokens_generated: 4,
                }))
            }
        }

        assert_eq!(LOW_MARGIN_RESULT_AGREED_FLOOR, 0.45);
        assert_eq!(LOW_MARGIN_READ_FLOOR, 0.65);

        let engine = TurnEngine::compiled();
        let door = MarginDoor;
        let alt_stmt = "SELECT * FROM note WHERE about('snake')";

        for (prob, alt, expected) in [
            (0.45, Some((alt_stmt, 0.40)), "margin_result_agreed"),
            (0.44, Some((alt_stmt, 0.40)), "low_margin_read"),
            (0.50, None, "low_margin_read"),
            (0.65, None, "passed"),
        ] {
            let mut st = SessionState::default();
            let model = MarginModel { prob, alt };
            let _ = engine
                .run_turn(
                    &model,
                    &door,
                    &mut st,
                    "my plant snake note",
                    &[],
                    None,
                    "UTC",
                    CancelFlag::new(),
                    &mut |_| {},
                )
                .unwrap();
            assert_eq!(
                st.last_trace
                    .as_ref()
                    .and_then(|t| t.guard_status.as_deref()),
                Some(expected),
                "prob={prob} alt={alt:?}"
            );
        }
    }

    #[test]
    fn competing_clarify_prob_triggers_low_margin_read_and_write() {
        use super::*;

        struct ClarifyDoor;
        impl VaultDoor for ClarifyDoor {
            fn dry_run_savepoint(
                &self,
                calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                Ok(SavepointPreview {
                    proposal: Proposal {
                        id: "p1".to_owned(),
                        op: "task.add".to_owned(),
                        calls: calls.to_vec(),
                        ready: true,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: Vec::new(),
                        editor_route: None,
                        summary_lines: vec!["Add task Buy milk".to_owned()],
                        pre_images: BTreeMap::new(),
                    },
                    summary_lines: vec!["Add task Buy milk".to_owned()],
                })
            }
            fn commit_pending(
                &self,
                _proposal: &Proposal,
                _tz: &str,
            ) -> Result<CommitOutcome, String> {
                unimplemented!()
            }
            fn execute_query(&self, _query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@w1".to_owned(),
                        kind: "note".to_owned(),
                        predicate: String::new(),
                        sort: String::new(),
                        total_count: 1,
                        cursor: None,
                        entity_ids: vec![[1u8; 16]],
                    },
                    cards: vec![Card::new("notes", "note", "n1", "Plant care")],
                    has_more: false,
                    summary: None,
                    next_page_count: None,
                })
            }
            fn peek_scoped_query(
                &self,
                query: &ReadPlan,
                _state: &SessionState,
                tz: &str,
            ) -> Result<Option<QueryResult>, String> {
                self.execute_query(query, tz).map(Some)
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn resolve_mention(
                &self,
                _surface: &str,
                _allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                Vec::new()
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
            fn vault_now_iso(&self, _tz: &str) -> Option<String> {
                Some("2026-12-23T10:00:00Z".to_owned())
            }
        }

        struct FixedModel {
            text: &'static str,
            prob: f32,
            clarify_prob: Option<f32>,
        }
        impl Model for FixedModel {
            fn has_adapter(&self) -> bool {
                false
            }
            fn has_vision(&self) -> bool {
                false
            }
            fn generate(
                &self,
                _req: &GenerateRequest,
                _on_tok: &mut dyn FnMut(&str),
            ) -> Result<GenerateOutput, ModelError> {
                Ok(GenerateOutput {
                    text: self.text.to_owned(),
                    decision_prob: Some(self.prob),
                    clarify_prob: self.clarify_prob,
                    tokens_generated: 4,
                })
            }
        }

        let engine = TurnEngine::compiled();
        let door = ClarifyDoor;

        for (text, prompt, clarify_prob, expected_status, expected_bps) in [
            (
                "SELECT * FROM note WHERE about('plant')",
                "my plant note",
                Some(0.30),
                "low_margin_read",
                Some(3000),
            ),
            (
                "SELECT * FROM note WHERE about('plant')",
                "my plant note",
                None,
                "passed",
                None,
            ),
            (
                "do(task.add(title='Buy milk'))",
                "add task buy milk",
                Some(0.30),
                "low_margin_write",
                Some(3000),
            ),
            (
                "do(task.add(title='Buy milk'))",
                "add task buy milk",
                None,
                "passed",
                None,
            ),
        ] {
            let mut st = SessionState::default();
            let model = FixedModel {
                text,
                prob: 0.90,
                clarify_prob,
            };
            let _ = engine
                .run_turn(
                    &model,
                    &door,
                    &mut st,
                    prompt,
                    &[],
                    None,
                    "UTC",
                    CancelFlag::new(),
                    &mut |_| {},
                )
                .unwrap();
            let trace = st.last_trace.as_ref().unwrap();
            assert_eq!(
                trace.guard_status.as_deref(),
                Some(expected_status),
                "{text} {clarify_prob:?}"
            );
            assert_eq!(
                trace.primary_clarify_bps, expected_bps,
                "{text} {clarify_prob:?}"
            );
        }
    }

    #[test]
    fn query_results_equivalent_handles_order_widening_extreme_and_guards_counts() {
        use super::*;

        let mk_res = |kind: &str,
                      total: u64,
                      ids: Vec<[u8; 16]>,
                      cards: Vec<Card>,
                      has_more: bool,
                      summary: Option<&str>| QueryResult {
            working_set: WorkingSet {
                handle: "@w1".to_owned(),
                kind: kind.to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: total,
                cursor: None,
                entity_ids: ids,
            },
            cards,
            has_more,
            summary: summary.map(str::to_owned),
            next_page_count: None,
        };
        let c1 = Card::new("money", "txn", "t1", "Coffee");
        let c2 = Card::new("money", "txn", "t2", "Tea");
        let id1 = [1u8; 16];
        let id2 = [2u8; 16];

        let q_list = ReadPlan {
            kind: "txn".to_owned(),
            ..Default::default()
        };
        let r_12 = mk_res(
            "txn",
            2,
            vec![id1, id2],
            vec![c1.clone(), c2.clone()],
            false,
            None,
        );
        let r_21 = mk_res(
            "txn",
            2,
            vec![id2, id1],
            vec![c2.clone(), c1.clone()],
            false,
            None,
        );
        assert!(query_results_equivalent(&q_list, &r_12, &q_list, &r_21));

        let r_paged_12 = mk_res("txn", 2, vec![id1, id2], vec![c1.clone()], true, None);
        let r_paged_21 = mk_res("txn", 2, vec![id2, id1], vec![c2.clone()], true, None);
        assert!(query_results_equivalent(
            &q_list,
            &r_paged_12,
            &q_list,
            &r_paged_21
        ));
        let r_paged_diff = mk_res("txn", 2, vec![id1, [3u8; 16]], vec![c1.clone()], true, None);
        assert!(!query_results_equivalent(
            &q_list,
            &r_paged_12,
            &q_list,
            &r_paged_diff
        ));
        let r_paged_empty_ids = mk_res("txn", 2, Vec::new(), vec![c1.clone()], true, None);
        assert!(!query_results_equivalent(
            &q_list,
            &r_paged_empty_ids,
            &q_list,
            &r_paged_empty_ids
        ));
        let r_total_mismatch = mk_res("txn", 3, vec![id1, id2], vec![c1.clone()], true, None);
        assert!(!query_results_equivalent(
            &q_list,
            &r_paged_12,
            &q_list,
            &r_total_mismatch
        ));

        let q_lim_a = ReadPlan {
            kind: "txn".to_owned(),
            limit: Some(2),
            sort: Some("posted_on_desc".to_owned()),
            ..Default::default()
        };
        let q_lim_b = ReadPlan {
            kind: "txn".to_owned(),
            limit: Some(2),
            sort: Some("posted_on_asc".to_owned()),
            ..Default::default()
        };
        assert!(query_results_equivalent(&q_lim_a, &r_12, &q_lim_a, &r_21));
        assert!(!query_results_equivalent(&q_lim_a, &r_12, &q_lim_b, &r_21));

        for empty_summary in [
            NOTHING_FOUND,
            "No events found.",
            "No matching transactions.",
            "No category named Snacks.",
            "No tag named Urgent.",
            "0 items.",
            "Nothing matches foo.\n",
        ] {
            let r = mk_res(
                "event",
                0,
                Vec::new(),
                Vec::new(),
                false,
                Some(empty_summary),
            );
            assert!(!query_result_has_hit(&r), "{empty_summary}");
        }

        let q_sum = ReadPlan {
            kind: "txn".to_owned(),
            aggregate: Some("sum".to_owned()),
            agg_field: Some("amount".to_owned()),
            ..Default::default()
        };
        let r_wide = mk_res(
            "txn",
            2,
            Vec::new(),
            Vec::new(),
            false,
            Some("Nothing matches coffee\n$10.00"),
        );
        let r_plain = mk_res("txn", 2, Vec::new(), Vec::new(), false, Some("$10.00"));
        assert!(query_results_equivalent(&q_sum, &r_wide, &q_sum, &r_plain));

        let q_grp_1 = ReadPlan {
            kind: "txn".to_owned(),
            aggregate: Some("sum".to_owned()),
            group_by: Some("category_id".to_owned()),
            ..Default::default()
        };
        let r_grp_a = mk_res(
            "txn",
            2,
            Vec::new(),
            Vec::new(),
            false,
            Some("Food: $5\nTravel: $8"),
        );
        let r_grp_b = mk_res(
            "txn",
            2,
            Vec::new(),
            Vec::new(),
            false,
            Some("Travel: $8\nFood: $5"),
        );
        assert!(query_results_equivalent(
            &q_grp_1, &r_grp_a, &q_grp_1, &r_grp_b
        ));

        let q_grp_lim_a = ReadPlan {
            limit: Some(2),
            sort: Some("amount_desc".to_owned()),
            ..q_grp_1.clone()
        };
        let q_grp_lim_b = ReadPlan {
            limit: Some(2),
            sort: Some("amount_asc".to_owned()),
            ..q_grp_1
        };
        assert!(!query_results_equivalent(
            &q_grp_lim_a,
            &r_grp_a,
            &q_grp_lim_b,
            &r_grp_b
        ));

        let q_cnt = ReadPlan {
            kind: "txn".to_owned(),
            aggregate: Some("count".to_owned()),
            ..Default::default()
        };
        let r_cnt_a = mk_res("txn", 2, vec![id1, id2], Vec::new(), false, Some("2 items"));
        let r_cnt_b = mk_res("txn", 2, vec![id2, id1], Vec::new(), false, Some("2 items"));
        let r_cnt_c = mk_res(
            "txn",
            2,
            vec![id1, [3u8; 16]],
            Vec::new(),
            false,
            Some("2 items"),
        );
        assert!(query_results_equivalent(&q_cnt, &r_cnt_a, &q_cnt, &r_cnt_b));
        assert!(!query_results_equivalent(
            &q_cnt, &r_cnt_a, &q_cnt, &r_cnt_c
        ));

        let q_max = ReadPlan {
            kind: "txn".to_owned(),
            aggregate: Some("max".to_owned()),
            agg_field: Some("amount".to_owned()),
            ..Default::default()
        };
        let q_top1 = ReadPlan {
            kind: "txn".to_owned(),
            limit: Some(1),
            sort: Some("highest".to_owned()),
            ..Default::default()
        };
        let r_one_t1 = mk_res(
            "txn",
            1,
            Vec::new(),
            vec![c1.clone()],
            false,
            Some("Coffee"),
        );
        let r_one_t2 = mk_res("txn", 1, Vec::new(), vec![c2], false, Some("Tea"));
        let r_one_more = mk_res("txn", 2, Vec::new(), vec![c1.clone()], true, Some("Coffee"));
        assert!(query_results_equivalent(
            &q_max, &r_one_t1, &q_top1, &r_one_t1
        ));
        assert!(!query_results_equivalent(
            &q_max, &r_one_t1, &q_top1, &r_one_t2
        ));
        assert!(!query_results_equivalent(
            &q_max,
            &r_one_t1,
            &q_top1,
            &r_one_more
        ));
        let q_max_grp = ReadPlan {
            group_by: Some("category_id".to_owned()),
            ..q_max
        };
        assert!(!query_results_equivalent(
            &q_max_grp, &r_one_t1, &q_top1, &r_one_t1
        ));
    }

    #[test]
    fn is_margin_dominant_calibrates_same_kind_while_preserving_guards() {
        use super::*;

        let mk_res = |cards: Vec<Card>| QueryResult {
            working_set: WorkingSet {
                handle: "@w1".to_owned(),
                kind: "txn".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: cards.len() as u64,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards,
            has_more: false,
            summary: None,
            next_page_count: None,
        };
        let hit = mk_res(vec![Card::new("money", "txn", "t1", "Coffee")]);
        let empty = mk_res(Vec::new());

        let mut q1 = ReadPlan {
            kind: "txn".to_owned(),
            ..Default::default()
        };
        q1.filters
            .insert("query".to_owned(), SlotValue::Text("coffee".to_owned()));
        let q2_other_kind = ReadPlan {
            kind: "note".to_owned(),
            ..Default::default()
        };
        assert!(is_margin_dominant(
            &q1,
            &hit,
            &q2_other_kind,
            &empty,
            Some(0.72),
            Some(0.15)
        ));
        assert!(!is_margin_dominant(
            &q1,
            &hit,
            &q2_other_kind,
            &empty,
            Some(0.71),
            Some(0.15)
        ));

        let q2_same = ReadPlan {
            kind: "txn".to_owned(),
            ..Default::default()
        };
        assert!(is_margin_dominant(
            &q1,
            &hit,
            &q2_same,
            &empty,
            Some(0.65),
            Some(0.30)
        ));
        assert!(is_margin_dominant(
            &q1,
            &hit,
            &q2_same,
            &empty,
            Some(0.70),
            Some(0.35)
        ));
        assert!(!is_margin_dominant(
            &q1,
            &hit,
            &q2_same,
            &empty,
            Some(0.64),
            Some(0.10)
        ));
        assert!(!is_margin_dominant(
            &q1,
            &hit,
            &q2_same,
            &empty,
            Some(0.65),
            Some(0.31)
        ));
        assert!(!is_margin_dominant(
            &q1,
            &empty,
            &q2_same,
            &empty,
            Some(0.80),
            Some(0.10)
        ));

        let mut q1_dec = q1.clone();
        q1_dec.filters.insert(
            "posted_on".to_owned(),
            SlotValue::Text("2026-12".to_owned()),
        );
        let mut q2_nov = q2_same.clone();
        q2_nov.filters.insert(
            "posted_on".to_owned(),
            SlotValue::Text("2026-11".to_owned()),
        );
        assert!(!is_margin_dominant(
            &q1_dec,
            &hit,
            &q2_nov,
            &empty,
            Some(0.70),
            Some(0.20)
        ));

        assert!(is_margin_dominant(
            &q1,
            &hit,
            &q2_same,
            &hit,
            Some(0.65),
            Some(0.25)
        ));
        let mut q2_diff_agg = q2_same;
        q2_diff_agg.aggregate = Some("sum".to_owned());
        assert!(!is_margin_dominant(
            &q1,
            &hit,
            &q2_diff_agg,
            &hit,
            Some(0.65),
            Some(0.25)
        ));
        let mut q2_excl = q1.clone();
        q2_excl.exclude_queries.push("tea".to_owned());
        let mut q1_extra = q1.clone();
        q1_extra.filters.insert(
            "category_id".to_owned(),
            SlotValue::Text("Dining".to_owned()),
        );
        assert!(!is_margin_dominant(
            &q1_extra,
            &hit,
            &q2_excl,
            &hit,
            Some(0.65),
            Some(0.25)
        ));
    }

    #[test]
    fn txn_date_cues_parses_holidays_explicit_day_month_and_years() {
        use super::*;

        struct NoopDoor;
        impl VaultDoor for NoopDoor {
            fn dry_run_savepoint(
                &self,
                _calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unimplemented!()
            }
            fn commit_pending(
                &self,
                _proposal: &Proposal,
                _tz: &str,
            ) -> Result<CommitOutcome, String> {
                unimplemented!()
            }
            fn execute_query(&self, _query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                unimplemented!()
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn resolve_mention(
                &self,
                _surface: &str,
                _allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                Vec::new()
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        }

        let now_date: jiff::civil::Date = "2026-12-23".parse().unwrap();

        let xmas_eve = txn_date_cues("photo from christmas eve", now_date);
        assert!(xmas_eve.iter().any(|t| t == "24 dec"), "{xmas_eve:?}");
        assert!(xmas_eve.iter().any(|t| t == "dec 24"), "{xmas_eve:?}");
        assert!(xmas_eve.iter().any(|t| t == "-12-24"), "{xmas_eve:?}");
        assert!(!xmas_eve.iter().any(|t| t == "25 dec"), "{xmas_eve:?}");
        assert!(!xmas_eve.iter().any(|t| t == "-12-25"), "{xmas_eve:?}");

        let xmas = txn_date_cues("christmas day dinner", now_date);
        assert!(xmas.iter().any(|t| t == "25 dec"), "{xmas:?}");
        assert!(xmas.iter().any(|t| t == "dec 25"), "{xmas:?}");
        assert!(xmas.iter().any(|t| t == "-12-25"), "{xmas:?}");

        for phrase in ["new year's eve", "new years eve"] {
            let nye = txn_date_cues(phrase, now_date);
            assert!(nye.iter().any(|t| t == "31 dec"), "{phrase}: {nye:?}");
            assert!(nye.iter().any(|t| t == "dec 31"), "{phrase}: {nye:?}");
            assert!(nye.iter().any(|t| t == "-12-31"), "{phrase}: {nye:?}");
            assert!(!nye.iter().any(|t| t == "1 jan"), "{phrase}: {nye:?}");
            assert!(!nye.iter().any(|t| t == "-01-01"), "{phrase}: {nye:?}");
        }

        let nyd = txn_date_cues("new year's day", now_date);
        assert!(nyd.iter().any(|t| t == "1 jan"), "{nyd:?}");
        assert!(nyd.iter().any(|t| t == "jan 1"), "{nyd:?}");
        assert!(nyd.iter().any(|t| t == "-01-01"), "{nyd:?}");

        let val = txn_date_cues("valentine's day", now_date);
        assert!(val.iter().any(|t| t == "14 feb"), "{val:?}");
        assert!(val.iter().any(|t| t == "feb 14"), "{val:?}");
        assert!(val.iter().any(|t| t == "-02-14"), "{val:?}");

        let explicit = txn_date_cues("25th december 2024", now_date);
        assert!(explicit.iter().any(|t| t == "25 dec"), "{explicit:?}");
        assert!(explicit.iter().any(|t| t == "dec 25"), "{explicit:?}");
        assert!(explicit.iter().any(|t| t == "-12-25"), "{explicit:?}");
        assert!(explicit.iter().any(|t| t == "25 december"), "{explicit:?}");
        assert!(explicit.iter().any(|t| t == "december 25"), "{explicit:?}");
        assert!(explicit.iter().any(|t| t == "2024"), "{explicit:?}");
        assert!(!explicit.iter().any(|t| t == "dec"), "{explicit:?}");

        let month_year = txn_date_cues("dec 2024", now_date);
        assert!(month_year.iter().any(|t| t == "dec"), "{month_year:?}");
        assert!(month_year.iter().any(|t| t == "2024"), "{month_year:?}");

        let bounds = txn_date_cues("1899 1900 2099 2100", now_date);
        assert!(!bounds.iter().any(|t| t == "1899"), "{bounds:?}");
        assert!(bounds.iter().any(|t| t == "1900"), "{bounds:?}");
        assert!(bounds.iter().any(|t| t == "2099"), "{bounds:?}");
        assert!(!bounds.iter().any(|t| t == "2100"), "{bounds:?}");

        let photo = |id: &str, title: &str| EntityHandle {
            handle: "@h1".to_owned(),
            kind: "photo".to_owned(),
            entity_id: id.to_owned(),
            title: title.to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        };
        let narrowed = narrow_dated_candidates(
            vec![
                photo("p1", "Sunset pier (25 Dec 2024)"),
                photo("p2", "Sunset pier (25 Dec 2025)"),
                photo("p3", "Sunset pier (10 Dec 2024)"),
            ],
            "delete sunset pier from 25 dec 2024",
            now_date,
            &NoopDoor,
        );
        assert_eq!(narrowed.len(), 1);
        assert_eq!(narrowed[0].entity_id, "p1");

        let day_bounded = narrow_dated_candidates(
            vec![
                photo("p5", "Sunset (5 Dec)"),
                photo("p25", "Sunset (25 Dec)"),
            ],
            "delete sunset from 5 dec",
            now_date,
            &NoopDoor,
        );
        assert_eq!(day_bounded.len(), 1);
        assert_eq!(day_bounded[0].entity_id, "p5");
    }

    #[test]
    fn user_asks_to_append_touch_notes_distinguishes_append_from_overwrite() {
        use super::user_asks_to_append_touch_notes;

        for yes in [
            "add to the note that we agreed on Q2",
            "Add a note about Tuesday",
            "also mention the lease",
            "append follow up in May",
            "also talked about hiring",
            "include the budget number",
            "tack on one more detail",
        ] {
            assert!(user_asks_to_append_touch_notes(yes), "{yes}");
        }
        for no in [
            "change the note to final",
            "replace the notes with summary",
            "add to the note and delete the old text",
            "overwrite the notes",
            "discussed Q1",
        ] {
            assert!(!user_asks_to_append_touch_notes(no), "{no}");
        }
    }

    #[test]
    fn phase_2a_lowering_refs_purge_and_respond_exemption() {
        use super::*;

        struct Phase2aDoor {
            has_trashed: bool,
        }
        impl VaultDoor for Phase2aDoor {
            fn dry_run_savepoint(
                &self,
                _calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unimplemented!()
            }
            fn commit_pending(
                &self,
                _proposal: &Proposal,
                _tz: &str,
            ) -> Result<CommitOutcome, String> {
                unimplemented!()
            }
            fn execute_query(&self, _query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                unimplemented!()
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn resolve_mention(
                &self,
                surface: &str,
                allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                if surface == "Cafe Blue" && allowed_kinds.contains(&"place") {
                    return vec![CeixHit {
                        kind: "place".to_owned(),
                        entity_id: "pl-1".to_owned(),
                        title: "Cafe Blue".to_owned(),
                        exact: true,
                        line: None,
                    }];
                }
                if surface == "Old Tax" {
                    return vec![CeixHit {
                        kind: "note".to_owned(),
                        entity_id: "n-live".to_owned(),
                        title: "Old Tax".to_owned(),
                        exact: true,
                        line: None,
                    }];
                }
                if surface == "Checking" && allowed_kinds.contains(&"account") {
                    return vec![CeixHit {
                        kind: "account".to_owned(),
                        entity_id: "a-1".to_owned(),
                        title: "Checking".to_owned(),
                        exact: true,
                        line: None,
                    }];
                }
                Vec::new()
            }
            fn resolve_trashed_mention(
                &self,
                surface: &str,
                _allowed_kinds: &[&str],
            ) -> Vec<CeixHit> {
                if self.has_trashed && surface == "Old Tax" {
                    vec![CeixHit {
                        kind: "note".to_owned(),
                        entity_id: "n-trashed".to_owned(),
                        title: "Old Tax".to_owned(),
                        exact: true,
                        line: None,
                    }]
                } else {
                    Vec::new()
                }
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
            fn account_currencies(&self) -> Vec<(String, String, bool)> {
                vec![("a-1".to_owned(), "INR".to_owned(), false)]
            }
        }

        let now: Zoned = "2026-12-17T09:00:00+05:30[Asia/Kolkata]".parse().unwrap();
        let door = Phase2aDoor { has_trashed: true };
        let state = SessionState::default();

        let lower = |step: &DoStep, text: &str| {
            let mut amb = Vec::new();
            let mut missing = Vec::new();
            let calls = lower_do_step(
                step,
                0,
                text,
                &[],
                None,
                &[],
                &now,
                &door,
                &state,
                &mut amb,
                &mut missing,
            )
            .unwrap();
            (calls, amb, missing)
        };

        let (calls, _, missing) = lower(
            &DoStep {
                op: "account.edit".to_owned(),
                args: vec![
                    (
                        "id".to_owned(),
                        DoValue::Ref(RefTarget::Name("Checking".to_owned())),
                    ),
                    ("opening".to_owned(), DoValue::Number("1500".to_owned())),
                ],
            },
            "set opening balance of checking to 1500",
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            calls[0].slots.get("opening"),
            Some(&SlotValue::Text("1500".to_owned()))
        );
        assert!(!calls[0].slots.contains_key("amount"));
        assert!(!calls[0].slots.contains_key("opening_minor"));

        let (calls, _, missing) = lower(
            &DoStep {
                op: "checkpoint.add".to_owned(),
                args: vec![
                    (
                        "account_id".to_owned(),
                        DoValue::Ref(RefTarget::Name("Checking".to_owned())),
                    ),
                    ("balance".to_owned(), DoValue::Number("250.50".to_owned())),
                ],
            },
            "record checking balance 250.50",
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            calls[0].slots.get("balance"),
            Some(&SlotValue::Text("250.50".to_owned()))
        );
        assert!(!calls[0].slots.contains_key("amount"));
        let fields = crate::exec::build_proposal_fields(
            &calls,
            &[],
            &state,
            crate::manifest::compiled_manifest(),
        );
        assert!(
            fields
                .iter()
                .any(|field| field.name == "balance" && !field.missing)
        );
        assert!(!fields.iter().any(|field| field.name == "balance_minor"));

        let (calls, _, missing) = lower(
            &DoStep {
                op: "account.add".to_owned(),
                args: vec![
                    ("title".to_owned(), DoValue::Str("USD Savings".to_owned())),
                    ("type".to_owned(), DoValue::Ident("savings".to_owned())),
                    ("opening".to_owned(), DoValue::Number("1000".to_owned())),
                ],
            },
            "add a USD savings account with $1000 opening",
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            calls[0].slots.get("opening"),
            Some(&SlotValue::Text("1000".to_owned()))
        );
        assert!(!calls[0].slots.contains_key("opening_minor"));

        let (calls, _, _) = lower(
            &DoStep {
                op: "budget.set".to_owned(),
                args: vec![
                    ("month".to_owned(), DoValue::Str("2026-12-15".to_owned())),
                    ("carry".to_owned(), DoValue::Bool(true)),
                ],
            },
            "turn on rollover for December",
        );
        assert_eq!(
            calls[0].slots.get("month"),
            Some(&SlotValue::Text("2026-12".to_owned()))
        );

        for (op, metric, when, expected) in [
            ("measurement.add", "sleep_min", "last night", "2026-12-17"),
            (
                "measurement.add",
                "sleep_core_min",
                "last night",
                "2026-12-17",
            ),
            (
                "measurement.clear",
                "sleep_deep_min",
                "last night",
                "2026-12-17",
            ),
            ("measurement.clear", "sleep_min", "last night", "2026-12-17"),
            ("measurement.clear", "sleep_min", "yesterday", "2026-12-16"),
            ("measurement.clear", "steps", "last night", "2026-12-16"),
        ] {
            let mut args = vec![
                ("metric".to_owned(), DoValue::Str(metric.to_owned())),
                ("day".to_owned(), DoValue::At(when.to_owned())),
            ];
            if op == "measurement.add" {
                args.push(("value".to_owned(), DoValue::Number("440".to_owned())));
            }
            let (calls, _, missing) = lower(
                &DoStep {
                    op: op.to_owned(),
                    args,
                },
                &format!("{op} {metric} {when}"),
            );
            assert!(missing.is_empty(), "{missing:?}");
            assert_eq!(
                calls[0].slots.get("day"),
                Some(&SlotValue::Text(expected.to_owned()))
            );
        }
        let mut transaction = DoStep {
            op: "txn.add".to_owned(),
            args: vec![
                ("title".to_owned(), DoValue::Str("Lunch".to_owned())),
                ("amount".to_owned(), DoValue::Number("4.125".to_owned())),
            ],
        };
        let (calls, _, missing) = lower(&transaction, "Lunch 4.125");
        assert!(missing.iter().any(|field| field == "0:flow"));
        assert!(!calls[0].slots.contains_key("flow"));
        transaction
            .args
            .push(("flow".to_owned(), DoValue::Ident("out".to_owned())));
        let (calls, _, _) = lower(&transaction, "Paid 4.125 for lunch");
        assert_eq!(
            calls[0].slots.get("amount"),
            Some(&SlotValue::Text("4.125".to_owned()))
        );
        assert_eq!(
            calls[0].slots.get("flow"),
            Some(&SlotValue::Text("out".to_owned()))
        );
        let (calls, _, missing) = lower(
            &DoStep {
                op: "measurement.clear".to_owned(),
                args: vec![
                    ("metric".to_owned(), DoValue::Ident("steps".to_owned())),
                    (
                        "day".to_owned(),
                        DoValue::Str("2026-12-17T09:00:00".to_owned()),
                    ),
                ],
            },
            "clear today's steps",
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(calls[0].op, "measurement.clear");
        assert_eq!(
            calls[0].slots.get("day"),
            Some(&SlotValue::Text("2026-12-17".to_owned()))
        );

        let mut amb = Vec::new();
        let mut missing = Vec::new();
        let resolved_place = resolve_ref_slot(
            0,
            "place.merge",
            "from",
            &RefTarget::Name("Cafe Blue".to_owned()),
            "merge Cafe Blue into Blue Cafe",
            &[],
            now.date(),
            &door,
            &state,
            &mut amb,
            &mut missing,
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            resolved_place,
            SlotValue::Handle(Handle::Entity("pl-1".to_owned()))
        );

        let mut amb = Vec::new();
        let mut missing = Vec::new();
        let resolved_trashed = resolve_ref_slot(
            0,
            "entity.purge",
            "id",
            &RefTarget::Name("Old Tax".to_owned()),
            "purge Old Tax",
            &[],
            now.date(),
            &door,
            &state,
            &mut amb,
            &mut missing,
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            resolved_trashed,
            SlotValue::Handle(Handle::Entity("n-trashed".to_owned()))
        );

        let restored = resolve_ref_slot(
            0,
            "entity.restore",
            "id",
            &RefTarget::Name("Old Tax".to_owned()),
            "restore Old Tax",
            &[],
            now.date(),
            &door,
            &state,
            &mut amb,
            &mut missing,
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            restored,
            SlotValue::Handle(Handle::Entity("n-trashed".to_owned()))
        );

        let selected = crate::ground::VaultMatch {
            handle: "@m1".to_owned(),
            kind: "note".to_owned(),
            entity_id: "n-trashed".to_owned(),
            title: "Old Tax".to_owned(),
            detail: "in Trash".to_owned(),
            overlap_words: vec!["old".to_owned(), "tax".to_owned()],
        };
        let via_match = resolve_ref_slot(
            0,
            "entity.restore",
            "id",
            &RefTarget::Match(1),
            "restore Old Tax",
            &[selected],
            now.date(),
            &door,
            &state,
            &mut amb,
            &mut missing,
        );
        assert_eq!(via_match, restored);
        let live_only_door = Phase2aDoor { has_trashed: false };
        assert!(
            write_candidates(
                "Old Tax",
                &["note"],
                "entity.restore",
                "id",
                &live_only_door,
                &state
            )
            .is_empty()
        );
        let mut amb = Vec::new();
        let mut missing = Vec::new();
        let resolved_live = resolve_ref_slot(
            0,
            "entity.purge",
            "id",
            &RefTarget::Name("Old Tax".to_owned()),
            "purge Old Tax",
            &[],
            now.date(),
            &live_only_door,
            &state,
            &mut amb,
            &mut missing,
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            resolved_live,
            SlotValue::Handle(Handle::Entity("n-live".to_owned()))
        );

        let step = |op: &str| DoStep {
            op: op.to_owned(),
            args: Vec::new(),
        };
        assert!(is_external_send_request("reply accepted to Friday dinner"));
        assert!(exempt_from_send_boundary(&[step("event.respond")]));
        assert!(exempt_from_send_boundary(&[step(
            "person.save_contact_point"
        )]));
        assert!(!exempt_from_send_boundary(&[step("note.add")]));
        assert!(!exempt_from_send_boundary(&[
            step("event.respond"),
            step("note.add")
        ]));
        assert!(!exempt_from_send_boundary(&[]));

        assert_eq!(
            special_action_words("entity.purge"),
            Some("Delete permanently")
        );
        assert_eq!(
            special_action_words("txn.unlink_transfer"),
            Some("Unlink transfer")
        );
        assert_eq!(
            label_do_choice(
                &[],
                &[ActCall {
                    op: "budget.set".to_owned(),
                    slots: BTreeMap::from([("carry".to_owned(), SlotValue::Bool(true))])
                }]
            ),
            "Set rollover"
        );
        assert_eq!(special_action_words("album.set_cover"), Some("Set cover"));
    }

    #[test]
    fn task_about_match_uses_id_for_task_and_parent_id_for_task_list() {
        use super::*;
        struct EmptyDoor;
        impl VaultDoor for EmptyDoor {
            fn dry_run_savepoint(
                &self,
                _calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unreachable!()
            }
            fn commit_pending(&self, _p: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }
            fn execute_query(&self, _q: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                unreachable!()
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn resolve_mention(
                &self,
                _surface: &str,
                _allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                Vec::new()
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        }

        let now: Zoned = "2026-12-21T08:00:00Z[UTC]".parse().unwrap();
        let door = EmptyDoor;
        let state = SessionState::default();
        let table = AssistSchema::compiled().table("task").unwrap();
        let Statement::Select(SelectStmt::Table(sel)) =
            parse_statement("SELECT due FROM task WHERE about(@m1)").unwrap()
        else {
            panic!("expected table select");
        };
        let task_match = [crate::ground::VaultMatch {
            handle: "@m1".to_owned(),
            kind: "task".to_owned(),
            entity_id: "t-1".to_owned(),
            title: "Renew car insurance".to_owned(),
            detail: String::new(),
            overlap_words: vec!["renew".to_owned()],
        }];
        let CompiledSelect::Single(task_q, _) = compile_table_select(
            &sel,
            table,
            "when is renew car insurance due",
            &task_match,
            &now,
            &door,
            &state,
        ) else {
            panic!("expected single compiled select");
        };
        assert_eq!(task_q.filters.get("id"), Some(&SlotValue::Text("t-1".to_owned())));
        assert!(!task_q.filters.contains_key("parent_id"));

        let list_match = [crate::ground::VaultMatch {
            handle: "@m1".to_owned(),
            kind: "task_list".to_owned(),
            entity_id: "l-1".to_owned(),
            title: "Errands".to_owned(),
            detail: String::new(),
            overlap_words: vec!["errands".to_owned()],
        }];
        let CompiledSelect::Single(list_q, _) = compile_table_select(
            &sel,
            table,
            "show errands",
            &list_match,
            &now,
            &door,
            &state,
        ) else {
            panic!("expected single compiled select");
        };
        assert_eq!(
            list_q.filters.get("parent_id"),
            Some(&SlotValue::Text("l-1".to_owned()))
        );
        assert!(!list_q.filters.contains_key("id"));
    }

    #[test]
    fn entity_move_narrows_parent_id_by_child_kind_regardless_of_arg_order() {
        use super::*;
        struct MoveDoor;
        impl VaultDoor for MoveDoor {
            fn dry_run_savepoint(
                &self,
                _calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                unreachable!()
            }
            fn commit_pending(&self, _p: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }
            fn execute_query(&self, _q: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                unreachable!()
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn lookup_entity(&self, id: &str) -> Option<EntityHandle> {
                (id == "t-eli").then(|| EntityHandle {
                    handle: String::new(),
                    kind: "task".to_owned(),
                    entity_id: "t-eli".to_owned(),
                    title: "Ask Eli about the parcel".to_owned(),
                    exact: true,
                    last_committed: false,
                    deleted: false,
                })
            }
            fn resolve_mention(
                &self,
                surface: &str,
                allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                let all = [
                    ("task", "t-eli", "Ask Eli about the parcel"),
                    ("notebook", "nb-work", "Work"),
                    ("folder", "f-work", "Work"),
                    ("task_list", "tl-work", "Work"),
                ];
                all.into_iter()
                    .filter(|(k, _, title)| {
                        allowed_kinds.contains(k)
                            && title.to_ascii_lowercase().contains(&surface.to_ascii_lowercase())
                    })
                    .map(|(k, id, title)| CeixHit {
                        kind: k.to_owned(),
                        entity_id: id.to_owned(),
                        title: title.to_owned(),
                        exact: title.eq_ignore_ascii_case(surface),
                        line: None,
                    })
                    .collect()
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        }

        let now: Zoned = "2026-12-21T08:00:00Z[UTC]".parse().unwrap();
        let door = MoveDoor;
        let state = SessionState::default();
        let task_m = [crate::ground::VaultMatch {
            handle: "@m1".to_owned(),
            kind: "task".to_owned(),
            entity_id: "t-eli".to_owned(),
            title: "Ask Eli about the parcel".to_owned(),
            detail: String::new(),
            overlap_words: vec!["eli".to_owned()],
        }];

        for (args, matches) in [
            (
                vec![
                    ("id".to_owned(), DoValue::Ref(RefTarget::Match(1))),
                    (
                        "parent_id".to_owned(),
                        DoValue::Ref(RefTarget::Name("Work".to_owned())),
                    ),
                ],
                &task_m[..],
            ),
            (
                vec![
                    (
                        "parent_id".to_owned(),
                        DoValue::Ref(RefTarget::Name("Work".to_owned())),
                    ),
                    ("id".to_owned(), DoValue::Ref(RefTarget::Match(1))),
                ],
                &task_m[..],
            ),
            (
                vec![
                    (
                        "parent_id".to_owned(),
                        DoValue::Ref(RefTarget::Name("Work".to_owned())),
                    ),
                    (
                        "id".to_owned(),
                        DoValue::Ref(RefTarget::Name("Ask Eli about the parcel".to_owned())),
                    ),
                ],
                &[][..],
            ),
        ] {
            let mut amb = Vec::new();
            let mut missing = Vec::new();
            let calls = lower_do_step(
                &DoStep {
                    op: "entity.move".to_owned(),
                    args,
                },
                0,
                "move Ask Eli about the parcel to Work",
                &[],
                None,
                matches,
                &now,
                &door,
                &state,
                &mut amb,
                &mut missing,
            )
            .unwrap();
            assert!(amb.is_empty(), "{amb:?}");
            assert!(missing.is_empty(), "{missing:?}");
            assert_eq!(
                calls[0].slots.get("parent_id"),
                Some(&SlotValue::Handle(Handle::Entity("tl-work".to_owned())))
            );
        }
    }

    #[test]
    fn preview_write_populates_turn1_entity_titles_from_door() {
        use super::*;
        struct TitleDoor;
        impl VaultDoor for TitleDoor {
            fn dry_run_savepoint(
                &self,
                calls: &[ActCall],
                _tz: &str,
            ) -> Result<SavepointPreview, crate::check::CheckError> {
                Ok(SavepointPreview {
                    proposal: Proposal {
                        id: "p1".to_owned(),
                        op: calls[0].op.clone(),
                        calls: calls.to_vec(),
                        ready: true,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: Vec::new(),
                        editor_route: None,
                        summary_lines: vec!["Add Buy batteries".to_owned()],
                        pre_images: BTreeMap::new(),
                    },
                    summary_lines: vec!["Add Buy batteries".to_owned()],
                })
            }
            fn commit_pending(&self, _p: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
                unreachable!()
            }
            fn execute_query(&self, _q: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
                unreachable!()
            }
            fn ground_matches(
                &self,
                _user_text: &str,
                _state: &SessionState,
                _tz: &str,
            ) -> Vec<crate::ground::VaultMatch> {
                Vec::new()
            }
            fn lookup_entity(&self, id: &str) -> Option<EntityHandle> {
                (id == "list-errands").then(|| EntityHandle {
                    handle: String::new(),
                    kind: "task_list".to_owned(),
                    entity_id: "list-errands".to_owned(),
                    title: "Errands".to_owned(),
                    exact: true,
                    last_committed: false,
                    deleted: false,
                })
            }
            fn resolve_mention(
                &self,
                _surface: &str,
                _allowed_kinds: &[&str],
                _state: &SessionState,
            ) -> Vec<CeixHit> {
                Vec::new()
            }
            fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        }

        let engine = TurnEngine::compiled();
        let mut state = SessionState::default();
        let outcome = engine.preview_write(
            vec![ActCall {
                op: "task.add".to_owned(),
                slots: BTreeMap::from([
                    ("title".to_owned(), SlotValue::Text("Buy batteries".to_owned())),
                    (
                        "parent_id".to_owned(),
                        SlotValue::Handle(Handle::Entity("list-errands".to_owned())),
                    ),
                ]),
            }],
            &TitleDoor,
            &mut state,
            "UTC",
            &mut |_| {},
        );
        let TurnOutcome::Answered {
            pending: Some(proposal),
            ..
        } = outcome
        else {
            panic!("expected pending proposal");
        };
        let parent_field = proposal
            .fields
            .iter()
            .find(|f| f.name == "parent_id")
            .expect("parent_id field");
        assert_eq!(parent_field.display_value, "Errands");
    }
}
