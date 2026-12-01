use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::{ToSpan, Zoned};
use serde::{Deserialize, Serialize};

use crate::escape::vault_text;
use crate::manifest::{CatalogManifest, FieldCard, FieldType, compiled_manifest};
use crate::model::{LoraMode, Model};
use crate::state::{EntityHandle, SALIENCE_RING_CAP, SessionState};

const TOP_K_CANDIDATES: usize = 10;
const DYNAMIC_TOKEN_TARGET: usize = 280;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueKind {
    Date,
    Money,
    Number,
    Phone,
    Email,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedValue {
    pub handle: String,
    pub kind: ValueKind,
    pub raw: String,
    pub normalized: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbiguousGroup {
    pub handle: String,
    pub surface: String,
    pub candidates: Vec<EntityHandle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CeixHit {
    pub kind: String,
    pub entity_id: String,
    pub title: String,
    pub exact: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenFocus {
    pub app: Option<String>,
    pub entity: Option<EntityHandle>,
    pub visible_cards: Vec<EntityHandle>,
    pub event_start_iso: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroundedTurn {
    pub user_text: String,
    pub ocr_lines: Vec<String>,
    pub values: Vec<ExtractedValue>,
    pub entities: Vec<EntityHandle>,
    pub visible_ids: Vec<String>,
    pub ambiguous: Vec<AmbiguousGroup>,
    pub candidate_ops: Vec<String>,
}

impl GroundedTurn {
    #[must_use]
    pub fn render_dynamic_prompt(&self) -> String {
        self.render_dynamic_prompt_inner(None, None, false)
    }

    #[must_use]
    pub fn render_dynamic_prompt_with_state(
        &self,
        state: &SessionState,
        catalog: &CatalogManifest,
    ) -> String {
        self.render_for_input(state, catalog, false)
    }

    #[must_use]
    pub fn render_for_input(
        &self,
        state: &SessionState,
        catalog: &CatalogManifest,
        image: bool,
    ) -> String {
        self.render_dynamic_prompt_inner(Some(state), Some(catalog), image)
    }

    pub(crate) fn date_anchor(&self, ir: &crate::ir::IntentIr) -> Option<String> {
        use crate::ir::{Handle, IntentIr, SlotValue};
        let mut refs = BTreeSet::new();
        let mut add = |v: &SlotValue| {
            if let SlotValue::Handle(Handle::Date(h)) = v {
                refs.insert(h.clone());
            }
        };
        match ir {
            IntentIr::Act(calls) => {
                for call in calls {
                    call.slots.values().for_each(&mut add);
                }
            }
            IntentIr::Query(query) => query.filters.values().for_each(add),
            _ => {}
        }
        if refs.is_empty() {
            return None;
        }
        let mut dates = self
            .values
            .iter()
            .filter(|v| v.kind == ValueKind::Date && refs.contains(&v.handle))
            .map(|v| v.normalized.as_str());
        let first = dates.next()?;
        dates.all(|date| date == first).then(|| first.to_owned())
    }

    fn micro_card(&self, name: &str, fields: &[FieldCard], gloss: &str) -> String {
        let words = self.user_text.to_lowercase();
        let matching = |field: &FieldCard| {
            if words.contains(&field.name.replace('_', " ")) {
                return true;
            }
            match field.field_type {
                FieldType::Date => {
                    self.values.iter().any(|v| v.kind == ValueKind::Date)
                        && matches!(
                            field.name.as_str(),
                            "due" | "starts" | "date" | "on" | "occurred_at"
                        )
                }
                FieldType::Money => self.values.iter().any(|v| v.kind == ValueKind::Money),
                FieldType::Phone => self.values.iter().any(|v| v.kind == ValueKind::Phone),
                FieldType::Email => self.values.iter().any(|v| v.kind == ValueKind::Email),
                FieldType::Enum(_) => field
                    .cue
                    .as_ref()
                    .is_some_and(|c| tokenize(c).iter().any(|v| v.len() > 2 && words.contains(v))),
                _ => false,
            }
        };
        let slots = fields
            .iter()
            .filter(|f| f.required || matching(f))
            .map(FieldCard::render_slot)
            .collect::<Vec<_>>();
        let gloss = gloss
            .split_whitespace()
            .take(5)
            .collect::<Vec<_>>()
            .join(" ");
        format!("{name}({}) // {gloss}", slots.join(","))
    }

    /// Shrinks the offered schema without separating a selected operation from its companions.
    /// An essential request or its extracted evidence may itself exceed the budget.
    #[must_use]
    pub fn fit_token_budget(
        &mut self,
        state: &SessionState,
        catalog: &CatalogManifest,
        count: impl Fn(&str) -> usize,
    ) -> bool {
        self.fit_token_budget_for_input(state, catalog, false, count)
    }

    #[must_use]
    pub fn fit_token_budget_for_input(
        &mut self,
        state: &SessionState,
        catalog: &CatalogManifest,
        image: bool,
        count: impl Fn(&str) -> usize,
    ) -> bool {
        if count(&self.render_for_input(state, catalog, image)) <= DYNAMIC_TOKEN_TARGET {
            return true;
        }
        let ranked = std::mem::take(&mut self.candidate_ops);
        for seed in &ranked {
            if self.candidate_ops.contains(seed) {
                continue;
            }
            let start = self.candidate_ops.len();
            self.candidate_ops.push(seed.clone());
            let mut idx = start;
            while idx < self.candidate_ops.len() {
                for sibling in catalog.siblings_for(&self.candidate_ops[idx]) {
                    if !self.candidate_ops.iter().any(|s| s == sibling) {
                        self.candidate_ops.push(sibling.to_owned());
                    }
                }
                idx += 1;
            }
            if count(&self.render_for_input(state, catalog, image)) > DYNAMIC_TOKEN_TARGET {
                if start == 0 {
                    return false;
                }
                self.candidate_ops.truncate(start);
                break;
            }
        }
        count(&self.render_for_input(state, catalog, image)) <= DYNAMIC_TOKEN_TARGET
    }

    fn render_dynamic_prompt_inner(
        &self,
        state: Option<&SessionState>,
        catalog: Option<&CatalogManifest>,
        image: bool,
    ) -> String {
        let mut out = String::from("<|im_start|>user\n");
        if image {
            out.push_str("<__media__>\n");
        }
        if let Some(cat) = catalog
            && !self.candidate_ops.is_empty()
        {
            out.push_str("TOOLS:\n");
            for op in &self.candidate_ops {
                if let Some(card) = cat.action(op) {
                    out.push_str(&self.micro_card(&card.op, &card.fields, &card.gloss));
                    out.push('\n');
                } else if let Some(read) = cat.read(op) {
                    out.push_str("read:");
                    out.push_str(&self.micro_card(&read.kind, &read.fields, &read.gloss));
                    out.push('\n');
                } else if let Some(guide) = cat.guide(op) {
                    out.push_str(&format!("{} {}", guide.id, guide.route));
                    out.push('\n');
                }
            }
        }
        if let Some(st) = state {
            out.push_str(&st.render_session_state());
        }
        if !self.values.is_empty() {
            out.push_str("VALUES:");
            for value in &self.values {
                out.push(' ');
                out.push_str(&value.handle);
                out.push('=');
                out.push_str(&vault_text(&value.normalized));
            }
            out.push('\n');
        }
        if !self.entities.is_empty() || !self.ambiguous.is_empty() {
            out.push_str("ENTITIES:");
            for entity in &self.entities {
                out.push(' ');
                out.push_str(&entity.handle);
                out.push('=');
                out.push_str(&vault_text(&entity.title));
                if let Some(idx) = self
                    .visible_ids
                    .iter()
                    .position(|id| id == &entity.entity_id)
                {
                    out.push_str(&format!("[#{}]", idx + 1));
                }
                if entity.exact {
                    out.push_str("[EXACT]");
                }
                if entity.last_committed {
                    out.push_str("[LAST_COMMITTED]");
                }
                if entity.deleted {
                    out.push_str("[DELETED]");
                }
            }
            for group in &self.ambiguous {
                let refs: Vec<&str> = group.candidates.iter().map(|c| c.handle.as_str()).collect();
                out.push(' ');
                out.push_str(&group.handle);
                out.push('=');
                out.push_str(&vault_text(&group.surface));
                out.push_str("[AMBIGUOUS: ");
                out.push_str(&refs.join(", "));
                out.push(']');
            }
            out.push('\n');
        }
        let mut references = ValueReferences::new(&self.values);
        let user = references.render(&self.user_text);
        if !self.ocr_lines.is_empty() {
            out.push_str("OCR:\n");
            for line in &self.ocr_lines {
                out.push_str(&vault_text(&references.render(line)));
                out.push('\n');
            }
        }
        out.push_str(&vault_text(&user));
        out.push_str(crate::state::ASSISTANT_START);
        out
    }
}

#[derive(Default)]
struct ValueNode<'a> {
    children: BTreeMap<char, usize>,
    handles: Vec<&'a str>,
    used: usize,
}

struct ValueReferences<'a>(Vec<ValueNode<'a>>);

impl<'a> ValueReferences<'a> {
    fn new(values: &'a [ExtractedValue]) -> Self {
        let mut nodes = vec![ValueNode::default()];
        for value in values
            .iter()
            .filter(|v| !v.raw.is_empty() && !v.handle.starts_with("@m_prev"))
        {
            let mut at = 0;
            for ch in value.raw.chars() {
                at = if let Some(next) = nodes[at].children.get(&ch) {
                    *next
                } else {
                    let next = nodes.len();
                    nodes.push(ValueNode::default());
                    nodes[at].children.insert(ch, next);
                    next
                };
            }
            nodes[at].handles.push(&value.handle);
        }
        Self(nodes)
    }

    fn render(&mut self, text: &str) -> String {
        let mut result = String::with_capacity(text.len());
        let mut offset = 0;
        while offset < text.len() {
            let rest = &text[offset..];
            let Some(first) = rest.chars().next() else {
                break;
            };
            let inside_word = first.is_alphanumeric()
                && text[..offset]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric);
            let mut matched = None;
            if !inside_word {
                let mut at = 0;
                for (idx, ch) in rest.char_indices() {
                    let Some(next) = self.0[at].children.get(&ch) else {
                        break;
                    };
                    at = *next;
                    let end = idx + ch.len_utf8();
                    if self.0[at].used < self.0[at].handles.len()
                        && !(ch.is_alphanumeric()
                            && rest[end..]
                                .chars()
                                .next()
                                .is_some_and(char::is_alphanumeric))
                    {
                        matched = Some((end, at));
                    }
                }
            }
            if let Some((len, at)) = matched {
                let node = &mut self.0[at];
                result.push_str(node.handles[node.used]);
                node.used += 1;
                offset += len;
            } else {
                result.push(first);
                offset += first.len_utf8();
            }
        }
        result
    }
}

#[derive(Debug, Default)]
pub struct PreGrounder {
    index: OnceLock<RetrievalIndex>,
}

impl PreGrounder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn ground(
        &self,
        user_text: &str,
        ocr_lines: &[String],
        state: &SessionState,
        tz: &str,
    ) -> GroundedTurn {
        self.ground_with_catalog(
            user_text,
            ocr_lines,
            state,
            compiled_manifest(),
            &[],
            None,
            tz,
            None,
        )
    }

    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn ground_with_catalog(
        &self,
        user_text: &str,
        ocr_lines: &[String],
        state: &SessionState,
        catalog: &CatalogManifest,
        ceix_hits: &[CeixHit],
        focus: Option<&ScreenFocus>,
        tz: &str,
        now_iso: Option<&str>,
    ) -> GroundedTurn {
        self.ground_with_index(
            user_text,
            ocr_lines,
            state,
            catalog,
            ceix_hits,
            focus,
            tz,
            now_iso,
            &RetrievalIndex::new(catalog),
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ground_for_model(
        &self,
        user_text: &str,
        ocr: &[String],
        state: &SessionState,
        catalog: &CatalogManifest,
        hits: &[CeixHit],
        focus: Option<&ScreenFocus>,
        tz: &str,
        model: &dyn Model,
    ) -> GroundedTurn {
        let index = self.index.get_or_init(|| RetrievalIndex::new(catalog));
        self.ground_with_index(
            user_text,
            ocr,
            state,
            catalog,
            hits,
            focus,
            tz,
            None,
            index,
            Some(model),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn ground_with_index(
        &self,
        user_text: &str,
        ocr_lines: &[String],
        state: &SessionState,
        catalog: &CatalogManifest,
        ceix_hits: &[CeixHit],
        focus: Option<&ScreenFocus>,
        tz: &str,
        now_iso: Option<&str>,
        index: &RetrievalIndex,
        model: Option<&dyn Model>,
    ) -> GroundedTurn {
        let mut combined_ocr = state.active_ocr_lines();
        if !state
            .ocr_retention
            .iter()
            .any(|entry| entry.turn_index == state.turn_count && entry.lines == ocr_lines)
        {
            combined_ocr.extend_from_slice(ocr_lines);
        }

        let (entities, ambiguous) = link_entities(user_text, state, ceix_hits, focus);
        let event_anchor = focus.and_then(|f| f.event_start_iso.as_deref());
        let values = extract_values(user_text, &combined_ocr, state, tz, now_iso, event_anchor);
        let candidate_ops = index.retrieve(
            user_text,
            &combined_ocr,
            focus
                .and_then(|f| f.app.as_deref())
                .or(state.scope_app.as_deref()),
            catalog,
            model,
        );

        GroundedTurn {
            user_text: user_text.to_owned(),
            ocr_lines: combined_ocr,
            values,
            entities,
            visible_ids: focus.filter(|f| !f.visible_cards.is_empty()).map_or_else(
                || state.visible_ids.clone(),
                |f| {
                    f.visible_cards
                        .iter()
                        .take(crate::result::CARD_CAP)
                        .map(|e| e.entity_id.clone())
                        .collect()
                },
            ),
            ambiguous,
            candidate_ops,
        }
    }
}

fn link_entities(
    user_text: &str,
    state: &SessionState,
    ceix_hits: &[CeixHit],
    focus: Option<&ScreenFocus>,
) -> (Vec<EntityHandle>, Vec<AmbiguousGroup>) {
    let mut merged: Vec<EntityHandle> = Vec::new();
    let lower_text = user_text.to_lowercase();

    let mut push_unique = |mut ent: EntityHandle, index_exact: bool| {
        if ent.kind == "locker" || ent.kind == "locker_item" {
            return;
        }
        ent.exact = index_exact
            || (!ent.title.is_empty()
                && contains_whole_phrase(&lower_text, &ent.title.to_lowercase()));
        if let Some(existing) = merged.iter_mut().find(|e| e.entity_id == ent.entity_id) {
            existing.exact |= ent.exact;
            existing.last_committed |= ent.last_committed;
            existing.deleted |= ent.deleted;
            return;
        }
        merged.push(ent);
    };

    let ordered_reference = [
        "first", "second", "third", "fourth", "fifth", "sixth", "these", "those", "it", "them",
    ]
    .iter()
    .any(|word| contains_whole_phrase(&lower_text, word))
        || lower_text.contains('#');
    let linked = |hit: &CeixHit| EntityHandle {
        handle: String::new(),
        kind: hit.kind.clone(),
        entity_id: hit.entity_id.clone(),
        title: hit.title.clone(),
        exact: hit.exact,
        last_committed: false,
        deleted: false,
    };
    if !ordered_reference {
        for hit in
            ceix_hits.iter().filter(|hit| {
                hit.exact
                    || hit.title.split_whitespace().next().is_some_and(|name| {
                        contains_whole_phrase(&lower_text, &name.to_lowercase())
                    })
            })
        {
            push_unique(linked(hit), hit.exact);
        }
    }
    if let Some(f) = focus {
        for card in f.visible_cards.iter().take(6) {
            push_unique(card.clone(), false);
        }
        if let Some(ent) = &f.entity {
            push_unique(ent.clone(), false);
        }
    }

    if ordered_reference {
        for id in &state.visible_ids {
            if let Some(ent) = state.salience_ring.iter().find(|e| &e.entity_id == id) {
                push_unique(ent.clone(), false);
            }
        }
        for ent in &state.salience_ring {
            push_unique(ent.clone(), false);
        }
    }
    for hit in ceix_hits {
        push_unique(linked(hit), hit.exact);
    }
    for ent in &state.salience_ring {
        push_unique(ent.clone(), false);
    }

    merged.truncate(SALIENCE_RING_CAP);
    for (idx, ent) in merged.iter_mut().enumerate() {
        ent.handle = format!("@e{}", idx + 1);
    }

    let mut by_first: BTreeMap<String, Vec<EntityHandle>> = BTreeMap::new();
    for ent in merged.iter().filter(|ent| !ent.deleted) {
        if let Some(first) = ent.title.split_whitespace().next() {
            let key = first
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            if key.len() >= 2 {
                by_first.entry(key).or_default().push(ent.clone());
            }
        }
    }

    let mut ambiguous = Vec::new();
    let mut amb_idx = 1usize;
    for (surface, group) in by_first {
        if group.len() < 2 {
            continue;
        }
        if !contains_whole_phrase(&lower_text, &surface) {
            continue;
        }
        let exact: Vec<_> = group.iter().filter(|ent| ent.exact).collect();
        let duplicate_title = exact.iter().enumerate().any(|(i, ent)| {
            exact[i + 1..]
                .iter()
                .any(|other| other.title.to_lowercase() == ent.title.to_lowercase())
        });
        if exact.is_empty() || duplicate_title {
            ambiguous.push(AmbiguousGroup {
                handle: format!("@?{amb_idx}"),
                surface,
                candidates: group,
            });
            amb_idx += 1;
        }
    }

    (merged, ambiguous)
}

fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack.match_indices(needle).any(|(start, matched)| {
        let end = start + matched.len();
        !haystack[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
            && !haystack[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
    })
}

fn extract_values(
    user_text: &str,
    ocr_lines: &[String],
    state: &SessionState,
    tz: &str,
    now_iso: Option<&str>,
    event_anchor: Option<&str>,
) -> Vec<ExtractedValue> {
    let mut out = Vec::new();
    let mut email_idx = 1usize;
    let mut phone_idx = 1usize;
    let mut money_idx = 1usize;
    let mut date_idx = 1usize;
    let mut num_idx = 1usize;

    let mut texts: Vec<&str> = Vec::with_capacity(1 + ocr_lines.len());
    texts.push(user_text);
    for line in ocr_lines {
        texts.push(line.as_str());
    }

    let anchor_dt = resolve_anchor_datetime(tz, now_iso);
    let focus_date = state.date_focus.as_deref().and_then(parse_iso_date_prefix);
    let event_dt = event_anchor.and_then(parse_iso_datetime_or_date);

    for text in texts {
        let mut consumed: Vec<(usize, usize)> = Vec::new();

        // 1. Emails (@em*)
        for (start, end, raw) in find_emails(text) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@em{email_idx}"),
                kind: ValueKind::Email,
                raw: raw.to_owned(),
                normalized: raw.to_ascii_lowercase(),
            });
            email_idx += 1;
        }

        // 2. Money (@m*)
        for (start, end, raw, norm) in find_money(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@m{money_idx}"),
                kind: ValueKind::Money,
                raw,
                normalized: norm,
            });
            money_idx += 1;
        }

        // 3. Dates & Times (@d*)
        for (start, end, raw, norm) in
            find_dates_and_times(text, anchor_dt, focus_date, event_dt, &consumed)
        {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@d{date_idx}"),
                kind: ValueKind::Date,
                raw,
                normalized: norm,
            });
            date_idx += 1;
        }

        // 4. Phones (@p*)
        for (start, end, raw, norm) in find_phones(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@p{phone_idx}"),
                kind: ValueKind::Phone,
                raw,
                normalized: norm,
            });
            phone_idx += 1;
        }

        // 5. Numbers & Units (@n*)
        for (start, end, raw, norm) in find_numbers(text, &consumed) {
            consumed.push((start, end));
            out.push(ExtractedValue {
                handle: format!("@n{num_idx}"),
                kind: ValueKind::Number,
                raw,
                normalized: norm,
            });
            num_idx += 1;
        }
    }

    for (idx, prev) in state.prev_money.iter().enumerate() {
        out.push(ExtractedValue {
            handle: format!("@m_prev{}", idx + 1),
            kind: ValueKind::Money,
            raw: prev.clone(),
            normalized: prev.clone(),
        });
    }

    out
}

