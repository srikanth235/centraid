use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::escape::vault_text;
use crate::ir::ActCall;

pub const SALIENCE_RING_CAP: usize = 8;
pub const WORKING_SET_ID_CAP: usize = 1_000;
pub const WORKING_SET_RING_CAP: usize = 3;
pub const OCR_RETENTION_TURNS: u32 = 2;
pub const MAX_CHECKPOINT_BYTES: usize = 1_024;

pub const STATIC_SYSTEM_PREFIX: &str = "\
<|im_start|>system\n\
You are Centraid Assist on-device compiler.\n\
Emit exactly one v0 IR form using only live handles:\n\
1) act [op(k=v, ...); ...] (1-3 steps, $1/$2 chain refs, omit missing slots)\n\
2) query [kind(k=v, within=@s*, exclude=@e*|@s*) | page(set=@s*, dir=next|prev) | aggregate(set=@s*, op=sum|count|avg, field=...)]\n\
3) guide <id> route=@screen.<name>\n\
4) chat or chat(context=@s*|@e*)\n\
Handles: @d* dates, @d_focus active date, @m*/@m_prev* money, @n* numbers, @p* phones, @em* emails, @e* entities, @?* ambiguous, @s* sets, @p0 pending, @u0 undo, @reply1 prior reply.\n\
Never invent literals for typed slots or read Locker secrets.\n\
<|im_end|>\n";

