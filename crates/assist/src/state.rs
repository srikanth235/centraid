use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::escape::vault_text;
use crate::exec::ActCall;

pub const SALIENCE_RING_CAP: usize = 8;
pub const WORKING_SET_ID_CAP: usize = 1_000;
pub const WORKING_SET_RING_CAP: usize = 3;
pub const OCR_RETENTION_TURNS: u32 = 2;
pub const MAX_CHECKPOINT_BYTES: usize = 1_024;

/// Qwen3.5's pinned generation prompt with `enable_thinking = false`.
pub const ASSISTANT_START: &str = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";

#[must_use]
pub fn static_system_prefix() -> &'static str {
    crate::prompt::render_static_prefix()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityHandle {
    pub handle: String,
    pub kind: String,
    pub entity_id: String,
    pub title: String,
    pub exact: bool,
    pub last_committed: bool,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingSet {
    pub handle: String,
    pub kind: String,
    pub predicate: String,
    pub sort: String,
    pub total_count: u64,
    pub cursor: Option<String>,
    pub entity_ids: Vec<[u8; 16]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalOption {
    pub id: String,
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalField {
    pub step_idx: usize,
    pub name: String,
    pub label: String,
    pub display_value: String,
    pub missing: bool,
    pub ambiguous: bool,
    pub question: String,
    pub options: Vec<ProposalOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub op: String,
    pub calls: Vec<ActCall>,
    pub ready: bool,
    pub destructive: bool,
    pub fields: Vec<ProposalField>,
    pub missing_slots: Vec<String>,
    pub editor_route: Option<String>,
    pub summary_lines: Vec<String>,
    pub pre_images: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentTurn {
    pub user: String,
    pub assistant: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetainedOcr {
    pub turn_index: u32,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastQuery {
    pub kind: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub filters: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aggregate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agg_field: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnTrace {
    pub grounded_values: Vec<String>,
    pub grounded_entities: Vec<String>,
    pub focus_entity: Option<String>,
    pub raw_primary_ir: Option<String>,
    pub primary_prob_bps: Option<u16>,
    pub raw_alternate_ir: Option<String>,
    pub selected_ir: Option<String>,
    pub guard_status: Option<String>,
    pub executed_query: Option<String>,
    pub outcome_kind: String,
    pub failure_reason: Option<String>,
    pub failure_detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnContextCheckpoint {
    pub version: u32,
    pub scope_app: Option<String>,
    pub date_focus: Option<String>,
    pub salience_ring: Vec<EntityHandle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visible_ids: Vec<String>,
    pub working_sets: Vec<WorkingSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_entity: Option<EntityHandle>,
    pub last_reply: Option<String>,
    pub recent_turns: Vec<RecentTurn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_undo_calls: Vec<ActCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_undo_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_query: Option<LastQuery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_stmt: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_results: Vec<EntityHandle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scalar: Option<String>,
}

impl TurnContextCheckpoint {
    /// Serializes a Locker-free checkpoint bounded to [`MAX_CHECKPOINT_BYTES`].
    ///
    /// # Errors
    /// Returns a JSON serialization error if encoding fails.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        let mut compact = self.clone();
        compact.sanitize_for_storage();
        let mut bytes = serde_json::to_vec(&compact)?;
        if bytes.len() > MAX_CHECKPOINT_BYTES {
            compact.last_reply = None;
            compact.visible_ids.clear();
            if serde_json::to_vec(&compact.last_undo_calls)?.len() > MAX_CHECKPOINT_BYTES / 2 {
                compact.last_undo_calls.clear();
                compact.last_undo_summary = None;
            }
            for turn in &mut compact.recent_turns {
                turn.user = truncate_chars(&turn.user, 48);
                turn.assistant = truncate_chars(&turn.assistant, 48);
            }
            for ent in &mut compact.salience_ring {
                ent.title = truncate_chars(&ent.title, 24);
            }
            if let Some(f) = &mut compact.focus_entity {
                f.title = truncate_chars(&f.title, 24);
            }
            for r in &mut compact.last_results {
                r.title = truncate_chars(&r.title, 24);
            }
            bytes = serde_json::to_vec(&compact)?;
        }
        while bytes.len() > MAX_CHECKPOINT_BYTES && !compact.recent_turns.is_empty() {
            compact.recent_turns.remove(0);
            bytes = serde_json::to_vec(&compact)?;
        }
        while bytes.len() > MAX_CHECKPOINT_BYTES && !compact.salience_ring.is_empty() {
            compact.salience_ring.pop();
            bytes = serde_json::to_vec(&compact)?;
        }
        while bytes.len() > MAX_CHECKPOINT_BYTES && !compact.last_results.is_empty() {
            compact.last_results.pop();
            bytes = serde_json::to_vec(&compact)?;
        }
        while bytes.len() > MAX_CHECKPOINT_BYTES && compact.working_sets.len() > 1 {
            compact.working_sets.remove(0);
            bytes = serde_json::to_vec(&compact)?;
        }
        while bytes.len() > MAX_CHECKPOINT_BYTES {
            if !compact.last_undo_calls.is_empty() || compact.last_undo_summary.is_some() {
                compact.last_undo_calls.clear();
                compact.last_undo_summary = None;
            } else if compact.focus_entity.is_some() {
                compact.focus_entity = None;
            } else if compact.last_query.is_some() {
                compact.last_query = None;
            } else if compact.last_scalar.is_some() {
                compact.last_scalar = None;
            } else if !compact.working_sets.is_empty() {
                compact.working_sets.remove(0);
            } else {
                compact.scope_app = None;
                compact.date_focus = None;
                compact.last_reply = None;
                compact.prev_stmt = None;
            }
            bytes = serde_json::to_vec(&compact)?;
        }
        Ok(bytes)
    }

    /// Deserializes a checkpoint from `thread.turn_context` bytes.
    ///
    /// # Errors
    /// Returns a JSON error if the payload is malformed.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        let mut parsed: Self = serde_json::from_slice(bytes)?;
        parsed.sanitize_for_storage();
        Ok(parsed)
    }

    fn sanitize_for_storage(&mut self) {
        if self
            .last_undo_calls
            .iter()
            .any(|call| call.op.starts_with("locker"))
        {
            self.last_undo_calls.clear();
        }
        if self.last_undo_calls.is_empty() {
            self.last_undo_summary = None;
        }
        if self.scope_app.as_deref() == Some("locker") {
            self.scope_app = None;
        }
        if self
            .last_query
            .as_ref()
            .is_some_and(|q| q.kind.starts_with("locker"))
        {
            self.last_query = None;
        }
        if self
            .focus_entity
            .as_ref()
            .is_some_and(|e| e.kind == "locker" || e.kind == "locker_item")
        {
            self.focus_entity = None;
        }
        self.salience_ring
            .retain(|e| e.kind != "locker" && e.kind != "locker_item");
        self.salience_ring.truncate(SALIENCE_RING_CAP);
        self.last_results.retain(|e| !e.kind.starts_with("locker"));
        self.last_results.truncate(5);
        for (idx, item) in self.last_results.iter_mut().enumerate() {
            item.handle = format!("@r{}", idx + 1);
        }
        // Drop all ordinals together if a row is gone; compacting the list would renumber the rest.
        if self.visible_ids.len() > crate::result::CARD_CAP
            || self
                .visible_ids
                .iter()
                .any(|id| !self.salience_ring.iter().any(|e| e.entity_id == *id))
        {
            self.visible_ids.clear();
        }
        self.working_sets
            .retain(|s| s.kind != "locker" && s.kind != "locker_item");
        self.working_sets.truncate(WORKING_SET_RING_CAP);
        for set in &mut self.working_sets {
            // Persisted checkpoints keep predicate + cursor only; IDs re-materialize from SQLite.
            set.entity_ids.clear();
        }
        if self.recent_turns.len() > 2 {
            let drain = self.recent_turns.len() - 2;
            self.recent_turns.drain(0..drain);
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionState {
    pub scope_app: Option<String>,
    pub date_focus: Option<String>,
    pub salience_ring: Vec<EntityHandle>,
    pub visible_ids: Vec<String>,
    pub working_sets: Vec<WorkingSet>,
    pub active_page: Option<String>,
    pub focus_entity: Option<EntityHandle>,
    pub pending_proposal: Option<Proposal>,
    pub pending_ir: Option<String>,
    pub proposal_choices: Vec<crate::result::Chip>,
    pub last_undo_summary: Option<String>,
    pub last_undo_calls: Vec<ActCall>,
    pub last_reply: Option<String>,
    pub prev_stmt: Option<String>,
    pub last_results: Vec<EntityHandle>,
    pub last_scalar: Option<String>,
    pub recent_turns: Vec<RecentTurn>,
    pub last_query: Option<LastQuery>,
    pub prev_money: Vec<String>,
    pub ocr_retention: Vec<RetainedOcr>,
    pub turn_count: u32,
    pub last_trace: Option<TurnTrace>,
    pub last_was_compose: bool,
    pub last_proposal_summary: Option<String>,
}

impl SessionState {
    #[must_use]
    pub fn to_checkpoint(&self) -> TurnContextCheckpoint {
        let mut checkpoint = TurnContextCheckpoint {
            version: 1,
            scope_app: self.scope_app.clone(),
            date_focus: self.date_focus.clone(),
            salience_ring: self
                .salience_ring
                .iter()
                .take(SALIENCE_RING_CAP)
                .cloned()
                .collect(),
            visible_ids: self.visible_ids.clone(),
            active_page: self.active_page.clone(),
            focus_entity: self.focus_entity.clone(),
            working_sets: self
                .working_sets
                .iter()
                .rev()
                .take(WORKING_SET_RING_CAP)
                .rev()
                .cloned()
                .collect(),
            last_reply: self.last_reply.clone(),
            prev_stmt: self.prev_stmt.clone(),
            last_results: self.last_results.iter().take(5).cloned().collect(),
            last_scalar: self.last_scalar.clone(),
            last_undo_calls: self.last_undo_calls.clone(),
            last_undo_summary: self.last_undo_summary.clone(),
            last_query: self.last_query.clone(),
            recent_turns: self
                .recent_turns
                .iter()
                .rev()
                .take(2)
                .rev()
                .cloned()
                .collect(),
        };
        checkpoint.sanitize_for_storage();
        checkpoint
    }

    #[must_use]
    pub fn from_checkpoint(mut checkpoint: TurnContextCheckpoint) -> Self {
        checkpoint.sanitize_for_storage();
        let prev_money = checkpoint
            .last_reply
            .as_deref()
            .map_or_else(Vec::new, crate::lex::prior_money);
        Self {
            scope_app: checkpoint.scope_app,
            date_focus: checkpoint.date_focus,
            salience_ring: checkpoint.salience_ring,
            visible_ids: checkpoint.visible_ids,
            active_page: checkpoint.active_page,
            focus_entity: checkpoint.focus_entity,
            working_sets: checkpoint.working_sets,
            pending_proposal: None,
            pending_ir: None,
            proposal_choices: Vec::new(),
            last_undo_summary: checkpoint.last_undo_summary,
            last_undo_calls: checkpoint.last_undo_calls,
            last_reply: checkpoint.last_reply,
            prev_stmt: checkpoint.prev_stmt,
            last_results: checkpoint.last_results,
            last_scalar: checkpoint.last_scalar,
            recent_turns: checkpoint.recent_turns,
            last_query: checkpoint.last_query,
            prev_money,
            ocr_retention: Vec::new(),
            turn_count: 0,
            last_trace: None,
            last_was_compose: false,
            last_proposal_summary: None,
        }
    }

    pub fn push_salient(&mut self, entity: EntityHandle) {
        if entity.kind == "locker"
            || entity.kind == "locker_item"
            || entity.kind == "daily_figure"
            || entity.title.trim().is_empty()
        {
            return;
        }
        self.salience_ring
            .retain(|existing| existing.entity_id != entity.entity_id);
        self.salience_ring.insert(0, entity);
        self.salience_ring.truncate(SALIENCE_RING_CAP);
        for (idx, item) in self.salience_ring.iter_mut().enumerate() {
            item.handle = format!("@e{}", idx + 1);
        }
        self.sync_focus_handle();
    }

    pub fn set_visible_entities(&mut self, visible: Vec<EntityHandle>) {
        let mut merged = Vec::with_capacity(SALIENCE_RING_CAP);
        for item in visible {
            if item.kind == "locker"
                || item.kind == "locker_item"
                || item.kind == "daily_figure"
                || item.title.trim().is_empty()
            {
                continue;
            }
            if !merged
                .iter()
                .any(|e: &EntityHandle| e.entity_id == item.entity_id)
            {
                merged.push(item);
            }
        }
        for existing in &self.salience_ring {
            if merged.len() >= SALIENCE_RING_CAP {
                break;
            }
            if !merged.iter().any(|e| e.entity_id == existing.entity_id) {
                merged.push(existing.clone());
            }
        }
        merged.truncate(SALIENCE_RING_CAP);
        for (idx, item) in merged.iter_mut().enumerate() {
            item.handle = format!("@e{}", idx + 1);
        }
        self.salience_ring = merged;
        self.sync_focus_handle();
    }

    fn sync_focus_handle(&mut self) {
        if let Some(focus) = &mut self.focus_entity {
            if focus.kind == "daily_figure" || focus.title.trim().is_empty() {
                self.focus_entity = None;
                return;
            }
            if let Some(live) = self
                .salience_ring
                .iter()
                .find(|e| e.entity_id == focus.entity_id)
            {
                focus.handle.clone_from(&live.handle);
            }
        }
    }

    pub fn register_working_set(&mut self, mut set: WorkingSet) -> String {
        if set.entity_ids.len() > WORKING_SET_ID_CAP {
            set.entity_ids.truncate(WORKING_SET_ID_CAP);
        }
        let indices = || {
            self.working_sets
                .iter()
                .filter_map(|s| s.handle.strip_prefix("@s")?.parse::<u32>().ok())
        };
        let handle = if set
            .handle
            .strip_prefix("@s")
            .and_then(|s| s.parse::<u32>().ok())
            .is_some_and(|i| i > 0 && set.handle == format!("@s{i}"))
        {
            set.handle.clone()
        } else {
            let next_idx = indices()
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .unwrap_or_else(|| {
                    (1..)
                        .find(|i| !indices().any(|used| used == *i))
                        .unwrap_or(1)
                });
            format!("@s{next_idx}")
        };
        set.handle.clone_from(&handle);
        self.working_sets.retain(|s| s.handle != handle);
        self.working_sets.push(set);
        if self.working_sets.len() > WORKING_SET_RING_CAP {
            let drain = self.working_sets.len() - WORKING_SET_RING_CAP;
            self.working_sets.drain(0..drain);
        }
        handle
    }

    #[must_use]
    pub fn working_set(&self, handle: &str) -> Option<&WorkingSet> {
        self.working_sets.iter().find(|s| s.handle == handle)
    }

    pub fn retain_ocr(&mut self, ocr_lines: &[String]) {
        if !ocr_lines.is_empty() {
            self.ocr_retention.push(RetainedOcr {
                turn_index: self.turn_count,
                lines: ocr_lines.to_vec(),
            });
        }
        let min_turn = self.turn_count.saturating_sub(OCR_RETENTION_TURNS - 1);
        self.ocr_retention
            .retain(|entry| entry.turn_index >= min_turn);
    }

    #[must_use]
    pub fn active_ocr_lines(&self) -> Vec<String> {
        let min_turn = self.turn_count.saturating_sub(OCR_RETENTION_TURNS - 1);
        let mut out = Vec::new();
        for entry in &self.ocr_retention {
            if entry.turn_index >= min_turn {
                out.extend(entry.lines.iter().cloned());
            }
        }
        out
    }

    pub fn record_turn(&mut self, user: &str, assistant: &str) {
        self.turn_count = self.turn_count.saturating_add(1);
        self.recent_turns.push(RecentTurn {
            user: truncate_chars(user, 160),
            assistant: truncate_chars(assistant, 200),
        });
        if self.recent_turns.len() > 2 {
            let drain = self.recent_turns.len() - 2;
            self.recent_turns.drain(0..drain);
        }
        if !assistant.trim().is_empty() {
            self.last_reply = Some(assistant.to_owned());
            self.prev_money = crate::lex::prior_money(assistant);
        }
        let min_turn = self.turn_count.saturating_sub(OCR_RETENTION_TURNS - 1);
        self.ocr_retention
            .retain(|entry| entry.turn_index >= min_turn);
    }

    pub fn replace_recent_reply(&mut self, reply: &str) {
        if let Some(turn) = self.recent_turns.last_mut() {
            turn.assistant = truncate_chars(reply, 200);
            self.last_reply = Some(reply.to_owned());
            self.prev_money = crate::lex::prior_money(reply);
        }
    }

    pub fn promote_committed(&mut self, entities: Vec<EntityHandle>, undo_summary: String) {
        for ent in &mut self.salience_ring {
            ent.last_committed = false;
        }
        for mut entity in entities {
            entity.last_committed = true;
            entity.deleted = false;
            self.push_salient(entity);
        }
        self.pending_proposal = None;
        self.pending_ir = None;
        self.proposal_choices.clear();
        self.last_undo_calls.clear();
        self.last_undo_summary = Some(truncate_chars(&undo_summary, 120));
    }

    #[must_use]
    pub fn pending_calls(&self) -> Option<&[ActCall]> {
        self.pending_proposal.as_ref().map(|p| p.calls.as_slice())
    }

    pub fn retract_pending(&mut self) -> bool {
        let had = self.pending_proposal.is_some();
        self.pending_proposal = None;
        self.pending_ir = None;
        self.proposal_choices.clear();
        had
    }

    #[must_use]
    pub fn render_session_state(&self) -> String {
        self.render_session_state_with_focus(None)
    }

    #[must_use]
    pub(crate) fn render_session_state_with_focus(&self, focus_handle: Option<&str>) -> String {
        let mut out = String::new();
        out.push_str("SESSION_STATE:");
        if let Some(scope) = &self.scope_app {
            out.push_str(" scope=");
            out.push_str(&vault_text(scope));
        }
        if let Some(date) = &self.date_focus {
            out.push_str(" @d0=");
            out.push_str(&vault_text(date));
        }
        if let Some(handle) = focus_handle {
            out.push_str(" FOCUS=");
            out.push_str(&vault_text(handle));
        }
        if let Some(lq) = &self.last_query {
            out.push_str(" LAST_QUERY=");
            out.push_str(&vault_text(&render_last_query(lq)));
        }
        if let Some(proposal) = &self.pending_proposal {
            let rendered: Vec<String> = proposal.calls.iter().map(render_pending_call).collect();
            out.push_str(" PENDING=");
            out.push_str(&vault_text(&rendered.join(", ")));
            if !proposal.missing_slots.is_empty() {
                out.push_str(" MISSING=");
                out.push_str(&vault_text(&proposal.missing_slots.join(",")));
            }
        }
        if let Some(undo) = &self.last_undo_summary
            && !self.last_undo_calls.is_empty()
        {
            out.push_str(" UNDO=");
            out.push_str(&vault_text(undo));
        }
        if self
            .last_reply
            .as_ref()
            .is_some_and(|reply| !reply.is_empty())
        {
            out.push_str(" REPLY=@reply");
        }
        out.push('\n');

        if !self.working_sets.is_empty() {
            out.push_str("SETS:");
            for set in &self.working_sets {
                out.push(' ');
                out.push_str(&set.handle);
                out.push('=');
                out.push_str(&vault_text(&set.kind));
                out.push('[');
                out.push_str(&set.total_count.to_string());
                if set.cursor.is_some() {
                    out.push_str(",paged");
                }
                out.push(']');
            }
            out.push('\n');
        }

        if !self.recent_turns.is_empty() {
            out.push_str("RECENT:\n");
            for turn in self.recent_turns.iter().rev().take(2).rev() {
                out.push_str("U: ");
                out.push_str(&vault_text(&truncate_chars(&turn.user, 120)));
                out.push('\n');
                out.push_str("A: ");
                out.push_str(&vault_text(&truncate_chars(&turn.assistant, 120)));
                out.push('\n');
            }
        }
        out
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        text.chars().take(max_chars).collect()
    }
}

fn render_last_query(lq: &LastQuery) -> String {
    let mut parts = vec![lq.kind.clone()];
    for (k, v) in &lq.filters {
        parts.push(format!(
            "{k}=\"{}\"",
            truncate_chars(v, 32).replace('"', "'")
        ));
    }
    let find_str = format!("find({})", parts.join(", "));
    if let Some(agg) = &lq.aggregate {
        if let Some(field) = &lq.agg_field {
            format!("calc({find_str}, {agg}, {field})")
        } else {
            format!("calc({find_str}, {agg})")
        }
    } else {
        find_str
    }
}

fn render_pending_call(call: &ActCall) -> String {
    use crate::exec::{Handle, SlotValue};
    if call.slots.is_empty() {
        return call.op.clone();
    }
    let parts: Vec<String> = call
        .slots
        .iter()
        .filter_map(|(k, v)| {
            let rendered = match v {
                SlotValue::Text(s) => {
                    let bounded = truncate_chars(s, 48).replace('"', "'");
                    format!("\"{bounded}\"")
                }
                SlotValue::Enum(s) => s.clone(),
                SlotValue::Bool(b) => b.to_string(),
                SlotValue::Handle(h) => h.as_str(),
                SlotValue::HandleList(list) => {
                    let items: Vec<String> = list.iter().map(Handle::as_str).collect();
                    format!("[{}]", items.join(","))
                }
                SlotValue::Json(val) => truncate_chars(&val.to_string(), 48),
                SlotValue::Find(_) => return None,
            };
            Some(format!("{k}={rendered}"))
        })
        .collect();
    if parts.is_empty() {
        call.op.clone()
    } else {
        format!("{}({})", call.op, parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_strips_locker_and_stays_under_one_kilobyte() {
        let mut state = SessionState {
            scope_app: Some("locker".to_owned()),
            date_focus: Some("2026-12-01".to_owned()),
            ..SessionState::default()
        };
        state.salience_ring.push(EntityHandle {
            handle: "@e1".to_owned(),
            kind: "locker_item".to_owned(),
            entity_id: "sec1".to_owned(),
            title: "Bank password".to_owned(),
            exact: false,
            last_committed: false,
            deleted: false,
        });
        state.push_salient(EntityHandle {
            handle: "@e2".to_owned(),
            kind: "person".to_owned(),
            entity_id: "p1".to_owned(),
            title: "Alex Chen".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "task".to_owned(),
            predicate: "status='open'".to_owned(),
            sort: "due ASC".to_owned(),
            total_count: 250,
            cursor: Some("c1".to_owned()),
            entity_ids: vec![[7u8; 16]; 250],
        });
        for i in 0..50 {
            state.record_turn(&format!("turn {i} user"), &format!("turn {i} reply $42.50"));
        }

        let cp = state.to_checkpoint();
        let bytes = cp.to_json_bytes().expect("serialize");
        assert!(bytes.len() <= MAX_CHECKPOINT_BYTES, "len={}", bytes.len());
        let restored = TurnContextCheckpoint::from_json_bytes(&bytes).expect("deserialize");
        assert_eq!(restored.scope_app, None);
        assert!(
            restored
                .salience_ring
                .iter()
                .all(|e| e.kind != "locker_item")
        );
        assert_eq!(restored.recent_turns.len(), 2);
        assert!(restored.working_sets[0].entity_ids.is_empty());
        assert_eq!(restored.working_sets[0].total_count, 250);
    }

    #[test]
    fn checkpoint_preserves_newest_working_set_and_last_query_when_trimming_to_budget() {
        let mut state = SessionState::default();
        for i in 1..=SALIENCE_RING_CAP {
            state.push_salient(EntityHandle {
                handle: format!("@e{i}"),
                kind: "task".to_owned(),
                entity_id: format!("id_{i}"),
                title: format!("Long reminder title number {i} for padding budget"),
                exact: true,
                last_committed: false,
                deleted: false,
            });
        }
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "task".to_owned(),
            predicate: "status='open' AND long_filter='older'".to_owned(),
            sort: "due ASC".to_owned(),
            total_count: 20,
            cursor: Some("cursor_older".to_owned()),
            entity_ids: Vec::new(),
        });
        state.register_working_set(WorkingSet {
            handle: "@s2".to_owned(),
            kind: "transaction".to_owned(),
            predicate: "category='groceries' AND posted='2026-12'".to_owned(),
            sort: "updated_at DESC".to_owned(),
            total_count: 14,
            cursor: Some("cursor_newest_txns_with_extra_payload_padding".to_owned()),
            entity_ids: Vec::new(),
        });
        state.last_query = Some(LastQuery {
            kind: "transaction".to_owned(),
            filters: BTreeMap::from([
                ("category".to_owned(), "groceries".to_owned()),
                ("posted".to_owned(), "2026-12".to_owned()),
            ]),
            aggregate: Some("sum".to_owned()),
            agg_field: Some("amount".to_owned()),
        });
        state.record_turn(
            "How much did I spend on groceries this month?",
            "Total spending on groceries this month is $120.00 across 14 items.",
        );
        state.record_turn(
            "Show me details for the largest transactions?",
            "Here are the top grocery transactions for this month.",
        );

        let bytes = state
            .to_checkpoint()
            .to_json_bytes()
            .expect("serialize checkpoint");
        assert!(bytes.len() <= MAX_CHECKPOINT_BYTES, "len={}", bytes.len());
        let restored = TurnContextCheckpoint::from_json_bytes(&bytes).expect("parse");
        assert!(
            restored.working_sets.iter().any(|w| w.handle == "@s2"),
            "newest working set must survive: {:?}",
            restored.working_sets
        );
        assert_eq!(restored.last_query, state.last_query);
    }
}