fn overlaps(start: usize, end: usize, spans: &[(usize, usize)]) -> bool {
    spans.iter().any(|(s, e)| start < *e && end > *s)
}

fn find_emails(text: &str) -> Vec<(usize, usize, &str)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut start = i;
            while start > 0 && is_email_local(bytes[start - 1]) {
                start -= 1;
            }
            let mut end = i + 1;
            while end < bytes.len() && is_email_domain(bytes[end]) {
                end += 1;
            }
            while end > i + 1 && matches!(bytes[end - 1], b'.' | b',' | b';' | b')') {
                end -= 1;
            }
            if start < i && end > i + 3 {
                let candidate = &text[start..end];
                let domain = &text[i + 1..end];
                if domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') {
                    found.push((start, end, candidate));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    found
}

fn is_email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn currency_word(word: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    let code = match lower.as_str() {
        "usd" | "dollar" | "dollars" | "buck" | "bucks" => "USD",
        "eur" | "euro" | "euros" => "EUR",
        "gbp" | "pound" | "pounds" => "GBP",
        "inr" | "rupee" | "rupees" => "INR",
        "jpy" | "yen" => "JPY",
        "cad" | "aud" | "cny" | "chf" | "nzd" | "sgd" | "hkd" | "aed" | "sar" => {
            return Some(lower.to_ascii_uppercase());
        }
        _ if word.len() == 3 && word.bytes().all(|b| b.is_ascii_uppercase()) => word,
        _ if word.len() == 3
            && centraid_domain::money::minor_units(&word.to_ascii_uppercase()) != 2 =>
        {
            return Some(word.to_ascii_uppercase());
        }
        _ => return None,
    };
    Some(code.to_owned())
}

