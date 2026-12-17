mod extract;
mod prompt;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::manifest::{CatalogManifest, compiled_manifest};
use crate::state::{EntityHandle, SALIENCE_RING_CAP, SessionState};

pub(crate) use extract::prior_money;
pub use prompt::CONTEXT_TOKEN_BUDGET;

use extract::extract_values;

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
    #[serde(default)]
    pub from_prior_reply: bool,
    #[serde(default)]
    pub from_ocr: bool,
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
}

impl GroundedTurn {
    fn date_refs(ir: &crate::ir::IntentIr) -> BTreeSet<String> {
        Self::collect_value_refs(ir)
            .into_iter()
            .filter(|h| h.starts_with("@d"))
            .collect()
    }

    pub(crate) fn collect_value_refs(ir: &crate::ir::IntentIr) -> BTreeSet<String> {
        use crate::ir::{CalcSource, ChatSource, Handle, IntentIr, QueryCall, SlotValue};
        let mut refs = BTreeSet::new();
        fn add_handle(h: &Handle, refs: &mut BTreeSet<String>) {
            match h {
                Handle::Date(s)
                | Handle::Money(s)
                | Handle::Number(s)
                | Handle::Phone(s)
                | Handle::Email(s) => {
                    refs.insert(s.clone());
                }
                _ => {}
            }
        }
        fn add_slot(v: &SlotValue, refs: &mut BTreeSet<String>) {
            match v {
                SlotValue::Handle(h) => add_handle(h, refs),
                SlotValue::HandleList(list) => {
                    for h in list {
                        add_handle(h, refs);
                    }
                }
                SlotValue::Find(q) => add_query(q, refs),
                _ => {}
            }
        }
        fn add_query(q: &QueryCall, refs: &mut BTreeSet<String>) {
            for v in q.filters.values() {
                add_slot(v, refs);
            }
        }
        match ir {
            IntentIr::Do(calls) => {
                for call in calls {
                    for v in call.slots.values() {
                        add_slot(v, &mut refs);
                    }
                }
            }
            IntentIr::Find(query) => add_query(query, &mut refs),
            IntentIr::Calc(calc) => {
                if let CalcSource::Find(q) = &calc.source {
                    add_query(q, &mut refs);
                }
            }
            IntentIr::Chat(chat) => {
                if let Some(ChatSource::Find(q)) = &chat.source {
                    add_query(q, &mut refs);
                }
            }
            IntentIr::Math(math) => {
                for tok in math
                    .expr
                    .split(|c: char| !(c.is_alphanumeric() || c == '@'))
                {
                    if tok.starts_with('@') {
                        refs.insert(tok.to_owned());
                    }
                }
            }
            IntentIr::More { .. } | IntentIr::Open(_) | IntentIr::Undo | IntentIr::Cancel => {}
        }
        refs
    }

    pub(crate) fn collect_entity_refs(ir: &crate::ir::IntentIr) -> BTreeSet<String> {
        use crate::ir::{CalcSource, ChatSource, Handle, IntentIr, QueryCall, SlotValue};
        let mut refs = BTreeSet::new();
        fn add_slot(v: &SlotValue, refs: &mut BTreeSet<String>) {
            match v {
                SlotValue::Handle(Handle::Entity(h) | Handle::Ambiguous(h)) => {
                    refs.insert(h.clone());
                }
                SlotValue::HandleList(list) => {
                    for h in list {
                        if let Handle::Entity(id) | Handle::Ambiguous(id) = h {
                            refs.insert(id.clone());
                        }
                    }
                }
                SlotValue::Find(q) => add_query(q, refs),
                _ => {}
            }
        }
        fn add_query(q: &QueryCall, refs: &mut BTreeSet<String>) {
            for v in q.filters.values() {
                add_slot(v, refs);
            }
        }
        match ir {
            IntentIr::Do(calls) => {
                for call in calls {
                    for v in call.slots.values() {
                        add_slot(v, &mut refs);
                    }
                }
            }
            IntentIr::Find(q) => add_query(q, &mut refs),
            IntentIr::Calc(c) => {
                if let CalcSource::Find(q) = &c.source {
                    add_query(q, &mut refs);
                }
            }
            IntentIr::Chat(c) => match &c.source {
                Some(ChatSource::Handle(Handle::Entity(h))) => {
                    refs.insert(h.clone());
                }
                Some(ChatSource::Find(q)) => add_query(q, &mut refs),
                _ => {}
            },
            _ => {}
        }
        refs
    }