#[must_use]
pub fn static_system_prefix() -> &'static str {
    STATIC_SYSTEM_PREFIX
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
pub struct PendingDraft {
    pub draft_id: String,
    pub calls: Vec<ActCall>,
    pub missing_slots: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingProposal {
    pub pending_id: String,
    pub calls: Vec<ActCall>,
    pub destructive: bool,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnContextCheckpoint {
    pub version: u32,
    pub scope_app: Option<String>,
    pub date_focus: Option<String>,
    pub salience_ring: Vec<EntityHandle>,
    pub working_sets: Vec<WorkingSet>,
    pub last_reply: Option<String>,
    pub recent_turns: Vec<RecentTurn>,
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
            compact.last_reply = compact.last_reply.map(|s| truncate_chars(&s, 64));
            for turn in &mut compact.recent_turns {
                turn.user = truncate_chars(&turn.user, 48);
                turn.assistant = truncate_chars(&turn.assistant, 48);
            }
            for ent in &mut compact.salience_ring {
                ent.title = truncate_chars(&ent.title, 24);
            }
            bytes = serde_json::to_vec(&compact)?;
        }
        while bytes.len() > MAX_CHECKPOINT_BYTES && !compact.recent_turns.is_empty() {
            compact.recent_turns.remove(0);
            bytes = serde_json::to_vec(&compact)?;
        }
        while bytes.len() > MAX_CHECKPOINT_BYTES && compact.salience_ring.len() > 2 {
            compact.salience_ring.pop();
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
        if self.scope_app.as_deref() == Some("locker") {
            self.scope_app = None;
        }
        self.salience_ring
            .retain(|e| e.kind != "locker" && e.kind != "locker_item");
        self.salience_ring.truncate(SALIENCE_RING_CAP);
        self.working_sets
            .retain(|s| s.kind != "locker" && s.kind != "locker_item");
        self.working_sets.truncate(WORKING_SET_RING_CAP);
        for set in &mut self.working_sets {
            // Persisted checkpoints keep predicate + cursor only; IDs re-materialize from SQLite.
            set.entity_ids.clear();
            set.predicate = truncate_chars(&set.predicate, 64);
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
    pub working_sets: Vec<WorkingSet>,
    pub pending_draft: Option<PendingDraft>,
    pub pending_proposal: Option<PendingProposal>,
    pub last_undo_summary: Option<String>,
    pub last_reply: Option<String>,
    pub recent_turns: Vec<RecentTurn>,
    pub prev_money: Vec<String>,
    pub ocr_retention: Vec<RetainedOcr>,
    pub turn_count: u32,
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
            working_sets: self
                .working_sets
                .iter()
                .rev()
                .take(WORKING_SET_RING_CAP)
                .rev()
                .cloned()
                .collect(),
            last_reply: self.last_reply.clone(),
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
        Self {
            scope_app: checkpoint.scope_app,
            date_focus: checkpoint.date_focus,
            salience_ring: checkpoint.salience_ring,
            working_sets: checkpoint.working_sets,
            pending_draft: None,
            pending_proposal: None,
            last_undo_summary: None,
            last_reply: checkpoint.last_reply,
            recent_turns: checkpoint.recent_turns,
            prev_money: Vec::new(),
            ocr_retention: Vec::new(),
            turn_count: 0,
        }
    }

    pub fn push_salient(&mut self, entity: EntityHandle) {
        if entity.kind == "locker" || entity.kind == "locker_item" {
            return;
        }
        self.salience_ring
            .retain(|existing| existing.entity_id != entity.entity_id);
        self.salience_ring.insert(0, entity);
        self.salience_ring.truncate(SALIENCE_RING_CAP);
        for (idx, item) in self.salience_ring.iter_mut().enumerate() {
            item.handle = format!("@e{}", idx + 1);
        }
    }

    pub fn set_visible_entities(&mut self, visible: Vec<EntityHandle>) {
        let mut merged = Vec::with_capacity(SALIENCE_RING_CAP);
        for item in visible {
            if item.kind == "locker" || item.kind == "locker_item" {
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
    }

    pub fn register_working_set(&mut self, mut set: WorkingSet) -> String {
        if set.entity_ids.len() > WORKING_SET_ID_CAP {
            set.entity_ids.truncate(WORKING_SET_ID_CAP);
        }
        let handle = if set.handle.starts_with("@s") && set.handle.len() > 2 {
            set.handle.clone()
        } else {
            let next_idx = self
                .working_sets
                .iter()
                .filter_map(|s| s.handle.strip_prefix("@s")?.parse::<usize>().ok())
                .max()
                .unwrap_or(0)
                + 1;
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
            self.last_reply = Some(truncate_chars(assistant, 240));
            self.prev_money = extract_prev_money(assistant);
        }
        let min_turn = self.turn_count.saturating_sub(OCR_RETENTION_TURNS - 1);
        self.ocr_retention
            .retain(|entry| entry.turn_index >= min_turn);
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
        self.pending_draft = None;
        self.last_undo_summary = Some(truncate_chars(&undo_summary, 120));
    }

    pub fn revise_pending(&mut self, updated_calls: Vec<ActCall>) -> bool {
        if let Some(proposal) = &mut self.pending_proposal {
            proposal.calls = updated_calls;
            true
        } else {
            false
        }
    }

    pub fn retract_pending(&mut self) -> bool {
        let had = self.pending_proposal.is_some() || self.pending_draft.is_some();
        self.pending_proposal = None;
        self.pending_draft = None;
        had
    }

    #[must_use]
    pub fn render_session_state(&self) -> String {
        let mut out = String::new();
        out.push_str("SESSION_STATE:");
        if let Some(scope) = &self.scope_app {
            out.push_str(" scope=");
            out.push_str(&vault_text(scope));
        }
        if let Some(date) = &self.date_focus {
            out.push_str(" @d_focus=");
            out.push_str(&vault_text(date));
        }
        if let Some(proposal) = &self.pending_proposal {
            let ops: Vec<&str> = proposal.calls.iter().map(|c| c.op.as_str()).collect();
            out.push_str(" PENDING=@p0(");
            out.push_str(&vault_text(&ops.join(";")));
            out.push(')');
        }
        if let Some(undo) = &self.last_undo_summary {
            out.push_str(" UNDO=@u0(");
            out.push_str(&vault_text(undo));
            out.push(')');
        }
        if let Some(reply) = &self.last_reply {
            out.push_str(" REPLY=@reply1(");
            out.push_str(&vault_text(&truncate_chars(reply, 80)));
            out.push(')');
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

fn extract_prev_money(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch == '$' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len()
                && (bytes[end].is_ascii_digit() || bytes[end] == b'.' || bytes[end] == b',')
            {
                end += 1;
            }
            if end > start {
                let num = text[start..end].replace(',', "");
                if let Ok(val) = num.parse::<f64>() {
                    found.push(format!("{val:.2} USD"));
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    found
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
}