fn currency_symbol(ch: char) -> Option<&'static str> {
    match ch {
        '$' => Some("USD"),
        '€' => Some("EUR"),
        '£' => Some("GBP"),
        '₹' => Some("INR"),
        '₩' => Some("KRW"),
        _ => None,
    }
}

fn exact_amount(raw: &str, currency: &str, negative: bool) -> Option<String> {
    let places = usize::from(centraid_domain::money::minor_units(currency));
    let (mut integer, mut fraction) = raw.split_once('.').unwrap_or((raw, ""));
    // A comma followed by a currency's fractional digits is an unambiguous decimal separator.
    if !raw.contains('.') && raw.matches(',').count() == 1 && places > 0 {
        let (left, right) = raw.split_once(',')?;
        if !right.is_empty() && right.len() <= places && right.len() != 3 {
            integer = left;
            fraction = right;
        }
    }
    let groups: Vec<_> = integer.split(',').collect();
    if groups.len() > 1 {
        let after_first = &groups[1..];
        let western = after_first.iter().all(|g| g.len() == 3);
        let indian = currency == "INR"
            && groups[0].len() <= 2
            && after_first.last().is_some_and(|g| g.len() == 3)
            && after_first[..after_first.len() - 1]
                .iter()
                .all(|g| g.len() == 2);
        if groups[0].is_empty() || groups[0].len() > 3 || (!western && !indian) {
            return None;
        }
    }
    if !groups.iter().all(|g| g.bytes().all(|c| c.is_ascii_digit()))
        || !fraction.bytes().all(|c| c.is_ascii_digit())
        || fraction.len() > places
        || (integer.is_empty() && fraction.is_empty())
    {
        return None;
    }
    let whole = groups.concat();
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let sign = if negative { "-" } else { "" };
    if places == 0 {
        Some(format!("{sign}{whole} {currency}"))
    } else {
        Some(format!("{sign}{whole}.{fraction:0<places$} {currency}"))
    }
}