    fn collect_text_literals(ir: &crate::ir::IntentIr) -> Vec<String> {
        use crate::ir::{CalcSource, ChatSource, IntentIr, QueryCall, SlotValue};
        let mut out = Vec::new();
        fn add_slot(v: &SlotValue, out: &mut Vec<String>) {
            match v {
                SlotValue::Text(s) | SlotValue::Enum(s) => out.push(s.to_lowercase()),
                SlotValue::Find(q) => add_query(q, out),
                _ => {}
            }
        }
        fn add_query(q: &QueryCall, out: &mut Vec<String>) {
            for v in q.filters.values() {
                add_slot(v, out);
            }
        }
        match ir {
            IntentIr::Do(calls) => {
                for call in calls {
                    for v in call.slots.values() {
                        add_slot(v, &mut out);
                    }
                }
            }
            IntentIr::Find(q) => add_query(q, &mut out),
            IntentIr::Calc(c) => {
                if let CalcSource::Find(q) = &c.source {
                    add_query(q, &mut out);
                }
            }
            IntentIr::Chat(c) => {
                if let Some(ChatSource::Find(q)) = &c.source {
                    add_query(q, &mut out);
                }
            }
            _ => {}
        }
        out
    }

    pub(crate) fn reuses_prior_set(ir: &crate::ir::IntentIr) -> bool {
        use crate::ir::{CalcSource, ChatSource, Handle, IntentIr};
        match ir {
            IntentIr::Calc(calc) => matches!(calc.source, CalcSource::Set(_)),
            IntentIr::Find(q) => matches!(q.within, Some(Handle::Set(_))),
            IntentIr::Chat(chat) => {
                matches!(chat.source, Some(ChatSource::Handle(Handle::Set(_))))
            }
            IntentIr::Do(calls) => calls.iter().any(|c| {
                c.slots.values().any(|v| match v {
                    crate::ir::SlotValue::Handle(Handle::Set(_)) => true,
                    crate::ir::SlotValue::Find(q) => matches!(q.within, Some(Handle::Set(_))),
                    _ => false,
                })
            }),
            _ => false,
        }
    }

    pub(crate) fn unused_grounded_values(
        &self,
        ir: &crate::ir::IntentIr,
        catalog: &CatalogManifest,
    ) -> Vec<&ExtractedValue> {
        use crate::ir::{CalcSource, ChatSource, IntentIr};
        use crate::manifest::FieldType;

        let reuses_set = Self::reuses_prior_set(ir);
        let used = Self::collect_value_refs(ir);
        let used_entities = Self::collect_entity_refs(ir);
        let text_literals = Self::collect_text_literals(ir);
        let referenced_titles: Vec<String> = self
            .entities
            .iter()
            .filter(|e| used_entities.contains(&e.handle))
            .map(|e| e.title.to_lowercase())
            .collect();

        let (check_dates, check_numbers) = if reuses_set {
            (true, true)
        } else {
            match ir {
                IntentIr::Find(_)
                | IntentIr::Chat(crate::ir::ChatCall {
                    source: Some(ChatSource::Find(_)),
                    ..
                }) => (true, false),
                IntentIr::Calc(c) => (true, matches!(c.source, CalcSource::Set(_))),
                IntentIr::Math(_) => (false, true),
                IntentIr::Do(calls) => {
                    let wants_date = calls.iter().any(|c| {
                        catalog.action(&c.op).is_some_and(|a| {
                            a.fields.iter().any(|f| f.field_type == FieldType::Date)
                        })
                    });
                    let wants_num = calls.iter().any(|c| {
                        catalog.action(&c.op).is_some_and(|a| {
                            a.fields.iter().any(|f| {
                                matches!(f.field_type, FieldType::Number | FieldType::Money)
                            })
                        })
                    });
                    (wants_date, wants_num)
                }
                _ => (false, false),
            }
        };

        self.values
            .iter()
            .filter(|v| !v.from_prior_reply && !v.from_ocr && !used.contains(&v.handle))
            .filter(|v| match v.kind {
                ValueKind::Date if check_dates => {
                    let raw_l = v.raw.to_lowercase();
                    !referenced_titles.iter().any(|t| t.contains(&raw_l))
                }
                ValueKind::Number if check_numbers => {
                    let has_unit = v.normalized.contains(' ')
                        || v.raw.trim().ends_with('%')
                        || matches!(ir, IntentIr::Math(_))
                        || reuses_set;
                    if !has_unit {
                        return false;
                    }
                    let raw_l = v.raw.to_lowercase();
                    !text_literals.iter().any(|t| t.contains(&raw_l))
                        && !referenced_titles.iter().any(|t| t.contains(&raw_l))
                }
                _ => false,
            })
            .collect()
    }

