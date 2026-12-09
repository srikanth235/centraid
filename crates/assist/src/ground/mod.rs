mod extract;
mod prompt;
mod retrieve;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::manifest::{CatalogManifest, compiled_manifest};
use crate::model::Model;
use crate::state::{EntityHandle, SALIENCE_RING_CAP, SessionState};

pub(crate) use extract::prior_money;
pub use prompt::{CONTEXT_TOKEN_BUDGET, TOOLS_TOKEN_BUDGET};
pub use retrieve::TOP_K_CANDIDATES;

use extract::extract_values;
use retrieve::{RetrievalIndex, contains_whole_phrase};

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
    pub(crate) fn date_anchor(&self, ir: &crate::ir::IntentIr) -> Option<String> {
        use crate::ir::{CalcSource, ChatSource, Handle, IntentIr, QueryCall, SlotValue};
        let mut refs = BTreeSet::new();
        fn add_slot(v: &SlotValue, refs: &mut BTreeSet<String>) {
            match v {
                SlotValue::Handle(Handle::Date(h)) => {
                    refs.insert(h.clone());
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
            IntentIr::More { .. } | IntentIr::Open(_) | IntentIr::Undo | IntentIr::Cancel => {}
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
            &values,
            &entities,
            focus
                .and_then(|f| f.app.as_deref())
                .or(state.scope_app.as_deref()),
            state.pending_proposal.as_ref().map(|p| p.op.as_str()),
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
        let prompt = g.render_for_input(&state, catalog, false);
        assert!(prompt.contains("task.add("));
        assert!(prompt.contains("?due:date"));
        assert!(prompt.contains("?description:text"));
    }

    #[test]
    fn split_budget_never_evicts_tools_to_fit_ocr() {
        let catalog = compiled_manifest();
        let state = SessionState::default();
        let ocr: Vec<String> = (0..40)
            .map(|i| format!("Line {i}: item description with extra words to consume tokens"))
            .collect();
        let mut g = PreGrounder::new().ground_with_catalog(
            "Log this receipt",
            &ocr,
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T09:00"),
        );
        let initial_ops = g.candidate_ops.clone();
        g.fit_token_budget_for_input(&state, catalog, false, |s| s.split_whitespace().count());
        assert_eq!(g.candidate_ops, initial_ops);
        assert!(g.ocr_lines.len() < ocr.len());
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
        let ranked = index.retrieve("canine", &[], &[], &[], None, None, &catalog, Some(&Words));
        assert_eq!(ranked.first().map(String::as_str), Some("sample.item11"));
        assert!(!index.has_cached_embeddings());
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