pub(crate) fn prior_money(text: &str) -> Vec<String> {
    find_money(text, &[])
        .into_iter()
        .map(|(_, _, _, normalized)| normalized)
        .collect()
}

fn find_money(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_digit()
            || bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || matches!(bytes[i], b'.' | b',')) {
            i += 1;
        }
        let number_end = text[..i].trim_end_matches(['.', ',']).len();
        // Never turn the tail of an identifier into a monetary amount ("order123 USD").
        if text[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
        {
            continue;
        }
        let before = text[..start].trim_end();
        let before_currency = before.trim_end_matches(['+', '-']).trim_end();
        let mut negative = before.ends_with('-');
        let prefix = before_currency.chars().next_back().and_then(|ch| {
            if let Some(code) = currency_symbol(ch) {
                return Some((before_currency.len() - ch.len_utf8(), code.to_owned()));
            }
            let begin = before_currency
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .len();
            let word = &before_currency[begin..];
            (!word.is_empty())
                .then(|| currency_word(word))
                .flatten()
                .map(|code| (begin, code))
        });
        let after = text[number_end..].trim_start();
        let after_start = text.len() - after.len();
        let suffix = after.chars().next().and_then(|ch| {
            if let Some(code) = currency_symbol(ch) {
                return Some((after_start + ch.len_utf8(), code.to_owned()));
            }
            let len = after.bytes().take_while(u8::is_ascii_alphabetic).count();
            currency_word(&after[..len]).map(|code| (after_start + len, code))
        });
        let (mut span_start, span_end, currency) = match (prefix, suffix) {
            (Some((s, code)), Some((e, end_code))) if code == end_code => (s, e, code),
            (Some((s, code)), _) => (s, number_end, code),
            (None, Some((e, code))) => (
                if before.ends_with(['+', '-']) {
                    before.len() - 1
                } else {
                    start
                },
                e,
                code,
            ),
            _ => continue,
        };
        if let Some(sign) = text[..span_start]
            .chars()
            .next_back()
            .filter(|c| matches!(c, '+' | '-'))
        {
            negative |= sign == '-';
            span_start -= sign.len_utf8();
        }
        if !overlaps(span_start, span_end, consumed)
            && let Some(normalized) = exact_amount(&text[start..number_end], &currency, negative)
        {
            found.push((
                span_start,
                span_end,
                text[span_start..span_end].to_owned(),
                normalized,
            ));
            i = span_end;
        }
    }
    found
}

fn resolve_anchor_datetime(tz: &str, now_iso: Option<&str>) -> DateTime {
    if let Some(iso) = now_iso
        && let Some(dt) = parse_iso_datetime_or_date(iso)
    {
        return dt;
    }
    if let Ok(zoned) = Zoned::now().in_tz(tz) {
        return zoned.datetime();
    }
    Zoned::now().datetime()
}

fn parse_iso_date_prefix(s: &str) -> Option<Date> {
    if s.len() < 10 {
        return None;
    }
    let y: i16 = s.get(0..4)?.parse().ok()?;
    if s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let m: i8 = s.get(5..7)?.parse().ok()?;
    let d: i8 = s.get(8..10)?.parse().ok()?;
    Date::new(y, m, d).ok()
}

fn parse_iso_datetime_or_date(s: &str) -> Option<DateTime> {
    let date = parse_iso_date_prefix(s)?;
    if s.len() >= 16 && matches!(s.as_bytes().get(10), Some(b'T' | b' ')) {
        let hh: i8 = s.get(11..13)?.parse().ok()?;
        let mm: i8 = s.get(14..16)?.parse().ok()?;
        if let Ok(t) = Time::new(hh, mm, 0, 0) {
            return Some(date.to_datetime(t));
        }
    }
    Some(date.to_datetime(Time::new(9, 0, 0, 0).expect("valid time")))
}