    pub(crate) fn date_anchor(&self, ir: &crate::ir::IntentIr) -> Option<String> {
        let refs = Self::date_refs(ir);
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
}

#[derive(Debug, Default)]
pub struct PreGrounder;

impl PreGrounder {
    #[must_use]
    pub fn new() -> Self {
        Self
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
        _catalog: &CatalogManifest,
        ceix_hits: &[CeixHit],
        focus: Option<&ScreenFocus>,
        tz: &str,
        now_iso: Option<&str>,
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
        }
    }
}

pub(crate) fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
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
    let health_topic_switch = !ordered_reference
        && !["that", "this", "him", "her", "same"]
            .iter()
            .any(|word| contains_whole_phrase(&lower_text, word))
        && (lower_text.contains("heart rate")
            || lower_text.contains("resting heart")
            || contains_whole_phrase(&lower_text, "rhr")
            || contains_whole_phrase(&lower_text, "steps")
            || contains_whole_phrase(&lower_text, "sleep")
            || contains_whole_phrase(&lower_text, "slept"));
    if let Some(ent) = &state.focus_entity
        && !ent.deleted
        && (!health_topic_switch || matches!(ent.kind.as_str(), "daily_figure" | "workout"))
    {
        push_unique(ent.clone(), false);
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
    if !health_topic_switch {
        for ent in &state.salience_ring {
            push_unique(ent.clone(), false);
        }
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

    let mut seen_groups: Vec<std::collections::BTreeSet<String>> = ambiguous
        .iter()
        .map(|g| {
            g.candidates
                .iter()
                .map(|c| c.entity_id.clone())
                .collect::<std::collections::BTreeSet<_>>()
        })
        .collect();

    const TOKEN_STOPWORDS: &[&str] = &[
        "the",
        "and",
        "for",
        "with",
        "from",
        "this",
        "that",
        "delete",
        "cancel",
        "remove",
        "trash",
        "move",
        "edit",
        "show",
        "find",
        "open",
        "add",
        "create",
        "task",
        "tasks",
        "reminder",
        "reminders",
        "note",
        "notes",
        "event",
        "events",
        "appointment",
        "meeting",
        "calendar",
        "list",
        "lists",
        "person",
        "contact",
        "photo",
        "photos",
        "document",
        "doc",
        "docs",
        "workout",
        "account",
        "transaction",
        "budget",
    ];

    let mut by_kind_token: BTreeMap<(String, String), Vec<EntityHandle>> = BTreeMap::new();
    for ent in merged
        .iter()
        .filter(|ent| !ent.deleted && !ent.kind.is_empty())
    {
        let mut seen_tokens = std::collections::BTreeSet::new();
        for raw_word in ent.title.split_whitespace() {
            let token = raw_word
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            if token.len() < 3
                || !token.chars().any(char::is_alphabetic)
                || TOKEN_STOPWORDS.contains(&token.as_str())
                || !seen_tokens.insert(token.clone())
            {
                continue;
            }
            if contains_whole_phrase(&lower_text, &token) {
                by_kind_token
                    .entry((ent.kind.clone(), token))
                    .or_default()
                    .push(ent.clone());
            }
        }
    }

    for ((_, surface), group) in by_kind_token {
        if group.len() < 2 {
            continue;
        }
        let exact: Vec<_> = group.iter().filter(|ent| ent.exact).collect();
        let duplicate_title = exact.iter().enumerate().any(|(i, ent)| {
            exact[i + 1..]
                .iter()
                .any(|other| other.title.to_lowercase() == ent.title.to_lowercase())
        });
        if exact.is_empty() || duplicate_title {
            let ids: std::collections::BTreeSet<String> =
                group.iter().map(|c| c.entity_id.clone()).collect();
            if seen_groups.contains(&ids) {
                continue;
            }
            seen_groups.push(ids);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_text_and_ocr_lines_are_never_mutated_while_values_stay_indexed() {
        let g = PreGrounder::new().ground_with_catalog(
            "Create note 2026 Q4 Goals and compute 15 * 12 for $12",
            &["Tea $12".into(), "Tea $12".into()],
            &SessionState::default(),
            compiled_manifest(),
            &[],
            None,
            "UTC",
            None,
        );
        let prompt = g.render_dynamic_prompt();
        assert!(prompt.contains("OCR:\nTea $12\nTea $12\n"));
        assert!(prompt.contains("Create note 2026 Q4 Goals and compute 15 * 12 for $12"));
        assert!(prompt.contains("@m1=12.00 USD"));
        assert!(prompt.contains("@m2=12.00 USD"));
        assert!(prompt.contains("@m3=12.00 USD"));
    }

    #[test]
    fn optional_schema_fields_are_never_hidden_in_rendered_micro_cards() {
        let catalog = compiled_manifest();
        let state = SessionState::default();
        let g = PreGrounder::new().ground_with_catalog(
            "Remind me to buy milk",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T09:00"),
        );
        let static_prefix = crate::state::static_system_prefix();
        assert!(static_prefix.contains("task.add("));
        assert!(static_prefix.contains("due:d"));
        assert!(static_prefix.contains("description"));
        assert!(
            g.render_for_input(&state, catalog, false)
                .contains("Remind me to buy milk")
        );
    }

    #[test]
    fn split_budget_never_evicts_extra_tools_to_fit_ocr() {
        let mut catalog = compiled_manifest().clone();
        catalog.actions.push(crate::manifest::ActionCard {
            op: "vehicle.log_service".into(),
            app: "vehicles".into(),
            command: "vehicle.log_service".into(),
            gloss: "record maintenance on vehicle".into(),
            destructive: false,
            fields: vec![crate::manifest::FieldCard {
                name: "title".into(),
                field_type: crate::manifest::FieldType::Text,
                required: true,
                cue: None,
            }],
        });
        let state = SessionState::default();
        let ocr: Vec<String> = (0..40)
            .map(|i| format!("Line {i}: item description with extra words to consume tokens"))
            .collect();
        let mut g = PreGrounder::new().ground_with_catalog(
            "Log this receipt",
            &ocr,
            &state,
            &catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T09:00"),
        );
        g.fit_token_budget_for_input(&state, &catalog, false, |s| s.split_whitespace().count());
        assert!(g.ocr_lines.len() < ocr.len());
        let rendered = g.render_for_input(&state, &catalog, false);
        assert!(rendered.contains("EXTRA_TOOLS:"));
        assert!(rendered.contains("vehicle.log_service("));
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
    fn ordinary_member_requests_expose_full_catalog_and_gbnf() {
        let catalog = compiled_manifest();
        let static_prefix = crate::state::static_system_prefix();
        let state = SessionState::default();
        for (ask, op) in [
            ("Remind me tomorrow to buy tea", "task.add"),
            ("Show my notes", "note"),
            ("Open Locker for my password", "locker.wall"),
            ("I spent $8.50 on lunch", "transaction.add"),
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
                static_prefix.contains(op),
                "{ask}: {op} missing from static prefix"
            );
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
                .any(|v| v.handle == "@m1" && v.normalized == "45.50 USD" && !v.from_prior_reply)
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m2" && v.normalized == "12.00 USD" && !v.from_prior_reply)
        );
        assert!(
            g.values
                .iter()
                .any(|v| v.handle == "@m3" && v.normalized == "19.99 USD" && v.from_prior_reply)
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
        let prompt = g.render_dynamic_prompt();
        assert!(prompt.contains("@m3=19.99 USD(prior reply)"));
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
        assert!(rendered.contains("@?1(person)=alex[AMBIGUOUS: @e1, @e2]"));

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

    #[test]
    fn extracts_in_relative_offsets_week_ranges_and_skips_named_weekdays() {
        let state = SessionState::default();
        let cat = compiled_manifest();
        let g_rel = PreGrounder::new().ground_with_catalog(
            "Remind me to take medicine in 2 hours and follow up in 3 days",
            &[],
            &state,
            cat,
            &[],
            None,
            "UTC",
            Some("2026-12-11T10:00"),
        );
        assert!(
            g_rel
                .values
                .iter()
                .any(|v| v.kind == ValueKind::Date && v.normalized == "2026-12-11T12:00"),
            "values: {:?}",
            g_rel.values
        );
        assert!(
            g_rel
                .values
                .iter()
                .any(|v| v.kind == ValueKind::Date && v.normalized == "2026-12-14"),
            "values: {:?}",
            g_rel.values
        );
        assert!(
            !g_rel.values.iter().any(|v| v.kind == ValueKind::Number),
            "unexpected number handles: {:?}",
            g_rel.values
        );

        let g_week = PreGrounder::new().ground_with_catalog(
            "Show tasks due this week vs last week and next week",
            &[],
            &state,
            cat,
            &[],
            None,
            "UTC",
            Some("2026-12-11T10:00"),
        );
        let norms: Vec<&str> = g_week
            .values
            .iter()
            .map(|v| v.normalized.as_str())
            .collect();
        assert_eq!(
            norms,
            vec![
                "2026-12-07..2026-12-13",
                "2026-11-30..2026-12-06",
                "2026-12-14..2026-12-20",
            ]
        );

        let g_named = PreGrounder::new().ground_with_catalog(
            "Create a shopping list named Saturday groceries",
            &[],
            &state,
            cat,
            &[],
            None,
            "UTC",
            Some("2026-12-11T10:00"),
        );
        assert!(
            !g_named.values.iter().any(|v| v.kind == ValueKind::Date),
            "named phrase must not extract bare weekday: {:?}",
            g_named.values
        );

        let g_scheduled = PreGrounder::new().ground_with_catalog(
            "Remind me Saturday",
            &[],
            &state,
            cat,
            &[],
            None,
            "UTC",
            Some("2026-12-11T10:00"),
        );
        assert!(
            g_scheduled
                .values
                .iter()
                .any(|v| v.kind == ValueKind::Date && v.normalized == "2026-12-12")
        );
    }

    #[test]
    fn groups_same_kind_non_first_word_content_token_matches_as_ambiguous() {
        let state = SessionState::default();
        let hits = vec![
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t1".to_owned(),
                title: "Book dentist appointment".to_owned(),
                exact: false,
            },
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t2".to_owned(),
                title: "Call the dentist".to_owned(),
                exact: false,
            },
            CeixHit {
                kind: "event".to_owned(),
                entity_id: "e1".to_owned(),
                title: "Dentist".to_owned(),
                exact: false,
            },
        ];
        let g = PreGrounder::new().ground_with_catalog(
            "Delete my dentist reminder",
            &[],
            &state,
            compiled_manifest(),
            &hits,
            None,
            "UTC",
            Some("2026-12-15T10:00"),
        );
        assert_eq!(g.ambiguous.len(), 1, "ambiguous={:?}", g.ambiguous);
        assert_eq!(g.ambiguous[0].surface, "dentist");
        assert_eq!(g.ambiguous[0].candidates.len(), 2);
        assert!(g.ambiguous[0].candidates.iter().all(|c| c.kind == "task"));
        let rendered = g.render_dynamic_prompt();
        assert!(rendered.contains("@?1(task)=dentist[AMBIGUOUS:"));
    }
}
