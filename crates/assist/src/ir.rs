use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ground::GroundedTurn;
use crate::manifest::{CatalogManifest, FieldType};
use crate::result::{Chip, ChipKind};
use crate::state::{PendingDraft, SessionState};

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
    Proposal(String),
    Undo(String),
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
            | Self::Proposal(s)
            | Self::Undo(s)
            | Self::Reply(s) => s.clone(),
            Self::ChainRef(n) => format!("${n}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotValue {
    Handle(Handle),
    HandleList(Vec<Handle>),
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideCall {
    pub id: String,
    pub route: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatCall {
    pub context: Option<Handle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntentIr {
    Act(Vec<ActCall>),
    Query(QueryCall),
    Guide(GuideCall),
    Chat(ChatCall),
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
}

pub struct AstGuard;

impl AstGuard {
    /// Checks an [`IntentIr`] for structural invariants.
    ///
    /// # Errors
    /// Returns [`AstGuardError`] if a self-edge or duplicate numeric handle reuse is detected.
    pub fn check(ir: &IntentIr) -> Result<(), AstGuardError> {
        let IntentIr::Act(calls) = ir else {
            return Ok(());
        };
        for call in calls {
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
                if let SlotValue::Handle(handle @ (Handle::Money(_) | Handle::Number(_))) = value
                    && !seen_numeric.insert(handle.clone())
                {
                    return Err(AstGuardError::DuplicateNumericHandle {
                        handle: format!("{handle:?}"),
                    });
                }
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn score_candidate(ir: &IntentIr, grounded: &GroundedTurn) -> f32 {
        let mut live = BTreeSet::new();
        for v in &grounded.values {
            live.insert(v.handle.clone());
        }
        for e in grounded.entities.iter().filter(|e| !e.deleted) {
            live.insert(e.handle.clone());
        }
        for a in &grounded.ambiguous {
            live.insert(a.handle.clone());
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
        let mut best: Option<(usize, f32)> = None;
        for (idx, (parsed, prob)) in candidates.iter().enumerate() {
            if Self::check(&parsed.ir).is_err() {
                continue;
            }
            let coverage = Self::score_candidate(&parsed.ir, grounded);
            let combined = 0.65 * coverage + 0.35 * prob.clamp(0.0, 1.0);
            if best.is_none_or(|(_, best_score)| combined > best_score) {
                best = Some((idx, combined));
            }
        }
        best.map(|(idx, _)| idx)
    }
}

fn collect_handles(ir: &IntentIr, out: &mut BTreeSet<String>) {
    match ir {
        IntentIr::Act(calls) => {
            for call in calls {
                for val in call.slots.values() {
                    collect_slot_handles(val, out);
                }
            }
        }
        IntentIr::Query(q) => {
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
        IntentIr::Chat(c) => {
            if let Some(h) = &c.context {
                out.insert(h.as_str());
            }
        }
        IntentIr::Guide(_) => {}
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
        SlotValue::Enum(_) | SlotValue::Bool(_) | SlotValue::Text(_) | SlotValue::Json(_) => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedWrite {
    Complete {
        calls: Vec<ActCall>,
    },
    Draft {
        draft: PendingDraft,
        chips: Vec<Chip>,
        question: String,
    },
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
        let mut new_slots = BTreeMap::new();
        for (key, val) in &call.slots {
            match val {
                SlotValue::Handle(Handle::Ambiguous(amb_handle)) => {
                    missing_slots.push(format!("{step_idx}:{key}"));
                    if let Some(group) = grounded.ambiguous.iter().find(|g| g.handle == *amb_handle)
                    {
                        question_parts.push(format!("Which {} did you mean?", group.surface));
                        for cand in &group.candidates {
                            chips.push(Chip {
                                id: format!("resolve_{step_idx}_{key}_{}", cand.entity_id),
                                label: cand.title.clone(),
                                kind: ChipKind::ResolveSlot,
                                payload: format!("{step_idx}:{key}=entity:{}", cand.entity_id),
                            });
                        }
                    } else {
                        question_parts.push(format!("Please clarify {key}."));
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
                            missing_slots.push(slot.clone());
                            if let Some(group) =
                                grounded.ambiguous.iter().find(|g| g.handle == *amb_handle)
                            {
                                question_parts
                                    .push(format!("Which {} did you mean?", group.surface));
                                for cand in &group.candidates {
                                    chips.push(Chip {
                                        id: format!(
                                            "resolve_{step_idx}_{key}_{index}_{}",
                                            cand.entity_id
                                        ),
                                        label: cand.title.clone(),
                                        kind: ChipKind::ResolveSlot,
                                        payload: format!("{slot}=entity:{}", cand.entity_id),
                                    });
                                }
                            }
                        }
                        bound.push(match substitute_handle(h, grounded, state) {
                            SlotValue::Handle(value) => value,
                            _ => h.clone(),
                        });
                    }
                    new_slots.insert(key.clone(), SlotValue::HandleList(bound));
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
                        question_parts.push(format!("What should {} be?", field.name));
                        append_slot_chips(
                            step_idx,
                            &field.name,
                            &field.field_type,
                            grounded,
                            &mut chips,
                        );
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
        let draft_id = format!("draft_{}", state.turn_count + 1);
        let question = if question_parts.is_empty() {
            "A few details are needed to continue.".to_owned()
        } else {
            question_parts.join(" ")
        };
        ResolvedWrite::Draft {
            draft: PendingDraft {
                draft_id,
                calls: resolved_calls,
                missing_slots,
            },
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
        Handle::Date(h) if h == "@d_focus" => {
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

fn append_slot_chips(
    step_idx: usize,
    field_name: &str,
    field_type: &FieldType,
    grounded: &GroundedTurn,
    chips: &mut Vec<Chip>,
) {
    match field_type {
        FieldType::Enum(values) => {
            for val in values.iter().take(4) {
                chips.push(Chip {
                    id: format!("slot_{step_idx}_{field_name}_{val}"),
                    label: val.replace('_', " "),
                    kind: ChipKind::ResolveSlot,
                    payload: format!("{step_idx}:{field_name}={val}"),
                });
            }
        }
        FieldType::EntityRef => {
            for ent in grounded.entities.iter().filter(|e| !e.deleted).take(3) {
                chips.push(Chip {
                    id: format!("slot_{step_idx}_{field_name}_{}", ent.entity_id),
                    label: ent.title.clone(),
                    kind: ChipKind::ResolveSlot,
                    payload: format!("{step_idx}:{field_name}=entity:{}", ent.entity_id),
                });
            }
        }
        FieldType::Money
        | FieldType::Date
        | FieldType::Number
        | FieldType::Phone
        | FieldType::Email
        | FieldType::ContactValue => {
            use crate::ground::ValueKind;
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
                chips.push(Chip {
                    id: format!("slot_{step_idx}_{field_name}_{}", value.handle),
                    label: value.normalized.clone(),
                    kind: ChipKind::ResolveSlot,
                    payload: format!("{step_idx}:{field_name}=value:{}", value.normalized),
                });
            }
        }
        FieldType::Bool => {
            for b in ["true", "false"] {
                chips.push(Chip {
                    id: format!("slot_{step_idx}_{field_name}_{b}"),
                    label: if b == "true" { "Yes" } else { "No" }.to_owned(),
                    kind: ChipKind::ResolveSlot,
                    payload: format!("{step_idx}:{field_name}={b}"),
                });
            }
        }
        _ => {}
    }
}

/// Parses an unescaped v0 IR line (`act`, `query`, `guide`, `chat`).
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

    fn eat_str(&mut self, lit: &str) -> bool {
        if self.rest().starts_with(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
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
        if self.eat_str("act") && self.next_is_boundary_or('[') {
            return self.parse_act();
        }
        if self.eat_str("query") && self.next_is_boundary_or('[') {
            return self.parse_query();
        }
        if self.eat_str("guide") && self.next_is_ws() {
            return self.parse_guide();
        }
        if self.eat_str("chat") && (self.is_eof() || self.peek() == Some('(') || self.next_is_ws())
        {
            return self.parse_chat();
        }
        Err(format!("unknown IR form: {:?}", self.rest()))
    }

    fn next_is_ws(&self) -> bool {
        self.peek().is_some_and(|c| c.is_ascii_whitespace())
    }

    fn next_is_boundary_or(&self, ch: char) -> bool {
        self.peek()
            .is_some_and(|c| c == ch || c.is_ascii_whitespace())
    }

    fn parse_act(&mut self) -> Result<IntentIr, String> {
        self.expect_char('[')?;
        let mut calls = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(']') {
                break;
            }
            let step_idx = calls.len();
            if step_idx >= 3 {
                return Err("act chain exceeds maximum of 3 steps".to_owned());
            }
            let call = self.parse_call(step_idx)?;
            calls.push(call);
            self.skip_ws();
            if self.peek() == Some(';') {
                self.pos += 1;
            } else {
                break;
            }
        }
        self.expect_char(']')?;
        if calls.is_empty() {
            return Err("act block must contain at least one call".to_owned());
        }
        Ok(IntentIr::Act(calls))
    }

    fn parse_call(&mut self, step_idx: usize) -> Result<ActCall, String> {
        self.skip_ws();
        let op = self.parse_ident()?;
        self.expect_char('(')?;
        let slots = self.parse_slot_map(step_idx)?;
        self.expect_char(')')?;
        Ok(ActCall { op, slots })
    }

    fn parse_query(&mut self) -> Result<IntentIr, String> {
        self.expect_char('[')?;
        self.skip_ws();
        let op = self.parse_ident()?;
        self.expect_char('(')?;
        let mut slots = self.parse_slot_map(0)?;
        self.expect_char(')')?;
        self.expect_char(']')?;

        if op == "page" {
            let within = match slots.remove("set") {
                Some(SlotValue::Handle(h @ Handle::Set(_))) => Some(h),
                other => return Err(format!("page requires set=@s*, got {other:?}")),
            };
            let page = slots.get("limit").and_then(|v| match v {
                SlotValue::Enum(s) | SlotValue::Text(s) => s.parse::<u32>().ok(),
                _ => None,
            });
            return Ok(IntentIr::Query(QueryCall {
                kind: "page".to_owned(),
                within,
                exclude: Vec::new(),
                filters: slots,
                aggregate: None,
                page,
            }));
        }

        if op == "aggregate" {
            let within = match slots.remove("set") {
                Some(SlotValue::Handle(h @ Handle::Set(_))) => Some(h),
                other => return Err(format!("aggregate requires set=@s*, got {other:?}")),
            };
            let aggregate = match slots.remove("op") {
                Some(SlotValue::Enum(s) | SlotValue::Text(s)) => Some(s),
                other => {
                    return Err(format!(
                        "aggregate requires op=sum|count|avg, got {other:?}"
                    ));
                }
            };
            return Ok(IntentIr::Query(QueryCall {
                kind: "aggregate".to_owned(),
                within,
                exclude: Vec::new(),
                filters: slots,
                aggregate,
                page: None,
            }));
        }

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

        Ok(IntentIr::Query(QueryCall {
            kind: op,
            within,
            exclude,
            filters: slots,
            aggregate: None,
            page,
        }))
    }

    fn parse_guide(&mut self) -> Result<IntentIr, String> {
        self.skip_ws();
        let id = self.parse_ident()?;
        self.skip_ws();
        if !self.eat_str("route=") {
            return Err(format!("guide missing route= near {:?}", self.rest()));
        }
        let route = self.parse_route()?;
        if !route.starts_with("@screen.") {
            return Err(format!("guide route must start with @screen., got {route}"));
        }
        Ok(IntentIr::Guide(GuideCall { id, route }))
    }

    fn parse_chat(&mut self) -> Result<IntentIr, String> {
        self.skip_ws();
        if self.peek() != Some('(') {
            return Ok(IntentIr::Chat(ChatCall { context: None }));
        }
        self.expect_char('(')?;
        self.skip_ws();
        if !self.eat_str("context=") {
            return Err(format!("chat() expects context=, got {:?}", self.rest()));
        }
        let handle = self.parse_handle(0)?;
        if !matches!(handle, Handle::Set(_) | Handle::Entity(_)) {
            return Err(format!("chat context must be @s* or @e*, got {handle:?}"));
        }
        self.expect_char(')')?;
        Ok(IntentIr::Chat(ChatCall {
            context: Some(handle),
        }))
    }

    fn parse_slot_map(&mut self, step_idx: usize) -> Result<BTreeMap<String, SlotValue>, String> {
        let mut map = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(')') {
                break;
            }
            let key = self.parse_ident()?;
            self.expect_char('=')?;
            let val = self.parse_slot_value(step_idx)?;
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

    fn parse_slot_value(&mut self, step_idx: usize) -> Result<SlotValue, String> {
        self.skip_ws();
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

    fn parse_route(&mut self) -> Result<String, String> {
        self.skip_ws();
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '-') {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("expected route near {:?}", self.rest()));
        }
        Ok(self.input[start..self.pos].to_owned())
    }
}

fn classify_handle(raw: &str) -> Result<Handle, String> {
    if raw == "@p0" {
        return Ok(Handle::Proposal(raw.to_owned()));
    }
    if raw == "@u0" {
        return Ok(Handle::Undo(raw.to_owned()));
    }
    if raw == "@reply1" {
        return Ok(Handle::Reply(raw.to_owned()));
    }
    if raw == "@d_focus" || (raw.starts_with("@d") && raw.len() > 2) {
        return Ok(Handle::Date(raw.to_owned()));
    }
    if raw.starts_with("@m_prev") || (raw.starts_with("@m") && raw.len() > 2) {
        return Ok(Handle::Money(raw.to_owned()));
    }
    if raw.starts_with("@em") && raw.len() > 3 {
        return Ok(Handle::Email(raw.to_owned()));
    }
    if raw.starts_with("@e") && raw.len() > 2 {
        return Ok(Handle::Entity(raw.to_owned()));
    }
    if raw.starts_with("@n") && raw.len() > 2 {
        return Ok(Handle::Number(raw.to_owned()));
    }
    if raw.starts_with("@p") && raw.len() > 2 {
        return Ok(Handle::Phone(raw.to_owned()));
    }
    if raw.starts_with("@?") && raw.len() > 2 {
        return Ok(Handle::Ambiguous(raw.to_owned()));
    }
    if raw.starts_with("@s") && raw.len() > 2 {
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
    fn parses_all_four_ir_forms_and_handle_lists() {
        let act = parse_ir(
            r#"act [touch.log(kind=in_person, people=[@e1, @e2], starts=@d1); tag.add(id=$1, tag="coffee")]"#,
        )
        .expect("act");
        let IntentIr::Act(calls) = &act.ir else {
            panic!("expected act");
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

        let q = parse_ir("query [task(status=open, within=@s1, exclude=@e2)]").expect("query");
        let IntentIr::Query(qc) = q.ir else {
            panic!("expected query");
        };
        assert_eq!(qc.within, Some(Handle::Set("@s1".to_owned())));
        assert_eq!(qc.exclude, vec![Handle::Entity("@e2".to_owned())]);

        let agg = parse_ir("query [aggregate(set=@s1, op=sum, field=amount)]").expect("agg");
        let IntentIr::Query(ac) = agg.ir else {
            panic!("expected query");
        };
        assert_eq!(ac.kind, "aggregate");
        assert_eq!(ac.aggregate.as_deref(), Some("sum"));

        let g = parse_ir("guide locker.wall route=@screen.locker").expect("guide");
        assert!(matches!(g.ir, IntentIr::Guide(_)));

        let c = parse_ir("chat(context=@s1)").expect("chat");
        assert_eq!(
            c.ir,
            IntentIr::Chat(ChatCall {
                context: Some(Handle::Set("@s1".to_owned()))
            })
        );
    }

    #[test]
    fn ast_guard_blocks_self_edge_and_duplicate_numeric_handle() {
        let self_edge = parse_ir("act [edge.add(from=@e1, to=@e1)]").expect("parse");
        assert!(matches!(
            AstGuard::check(&self_edge.ir),
            Err(AstGuardError::SelfTransfer { .. })
        ));

        let dup_num = parse_ir("act [vehicle.service(cost=@n1, mileage=@n1)]").expect("parse");
        assert!(matches!(
            AstGuard::check(&dup_num.ir),
            Err(AstGuardError::DuplicateNumericHandle { .. })
        ));
    }

    #[test]
    fn partial_resolver_substitutes_values_and_emits_draft_for_ambiguous_or_missing() {
        let grounded = GroundedTurn {
            user_text: "Had coffee with Alex".to_owned(),
            values: vec![ExtractedValue {
                handle: "@d1".to_owned(),
                kind: ValueKind::Date,
                raw: "today".to_owned(),
                normalized: "2026-12-01".to_owned(),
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
            parse_ir("act [touch.log(kind=in_person, people=@?1, starts=@d1)]").expect("parse");
        let IntentIr::Act(calls) = parsed.ir else {
            panic!("expected act");
        };
        let resolved = resolve_partial_ir(
            &calls,
            &grounded,
            &SessionState::default(),
            compiled_manifest(),
        );
        let ResolvedWrite::Draft { draft, chips, .. } = resolved else {
            panic!("expected draft");
        };
        assert_eq!(draft.missing_slots, vec!["0:people"]);
        assert_eq!(chips.len(), 2);
        assert_eq!(
            draft.calls[0].slots.get("starts"),
            Some(&SlotValue::Text("2026-12-01".to_owned()))
        );
    }
}