fn find_dates_and_times(
    text: &str,
    anchor: DateTime,
    focus_date: Option<Date>,
    event_dt: Option<DateTime>,
    consumed: &[(usize, usize)],
) -> Vec<(usize, usize, String, String)> {
    let mut found: Vec<(usize, usize, String, String)> = Vec::new();
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();

    // ISO dates YYYY-MM-DD[THH:MM]
    let mut i = 0;
    while i + 10 <= bytes.len() {
        if bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes[i + 4] == b'-'
            && bytes[i + 7] == b'-'
        {
            let mut end = i + 10;
            if end + 6 <= bytes.len()
                && bytes[end] == b'T'
                && bytes[end + 3] == b':'
                && bytes[end + 1].is_ascii_digit()
                && bytes[end + 2].is_ascii_digit()
                && bytes[end + 4].is_ascii_digit()
                && bytes[end + 5].is_ascii_digit()
            {
                end += 6;
            }
            if !overlaps(i, end, consumed)
                && text.get(i..end).and_then(parse_iso_date_prefix).is_some()
            {
                let raw = text[i..end].to_owned();
                found.push((i, end, raw.clone(), raw));
                i = end;
                continue;
            }
        }
        i += 1;
    }

    // Relative context shifts ("that day", "next day", "the next day", "N hours later", "N minutes later")
    let ref_date = event_dt
        .map(DateTime::date)
        .or(focus_date)
        .unwrap_or_else(|| anchor.date());
    let ref_dt = event_dt.unwrap_or_else(|| {
        focus_date.map_or(anchor, |d| {
            d.to_datetime(Time::new(9, 0, 0, 0).expect("valid time"))
        })
    });

    for (phrase, days_offset) in [
        ("the next day", 1i64),
        ("next day", 1i64),
        ("that day", 0i64),
        ("tomorrow", 1i64),
        ("yesterday", -1i64),
        ("today", 0i64),
    ] {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(phrase) {
            let start = search_from + pos;
            let end = start + phrase.len();
            let left_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let right_ok = end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok
                && right_ok
                && !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                let base = if phrase == "that day" || phrase.contains("next day") {
                    ref_date
                } else {
                    anchor.date()
                };
                if let Ok(resolved) = base.checked_add(days_offset.days()) {
                    found.push((
                        start,
                        end,
                        text[start..end].to_owned(),
                        resolved.to_string(),
                    ));
                }
            }
            search_from = end;
        }
    }

    // "N hours later" / "N minutes later" / "in N days"
    for (unit, multiplier_mins, is_days) in [
        ("hours later", 60i64, false),
        ("hour later", 60i64, false),
        ("minutes later", 1i64, false),
        ("minute later", 1i64, false),
        ("mins later", 1i64, false),
    ] {
        let mut pos = 0;
        while let Some(hit) = lower[pos..].find(unit) {
            let unit_start = pos + hit;
            let unit_end = unit_start + unit.len();
            let prefix = lower[..unit_start].trim_end();
            let num_start = prefix
                .rfind(|c: char| !c.is_ascii_digit())
                .map_or(0, |p| p + 1);
            if num_start < prefix.len()
                && let Ok(n) = prefix[num_start..].parse::<i64>()
                && !overlaps(num_start, unit_end, consumed)
                && !found
                    .iter()
                    .any(|(s, e, _, _)| num_start < *e && unit_end > *s)
            {
                let _ = is_days;
                if let Ok(shifted) = ref_dt.checked_add((n * multiplier_mins).minutes()) {
                    let norm = format!(
                        "{}T{:02}:{:02}",
                        shifted.date(),
                        shifted.hour(),
                        shifted.minute()
                    );
                    found.push((
                        num_start,
                        unit_end,
                        text[num_start..unit_end].to_owned(),
                        norm,
                    ));
                }
            }
            pos = unit_end;
        }
    }

    // "next <weekday>"
    for (name, wd) in [
        ("next monday", Weekday::Monday),
        ("next tuesday", Weekday::Tuesday),
        ("next wednesday", Weekday::Wednesday),
        ("next thursday", Weekday::Thursday),
        ("next friday", Weekday::Friday),
        ("next saturday", Weekday::Saturday),
        ("next sunday", Weekday::Sunday),
    ] {
        if let Some(start) = lower.find(name) {
            let end = start + name.len();
            if !overlaps(start, end, consumed)
                && !found.iter().any(|(s, e, _, _)| start < *e && end > *s)
            {
                let mut d = anchor.date();
                for step in 1..=7i64 {
                    if let Ok(cand) = d.checked_add(step.days())
                        && cand.weekday() == wd
                    {
                        d = cand;
                        break;
                    }
                }
                found.push((start, end, text[start..end].to_owned(), d.to_string()));
            }
        }
    }

    // Clock times like "3pm", "3:30 pm", "14:00"
    let mut ti = 0;
    while ti < bytes.len() {
        if bytes[ti].is_ascii_digit() && (ti == 0 || !bytes[ti - 1].is_ascii_alphanumeric()) {
            let start = ti;
            let mut p = ti;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            let hour_str = &text[start..p];
            let mut min_val = 0i8;
            let mut has_colon = false;
            if p < bytes.len() && bytes[p] == b':' {
                let mstart = p + 1;
                if mstart + 2 <= bytes.len()
                    && bytes[mstart].is_ascii_digit()
                    && bytes[mstart + 1].is_ascii_digit()
                    && let Ok(m) = text[mstart..mstart + 2].parse::<i8>()
                {
                    min_val = m;
                    p = mstart + 2;
                    has_colon = true;
                }
            }
            let mut ampm_p = p;
            while ampm_p < bytes.len() && bytes[ampm_p] == b' ' {
                ampm_p += 1;
            }
            let mut ampm = None;
            if let Some(tag) = text.get(ampm_p..ampm_p.saturating_add(2)) {
                let tag = tag.to_ascii_lowercase();
                if (tag == "am" || tag == "pm")
                    && (ampm_p + 2 == bytes.len() || !bytes[ampm_p + 2].is_ascii_alphanumeric())
                {
                    ampm = Some(tag);
                    p = ampm_p + 2;
                }
            }
            if (has_colon || ampm.is_some())
                && let Ok(mut hour) = hour_str.parse::<i8>()
            {
                if let Some(tag) = ampm {
                    if tag == "pm" && hour < 12 {
                        hour += 12;
                    } else if tag == "am" && hour == 12 {
                        hour = 0;
                    }
                }
                if (0..=23).contains(&hour)
                    && (0..=59).contains(&min_val)
                    && !overlaps(start, p, consumed)
                    && !found.iter().any(|(s, e, _, _)| start < *e && p > *s)
                {
                    found.push((
                        start,
                        p,
                        text[start..p].to_owned(),
                        format!("{ref_date}T{hour:02}:{min_val:02}"),
                    ));
                    ti = p;
                    continue;
                }
            }
            ti = p.max(ti + 1);
        } else {
            ti += 1;
        }
    }

    found.sort_by_key(|(s, _, _, _)| *s);
    found
}

