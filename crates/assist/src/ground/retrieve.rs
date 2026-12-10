use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use crate::manifest::CatalogManifest;
use crate::model::{LoraMode, Model};

pub const TOP_K_CANDIDATES: usize = 8;

#[derive(Debug)]
struct DocEntry {
    id: String,
    command: Option<String>,
    app: String,
    tokens: Vec<String>,
    trigrams: BTreeSet<String>,
    is_guide: bool,
}

pub(crate) fn tokenize(text: &str) -> Vec<String> {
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
pub(crate) struct RetrievalIndex {
    docs: Vec<DocEntry>,
    df: BTreeMap<String, usize>,
    avg_dl: f32,
    embeddings: Mutex<Option<Arc<SchemaVectors>>>,
}

#[cfg(test)]
impl RetrievalIndex {
    pub(super) fn has_cached_embeddings(&self) -> bool {
        self.embeddings.lock().unwrap().is_some()
    }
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
    // Power iteration on X^T X uses only O(embedding width) auxiliary storage.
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
    pub(crate) fn new(catalog: &CatalogManifest) -> Self {
        let mut docs =
            Vec::with_capacity(catalog.actions.len() + catalog.reads.len() + catalog.guides.len());
        for a in &catalog.actions {
            let text = format!("{} {} {}", a.app, a.op, a.render_micro_card());
            docs.push(DocEntry {
                id: a.op.clone(),
                command: Some(a.command.clone()),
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
                command: None,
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
                command: None,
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

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn retrieve(
        &self,
        user_text: &str,
        ocr_lines: &[String],
        values: &[crate::ground::ExtractedValue],
        entities: &[crate::state::EntityHandle],
        scope: Option<&str>,
        pending_op: Option<&str>,
        catalog: &CatalogManifest,
        model: Option<&dyn Model>,
    ) -> Vec<String> {
        let mut query_text = user_text.to_owned();
        for line in ocr_lines.iter().take(12) {
            query_text.push(' ');
            query_text.extend(line.chars().take(80));
        }
        let mut seen = BTreeSet::new();
        let q_tokens: Vec<_> = tokenize(&query_text)
            .into_iter()
            .filter(|word| seen.insert(word.clone()))
            .take(64)
            .collect();
        let query_words: BTreeSet<&str> = q_tokens.iter().map(String::as_str).collect();
        let is_question = user_text.trim_end().ends_with('?')
            || matches!(
                q_tokens.first().map(String::as_str),
                Some(
                    "did"
                        | "have"
                        | "has"
                        | "is"
                        | "are"
                        | "was"
                        | "were"
                        | "am"
                        | "any"
                        | "what"
                        | "whats"
                        | "when"
                        | "where"
                        | "who"
                        | "which"
                        | "how"
                )
            );
        let wants_read = is_question
            || [
                "show",
                "find",
                "list",
                "which",
                "who",
                "when",
                "how",
                "upcoming",
                "search",
                "summarize",
                "recap",
                "total",
                "spend",
                "average",
                "pull",
                "check",
            ]
            .iter()
            .any(|s| query_words.contains(s));
        let wants_write = [
            "add", "create", "remind", "set", "schedule", "book", "log", "logged", "save",
            "record", "make", "start", "jot", "put", "spent", "paid", "blew", "dropped",
        ]
        .iter()
        .any(|s| query_words.contains(s));
        let wants_edit = [
            "move",
            "reschedule",
            "rename",
            "update",
            "change",
            "edit",
            "postpone",
            "push",
            "bump",
            "add",
        ]
        .iter()
        .any(|s| query_words.contains(s));
        let wants_reschedule = ["move", "reschedule", "postpone", "push", "bump", "change"]
            .iter()
            .any(|s| query_words.contains(s));
        let wants_complete = (query_words.contains("mark") && query_words.contains("done"))
            || query_words.contains("finished")
            || query_words.contains("completed")
            || query_words.contains("done");
        let has_money = values
            .iter()
            .any(|v| v.kind == crate::ground::ValueKind::Money && !v.from_prior_reply)
            || query_words.contains("receipt");
        let has_contact_val = values.iter().any(|v| {
            matches!(
                v.kind,
                crate::ground::ValueKind::Phone | crate::ground::ValueKind::Email
            )
        });
        let linked_kinds: BTreeSet<&str> = entities
            .iter()
            .filter(|e| !e.deleted)
            .map(|e| e.kind.as_str())
            .collect();
        let q_trigrams = char_trigrams(&query_text);
        let locker_intent = [
            "password", "passkey", "locker", "totp", "2fa", "secret", "login",
        ]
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
                if pending_op == Some(doc.id.as_str()) {
                    score += 1.25;
                }
                let cue_hit = centraid_domain::chat::operation_cues(&doc.id)
                    .iter()
                    .chain(
                        doc.command
                            .as_deref()
                            .into_iter()
                            .flat_map(centraid_domain::chat::operation_cues),
                    )
                    .any(|cue| contains_whole_phrase(&normalized, cue));
                if cue_hit {
                    score += 0.7;
                }
                let parts: Vec<_> = doc.id.split(['.', '_', '/']).collect();
                let doc_kind = doc.id.split('.').next().unwrap_or(&doc.id);
                let entity_kind_match = linked_kinds.contains(doc_kind);
                let exact_terms = parts
                    .iter()
                    .filter(|part| {
                        query_words.contains(**part)
                            || query_words.contains(format!("{part}s").as_str())
                    })
                    .count();
                score += (exact_terms as f32) * 0.15;
                if parts.iter().any(|part| matches!(*part, "add" | "create"))
                    && wants_write
                    && (exact_terms > 0 || scope == Some(doc.app.as_str()))
                {
                    score += 0.18;
                }
                if doc.id == format!("{doc_kind}.edit")
                    && wants_edit
                    && (exact_terms > 0 || entity_kind_match || scope == Some(doc.app.as_str()))
                {
                    score += if entity_kind_match { 0.85 } else { 0.45 };
                }
                if doc.id == "task.edit"
                    && wants_reschedule
                    && (query_words.contains("overdue")
                        || query_words.contains("tasks")
                        || query_words.contains("task")
                        || query_words.contains("stuff"))
                {
                    score += 0.75;
                }
                if doc.id == "task.complete"
                    && wants_complete
                    && !is_question
                    && (entity_kind_match || linked_kinds.contains("task") || exact_terms > 0)
                {
                    score += 0.75;
                }
                let is_future_schedule = [
                    "schedule", "book", "invite", "tmrw", "tomorrow", "calendar", "plan",
                ]
                .iter()
                .any(|w| query_words.contains(w));
                if doc.id == "touch.log"
                    && linked_kinds.contains("person")
                    && !is_future_schedule
                    && [
                        "text", "texted", "call", "called", "coffee", "lunch", "dinner", "met",
                    ]
                    .iter()
                    .any(|w| query_words.contains(w))
                {
                    score += 0.85;
                }
                if doc.id == "event.propose" && is_future_schedule && !is_question {
                    score += 0.55;
                }
                if doc.id == "person.add_note"
                    && linked_kinds.contains("person")
                    && query_words.contains("note")
                    && !is_question
                {
                    score += 0.90;
                }
                if has_contact_val
                    && matches!(doc.id.as_str(), "person.save_contact_point" | "person.add")
                {
                    score += 0.85;
                }
                if has_money && doc.app == "money" {
                    score += 0.35;
                    if wants_write && !is_question && doc.id == "transaction.add" {
                        score += 0.65;
                    }
                    if wants_edit && doc.id == "transaction.edit" {
                        score += 0.65;
                    }
                    if wants_read && doc.id == "transaction" {
                        score += 0.45;
                    }
                }
                if catalog.read(&doc.id).is_some() && wants_read {
                    if doc.id == "note"
                        && (query_words.contains("note") || query_words.contains("notes"))
                    {
                        score += 0.45;
                    }
                    if entity_kind_match {
                        score += 0.85;
                    } else if exact_terms > 0 || scope == Some(doc.app.as_str()) {
                        score += 0.35;
                    } else if is_question
                        && ((doc.id == "event"
                            && (query_words.contains("book")
                                || query_words.contains("booked")
                                || query_words.contains("cancel")
                                || query_words.contains("cancelled")))
                            || (doc.id == "transaction"
                                && (query_words.contains("log")
                                    || query_words.contains("spend")
                                    || query_words.contains("spent")
                                    || query_words.contains("paid")))
                            || (doc.id == "note"
                                && (query_words.contains("note")
                                    || query_words.contains("notes")
                                    || query_words.contains("jot")
                                    || query_words.contains("write"))))
                    {
                        score += 0.65;
                    }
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
