use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::action::{field_label, slot_prompt};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ground::{GroundedTurn, ValueKind};
use crate::manifest::{CatalogManifest, FieldType};
use crate::result::{Chip, ChipKind};
use crate::state::{Proposal, ProposalField, ProposalOption, SessionState};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Handle {
    Date(String),
    Money(String),
    Number(String),
    Phone(String),
    Email(String),
    Entity(String),
    Ambiguous(String),
    Set(String),
    Reply(String),
    ChainRef(u8),
}

impl Handle {
    #[must_use]
    pub fn as_str(&self) -> String {
        match self {
            Self::Date(s)
            | Self::Money(s)
            | Self::Number(s)
            | Self::Phone(s)
            | Self::Email(s)
            | Self::Entity(s)
            | Self::Ambiguous(s)
            | Self::Set(s)
            | Self::Reply(s) => s.clone(),
            Self::ChainRef(n) => format!("${n}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotValue {
    Handle(Handle),
    HandleList(Vec<Handle>),
    Find(Box<QueryCall>),
    Enum(String),
    Bool(bool),
    Text(String),
    Json(serde_json::Value),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActCall {
    pub op: String,
    pub slots: BTreeMap<String, SlotValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryCall {
    pub kind: String,
    pub within: Option<Handle>,
    pub exclude: Vec<Handle>,
    pub filters: BTreeMap<String, SlotValue>,
    pub aggregate: Option<String>,
    pub page: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalcOp {
    Sum,
    Avg,
    Count,
    Max,
    Min,
}

impl CalcOp {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::Count => "count",
            Self::Max => "max",
            Self::Min => "min",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalcSource {
    Set(Handle),
    Find(QueryCall),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcCall {
    pub source: CalcSource,
    pub op: CalcOp,
    pub field: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatSource {
    Handle(Handle),
    Find(QueryCall),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatCall {
    pub source: Option<ChatSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenCall {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MathCall {
    pub expr: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntentIr {
    Do(Vec<ActCall>),
    Find(QueryCall),
    More { set: Handle },
    Calc(CalcCall),
    Math(MathCall),
    Chat(ChatCall),
    Open(OpenCall),
    Undo,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTurn {
    pub raw: String,
    pub ir: IntentIr,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AstGuardError {
    #[error("from and to slots must not reference the same handle ({handle})")]
    SelfTransfer { handle: String },
    #[error("numeric handle {handle} reused across incompatible slots")]
    DuplicateNumericHandle { handle: String },
    #[error("locker target {target} must be routed through open(\"locker.wall\")")]
    LockerBoundary { target: String },
    #[error("nested find() is limited to depth 1")]
    NestingDepthExceeded,
    #[error("handle {handle} is not live in the current turn")]
    UnknownHandle { handle: String },
    #[error("referenced entity {handle} was deleted since it was last shown")]
    DeletedEntity { handle: String },
}

pub struct AstGuard;

impl AstGuard {
    /// Checks an [`IntentIr`] for structural and security invariants.
    ///
    /// # Errors
    /// Returns [`AstGuardError`] if a self-edge, duplicate numeric handle, locker access, or depth violation is found.
    pub fn check(ir: &IntentIr) -> Result<(), AstGuardError> {
        match ir {
            IntentIr::Do(calls) => {
                for call in calls {
                    if is_locker_target(&call.op) {
                        return Err(AstGuardError::LockerBoundary {
                            target: call.op.clone(),
                        });
                    }
                    for (lhs, rhs) in [("from", "to"), ("source", "target")] {
                        if let (Some(a), Some(b)) = (call.slots.get(lhs), call.slots.get(rhs))
                            && a == b
                        {
                            return Err(AstGuardError::SelfTransfer {
                                handle: format!("{a:?}"),
                            });
                        }
                    }
                    let mut seen_numeric = BTreeSet::new();
                    for value in call.slots.values() {
                        match value {
                            SlotValue::Handle(handle @ (Handle::Money(_) | Handle::Number(_)))
                                if !seen_numeric.insert(handle.clone()) =>
                            {
                                return Err(AstGuardError::DuplicateNumericHandle {
                                    handle: format!("{handle:?}"),
                                });
                            }
                            SlotValue::Find(query) => check_query(query)?,
                            _ => {}
                        }
                    }
                }
                Ok(())
            }
            IntentIr::Find(query) => check_query(query),
            IntentIr::Calc(calc) => {
                if let CalcSource::Find(query) = &calc.source {
                    check_query(query)?;
                }
                Ok(())
            }
            IntentIr::Chat(chat) => {
                if let Some(ChatSource::Find(query)) = &chat.source {
                    check_query(query)?;
                }
                Ok(())
            }
            IntentIr::More { .. }
            | IntentIr::Math(_)
            | IntentIr::Open(_)
            | IntentIr::Undo
            | IntentIr::Cancel => Ok(()),
        }
    }

    /// Verifies that every handle referenced in `ir` is live in `grounded` or `state`.
    ///
    /// # Errors
    /// Returns [`AstGuardError::DeletedEntity`] or [`AstGuardError::UnknownHandle`] on violation.
    pub fn check_provenance(
        ir: &IntentIr,
        grounded: &GroundedTurn,
        state: &SessionState,
    ) -> Result<(), AstGuardError> {
        match ir {
            IntentIr::Do(calls) => {
                for (step_idx, call) in calls.iter().enumerate() {
                    for value in call.slots.values() {
                        check_slot_provenance(value, step_idx, grounded, state)?;
                    }
                }
                Ok(())
            }
            IntentIr::Find(query) => check_query_provenance(query, grounded, state),
            IntentIr::More { set } => check_handle_provenance(set, 0, grounded, state),
            IntentIr::Calc(calc) => match &calc.source {
                CalcSource::Set(set) => check_handle_provenance(set, 0, grounded, state),
                CalcSource::Find(query) => check_query_provenance(query, grounded, state),
            },
            IntentIr::Math(math) => {
                let handles = crate::math::handles_in_math_expr(&math.expr).map_err(|_| {
                    AstGuardError::UnknownHandle {
                        handle: math.expr.clone(),
                    }
                })?;
                if handles.is_empty() {
                    return Err(AstGuardError::UnknownHandle {
                        handle: math.expr.clone(),
                    });
                }
                for raw in handles {
                    let h = if raw.starts_with("@m") {
                        Handle::Money(raw)
                    } else {
                        Handle::Number(raw)
                    };
                    check_handle_provenance(&h, 0, grounded, state)?;
                }
                Ok(())
            }
            IntentIr::Chat(chat) => match &chat.source {
                Some(ChatSource::Handle(h)) => check_handle_provenance(h, 0, grounded, state),
                Some(ChatSource::Find(query)) => check_query_provenance(query, grounded, state),
                None => Ok(()),
            },
            IntentIr::Open(_) | IntentIr::Undo | IntentIr::Cancel => Ok(()),
        }
    }

    #[must_use]
    pub fn score_candidate(ir: &IntentIr, grounded: &GroundedTurn) -> f32 {
        let mut live = BTreeSet::new();
        for v in &grounded.values {
            live.insert(v.handle.clone());
        }
        for e in grounded.entities.iter().filter(|e| !e.deleted && e.exact) {
            live.insert(e.handle.clone());
        }
        if live.is_empty() {
            return 0.0;
        }
        let mut used = BTreeSet::new();
        collect_handles(ir, &mut used);
        let covered = used.iter().filter(|h| live.contains(*h)).count();
        (covered as f32) / (live.len() as f32)
    }

    #[must_use]
    pub fn pick_best_beam(
        candidates: &[(ParsedTurn, f32)],
        grounded: &GroundedTurn,
    ) -> Option<usize> {
        let valid: Vec<(usize, f32, f32)> = candidates
            .iter()
            .enumerate()
            .filter_map(|(idx, (parsed, prob))| {
                Self::check(&parsed.ir).ok()?;
                Some((
                    idx,
                    prob.clamp(0.0, 1.0),
                    Self::score_candidate(&parsed.ir, grounded),
                ))
            })
            .collect();
        let &(first_idx, first_prob, first_cov) = valid.first()?;
        if first_idx == 0 {
            if matches!(
                candidates[0].0.ir,
                IntentIr::Open(_) | IntentIr::Undo | IntentIr::Cancel
            ) {
                return Some(0);
            }
            let primary_is_chat = matches!(candidates[0].0.ir, IntentIr::Chat(_));
            let mut best_idx = 0usize;
            let mut best_score = 0.80 * first_prob + 0.20 * first_cov;
            for &(idx, prob, cov) in valid.iter().skip(1) {
                if prob < 0.25 {
                    continue;
                }
                if primary_is_chat && matches!(candidates[idx].0.ir, IntentIr::Do(_)) {
                    continue;
                }
                let score = 0.80 * prob + 0.20 * cov;
                if score > best_score && (cov > first_cov || prob > first_prob) {
                    best_idx = idx;
                    best_score = score;
                }
            }
            return Some(best_idx);
        }
        valid
            .into_iter()
            .max_by(|a, b| (0.80 * a.1 + 0.20 * a.2).total_cmp(&(0.80 * b.1 + 0.20 * b.2)))
            .map(|(idx, _, _)| idx)
    }
}

fn is_locker_target(name: &str) -> bool {
    name == "locker" || name == "locker_item" || name.starts_with("locker.")
}

fn check_query(query: &QueryCall) -> Result<(), AstGuardError> {
    if is_locker_target(&query.kind) {
        return Err(AstGuardError::LockerBoundary {
            target: query.kind.clone(),
        });
    }
    for value in query.filters.values() {
        if matches!(value, SlotValue::Find(_)) {
            return Err(AstGuardError::NestingDepthExceeded);
        }
    }
    Ok(())
}

fn check_query_provenance(
    query: &QueryCall,
    grounded: &GroundedTurn,
    state: &SessionState,
) -> Result<(), AstGuardError> {
    if let Some(within) = &query.within {
        check_handle_provenance(within, 0, grounded, state)?;
    }
    for ex in &query.exclude {
        check_handle_provenance(ex, 0, grounded, state)?;
    }
    for value in query.filters.values() {
        check_slot_provenance(value, 0, grounded, state)?;
    }
    Ok(())
}

fn check_slot_provenance(
    val: &SlotValue,
    step_idx: usize,
    grounded: &GroundedTurn,
    state: &SessionState,
) -> Result<(), AstGuardError> {
    match val {
        SlotValue::Handle(h) => check_handle_provenance(h, step_idx, grounded, state),
        SlotValue::HandleList(list) => {
            for h in list {
                check_handle_provenance(h, step_idx, grounded, state)?;
            }
            Ok(())
        }
        SlotValue::Find(query) => check_query_provenance(query, grounded, state),
        SlotValue::Enum(_) | SlotValue::Bool(_) | SlotValue::Text(_) | SlotValue::Json(_) => Ok(()),
    }
}

fn check_handle_provenance(
    handle: &Handle,
    step_idx: usize,
    grounded: &GroundedTurn,
    state: &SessionState,
) -> Result<(), AstGuardError> {
    match handle {
        Handle::Date(h) if h == "@d0" => {
            if state.date_focus.is_some() {
                Ok(())
            } else {
                Err(AstGuardError::UnknownHandle { handle: h.clone() })
            }
        }
        Handle::Date(h) => check_value_handle(h, ValueKind::Date, grounded),
        Handle::Money(h) => check_value_handle(h, ValueKind::Money, grounded),
        Handle::Number(h) => check_value_handle(h, ValueKind::Number, grounded),
        Handle::Phone(h) => check_value_handle(h, ValueKind::Phone, grounded),
        Handle::Email(h) => check_value_handle(h, ValueKind::Email, grounded),
        Handle::Entity(h) => {
            if state
                .salience_ring
                .iter()
                .any(|e| e.handle == *h && e.deleted)
            {
                return Err(AstGuardError::DeletedEntity { handle: h.clone() });
            }
            if grounded
                .entities
                .iter()
                .any(|e| e.handle == *h && !e.deleted)
            {
                Ok(())
            } else {
                Err(AstGuardError::UnknownHandle { handle: h.clone() })
            }
        }
        Handle::Ambiguous(h) => {
            if grounded.ambiguous.iter().any(|a| a.handle == *h) {
                Ok(())
            } else {
                Err(AstGuardError::UnknownHandle { handle: h.clone() })
            }
        }
        Handle::Set(h) => {
            if state.working_set(h).is_some() {
                Ok(())
            } else {
                Err(AstGuardError::UnknownHandle { handle: h.clone() })
            }
        }
        Handle::Reply(h) => {
            if state.last_reply.as_ref().is_some_and(|r| !r.is_empty()) {
                Ok(())
            } else {
                Err(AstGuardError::UnknownHandle { handle: h.clone() })
            }
        }
        Handle::ChainRef(n) => {
            if *n > 0 && usize::from(*n) <= step_idx {
                Ok(())
            } else {
                Err(AstGuardError::UnknownHandle {
                    handle: format!("${n}"),
                })
            }
        }
    }
}

fn check_value_handle(
    handle: &str,
    kind: ValueKind,
    grounded: &GroundedTurn,
) -> Result<(), AstGuardError> {
    if grounded
        .values
        .iter()
        .any(|v| v.handle == handle && v.kind == kind)
    {
        Ok(())
    } else {
        Err(AstGuardError::UnknownHandle {
            handle: handle.to_owned(),
        })
    }
}

fn collect_handles(ir: &IntentIr, out: &mut BTreeSet<String>) {
    match ir {
        IntentIr::Do(calls) => {
            for call in calls {
                for val in call.slots.values() {
                    collect_slot_handles(val, out);
                }
            }
        }
        IntentIr::Find(q) => collect_query_handles(q, out),
        IntentIr::More { set } => {
            out.insert(set.as_str());
        }
        IntentIr::Calc(c) => match &c.source {
            CalcSource::Set(h) => {
                out.insert(h.as_str());
            }
            CalcSource::Find(q) => collect_query_handles(q, out),
        },
        IntentIr::Math(m) => {
            if let Ok(handles) = crate::math::handles_in_math_expr(&m.expr) {
                for h in handles {
                    out.insert(h);
                }
            }
        }
        IntentIr::Chat(c) => match &c.source {
            Some(ChatSource::Handle(h)) => {
                out.insert(h.as_str());
            }
            Some(ChatSource::Find(q)) => collect_query_handles(q, out),
            None => {}
        },
        IntentIr::Open(_) | IntentIr::Undo | IntentIr::Cancel => {}
    }
}

fn collect_query_handles(q: &QueryCall, out: &mut BTreeSet<String>) {
    if let Some(h) = &q.within {
        out.insert(h.as_str());
    }
    for h in &q.exclude {
        out.insert(h.as_str());
    }
    for val in q.filters.values() {
        collect_slot_handles(val, out);
    }
}

fn collect_slot_handles(val: &SlotValue, out: &mut BTreeSet<String>) {
    match val {
        SlotValue::Handle(h) => {
            out.insert(h.as_str());
        }
        SlotValue::HandleList(list) => {
            for h in list {
                out.insert(h.as_str());
            }
        }
        SlotValue::Find(q) => collect_query_handles(q, out),
        SlotValue::Enum(_) | SlotValue::Bool(_) | SlotValue::Text(_) | SlotValue::Json(_) => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedWrite {
    Complete {
        calls: Vec<ActCall>,
    },
    Incomplete {
        proposal: Box<Proposal>,
        chips: Vec<Chip>,
        question: String,
    },
}

#[must_use]
pub fn editor_route_for_op(op: &str, catalog: &CatalogManifest) -> Option<String> {
    let card = catalog.action(op)?;
    let kind = op.split('.').next().unwrap_or(op);
    Some(format!("@screen.{}.{kind}", card.app))
}

#[must_use]
pub fn build_proposal_fields(
    calls: &[ActCall],
    grounded: Option<&GroundedTurn>,
    state: &SessionState,
    catalog: &CatalogManifest,
) -> Vec<ProposalField> {
    let mut fields = Vec::new();
    for (step_idx, call) in calls.iter().enumerate() {
        let kind = call.op.split('.').next().unwrap_or(&call.op);
        let card = catalog.action(&call.op);
        let mut seen = BTreeSet::new();

        if let Some(card) = card {
            for fc in &card.fields {
                let bound = call.slots.get(&fc.name);
                if bound.is_none() && !fc.required {
                    continue;
                }
                seen.insert(fc.name.clone());
                let (display_value, missing, ambiguous, question, options) = match bound {
                    None => {
                        let opts = grounded.map_or_else(Vec::new, |g| {
                            slot_options(step_idx, kind, &fc.name, &fc.field_type, g)
                        });
                        (
                            String::new(),
                            true,
                            false,
                            slot_prompt(kind, &fc.name).to_owned(),
                            opts,
                        )
                    }
                    Some(SlotValue::Handle(Handle::Ambiguous(amb_handle))) => {
                        let (q, opts) = ambiguous_prompt_and_options(
                            step_idx, &fc.name, None, amb_handle, kind, grounded,
                        );
                        (String::new(), true, true, q, opts)
                    }
                    Some(SlotValue::HandleList(list))
                        if list.iter().any(|h| matches!(h, Handle::Ambiguous(_))) =>
                    {
                        let first_amb = list.iter().enumerate().find_map(|(i, h)| {
                            if let Handle::Ambiguous(ah) = h {
                                Some((i, ah.as_str()))
                            } else {
                                None
                            }
                        });
                        let (q, opts) = if let Some((idx, ah)) = first_amb {
                            ambiguous_prompt_and_options(
                                step_idx,
                                &fc.name,
                                Some(idx),
                                ah,
                                kind,
                                grounded,
                            )
                        } else {
                            (slot_prompt(kind, &fc.name).to_owned(), Vec::new())
                        };
                        (
                            display_slot_value(bound.unwrap(), state),
                            true,
                            true,
                            q,
                            opts,
                        )
                    }
                    Some(val) => (
                        display_slot_value(val, state),
                        false,
                        false,
                        String::new(),
                        Vec::new(),
                    ),
                };
                fields.push(ProposalField {
                    step_idx,
                    name: fc.name.clone(),
                    label: field_label(&fc.name).to_owned(),
                    display_value,
                    missing,
                    ambiguous,
                    question,
                    options,
                });
            }
        }

        for (key, val) in &call.slots {
            if seen.contains(key) {
                continue;
            }
            fields.push(ProposalField {
                step_idx,
                name: key.clone(),
                label: field_label(key).to_owned(),
                display_value: display_slot_value(val, state),
                missing: false,
                ambiguous: false,
                question: String::new(),
                options: Vec::new(),
            });
        }
    }
    fields
}

fn display_slot_value(val: &SlotValue, state: &SessionState) -> String {
    match val {
        SlotValue::Text(s) | SlotValue::Enum(s) => s.clone(),
        SlotValue::Bool(b) => if *b { "Yes" } else { "No" }.to_owned(),
        SlotValue::Handle(Handle::Entity(id)) => state
            .salience_ring
            .iter()
            .find(|e| e.entity_id == *id || e.handle == *id)
            .map_or_else(|| id.clone(), |e| e.title.clone()),
        SlotValue::Handle(h) => h.as_str(),
        SlotValue::HandleList(list) => list
            .iter()
            .map(|h| match h {
                Handle::Entity(id) => state
                    .salience_ring
                    .iter()
                    .find(|e| e.entity_id == *id || e.handle == *id)
                    .map_or_else(|| id.clone(), |e| e.title.clone()),
                other => other.as_str(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        SlotValue::Find(q) => format!("find({})", q.kind),
        SlotValue::Json(v) => v.to_string(),
    }
}

fn human_kind_label(kind: &str) -> &'static str {
    match kind {
        "task" => "Reminder",
        "list" | "task_list" => "List",
        "note" => "Note",
        "event" => "Event",
        "document" => "Document",
        "person" => "Person",
        "place" => "Place",
        "photo" => "Photo",
        "account" => "Account",
        "transaction" | "txn" => "Transaction",
        "category" => "Category",
        _ => "Item",
    }
}

fn ambiguous_candidates<'a>(
    amb_handle: &str,
    kind: &str,
    field_name: &str,
    grounded: Option<&'a GroundedTurn>,
) -> Option<(&'a str, Vec<&'a crate::state::EntityHandle>)> {
    let group = grounded.and_then(|g| g.ambiguous.iter().find(|a| a.handle == amb_handle))?;
    let cands = group
        .candidates
        .iter()
        .filter(|cand| !cand.deleted && reference_accepts(kind, field_name, &cand.kind))
        .collect();
    Some((group.surface.as_str(), cands))
}

fn ambiguous_prompt_and_options(
    step_idx: usize,
    field_name: &str,
    list_idx: Option<usize>,
    amb_handle: &str,
    kind: &str,
    grounded: Option<&GroundedTurn>,
) -> (String, Vec<ProposalOption>) {
    let slot_key = match list_idx {
        Some(idx) => format!("{step_idx}:{field_name}[{idx}]"),
        None => format!("{step_idx}:{field_name}"),
    };
    if let Some((surface, cands)) = ambiguous_candidates(amb_handle, kind, field_name, grounded) {
        let opts = cands
            .iter()
            .map(|cand| {
                let duplicate_title = cands
                    .iter()
                    .filter(|other| other.title.eq_ignore_ascii_case(&cand.title))
                    .count()
                    > 1;
                let mixed_kinds = cands.iter().any(|other| other.kind != cand.kind);
                let label = if (duplicate_title || mixed_kinds) && !cand.kind.is_empty() {
                    format!("{} ({})", cand.title, human_kind_label(&cand.kind))
                } else {
                    cand.title.clone()
                };
                ProposalOption {
                    id: match list_idx {
                        Some(idx) => {
                            format!("resolve_{step_idx}_{field_name}_{idx}_{}", cand.entity_id)
                        }
                        None => format!("resolve_{step_idx}_{field_name}_{}", cand.entity_id),
                    },
                    label,
                    value: format!("{slot_key}=entity:{}", cand.entity_id),
                }
            })
            .collect();
        (format!("Which {surface} did you mean?"), opts)
    } else {
        (slot_prompt(kind, field_name).to_owned(), Vec::new())
    }
}

fn normalize_all_caps_title(raw: &str) -> String {
    let trimmed = raw.trim();
    let has_upper = trimmed.chars().any(char::is_uppercase);
    let has_lower = trimmed.chars().any(char::is_lowercase);
    if !has_upper || has_lower || trimmed.len() < 4 || !trimmed.contains(' ') {
        return raw.to_owned();
    }
    trimmed
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => {
                    let mut s: String = first.to_uppercase().collect();
                    s.extend(chars.flat_map(char::to_lowercase));
                    s
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[must_use]
pub fn resolve_partial_ir(
    calls: &[ActCall],
    grounded: &GroundedTurn,
    state: &SessionState,
    catalog: &CatalogManifest,
) -> ResolvedWrite {
    let mut resolved_calls = Vec::with_capacity(calls.len());
    let mut missing_slots = Vec::new();
    let mut chips = Vec::new();
    let mut question_parts = Vec::new();

    for (step_idx, call) in calls.iter().enumerate() {
        let kind = call.op.split('.').next().unwrap_or(&call.op);
        let mut new_slots = BTreeMap::new();
        for (key, val) in &call.slots {
            match val {
                SlotValue::Handle(Handle::Ambiguous(amb_handle)) => {
                    if matches!(
                        key.as_str(),
                        "parent_id"
                            | "list_id"
                            | "calendar_id"
                            | "notebook_id"
                            | "folder_id"
                            | "album_id"
                    ) && let Some((_, cands)) =
                        ambiguous_candidates(amb_handle, kind, key, Some(grounded))
                        && cands.len() == 1
                    {
                        new_slots.insert(
                            key.clone(),
                            SlotValue::Handle(Handle::Entity(cands[0].entity_id.clone())),
                        );
                        continue;
                    }
                    missing_slots.push(format!("{step_idx}:{key}"));
                    let (q, opts) = ambiguous_prompt_and_options(
                        step_idx,
                        key,
                        None,
                        amb_handle,
                        kind,
                        Some(grounded),
                    );
                    if !question_parts.contains(&q) {
                        question_parts.push(q);
                    }
                    for opt in opts {
                        chips.push(Chip {
                            id: opt.id,
                            label: opt.label,
                            kind: ChipKind::ResolveSlot,
                            payload: opt.value,
                        });
                    }
                    new_slots.insert(key.clone(), val.clone());
                }
                SlotValue::Handle(h) => {
                    new_slots.insert(key.clone(), substitute_handle(h, grounded, state));
                }
                SlotValue::HandleList(list) => {
                    let mut bound = Vec::with_capacity(list.len());
                    for (index, h) in list.iter().enumerate() {
                        if let Handle::Ambiguous(amb_handle) = h {
                            let slot = format!("{step_idx}:{key}[{index}]");
                            missing_slots.push(slot);
                            let (q, opts) = ambiguous_prompt_and_options(
                                step_idx,
                                key,
                                Some(index),
                                amb_handle,
                                kind,
                                Some(grounded),
                            );
                            question_parts.push(q);
                            for opt in opts {
                                chips.push(Chip {
                                    id: opt.id,
                                    label: opt.label,
                                    kind: ChipKind::ResolveSlot,
                                    payload: opt.value,
                                });
                            }
                        }
                        bound.push(match substitute_handle(h, grounded, state) {
                            SlotValue::Handle(value) => value,
                            _ => h.clone(),
                        });
                    }
                    new_slots.insert(key.clone(), SlotValue::HandleList(bound));
                }
                SlotValue::Text(text) if key == "title" => {
                    new_slots.insert(key.clone(), SlotValue::Text(normalize_all_caps_title(text)));
                }
                other => {
                    new_slots.insert(key.clone(), other.clone());
                }
            }
        }

        if let Some(card) = catalog.action(&call.op) {
            for field in &card.fields {
                if field.required && !new_slots.contains_key(&field.name) {
                    let slot_key = format!("{step_idx}:{}", field.name);
                    if !missing_slots.contains(&slot_key) {
                        missing_slots.push(slot_key);
                        question_parts.push(slot_prompt(kind, &field.name).to_owned());
                        for opt in
                            slot_options(step_idx, kind, &field.name, &field.field_type, grounded)
                        {
                            chips.push(Chip {
                                id: opt.id,
                                label: opt.label,
                                kind: ChipKind::ResolveSlot,
                                payload: opt.value,
                            });
                        }
                    }
                }
            }
        }

        resolved_calls.push(ActCall {
            op: call.op.clone(),
            slots: new_slots,
        });
    }

    if missing_slots.is_empty() {
        ResolvedWrite::Complete {
            calls: resolved_calls,
        }
    } else {
        let proposal_id = format!("proposal_{}", state.turn_count + 1);
        let op = resolved_calls
            .first()
            .map_or_else(String::new, |c| c.op.clone());
        let destructive = resolved_calls
            .iter()
            .any(|c| catalog.action(&c.op).is_some_and(|a| a.destructive));
        let fields = build_proposal_fields(&resolved_calls, Some(grounded), state, catalog);
        let editor_route = editor_route_for_op(&op, catalog);
        let question = if question_parts.is_empty() {
            "A few details are needed to continue.".to_owned()
        } else {
            question_parts.join(" ")
        };
        ResolvedWrite::Incomplete {
            proposal: Box::new(Proposal {
                id: proposal_id,
                op,
                calls: resolved_calls,
                ready: false,
                destructive,
                fields,
                missing_slots,
                editor_route,
                summary_lines: Vec::new(),
                pre_images: BTreeMap::new(),
            }),
            chips,
            question,
        }
    }
}

pub(crate) fn substitute_handle(
    handle: &Handle,
    grounded: &GroundedTurn,
    state: &SessionState,
) -> SlotValue {
    match handle {
        Handle::Date(h) if h == "@d0" => {
            if let Some(focus) = &state.date_focus {
                SlotValue::Text(focus.clone())
            } else {
                SlotValue::Handle(handle.clone())
            }
        }
        Handle::Date(h)
        | Handle::Money(h)
        | Handle::Number(h)
        | Handle::Phone(h)
        | Handle::Email(h) => {
            if let Some(found) = grounded.values.iter().find(|v| v.handle == *h) {
                SlotValue::Text(found.normalized.clone())
            } else {
                SlotValue::Handle(handle.clone())
            }
        }
        Handle::Entity(h) => grounded
            .entities
            .iter()
            .find(|e| e.handle == *h && !e.deleted)
            .map_or_else(
                || SlotValue::Handle(handle.clone()),
                |e| SlotValue::Handle(Handle::Entity(e.entity_id.clone())),
            ),
        Handle::Reply(_) => {
            if let Some(reply) = &state.last_reply {
                SlotValue::Text(reply.clone())
            } else {
                SlotValue::Handle(handle.clone())
            }
        }
        _ => SlotValue::Handle(handle.clone()),
    }
}

#[must_use]
pub fn reference_accepts(kind: &str, field: &str, candidate: &str) -> bool {
    reference_accepts_op(kind, field, candidate)
}

pub(crate) fn reference_accepts_op(op: &str, field: &str, candidate: &str) -> bool {
    if candidate.is_empty() {
        return true;
    }
    let op_kind = op.split('.').next().unwrap_or(op);
    let expected = match (op_kind, field) {
        ("task", "parent_id") => return matches!(candidate, "task" | "list" | "task_list"),
        ("task", "next_id") => "task",
        ("category", "parent_id") => "category",
        ("transaction" | "txn", "other_id") => return matches!(candidate, "transaction" | "txn"),
        ("person", "from" | "into") => "person",
        ("place", "from" | "into") => "place",
        ("workout", "with") => "person",
        _ => match field {
            "account_id" | "from_account_id" | "to_account_id" => "account",
            "category_id" => "category",
            "person_id" | "people" | "target" | "guests" | "related_id" => "person",
            "place_id" => "place",
            "note_id" => "note",
            "photo_id" => "photo",
            "calendar_id" => "calendar",
            "list_id" => "list",
            "notebook_id" => "notebook",
            "folder_id" => "folder",
            "album_id" => "album",
            "parent_id" => match op_kind {
                "note" => "notebook",
                "document" => "folder",
                "event" => "calendar",
                _ => return true,
            },
            "id" if !matches!(op_kind, "entity" | "tag" | "flag") => match op_kind {
                k @ ("task" | "event" | "note" | "document" | "person" | "place" | "photo"
                | "album" | "account" | "transaction" | "txn" | "rule" | "workout") => k,
                _ => return true,
            },
            _ => return true,
        },
    };
    candidate == expected
        || matches!(
            (expected, candidate),
            ("transaction", "txn")
                | ("txn", "transaction")
                | ("list", "task_list")
                | ("task_list", "list")
        )
}

fn slot_options(
    step_idx: usize,
    kind: &str,
    field_name: &str,
    field_type: &FieldType,
    grounded: &GroundedTurn,
) -> Vec<ProposalOption> {
    let mut opts = Vec::new();
    match field_type {
        FieldType::Enum(values) => {
            for val in values.iter().take(4) {
                opts.push(ProposalOption {
                    id: format!("slot_{step_idx}_{field_name}_{val}"),
                    label: val.replace('_', " "),
                    value: format!("{step_idx}:{field_name}={val}"),
                });
            }
        }
        FieldType::EntityRef => {
            for ent in grounded
                .entities
                .iter()
                .filter(|e| !e.deleted && reference_accepts(kind, field_name, &e.kind))
                .take(3)
            {
                opts.push(ProposalOption {
                    id: format!("slot_{step_idx}_{field_name}_{}", ent.entity_id),
                    label: ent.title.clone(),
                    value: format!("{step_idx}:{field_name}=entity:{}", ent.entity_id),
                });
            }
        }
        FieldType::Money
        | FieldType::Date
        | FieldType::Number
        | FieldType::Phone
        | FieldType::Email
        | FieldType::ContactValue => {
            let mut offered = BTreeSet::new();
            for value in grounded
                .values
                .iter()
                .filter(|v| {
                    matches!(
                        (field_type, v.kind),
                        (FieldType::Money, ValueKind::Money)
                            | (FieldType::Date, ValueKind::Date)
                            | (FieldType::Number, ValueKind::Number)
                            | (FieldType::Phone | FieldType::ContactValue, ValueKind::Phone)
                            | (FieldType::Email | FieldType::ContactValue, ValueKind::Email)
                    )
                })
                .filter(|v| offered.insert(&v.normalized))
                .take(4)
            {
                opts.push(ProposalOption {
                    id: format!("slot_{step_idx}_{field_name}_{}", value.handle),
                    label: value.normalized.clone(),
                    value: format!("{step_idx}:{field_name}=value:{}", value.normalized),
                });
            }
        }
        FieldType::Bool => {
            for b in ["true", "false"] {
                opts.push(ProposalOption {
                    id: format!("slot_{step_idx}_{field_name}_{b}"),
                    label: if b == "true" { "Yes" } else { "No" }.to_owned(),
                    value: format!("{step_idx}:{field_name}={b}"),
                });
            }
        }
        _ => {}
    }
    opts
}

/// Parses an unescaped v0 composable Python-native IR call.
///
/// # Errors
/// Returns a diagnostic string when `unescaped_text` is not a valid v0 IR form.
pub fn parse_ir(unescaped_text: &str) -> Result<ParsedTurn, String> {
    let trimmed = unescaped_text.trim();
    if trimmed.is_empty() {
        return Err("empty IR output".to_owned());
    }
    let mut parser = Parser::new(trimmed);
    let ir = parser.parse_root()?;
    parser.skip_ws();
    if !parser.is_eof() {
        return Err(format!("trailing tokens in IR: {:?}", parser.rest()));
    }
    Ok(ParsedTurn {
        raw: trimmed.to_owned(),
        ir,
    })
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.input.len()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
    }

    fn eat_keyword(&mut self, kw: &str) -> bool {
        let rest = self.rest();
        if let Some(after) = rest.strip_prefix(kw) {
            let next = after.chars().next();
            if next == Some('(') || next.is_some_and(|c| c.is_ascii_whitespace()) {
                self.pos += kw.len();
                return true;
            }
        }
        false
    }

    fn expect_char(&mut self, expected: char) -> Result<(), String> {
        self.skip_ws();
        match self.peek() {
            Some(c) if c == expected => {
                self.pos += c.len_utf8();
                Ok(())
            }
            other => Err(format!(
                "expected '{expected}', found {other:?} near {:?}",
                self.rest()
            )),
        }
    }

    fn parse_root(&mut self) -> Result<IntentIr, String> {
        self.skip_ws();
        if self.eat_keyword("do") {
            return self.parse_do();
        }
        if self.eat_keyword("find") {
            return Ok(IntentIr::Find(self.parse_find(0)?));
        }
        if self.eat_keyword("more") {
            return self.parse_more();
        }
        if self.eat_keyword("calc") {
            return self.parse_calc();
        }
        if self.eat_keyword("math") {
            return self.parse_math();
        }
        if self.eat_keyword("chat") {
            return self.parse_chat();
        }
        if self.eat_keyword("open") {
            return self.parse_open();
        }
        if self.eat_keyword("undo") {
            self.expect_char('(')?;
            self.expect_char(')')?;
            return Ok(IntentIr::Undo);
        }
        if self.eat_keyword("cancel") {
            self.expect_char('(')?;
            self.expect_char(')')?;
            return Ok(IntentIr::Cancel);
        }
        Err(format!("unknown IR form: {:?}", self.rest()))
    }

    fn parse_do(&mut self) -> Result<IntentIr, String> {
        self.expect_char('(')?;
        let mut calls = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(')') {
                break;
            }
            let step_idx = calls.len();
            if step_idx >= 3 {
                return Err("do() chain exceeds maximum of 3 steps".to_owned());
            }
            let call = self.parse_act_call(step_idx)?;
            calls.push(call);
            self.skip_ws();
            if self.peek() == Some(',') {
                self.pos += 1;
            } else {
                break;
            }
        }
        self.expect_char(')')?;
        if calls.is_empty() {
            return Err("do() must contain at least one call".to_owned());
        }
        Ok(IntentIr::Do(calls))
    }

    fn parse_act_call(&mut self, step_idx: usize) -> Result<ActCall, String> {
        self.skip_ws();
        let op = self.parse_ident()?;
        self.expect_char('(')?;
        let slots = self.parse_slot_map(step_idx, true)?;
        self.expect_char(')')?;
        Ok(ActCall { op, slots })
    }

    fn parse_find(&mut self, depth: u8) -> Result<QueryCall, String> {
        if depth > 1 {
            return Err("nested find() is limited to depth 1".to_owned());
        }
        self.expect_char('(')?;
        self.skip_ws();
        let kind = self.parse_ident()?;
        self.skip_ws();
        let mut slots = if self.peek() == Some(',') {
            self.pos += 1;
            self.parse_slot_map(0, false)?
        } else {
            BTreeMap::new()
        };
        self.expect_char(')')?;

        let within = match slots.remove("within") {
            Some(SlotValue::Handle(h @ Handle::Set(_))) => Some(h),
            Some(other) => return Err(format!("within must be @s*, got {other:?}")),
            None => None,
        };
        let exclude = match slots.remove("exclude") {
            Some(SlotValue::Handle(h)) => vec![h],
            Some(SlotValue::HandleList(list)) => list,
            Some(other) => return Err(format!("exclude must be handle(s), got {other:?}")),
            None => Vec::new(),
        };
        let page = slots.remove("page").and_then(|v| match v {
            SlotValue::Enum(s) | SlotValue::Text(s) => s.parse::<u32>().ok(),
            _ => None,
        });

        Ok(QueryCall {
            kind,
            within,
            exclude,
            filters: slots,
            aggregate: None,
            page,
        })
    }

    fn parse_more(&mut self) -> Result<IntentIr, String> {
        self.expect_char('(')?;
        let handle = self.parse_handle(0)?;
        if !matches!(handle, Handle::Set(_)) {
            return Err(format!("more() requires @s*, got {handle:?}"));
        }
        self.expect_char(')')?;
        Ok(IntentIr::More { set: handle })
    }

    fn parse_calc(&mut self) -> Result<IntentIr, String> {
        self.expect_char('(')?;
        self.skip_ws();
        let source = if self.eat_keyword("find") {
            CalcSource::Find(self.parse_find(1)?)
        } else {
            let h = self.parse_handle(0)?;
            if !matches!(h, Handle::Set(_)) {
                return Err(format!("calc() source must be find(...) or @s*, got {h:?}"));
            }
            CalcSource::Set(h)
        };
        self.expect_char(',')?;
        let op_tok = self.parse_ident()?;
        let op = match op_tok.as_str() {
            "sum" => CalcOp::Sum,
            "avg" => CalcOp::Avg,
            "count" => CalcOp::Count,
            "max" => CalcOp::Max,
            "min" => CalcOp::Min,
            other => {
                return Err(format!(
                    "calc() op must be sum|avg|count|max|min, got {other}"
                ));
            }
        };
        self.skip_ws();
        let field = if self.peek() == Some(',') {
            self.pos += 1;
            Some(self.parse_ident()?)
        } else {
            None
        };
        self.expect_char(')')?;
        Ok(IntentIr::Calc(CalcCall { source, op, field }))
    }

    fn parse_math(&mut self) -> Result<IntentIr, String> {
        self.expect_char('(')?;
        let start = self.pos;
        let mut depth = 1usize;
        while let Some(c) = self.peek() {
            match c {
                '(' => {
                    depth += 1;
                    self.pos += 1;
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let expr = self.input[start..self.pos].trim().to_owned();
                        self.pos += 1;
                        crate::math::handles_in_math_expr(&expr)?;
                        return Ok(IntentIr::Math(MathCall { expr }));
                    }
                    self.pos += 1;
                }
                _ => self.pos += c.len_utf8(),
            }
        }
        Err("unclosed math() expression".to_owned())
    }

    fn parse_chat(&mut self) -> Result<IntentIr, String> {
        self.expect_char('(')?;
        self.skip_ws();
        if self.peek() == Some(')') {
            self.pos += 1;
            return Ok(IntentIr::Chat(ChatCall { source: None }));
        }
        let source = if self.eat_keyword("find") {
            ChatSource::Find(self.parse_find(1)?)
        } else {
            let h = self.parse_handle(0)?;
            if !matches!(h, Handle::Set(_) | Handle::Entity(_)) {
                return Err(format!(
                    "chat() source must be find(...), @s*, or @e*, got {h:?}"
                ));
            }
            ChatSource::Handle(h)
        };
        self.expect_char(')')?;
        Ok(IntentIr::Chat(ChatCall {
            source: Some(source),
        }))
    }

    fn parse_open(&mut self) -> Result<IntentIr, String> {
        self.expect_char('(')?;
        let id = self.parse_quoted_string()?;
        if id.is_empty() {
            return Err("open() requires a non-empty guide id".to_owned());
        }
        self.expect_char(')')?;
        Ok(IntentIr::Open(OpenCall { id }))
    }

    fn parse_slot_map(
        &mut self,
        step_idx: usize,
        allow_find: bool,
    ) -> Result<BTreeMap<String, SlotValue>, String> {
        let mut map = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(')') {
                break;
            }
            let key = self.parse_ident()?;
            self.expect_char('=')?;
            let val = self.parse_slot_value(step_idx, allow_find)?;
            if map.insert(key.clone(), val).is_some() {
                return Err(format!("duplicate slot {key}"));
            }
            self.skip_ws();
            if self.peek() == Some(',') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(map)
    }

    fn parse_slot_value(&mut self, step_idx: usize, allow_find: bool) -> Result<SlotValue, String> {
        self.skip_ws();
        if self.eat_keyword("find") {
            if !allow_find {
                return Err("nested find() is limited to depth 1".to_owned());
            }
            return Ok(SlotValue::Find(Box::new(self.parse_find(1)?)));
        }
        match self.peek() {
            Some('"') => Ok(SlotValue::Text(self.parse_quoted_string()?)),
            Some('[') => {
                self.pos += 1;
                let mut list = Vec::new();
                loop {
                    self.skip_ws();
                    if self.peek() == Some(']') {
                        break;
                    }
                    list.push(self.parse_handle(step_idx)?);
                    self.skip_ws();
                    if self.peek() == Some(',') {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                self.expect_char(']')?;
                Ok(SlotValue::HandleList(list))
            }
            Some('@' | '$') => Ok(SlotValue::Handle(self.parse_handle(step_idx)?)),
            Some(_) => {
                let tok = self.parse_ident()?;
                if tok == "true" {
                    Ok(SlotValue::Bool(true))
                } else if tok == "false" {
                    Ok(SlotValue::Bool(false))
                } else {
                    Ok(SlotValue::Enum(tok))
                }
            }
            None => Err("unexpected EOF while parsing slot value".to_owned()),
        }
    }

    fn parse_handle(&mut self, step_idx: usize) -> Result<Handle, String> {
        self.skip_ws();
        let start = self.pos;
        if self.peek() == Some('$') {
            self.pos += 1;
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let raw = &self.input[start..self.pos];
            let n: u8 = raw[1..]
                .parse()
                .map_err(|_| format!("invalid chain ref {raw}"))?;
            if n == 0 || usize::from(n) > step_idx {
                return Err(format!(
                    "chain ref {raw} is out of range for step {}",
                    step_idx + 1
                ));
            }
            return Ok(Handle::ChainRef(n));
        }

        if self.peek() != Some('@') {
            return Err(format!(
                "expected handle starting with @ or $, got {:?}",
                self.rest()
            ));
        }
        self.pos += 1;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '?') {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        let raw = self.input[start..self.pos].to_owned();
        classify_handle(&raw)
    }

    fn parse_quoted_string(&mut self) -> Result<String, String> {
        self.expect_char('"')?;
        let mut out = String::new();
        let mut escaped = false;
        while let Some(c) = self.peek() {
            self.pos += c.len_utf8();
            if escaped {
                match c {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    other => out.push(other),
                }
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                return Ok(out);
            } else {
                out.push(c);
            }
        }
        Err("unterminated quoted string".to_owned())
    }

    fn parse_ident(&mut self) -> Result<String, String> {
        self.skip_ws();
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/') {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("expected identifier near {:?}", self.rest()));
        }
        Ok(self.input[start..self.pos].to_owned())
    }
}

fn classify_handle(raw: &str) -> Result<Handle, String> {
    if raw == "@reply" {
        return Ok(Handle::Reply(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@d")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Date(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@em")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Email(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@e")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Entity(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@m")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Money(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@n")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Number(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@p")
        && !rest.is_empty()
        && rest != "0"
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Phone(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@?")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Ambiguous(raw.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix("@s")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(Handle::Set(raw.to_owned()));
    }
    Err(format!("unrecognized handle {raw}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ground::{AmbiguousGroup, ExtractedValue, ValueKind};
    use crate::manifest::compiled_manifest;
    use crate::state::EntityHandle;

    #[test]
    fn parses_composable_python_native_ir_forms() {
        let act = parse_ir(
            r#"do(touch.log(kind=in_person, people=[@e1, @e2], starts=@d1), tag.add(id=$1, tag="coffee"))"#,
        )
        .expect("do");
        let IntentIr::Do(calls) = &act.ir else {
            panic!("expected do");
        };
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0].slots.get("people"),
            Some(&SlotValue::HandleList(vec![
                Handle::Entity("@e1".to_owned()),
                Handle::Entity("@e2".to_owned()),
            ]))
        );
        assert_eq!(
            calls[1].slots.get("id"),
            Some(&SlotValue::Handle(Handle::ChainRef(1)))
        );

        let bulk = parse_ir("do(task.edit(id=find(task, status=open, due_before=@d1), due=@d2))")
            .expect("bulk");
        let IntentIr::Do(bcalls) = bulk.ir else {
            panic!("expected do");
        };
        assert!(matches!(
            bcalls[0].slots.get("id"),
            Some(SlotValue::Find(_))
        ));

        let q = parse_ir(r#"find(task, status=open, within=@s1, exclude=@e2, tag="work")"#)
            .expect("find");
        let IntentIr::Find(qc) = q.ir else {
            panic!("expected find");
        };
        assert_eq!(qc.within, Some(Handle::Set("@s1".to_owned())));
        assert_eq!(qc.exclude, vec![Handle::Entity("@e2".to_owned())]);

        let more = parse_ir("more(@s1)").expect("more");
        assert_eq!(
            more.ir,
            IntentIr::More {
                set: Handle::Set("@s1".to_owned())
            }
        );

        let calc = parse_ir(r#"calc(find(transaction, category="coffee", date=@d1), sum, amount)"#)
            .expect("calc");
        let IntentIr::Calc(cc) = calc.ir else {
            panic!("expected calc");
        };
        assert_eq!(cc.op, CalcOp::Sum);
        assert_eq!(cc.field.as_deref(), Some("amount"));
        assert!(matches!(cc.source, CalcSource::Find(_)));

        let open = parse_ir(r#"open("locker.wall")"#).expect("open");
        assert_eq!(
            open.ir,
            IntentIr::Open(OpenCall {
                id: "locker.wall".to_owned()
            })
        );

        let chat_find = parse_ir("chat(find(note, updated=@d1))").expect("chat find");
        assert!(matches!(
            chat_find.ir,
            IntentIr::Chat(ChatCall {
                source: Some(ChatSource::Find(_))
            })
        ));
        assert_eq!(
            parse_ir("chat()").unwrap().ir,
            IntentIr::Chat(ChatCall { source: None })
        );
        assert_eq!(parse_ir("undo()").unwrap().ir, IntentIr::Undo);
        assert_eq!(parse_ir("cancel()").unwrap().ir, IntentIr::Cancel);
    }

    #[test]
    fn rejects_retired_sigils_and_depth_two_find() {
        for bad in [
            "do(task.edit(id=@p0))",
            "do(task.edit(id=@u0))",
            "find(task, due=@d_focus)",
            "do(transaction.add(amount_minor=@m_prev1))",
            "do(note.create(body=@reply1))",
            "find(task, within=find(task))",
        ] {
            assert!(parse_ir(bad).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn ast_guard_blocks_self_edge_duplicate_numeric_and_locker() {
        let self_edge = parse_ir("do(edge.add(from=@e1, to=@e1))").expect("parse");
        assert!(matches!(
            AstGuard::check(&self_edge.ir),
            Err(AstGuardError::SelfTransfer { .. })
        ));

        let dup_num = parse_ir("do(vehicle.service(cost=@n1, mileage=@n1))").expect("parse");
        assert!(matches!(
            AstGuard::check(&dup_num.ir),
            Err(AstGuardError::DuplicateNumericHandle { .. })
        ));

        let locker_read = parse_ir("find(locker_item)").expect("parse");
        assert!(matches!(
            AstGuard::check(&locker_read.ir),
            Err(AstGuardError::LockerBoundary { .. })
        ));

        let locker_write = parse_ir(r#"do(locker.add(title="Gmail"))"#).expect("parse");
        assert!(matches!(
            AstGuard::check(&locker_write.ir),
            Err(AstGuardError::LockerBoundary { .. })
        ));
    }

    #[test]
    fn partial_resolver_substitutes_values_and_emits_incomplete_proposal_with_human_prompts() {
        let grounded = GroundedTurn {
            user_text: "Had coffee with Alex".to_owned(),
            values: vec![ExtractedValue {
                handle: "@d1".to_owned(),
                kind: ValueKind::Date,
                raw: "today".to_owned(),
                normalized: "2026-12-01".to_owned(),
                from_prior_reply: false,
                from_ocr: false,
            }],
            ambiguous: vec![AmbiguousGroup {
                handle: "@?1".to_owned(),
                surface: "alex".to_owned(),
                candidates: vec![
                    EntityHandle {
                        handle: "@e1".to_owned(),
                        kind: "person".to_owned(),
                        entity_id: "p1".to_owned(),
                        title: "Alex Chen".to_owned(),
                        exact: false,
                        last_committed: false,
                        deleted: false,
                    },
                    EntityHandle {
                        handle: "@e2".to_owned(),
                        kind: "person".to_owned(),
                        entity_id: "p2".to_owned(),
                        title: "Alex Rivera".to_owned(),
                        exact: false,
                        last_committed: false,
                        deleted: false,
                    },
                ],
            }],
            ..GroundedTurn::default()
        };
        let parsed =
            parse_ir("do(touch.log(kind=in_person, people=@?1, starts=@d1))").expect("parse");
        let IntentIr::Do(calls) = parsed.ir else {
            panic!("expected do");
        };
        let resolved = resolve_partial_ir(
            &calls,
            &grounded,
            &SessionState::default(),
            compiled_manifest(),
        );
        let ResolvedWrite::Incomplete {
            proposal, chips, ..
        } = resolved
        else {
            panic!("expected incomplete proposal");
        };
        assert!(!proposal.ready);
        assert_eq!(proposal.missing_slots, vec!["0:people"]);
        assert_eq!(chips.len(), 2);
        assert_eq!(
            proposal.calls[0].slots.get("starts"),
            Some(&SlotValue::Text("2026-12-01".to_owned()))
        );
    }

    #[test]
    fn account_choices_never_offer_other_record_types_or_deleted_accounts() {
        let entity = |handle: &str, kind: &str, deleted| EntityHandle {
            handle: handle.into(),
            kind: kind.into(),
            entity_id: handle.into(),
            title: format!("{kind} {handle}"),
            exact: true,
            last_committed: false,
            deleted,
        };
        let grounded = GroundedTurn {
            entities: vec![
                entity("@e1", "task", false),
                entity("@e2", "account", false),
                entity("@e3", "document", false),
                entity("@e4", "account", true),
            ],
            ..GroundedTurn::default()
        };
        let fields = build_proposal_fields(
            &[ActCall {
                op: "transaction.add".into(),
                slots: BTreeMap::new(),
            }],
            Some(&grounded),
            &SessionState::default(),
            compiled_manifest(),
        );
        let account = fields
            .iter()
            .find(|f| f.name == "account_id")
            .expect("account field");
        assert_eq!(account.options.len(), 1);
        assert_eq!(account.options[0].label, "account @e2");
        assert!(reference_accepts("transaction", "category_id", "category"));
        assert!(!reference_accepts("transaction", "category_id", "document"));
        assert!(reference_accepts("task", "parent_id", "list"));
        assert!(!reference_accepts("task", "parent_id", "account"));
    }

    #[test]
    fn beam_selection_preserves_chat_and_ignores_non_exact_entity_distractors() {
        let grounded_distractor = GroundedTurn {
            entities: vec![EntityHandle {
                handle: "@e1".into(),
                kind: "note".into(),
                entity_id: "n1".into(),
                title: "Weekend ideas".into(),
                exact: false,
                last_committed: false,
                deleted: false,
            }],
            ..GroundedTurn::default()
        };
        let chat_cands = vec![
            (parse_ir("chat()").unwrap(), 0.55),
            (
                parse_ir("do(note.edit(id=@e1, title=\"Hi there\"))").unwrap(),
                0.44,
            ),
        ];
        assert_eq!(
            AstGuard::pick_best_beam(&chat_cands, &grounded_distractor),
            Some(0)
        );

        let create_cands = vec![
            (
                parse_ir("do(note.create(title=\"New note\"))").unwrap(),
                0.60,
            ),
            (
                parse_ir("do(note.edit(id=@e1, title=\"New note\"))").unwrap(),
                0.39,
            ),
        ];
        assert_eq!(
            AstGuard::pick_best_beam(&create_cands, &grounded_distractor),
            Some(0)
        );

        let grounded_money = GroundedTurn {
            values: vec![ExtractedValue {
                handle: "@m1".into(),
                kind: ValueKind::Money,
                raw: "$12".into(),
                normalized: "12.00 USD".into(),
                from_prior_reply: false,
                from_ocr: false,
            }],
            ..GroundedTurn::default()
        };
        let upgrade_cands = vec![
            (
                parse_ir("do(transaction.add(title=\"Lunch\"))").unwrap(),
                0.55,
            ),
            (
                parse_ir("do(transaction.add(title=\"Lunch\", amount_minor=@m1))").unwrap(),
                0.40,
            ),
        ];
        assert_eq!(
            AstGuard::pick_best_beam(&upgrade_cands, &grounded_money),
            Some(1)
        );

        let low_prob_alt = vec![
            (
                parse_ir("do(transaction.add(title=\"Lunch\"))").unwrap(),
                0.60,
            ),
            (
                parse_ir("do(transaction.add(title=\"Lunch\", amount_minor=@m1))").unwrap(),
                0.20,
            ),
        ];
        assert_eq!(
            AstGuard::pick_best_beam(&low_prob_alt, &grounded_money),
            Some(0)
        );
    }

    #[test]
    fn catalog_cleanups_and_subjectless_reminder_parks_incomplete_proposal() {
        let cat = compiled_manifest();
        let archived = cat.action("flag.set/archived").expect("flag.set/archived");
        assert!(
            archived.fields.iter().all(|f| f.name != "flag"),
            "fixed flag field should be omitted from catalog: {:?}",
            archived.fields
        );
        let task_add = cat.action("task.add").expect("task.add");
        assert!(task_add.fields.iter().all(|f| f.name != "reminders"));
        let prio = task_add
            .fields
            .iter()
            .find(|f| f.name == "priority")
            .expect("priority field");
        assert!(matches!(&prio.field_type, FieldType::Enum(vals) if vals.contains(&"high".into())));
        let account_add = cat.action("account.add").expect("account.add");
        let acc_type = account_add
            .fields
            .iter()
            .find(|f| f.name == "type")
            .expect("type field");
        assert!(
            matches!(&acc_type.field_type, FieldType::Enum(vals) if vals.contains(&"cash".into()))
        );

        let grounded = GroundedTurn {
            values: vec![ExtractedValue {
                handle: "@d1".into(),
                kind: ValueKind::Date,
                raw: "tomorrow".into(),
                normalized: "2026-12-12".into(),
                from_prior_reply: false,
                from_ocr: false,
            }],
            ..GroundedTurn::default()
        };
        let parsed = parse_ir("do(task.add(due=@d1))").unwrap();
        let IntentIr::Do(calls) = parsed.ir else {
            panic!("expected do");
        };
        let ResolvedWrite::Incomplete { proposal, .. } =
            resolve_partial_ir(&calls, &grounded, &SessionState::default(), cat)
        else {
            panic!("expected incomplete proposal for subject-less reminder");
        };
        assert!(!proposal.ready);
        assert_eq!(proposal.missing_slots, vec!["0:title"]);
        assert_eq!(
            proposal.calls[0].slots.get("due"),
            Some(&SlotValue::Text("2026-12-12".to_owned()))
        );
    }
}