fn find_phones(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if (bytes[i] == b'+' || bytes[i] == b'(' || bytes[i].is_ascii_digit())
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let start = i;
            let mut end = i;
            let mut digits = 0usize;
            let mut has_sep = false;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_digit() {
                    digits += 1;
                    end += 1;
                } else if matches!(b, b'-' | b' ' | b'(' | b')' | b'.')
                    || (b == b'+' && end == start)
                {
                    if b != b'+' {
                        has_sep = true;
                    }
                    end += 1;
                } else {
                    break;
                }
            }
            while end > start && !bytes[end - 1].is_ascii_digit() {
                end -= 1;
            }
            let raw = &text[start..end];
            if (7..=15).contains(&digits)
                && (has_sep || raw.starts_with('+'))
                && !overlaps(start, end, consumed)
            {
                let mut norm = String::new();
                if raw.starts_with('+') {
                    norm.push('+');
                }
                for c in raw.chars() {
                    if c.is_ascii_digit() {
                        norm.push(c);
                    }
                }
                found.push((start, end, raw.to_owned(), norm));
                i = end;
                continue;
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    found
}

fn find_numbers(text: &str, consumed: &[(usize, usize)]) -> Vec<(usize, usize, String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            let mut end = i;
            while end < bytes.len()
                && (bytes[end].is_ascii_digit() || bytes[end] == b'.' || bytes[end] == b',')
            {
                end += 1;
            }
            while end > start && matches!(bytes[end - 1], b'.' | b',') {
                end -= 1;
            }
            if !overlaps(start, end, consumed) {
                let num_clean = text[start..end].replace(',', "");
                if num_clean.parse::<f64>().is_ok() {
                    let mut full_end = end;
                    let mut unit = String::new();
                    let mut ws = end;
                    while ws < bytes.len() && bytes[ws] == b' ' {
                        ws += 1;
                    }
                    let mut wend = ws;
                    while wend < bytes.len()
                        && (bytes[wend].is_ascii_alphabetic() || bytes[wend] == b'%')
                    {
                        wend += 1;
                    }
                    if wend > ws {
                        let cand = text[ws..wend].to_ascii_lowercase();
                        if matches!(
                            cand.as_str(),
                            "km" | "mi"
                                | "miles"
                                | "mile"
                                | "min"
                                | "mins"
                                | "minutes"
                                | "hr"
                                | "hrs"
                                | "hour"
                                | "hours"
                                | "kg"
                                | "lb"
                                | "lbs"
                                | "days"
                                | "day"
                                | "ml"
                                | "oz"
                                | "%"
                        ) {
                            unit = cand;
                            full_end = wend;
                        }
                    }
                    let norm = if unit.is_empty() {
                        num_clean
                    } else {
                        format!("{num_clean} {unit}")
                    };
                    found.push((start, full_end, text[start..full_end].to_owned(), norm));
                    i = full_end;
                    continue;
                }
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    found
}

#[derive(Debug)]
struct DocEntry {
    id: String,
    app: String,
    tokens: Vec<String>,
    trigrams: BTreeSet<String>,
    is_guide: bool,
}

fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            cur.extend(ch.to_lowercase());
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn char_trigrams(text: &str) -> BTreeSet<String> {
    let clean: Vec<char> = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                ' '
            }
        })
        .collect();
    let mut out = BTreeSet::new();
    if clean.len() < 3 {
        if !clean.is_empty() {
            out.insert(clean.into_iter().collect());
        }
        return out;
    }
    for win in clean.windows(3) {
        out.insert(win.iter().collect());
    }
    out
}

#[derive(Debug)]
struct SchemaVectors {
    base: Option<String>,
    component: Vec<f32>,
    vectors: BTreeMap<String, Vec<f32>>,
}

#[derive(Debug)]
struct RetrievalIndex {
    docs: Vec<DocEntry>,
    df: BTreeMap<String, usize>,
    avg_dl: f32,
    embeddings: Mutex<Option<Arc<SchemaVectors>>>,
}

fn sif_vector(
    words: &[String],
    df: &BTreeMap<String, usize>,
    n_docs: usize,
    mut embedding: impl FnMut(&str) -> Option<Vec<f32>>,
) -> Option<Vec<f32>> {
    let mut sum = Vec::new();
    for word in words {
        let Some(row) = embedding(word) else { continue };
        if sum.is_empty() {
            sum.resize(row.len(), 0.0);
        }
        if sum.len() != row.len() {
            return None;
        }
        let freq = df.get(word).copied().unwrap_or(1) as f32 / n_docs.max(1) as f32;
        let weight = 0.05 / (0.05 + freq);
        for (value, component) in sum.iter_mut().zip(row) {
            *value += weight * component;
        }
    }
    normalize(&mut sum).then_some(sum)
}

fn normalize(values: &mut [f32]) -> bool {
    let norm = dot(values, values).sqrt();
    if !norm.is_finite() || norm <= f32::EPSILON {
        return false;
    }
    for value in values {
        *value /= norm;
    }
    true
}

fn dot(lhs: &[f32], rhs: &[f32]) -> f32 {
    lhs.iter().zip(rhs).map(|(a, b)| a * b).sum()
}

fn common_component(rows: &BTreeMap<String, Vec<f32>>) -> Vec<f32> {
    let Some(first) = rows.values().next() else {
        return Vec::new();
    };
    if rows.len() < 2 {
        return Vec::new();
    }
    let mut axis = first.clone();
    // Power iteration on XᵀX uses only O(embedding width) auxiliary storage.
    for _ in 0..8 {
        let mut next = vec![0.0; axis.len()];
        for row in rows.values() {
            let weight = dot(row, &axis);
            for (x, v) in next.iter_mut().zip(row) {
                *x += weight * v;
            }
        }
        if !normalize(&mut next) {
            return Vec::new();
        }
        axis = next;
    }
    axis
}

fn remove_component(row: &mut [f32], axis: &[f32]) {
    if !axis.is_empty() {
        let weight = dot(row, axis);
        for (value, basis) in row.iter_mut().zip(axis) {
            *value -= weight * basis;
        }
        let _ = normalize(row);
    }
}

impl RetrievalIndex {
    fn new(catalog: &CatalogManifest) -> Self {
        let mut docs =
            Vec::with_capacity(catalog.actions.len() + catalog.reads.len() + catalog.guides.len());
        for a in &catalog.actions {
            let text = format!("{} {} {}", a.app, a.op, a.render_micro_card());
            docs.push(DocEntry {
                id: a.op.clone(),
                app: a.app.clone(),
                tokens: tokenize(&text),
                trigrams: char_trigrams(&text),
                is_guide: false,
            });
        }
        for r in &catalog.reads {
            let text = format!("{} {} {}", r.app, r.kind, r.render_micro_card());
            docs.push(DocEntry {
                id: r.kind.clone(),
                app: r.app.clone(),
                tokens: tokenize(&text),
                trigrams: char_trigrams(&text),
                is_guide: false,
            });
        }
        for g in &catalog.guides {
            let text = format!("{} {} {} {}", g.app, g.id, g.title, g.gloss);
            docs.push(DocEntry {
                id: g.id.clone(),
                app: g.app.clone(),
                tokens: tokenize(&text),
                trigrams: char_trigrams(&text),
                is_guide: true,
            });
        }

        let n_docs = docs.len();
        let mut df: BTreeMap<String, usize> = BTreeMap::new();
        let mut total_len = 0usize;
        for doc in &docs {
            total_len += doc.tokens.len();
            let uniq: BTreeSet<&String> = doc.tokens.iter().collect();
            for tok in uniq {
                *df.entry(tok.clone()).or_insert(0) += 1;
            }
        }
        let avg_dl = total_len.max(1) as f32 / n_docs.max(1) as f32;
        Self {
            docs,
            df,
            avg_dl,
            embeddings: Mutex::new(None),
        }
    }

    fn schema_vectors(&self, model: &dyn Model) -> Arc<SchemaVectors> {
        let base = model
            .cartridge_key("", LoraMode::Off)
            .map(|key| key.base_sha256);
        let mut cache = self
            .embeddings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(previous) = cache.as_ref()
            && base.is_some()
            && previous.base == base
        {
            return Arc::clone(previous);
        }
        let vocabulary: BTreeMap<_, _> = self
            .df
            .keys()
            .filter_map(|word| model.token_embedding(word).map(|vec| (word.as_str(), vec)))
            .collect();
        let mut vectors: BTreeMap<_, _> = self
            .docs
            .iter()
            .filter_map(|doc| {
                sif_vector(&doc.tokens, &self.df, self.docs.len(), |word| {
                    vocabulary.get(word).cloned()
                })
                .map(|vec| (doc.id.clone(), vec))
            })
            .collect();
        let component = common_component(&vectors);
        for vec in vectors.values_mut() {
            remove_component(vec, &component);
        }
        let schema = Arc::new(SchemaVectors {
            base,
            component,
            vectors,
        });
        // Cache only public schema vectors from a model with a stable weight identity.
        if schema.base.is_some() {
            *cache = Some(Arc::clone(&schema));
        }
        schema
    }

    fn retrieve(
        &self,
        user_text: &str,
        ocr_lines: &[String],
        scope: Option<&str>,
        catalog: &CatalogManifest,
        model: Option<&dyn Model>,
    ) -> Vec<String> {
        let mut query_text = user_text.to_owned();
        for line in ocr_lines.iter().take(12) {
            query_text.push(' ');
            query_text.extend(line.chars().take(80));
        }
        let mut seen = BTreeSet::new();
        // A receipt may have hundreds of repeated amounts or product names. Read each distinct
        // embedding at most once, and bound first-pass retrieval independently of OCR length.
        let q_tokens: Vec<_> = tokenize(&query_text)
            .into_iter()
            .filter(|word| seen.insert(word.clone()))
            .take(64)
            .collect();
        let query_words: BTreeSet<&str> = q_tokens.iter().map(String::as_str).collect();
        let wants_read = [
            "show", "find", "list", "which", "who", "when", "how", "upcoming", "search",
        ]
        .iter()
        .any(|s| query_words.contains(s));
        let wants_write = [
            "add", "create", "remind", "set", "schedule", "log", "save", "record",
        ]
        .iter()
        .any(|s| query_words.contains(s));
        let q_trigrams = char_trigrams(&query_text);
        let locker_intent = ["password", "passkey", "locker", "totp", "2fa", "secret"]
            .iter()
            .any(|s| query_words.contains(s));
        let n_docs = self.docs.len();
        let mut query_vector = model.and_then(|model| {
            sif_vector(&q_tokens, &self.df, n_docs, |word| {
                model.token_embedding(word)
            })
        });
        let semantics = query_vector
            .as_ref()
            .and_then(|_| model.map(|model| self.schema_vectors(model)));
        if let (Some(query), Some(schema)) = (&mut query_vector, &semantics) {
            remove_component(query, &schema.component);
        }
        let normalized = query_text.to_lowercase();
        let k1 = 1.2f32;
        let b = 0.75f32;

        let mut scored: Vec<(f32, String)> = self
            .docs
            .iter()
            .map(|doc| {
                let dl = doc.tokens.len().max(1) as f32;
                let mut bm25 = 0.0f32;
                for qt in &q_tokens {
                    let tf = doc.tokens.iter().filter(|t| *t == qt).count() as f32;
                    if tf > 0.0 {
                        let df_t = *self.df.get(qt).unwrap_or(&0) as f32;
                        let idf = (((n_docs as f32) - df_t + 0.5) / (df_t + 0.5) + 1.0).ln();
                        bm25 += idf * (tf * (k1 + 1.0))
                            / (tf + k1 * (1.0 - b + b * (dl / self.avg_dl)));
                    }
                }
                let bm25_norm = bm25 / (bm25 + 3.0);

                let inter = q_trigrams.intersection(&doc.trigrams).count() as f32;
                let union = q_trigrams.union(&doc.trigrams).count().max(1) as f32;
                let trigram = inter / union;

                let sif = semantics
                    .as_ref()
                    .and_then(|schema| schema.vectors.get(&doc.id))
                    .and_then(|vec| query_vector.as_ref().map(|q| dot(q, vec).max(0.0)))
                    .unwrap_or(0.0);

                let mut score = 0.55 * bm25_norm + 0.22 * trigram + 0.23 * sif;
                if centraid_domain::chat::operation_cues(&doc.id)
                    .iter()
                    .any(|cue| contains_whole_phrase(&normalized, cue))
                {
                    score += 0.7;
                }
                let parts: Vec<_> = doc.id.split(['.', '_', '/']).collect();
                let exact_terms = parts
                    .iter()
                    .filter(|part| query_words.contains(**part))
                    .count();
                score += (exact_terms as f32) * 0.15;
                if parts.iter().any(|part| matches!(*part, "add" | "create"))
                    && wants_write
                    && (exact_terms > 0 || scope == Some(doc.app.as_str()))
                {
                    score += 0.18;
                }
                if catalog.read(&doc.id).is_some()
                    && wants_read
                    && (exact_terms > 0 || scope == Some(doc.app.as_str()))
                {
                    score += 0.23;
                }
                if scope == Some(doc.app.as_str()) {
                    score += 0.12;
                }
                if locker_intent && doc.is_guide && doc.app == "locker" {
                    score += 0.50;
                }
                (score, doc.id.clone())
            })
            .collect();

        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });

        let mut chosen = Vec::new();
        for (_, seed) in scored {
            if chosen.contains(&seed) {
                continue;
            }
            let mut family = vec![seed];
            let mut next = 0;
            while next < family.len() {
                for sibling in catalog.siblings_for(&family[next]) {
                    if !family.iter().any(|id| id == sibling)
                        && !chosen.iter().any(|id| id == sibling)
                    {
                        family.push(sibling.to_owned());
                    }
                }
                next += 1;
            }
            if chosen.len() + family.len() <= TOP_K_CANDIDATES {
                chosen.extend(family);
            }
            if chosen.len() == TOP_K_CANDIDATES {
                break;
            }
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_receipt_lines_keep_separate_amount_handles_across_the_user_and_image() {
        let g = PreGrounder::new().ground_with_catalog(
            "I paid $12",
            &["Tea $12".into(), "Tea $12".into()],
            &SessionState::default(),
            compiled_manifest(),
            &[],
            None,
            "UTC",
            None,
        );
        let prompt = g.render_dynamic_prompt();
        assert!(prompt.contains("Tea @m2\nTea @m3\nI paid @m1"));
    }

    #[test]
    fn embedding_only_synonyms_reach_an_unkeyed_model_without_touching_member_history() {
        struct Words;
        impl Model for Words {
            fn generate(
                &self,
                _: &crate::model::GenerateRequest,
                _: &mut dyn FnMut(&str),
            ) -> Result<crate::model::GenerateOutput, crate::model::ModelError> {
                unreachable!()
            }
            fn has_vision(&self) -> bool {
                false
            }
            fn has_adapter(&self) -> bool {
                false
            }
            fn token_embedding(&self, word: &str) -> Option<Vec<f32>> {
                match word {
                    "canine" | "puppy" => Some(vec![0., 1.]),
                    "table" => Some(vec![1., 0.]),
                    _ => None,
                }
            }
        }
        let mut catalog = CatalogManifest::empty();
        for n in 0..12 {
            catalog.actions.push(crate::manifest::ActionCard {
                op: format!("sample.item{n:02}"),
                app: "samples".into(),
                command: "test".into(),
                gloss: if n == 11 { "puppy" } else { "table" }.into(),
                destructive: false,
                fields: vec![],
            });
        }
        let index = RetrievalIndex::new(&catalog);
        let ranked = index.retrieve("canine", &[], None, &catalog, Some(&Words));
        assert_eq!(ranked.first().map(String::as_str), Some("sample.item11"));
        assert!(index.embeddings.lock().unwrap().is_none());
    }

    #[test]
    fn money_handles_preserve_precision_sign_and_currency_exponent() {
        let values = prior_money(
            "USD 9007199254740993.01, -$1.25 and 2.345 KWD; 30 JPY; 4.0001 CLF; ₹1,23,456.78; 12,50 EUR.",
        );
        assert_eq!(
            values,
            [
                "9007199254740993.01 USD",
                "-1.25 USD",
                "2.345 KWD",
                "30 JPY",
                "4.0001 CLF",
                "123456.78 INR",
                "12.50 EUR"
            ]
        );
        assert!(prior_money("$1.234 and 10.5 JPY").is_empty());
    }

    #[test]
    fn ordinary_member_requests_offer_the_real_action_read_or_guide_and_all_companions() {
        let catalog = compiled_manifest();
        let state = SessionState::default();
        for (ask, op) in [
            ("Remind me tomorrow to buy tea", "task.add"),
            ("Show my notes", "note"),
            ("Open Locker for my password", "locker.wall"),
            ("I spent $8.50 on lunch", "txn.add"),
            ("Schedule a meeting tomorrow", "event.propose"),
        ] {
            let g = PreGrounder::new().ground_with_catalog(
                ask,
                &[],
                &state,
                catalog,
                &[],
                None,
                "UTC",
                Some("2026-12-01T09:00"),
            );
            assert!(
                g.candidate_ops.iter().any(|id| id == op),
                "{ask}: {:?}",
                g.candidate_ops
            );
            assert!(g.candidate_ops.len() <= TOP_K_CANDIDATES);
            for id in &g.candidate_ops {
                for sibling in catalog.siblings_for(id) {
                    assert!(
                        g.candidate_ops.iter().any(|cand| cand == sibling),
                        "{id} misses {sibling}"
                    );
                }
            }
            let grammar = crate::grammar::compile_provenance_gbnf_with_state(&g, catalog, &state);
            assert!(grammar.contains(op));
        }
    }

    #[test]
    fn duplicate_exact_names_need_choices_and_a_deleted_row_is_never_an_option() {
        let state = SessionState::default();
        let hit = |id: &str| CeixHit {
            kind: "person".into(),
            entity_id: id.into(),
            title: "Élodie".into(),
            exact: true,
        };
        let (entities, ambiguous) =
            link_entities("Call Élodie", &state, &[hit("a"), hit("b")], None);
        assert_eq!(ambiguous[0].candidates.len(), 2);
        let mut state = SessionState {
            salience_ring: entities,
            ..SessionState::default()
        };
        state.salience_ring[0].deleted = true;
        let grounded = PreGrounder::new().ground_with_catalog(
            "Call Élodie",
            &[],
            &state,
            compiled_manifest(),
            &[],
            None,
            "UTC",
            None,
        );
        assert!(grounded.ambiguous.is_empty());
        assert!(
            !crate::grammar::compile_provenance_gbnf_with_state(
                &grounded,
                compiled_manifest(),
                &state
            )
            .contains("\"@e1\"")
        );
    }

    #[test]
    fn extracts_money_dates_relative_shifts_phones_emails_and_numbers() {
        let state = SessionState {
            date_focus: Some("2026-12-01".to_owned()),
            prev_money: vec!["19.99 USD".to_owned()],
            ..SessionState::default()
        };
        let focus = ScreenFocus {
            event_start_iso: Some("2026-12-01T14:00".to_owned()),
            ..ScreenFocus::default()
        };
        let g = PreGrounder::new().ground_with_catalog(
            "Email alex@example.com or call +1 (555) 123-4567 about $45.50, 2 hours later, 5 km",
            &["Receipt total $12.00".to_owned()],
            &state,
            compiled_manifest(),
            &[],
            Some(&focus),
            "UTC",
            Some("2026-12-01T09:00"),
        );

        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@em1" && v.normalized == "alex@example.com")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@p1" && v.normalized == "+15551234567")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m1" && v.normalized == "45.50 USD")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m2" && v.normalized == "12.00 USD")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m_prev1" && v.normalized == "19.99 USD")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.kind == ValueKind::Date && v.normalized == "2026-12-01T16:00")
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.kind == ValueKind::Number && v.normalized == "5 km")
        );
    }

    #[test]
    fn links_homonyms_as_ambiguous_and_exact_full_name_as_exact() {
        let state = SessionState::default();
        let hits = vec![
            CeixHit {
                kind: "person".to_owned(),
                entity_id: "p1".to_owned(),
                title: "Alex Chen".to_owned(),
                exact: false,
            },
            CeixHit {
                kind: "person".to_owned(),
                entity_id: "p2".to_owned(),
                title: "Alex Rivera".to_owned(),
                exact: false,
            },
        ];
        let g = PreGrounder::new().ground_with_catalog(
            "Had coffee with Alex",
            &[],
            &state,
            compiled_manifest(),
            &hits,
            None,
            "UTC",
            Some("2026-12-01T09:00"),
        );
        assert_eq!(g.ambiguous.len(), 1);
        assert_eq!(g.ambiguous[0].handle, "@?1");
        assert_eq!(g.ambiguous[0].candidates.len(), 2);
        let rendered = g.render_dynamic_prompt();
        assert!(rendered.contains("@?1=alex[AMBIGUOUS: @e1, @e2]"));

        let g_exact = PreGrounder::new().ground_with_catalog(
            "Had coffee with Alex Chen",
            &[],
            &state,
            compiled_manifest(),
            &hits,
            None,
            "UTC",
            Some("2026-12-01T09:00"),
        );
        assert!(g_exact.ambiguous.is_empty());
        assert!(
            g_exact
                .entities
                .iter()
                .any(|e| e.title == "Alex Chen" && e.exact)
        );
    }
}
