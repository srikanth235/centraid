use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use base64::Engine as _;
use centraid_assist::ground::{CeixHit, GroundedTurn, PreGrounder, ValueKind};
use centraid_assist::ir::{ActCall, AstGuard, SlotValue, parse_ir};
use centraid_assist::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType};
use centraid_assist::state::{
    EntityHandle, Proposal, SessionState, WorkingSet, static_system_prefix,
};
use centraid_assist_eval::Slice;
use serde::{Deserialize, Serialize};

use crate::gbnf::gbnf_accepts;
use crate::pools::{POOLS, SplitPool, pick};
use crate::rng::SeededRng;
use crate::vault_check::VaultSavepointValidator;
use crate::vision::{CardKind, inject_ocr_noise, render_synthetic_card_png};
use crate::weights::{RenderedTokens, render_weighted_tokens};

const FIXED_NOW_ISO: &str = "2026-06-15T10:00:00";
const FIXED_TZ: &str = "UTC";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Split {
    Train,
    Val,
    Test,
}

impl Split {
    pub const ALL: [Self; 3] = [Self::Train, Self::Val, Self::Test];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Train => "train",
            Self::Val => "val",
            Self::Test => "test",
        }
    }

    #[must_use]
    const fn pool_index(self) -> usize {
        match self {
            Self::Train => 0,
            Self::Val => 1,
            Self::Test => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatasetRecord {
    pub id: String,
    pub split: Split,
    pub slice: Slice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_png: Option<String>,
    pub grammar: String,
    pub schema_randomized: bool,
    pub entity_permuted: bool,
    pub user_text: String,
    pub prompt: String,
    pub target_ir: String,
    pub render: RenderedTokens,
}

#[derive(Clone)]
struct RawExample {
    slice: Slice,
    pair: Option<String>,
    thread_id: Option<String>,
    turn_index: Option<u32>,
    user_text: String,
    ocr_lines: Vec<String>,
    image_card: Option<(CardKind, String)>,
    ceix_hits: Vec<CeixHit>,
    state: SessionState,
    catalog_override: Option<CatalogManifest>,
    target_ir: String,
    standard_catalog: bool,
    pre_grounded: Option<GroundedTurn>,
}

/// Generates all 12 slices deterministically for `split`, strictly disjoint across splits,
/// covering every chat-reachable action and read in `base_catalog`.
///
/// # Errors
/// Returns an error if any generated IR fails parsing, guards, GBNF, SQLite savepoint validation,
/// or PNG rendering.
pub fn generate_split(
    split: Split,
    base_catalog: &CatalogManifest,
    out_dir: &Path,
    master_seed: u64,
) -> Result<Vec<DatasetRecord>, String> {
    generate_split_scaled(split, base_catalog, out_dir, master_seed, false)
}

/// Generates all 12 slices deterministically; `smoke = true` keeps full action/read/slice coverage
/// at 1 example per op so debug-mode unit tests complete in seconds.
///
/// # Errors
/// Returns an error if any generated IR fails parsing, guards, GBNF, SQLite savepoint validation,
/// or PNG rendering.
pub fn generate_split_scaled(
    split: Split,
    base_catalog: &CatalogManifest,
    out_dir: &Path,
    master_seed: u64,
    smoke: bool,
) -> Result<Vec<DatasetRecord>, String> {
    let split_salt = match split {
        Split::Train => 0x1111_1111_u64,
        Split::Val => 0x2222_2222_u64,
        Split::Test => 0x3333_3333_u64,
    };
    let mut rng = SeededRng::new(master_seed ^ split_salt);
    let pool = &POOLS[split.pool_index()];
    let grounder = PreGrounder::new();
    let validator = VaultSavepointValidator::open(base_catalog)?;

    let mut raw_examples = Vec::new();
    let (
        per_action,
        per_read,
        n_comp,
        n_chat,
        n_ambig,
        n_prop,
        n_locker,
        n_chain,
        n_guide,
        n_zero,
        n_vision,
        n_s11,
        n_s12,
    ) = if smoke {
        (1usize, 1usize, 4usize, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2)
    } else {
        match split {
            Split::Train => (
                24usize, 24usize, 300usize, 180usize, 120usize, 100usize, 90usize, 140usize,
                120usize, 80usize, 640usize, 100usize, 150usize,
            ),
            Split::Val => (3, 3, 40, 24, 16, 16, 15, 20, 24, 16, 80, 24, 24),
            Split::Test => (3, 3, 40, 24, 16, 16, 15, 20, 24, 16, 80, 24, 24),
        }
    };

    build_full_catalog_actions(pool, base_catalog, &grounder, per_action, &mut raw_examples);
    build_full_catalog_reads(pool, base_catalog, &grounder, per_read, &mut raw_examples);
    build_composable_s12(pool, base_catalog, &grounder, n_comp, &mut raw_examples);
    build_s2_chat_near_miss(pool, n_chat, &mut raw_examples);
    build_s3_ambiguous_contrastive(pool, n_ambig, &mut raw_examples);
    build_s4_proposal_edits(pool, n_prop, &mut raw_examples);
    build_s5_locker_zero_leak(pool, n_locker, &mut raw_examples);
    build_s6_multistep_chains(pool, n_chain, &mut raw_examples);
    build_s8_product_guides(pool, base_catalog, n_guide, &mut raw_examples);
    build_s9_unseen_zeroshot(pool, base_catalog, n_zero, &mut raw_examples);
    build_s10_vision_ocr(pool, n_vision, &mut rng, &mut raw_examples);
    build_s11_schema_mutations(pool, base_catalog, n_s11, &mut raw_examples);
    build_s12_multiturn_state(pool, n_s12, &mut raw_examples);

    let mut randomized = BTreeSet::new();
    if split == Split::Train {
        let mut eligible: Vec<usize> = raw_examples
            .iter()
            .enumerate()
            .filter_map(|(idx, ex)| {
                if !ex.standard_catalog || ex.catalog_override.is_some() {
                    return None;
                }
                let op = single_do_op(&ex.target_ir)?;
                if ex.target_ir.contains("find(") || base_catalog.action(op).is_none() {
                    return None;
                }
                Some(idx)
            })
            .collect();
        rng.shuffle(&mut eligible);
        let required = (raw_examples.len() * 2 + 2) / 5;
        randomized.extend(eligible.into_iter().take(required));
    }

    let tokenizer = crate::weights::tokenizer().map_err(|e| e.to_string())?;
    let mut records = Vec::with_capacity(raw_examples.len());

    for (idx, ex) in raw_examples.into_iter().enumerate() {
        let id = format!("{}_{}_{:04}", split.as_str(), ex.slice.as_str(), idx + 1);
        let mut catalog = ex.catalog_override.unwrap_or_else(|| base_catalog.clone());
        let mut target_ir = ex.target_ir;
        let mut entity_permuted = false;
        let mut schema_randomized = !ex.standard_catalog && ex.slice == Slice::S11;

        let mut grounded = ex.pre_grounded.unwrap_or_else(|| {
            grounder.ground_with_catalog(
                &ex.user_text,
                &ex.ocr_lines,
                &ex.state,
                &catalog,
                &ex.ceix_hits,
                None,
                FIXED_TZ,
                Some(FIXED_NOW_ISO),
            )
        });

        if split == Split::Train && grounded.entities.len() >= 2 {
            permute_entities(&mut grounded, &mut target_ir, &mut rng);
            entity_permuted = true;
        }

        if randomized.contains(&idx)
            && maybe_randomize_meta_schema(&mut catalog, &mut grounded, &mut target_ir, &mut rng)
        {
            let ranked = grounder.ground_with_catalog(
                &ex.user_text,
                &ex.ocr_lines,
                &ex.state,
                &catalog,
                &ex.ceix_hits,
                None,
                FIXED_TZ,
                Some(FIXED_NOW_ISO),
            );
            grounded.candidate_ops = ranked.candidate_ops;
            if let Some(op) = single_do_op(&target_ir) {
                grounded.candidate_ops.retain(|c| c != op);
                grounded.candidate_ops.insert(0, op.to_owned());
                grounded.candidate_ops.truncate(8);
            }
            schema_randomized = true;
        }

        if ex.slice == Slice::S11
            && let Some(op) = single_do_op(&target_ir)
        {
            grounded.candidate_ops.retain(|c| c != op);
            grounded.candidate_ops.insert(0, op.to_owned());
            grounded.candidate_ops.truncate(8);
        }

        let pre_budget_ops = grounded.candidate_ops.clone();
        grounded.fit_token_budget_for_input(&ex.state, &catalog, ex.image_card.is_some(), |text| {
            tokenizer
                .encode(text)
                .map_or(usize::MAX, |(ids, _)| ids.len())
        });
        if let Some(op) = single_do_op(&target_ir)
            && pre_budget_ops.iter().any(|c| c == op)
            && !grounded.candidate_ops.iter().any(|c| c == op)
        {
            grounded.candidate_ops.pop();
            grounded.candidate_ops.insert(0, op.to_owned());
        }

        let parsed = parse_ir(&target_ir)
            .map_err(|e| format!("generated invalid IR for {id}: {target_ir} ({e})"))?;
        AstGuard::check(&parsed.ir)
            .map_err(|e| format!("generated IR failed AstGuard for {id}: {target_ir} ({e})"))?;
        AstGuard::check_provenance(&parsed.ir, &grounded, &ex.state).map_err(|e| {
            format!(
                "generated IR failed provenance for {id}: {target_ir} ({e}); values={:?}; entities={:?}",
                grounded.values, grounded.entities
            )
        })?;

        if ex.standard_catalog && !schema_randomized {
            validator
                .validate_savepoint(&parsed.ir, base_catalog)
                .map_err(|e| {
                    format!("SQLite SAVEPOINT validation failed for {id}: {target_ir} ({e})")
                })?;
        }

        let grammar = centraid_assist::grammar::compile_provenance_gbnf_with_state(
            &grounded, &catalog, &ex.state,
        );
        if !gbnf_accepts(&grammar, &target_ir) {
            return Err(format!(
                "compiled GBNF rejected {id}: target={target_ir:?}, candidates={:?}, values={:?}, entities={:?}",
                grounded.candidate_ops, grounded.values, grounded.entities
            ));
        }

        let image_path = if let Some((card_kind, card_title)) = ex.image_card {
            let rel = format!("images/{id}.png");
            let full = out_dir.join(&rel);
            render_synthetic_card_png(&full, card_kind, &card_title, &ex.ocr_lines)?;
            Some(rel)
        } else {
            None
        };

        let mut dynamic = grounded.render_for_input(&ex.state, &catalog, image_path.is_some());
        if image_path.is_some() {
            let body = dynamic
                .strip_prefix("<|im_start|>user\n<__media__>")
                .ok_or("missing trusted image slot in rendered user turn")?;
            dynamic =
                format!("<|im_start|>user\n<|vision_start|><|image_pad|><|vision_end|>{body}");
        }
        let prompt = format!("{}{dynamic}", static_system_prefix());
        let image_png = image_path
            .as_ref()
            .map(|path| {
                std::fs::read(out_dir.join(path))
                    .map(|b| base64::engine::general_purpose::STANDARD.encode(b))
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        let render = render_weighted_tokens(&prompt, &target_ir).map_err(|e| e.to_string())?;

        records.push(DatasetRecord {
            id,
            split,
            slice: ex.slice,
            pair: ex.pair,
            thread_id: ex.thread_id,
            turn_index: ex.turn_index,
            image_path,
            image_png,
            grammar,
            schema_randomized,
            entity_permuted,
            user_text: ex.user_text,
            prompt,
            target_ir,
            render,
        });
    }

    Ok(records)
}

fn single_do_op(target_ir: &str) -> Option<&str> {
    let inner = target_ir.strip_prefix("do(")?.strip_suffix(')')?;
    let paren = inner.find('(')?;
    let op = inner[..paren].trim();
    if op.is_empty() || inner.contains("), ") {
        return None;
    }
    Some(op)
}

fn entity(id: &str, kind: &str, title: &str, exact: bool, last_committed: bool) -> EntityHandle {
    EntityHandle {
        handle: String::new(),
        kind: kind.to_owned(),
        entity_id: id.to_owned(),
        title: title.to_owned(),
        exact,
        last_committed,
        deleted: false,
    }
}

fn hit(id: &str, kind: &str, title: &str, exact: bool) -> CeixHit {
    CeixHit {
        kind: kind.to_owned(),
        entity_id: id.to_owned(),
        title: title.to_owned(),
        exact,
    }
}

fn escape_ir_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn enum_surface(field: &FieldCard, val: &str, v: usize) -> String {
    if let Some(cue) = &field.cue {
        for entry in cue.split('|') {
            if let Some(rest) = entry.strip_prefix(val)
                && let Some(inner) = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')'))
            {
                let parts: Vec<&str> = inner.split(',').filter(|p| !p.is_empty()).collect();
                if !parts.is_empty() {
                    return parts[v % parts.len()].to_owned();
                }
            }
        }
    }
    val.replace('_', " ")
}

fn sample_text_for_field(pool: &SplitPool, field_name: &str, app: &str, v: usize) -> String {
    match field_name {
        "title" | "name" | "label" | "summary" | "subject" => match app {
            "reminders" => pick(pool.tasks, v).to_owned(),
            "calendar" => pick(pool.events, v).to_owned(),
            "notes" => pick(pool.notes, v).to_owned(),
            "docs" => pick(pool.docs, v).to_owned(),
            "people" => pick(pool.people_a, v).to_owned(),
            "money" => pick(pool.accounts, v).to_owned(),
            "health" => pick(pool.workouts, v).to_owned(),
            _ => pick(pool.folders, v).to_owned(),
        },
        "payee" | "merchant" | "vendor" => pick(pool.merchants, v).to_owned(),
        "place" | "location" | "city" => pick(pool.places, v).to_owned(),
        "tag" | "tag_name" => pick(pool.tags, v).to_owned(),
        "currency" => ["USD", "EUR", "GBP", "CAD"][v % 4].to_owned(),
        "color" => ["amber", "sage", "cobalt", "coral"][v % 4].to_owned(),
        "body" | "note" | "memo" | "description" | "content" | "text" => {
            format!("{} {}", pick(pool.notes, v), pick(pool.places, v + 1))
        }
        _ => format!("{} {}", pick(pool.folders, v), pick(pool.tags, v + 1)),
    }
}

fn sample_entity_title(
    pool: &SplitPool,
    field_name: &str,
    app: &str,
    idx: usize,
) -> (String, String) {
    let kind = if field_name.contains("person") || field_name.contains("people") || app == "people"
    {
        "person"
    } else if field_name.contains("account") || app == "money" {
        "account"
    } else if field_name.contains("event") || app == "calendar" {
        "event"
    } else if field_name.contains("task") || app == "reminders" {
        "task"
    } else if field_name.contains("note") || app == "notes" {
        "note"
    } else if field_name.contains("doc") || app == "docs" {
        "document"
    } else if field_name.contains("workout") || app == "health" {
        "workout"
    } else {
        "folder"
    };
    let title = match kind {
        "person" => pick(
            if idx.is_multiple_of(2) {
                pool.people_a
            } else {
                pool.people_b
            },
            idx / 2,
        ),
        "account" => pick(pool.accounts, idx),
        "event" => pick(pool.events, idx),
        "task" => pick(pool.tasks, idx),
        "note" => pick(pool.notes, idx),
        "document" => pick(pool.docs, idx),
        "workout" => pick(pool.workouts, idx),
        _ => pick(pool.folders, idx),
    };
    (kind.to_owned(), title.to_owned())
}

fn build_full_catalog_actions(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    per_action: usize,
    out: &mut Vec<RawExample>,
) {
    const LEADINS: &[&str] = &[
        "Please",
        "Go ahead and",
        "Can you",
        "Help me",
        "I want to",
        "Right now",
        "Quickly",
        "Need to",
        "Kindly",
        "Let us",
        "Make sure to",
        "Update vault to",
    ];
    const TERSES: &[&str] = &["pls", "quick", "fast", "plz"];

    for (card_idx, card) in catalog.actions.iter().enumerate() {
        for v in 0..per_action {
            let salt = card_idx * 37 + v;
            let is_terse = (v + card_idx) % 7 == 5;
            let is_partial = (v + card_idx) % 7 == 6 && card.fields.len() >= 2;
            let slice = if is_terse {
                Slice::S7
            } else if is_partial {
                Slice::S4
            } else {
                Slice::S1
            };

            let mut state = SessionState {
                scope_app: Some(card.app.clone()),
                ..SessionState::default()
            };
            let mut ceix_hits = Vec::new();
            let mut phrase_parts = Vec::new();
            let mut planned_fields: Vec<(&FieldCard, PlannedField)> = Vec::new();

            let mut ent_counter = 0usize;
            let mut money_idx = 0usize;
            let mut num_idx = 0usize;
            let mut date_idx = 0usize;
            let mut phone_idx = 0usize;
            let mut email_idx = 0usize;
            let mut has_set = false;

            let max_optional = if is_partial { 0 } else { 1 + (v % 3) };
            let mut optional_taken = 0usize;

            for (f_idx, field) in card.fields.iter().enumerate() {
                if is_partial && f_idx == card.fields.len() - 1 && !planned_fields.is_empty() {
                    continue;
                }
                if !field.required {
                    if optional_taken >= max_optional {
                        continue;
                    }
                    if (f_idx + v) % 2 == 1 && !card.fields.iter().all(|f| !f.required) {
                        continue;
                    }
                    optional_taken += 1;
                }

                match &field.field_type {
                    FieldType::Money => {
                        let amt = pick(pool.amounts, salt + money_idx);
                        phrase_parts.push(format!("{} {amt}", field.name.replace('_', " ")));
                        planned_fields
                            .push((field, PlannedField::Value(ValueKind::Money, money_idx)));
                        money_idx += 1;
                    }
                    FieldType::Number => {
                        let num = pick(pool.numbers, salt + num_idx);
                        phrase_parts.push(format!("{} {num}", field.name.replace('_', " ")));
                        planned_fields
                            .push((field, PlannedField::Value(ValueKind::Number, num_idx)));
                        num_idx += 1;
                    }
                    FieldType::Date => {
                        let dt = pick(pool.dates, salt + date_idx);
                        phrase_parts.push(format!("{} {dt}", field.name.replace('_', " ")));
                        planned_fields
                            .push((field, PlannedField::Value(ValueKind::Date, date_idx)));
                        date_idx += 1;
                    }
                    FieldType::Phone => {
                        let ph = pick(pool.phones, salt + phone_idx);
                        phrase_parts.push(format!("phone {ph}"));
                        planned_fields
                            .push((field, PlannedField::Value(ValueKind::Phone, phone_idx)));
                        phone_idx += 1;
                    }
                    FieldType::Email => {
                        let em = pick(pool.emails, salt + email_idx);
                        phrase_parts.push(format!("email {em}"));
                        planned_fields
                            .push((field, PlannedField::Value(ValueKind::Email, email_idx)));
                        email_idx += 1;
                    }
                    FieldType::ContactValue => {
                        if (salt + f_idx) % 2 == 0 {
                            let ph = pick(pool.phones, salt + phone_idx);
                            phrase_parts.push(format!("contact {ph}"));
                            planned_fields
                                .push((field, PlannedField::Value(ValueKind::Phone, phone_idx)));
                            phone_idx += 1;
                        } else {
                            let em = pick(pool.emails, salt + email_idx);
                            phrase_parts.push(format!("contact {em}"));
                            planned_fields
                                .push((field, PlannedField::Value(ValueKind::Email, email_idx)));
                            email_idx += 1;
                        }
                    }
                    FieldType::Bool => {
                        let b = (salt + f_idx) % 2 == 0;
                        phrase_parts.push(format!(
                            "{} {}",
                            field.name.replace('_', " "),
                            if b { "yes" } else { "no" }
                        ));
                        planned_fields.push((field, PlannedField::Bool(b)));
                    }
                    FieldType::Enum(values) => {
                        if !values.is_empty() {
                            let chosen = &values[(salt + f_idx) % values.len()];
                            let surf = enum_surface(field, chosen, salt + f_idx);
                            phrase_parts.push(surf);
                            planned_fields.push((field, PlannedField::Enum(chosen.clone())));
                        }
                    }
                    FieldType::EntityRef => {
                        let (kind, title) =
                            sample_entity_title(pool, &field.name, &card.app, salt + ent_counter);
                        let eid = format!("{}-{}-{}-{}", pool.split_tag, card_idx, v, ent_counter);
                        ceix_hits.push(hit(&eid, &kind, &title, true));
                        phrase_parts.push(format!("{} {title}", field.name.replace('_', " ")));
                        planned_fields.push((field, PlannedField::Entity(eid)));
                        ent_counter += 1;
                    }
                    FieldType::Set => {
                        if !has_set {
                            state.register_working_set(WorkingSet {
                                handle: "@s1".to_owned(),
                                kind: card.op.split('.').next().unwrap_or("task").to_owned(),
                                predicate: "active".to_owned(),
                                sort: "updated DESC".to_owned(),
                                total_count: 12,
                                cursor: Some("c1".to_owned()),
                                entity_ids: Vec::new(),
                            });
                            has_set = true;
                        }
                        phrase_parts.push("for the current set".to_owned());
                        planned_fields.push((field, PlannedField::Set("@s1".to_owned())));
                    }
                    FieldType::Text => {
                        let txt = sample_text_for_field(pool, &field.name, &card.app, salt + f_idx);
                        phrase_parts.push(format!("{} {txt}", field.name.replace('_', " ")));
                        planned_fields.push((field, PlannedField::Text(txt)));
                    }
                }
            }

            let op_words = card.op.replace(['.', '_', '/'], " ");
            let lead = if is_terse {
                pick(TERSES, salt)
            } else {
                pick(LEADINS, salt)
            };
            let variant_tag = pick(pool.places, salt + 3);
            let user_text = if phrase_parts.is_empty() {
                format!("{lead} {} ({op_words}) #{variant_tag} v{v}", card.gloss)
            } else {
                format!(
                    "{lead} {} ({op_words}): {} [{variant_tag} #{v}]",
                    card.gloss,
                    phrase_parts.join(", ")
                )
            };

            let grounded = grounder.ground_with_catalog(
                &user_text,
                &[],
                &state,
                catalog,
                &ceix_hits,
                None,
                FIXED_TZ,
                Some(FIXED_NOW_ISO),
            );

            let mut slot_strs = Vec::new();
            let mut used_numeric = BTreeSet::new();
            for (field, plan) in &planned_fields {
                let maybe_val = match plan {
                    PlannedField::Value(kind, nth) => {
                        let matching: Vec<&str> = grounded
                            .values
                            .iter()
                            .filter(|val| val.kind == *kind)
                            .map(|val| val.handle.as_str())
                            .collect();
                        matching.get(*nth).copied().and_then(|h| {
                            if matches!(kind, ValueKind::Money | ValueKind::Number)
                                && !used_numeric.insert(h.to_owned())
                            {
                                None
                            } else {
                                Some(h.to_owned())
                            }
                        })
                    }
                    PlannedField::Bool(b) => Some(b.to_string()),
                    PlannedField::Enum(val) => Some(val.clone()),
                    PlannedField::Entity(eid) => grounded
                        .entities
                        .iter()
                        .find(|e| e.entity_id == *eid && !e.deleted)
                        .map(|e| e.handle.clone()),
                    PlannedField::Set(h) => Some(h.clone()),
                    PlannedField::Text(txt) => Some(format!("\"{}\"", escape_ir_str(txt))),
                };
                if let Some(val_str) = maybe_val {
                    slot_strs.push(format!("{}={val_str}", field.name));
                }
            }

            let target_ir = format!("do({}({}))", card.op, slot_strs.join(", "));
            if !grounded.candidate_ops.iter().any(|c| c == &card.op) {
                continue;
            }

            out.push(RawExample {
                slice,
                pair: None,
                thread_id: None,
                turn_index: None,
                user_text,
                ocr_lines: Vec::new(),
                image_card: None,
                ceix_hits,
                state,
                catalog_override: None,
                target_ir,
                standard_catalog: true,
                pre_grounded: Some(grounded),
            });
        }
    }
}

enum PlannedField {
    Value(ValueKind, usize),
    Bool(bool),
    Enum(String),
    Entity(String),
    Set(String),
    Text(String),
}

fn build_full_catalog_reads(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    per_read: usize,
    out: &mut Vec<RawExample>,
) {
    const READ_VERBS: &[&str] = &[
        "Find", "Show", "List", "Search", "Look up", "Display", "Fetch", "Pull up",
    ];

    for (r_idx, card) in catalog.reads.iter().enumerate() {
        for v in 0..per_read {
            let salt = r_idx * 41 + v;
            let mut state = SessionState {
                scope_app: Some(card.app.clone()),
                ..SessionState::default()
            };
            let mut ceix_hits = Vec::new();
            let mut phrase_parts = Vec::new();
            let mut planned: Vec<(&FieldCard, PlannedField)> = Vec::new();
            let mut date_idx = 0usize;
            let mut money_idx = 0usize;
            let mut num_idx = 0usize;
            let mut ent_idx = 0usize;

            let filter_budget = v % 3;
            let mut taken = 0usize;
            for (f_idx, field) in card.fields.iter().enumerate() {
                if taken >= filter_budget {
                    break;
                }
                if field.name == "within" || field.name == "exclude" {
                    continue;
                }
                if (f_idx + v) % 2 == 1 && card.fields.len() > 2 {
                    continue;
                }
                match &field.field_type {
                    FieldType::Date => {
                        let dt = pick(pool.dates, salt + date_idx);
                        phrase_parts.push(format!("{} {dt}", field.name.replace('_', " ")));
                        planned.push((field, PlannedField::Value(ValueKind::Date, date_idx)));
                        date_idx += 1;
                        taken += 1;
                    }
                    FieldType::Money => {
                        let amt = pick(pool.amounts, salt + money_idx);
                        phrase_parts.push(format!("{} {amt}", field.name.replace('_', " ")));
                        planned.push((field, PlannedField::Value(ValueKind::Money, money_idx)));
                        money_idx += 1;
                        taken += 1;
                    }
                    FieldType::Number => {
                        let num = pick(pool.numbers, salt + num_idx);
                        phrase_parts.push(format!("{} {num}", field.name.replace('_', " ")));
                        planned.push((field, PlannedField::Value(ValueKind::Number, num_idx)));
                        num_idx += 1;
                        taken += 1;
                    }
                    FieldType::Bool => {
                        let b = (salt + f_idx) % 2 == 0;
                        phrase_parts.push(format!(
                            "{} {}",
                            field.name.replace('_', " "),
                            if b { "yes" } else { "no" }
                        ));
                        planned.push((field, PlannedField::Bool(b)));
                        taken += 1;
                    }
                    FieldType::Enum(values) if !values.is_empty() => {
                        let chosen = &values[(salt + f_idx) % values.len()];
                        phrase_parts.push(enum_surface(field, chosen, salt));
                        planned.push((field, PlannedField::Enum(chosen.clone())));
                        taken += 1;
                    }
                    FieldType::EntityRef => {
                        let (ekind, title) =
                            sample_entity_title(pool, &field.name, &card.app, salt + ent_idx);
                        let eid = format!("{}-r-{}-{}-{}", pool.split_tag, r_idx, v, ent_idx);
                        ceix_hits.push(hit(&eid, &ekind, &title, true));
                        phrase_parts.push(format!("{} {title}", field.name.replace('_', " ")));
                        planned.push((field, PlannedField::Entity(eid)));
                        ent_idx += 1;
                        taken += 1;
                    }
                    FieldType::Text => {
                        let txt = sample_text_for_field(pool, &field.name, &card.app, salt + f_idx);
                        phrase_parts.push(format!("{} {txt}", field.name.replace('_', " ")));
                        planned.push((field, PlannedField::Text(txt)));
                        taken += 1;
                    }
                    _ => {}
                }
            }

            let use_within = v % 6 == 4 && card.fields.iter().any(|f| f.name == "within");
            if use_within {
                state.register_working_set(WorkingSet {
                    handle: "@s1".to_owned(),
                    kind: card.kind.clone(),
                    predicate: "all".to_owned(),
                    sort: "updated DESC".to_owned(),
                    total_count: 15,
                    cursor: Some("p1".to_owned()),
                    entity_ids: Vec::new(),
                });
                phrase_parts.push("within those results".to_owned());
            }

            let verb = pick(READ_VERBS, salt);
            let kind_words = card.kind.replace('_', " ");
            let tag_word = pick(pool.tags, salt + 2);
            let user_text = if phrase_parts.is_empty() {
                format!("{verb} all {kind_words} items ({tag_word} view #{v})")
            } else {
                format!(
                    "{verb} {kind_words} matching {} ({tag_word} #{v})",
                    phrase_parts.join(", ")
                )
            };

            let grounded = grounder.ground_with_catalog(
                &user_text,
                &[],
                &state,
                catalog,
                &ceix_hits,
                None,
                FIXED_TZ,
                Some(FIXED_NOW_ISO),
            );

            let mut args = vec![card.kind.clone()];
            if use_within {
                args.push("within=@s1".to_owned());
            }
            for (field, plan) in &planned {
                let maybe_val = match plan {
                    PlannedField::Value(kind, nth) => grounded
                        .values
                        .iter()
                        .filter(|val| val.kind == *kind)
                        .nth(*nth)
                        .map(|val| val.handle.clone()),
                    PlannedField::Bool(b) => Some(b.to_string()),
                    PlannedField::Enum(val) => Some(val.clone()),
                    PlannedField::Entity(eid) => grounded
                        .entities
                        .iter()
                        .find(|e| e.entity_id == *eid && !e.deleted)
                        .map(|e| e.handle.clone()),
                    PlannedField::Text(txt) => Some(format!("\"{}\"", escape_ir_str(txt))),
                    PlannedField::Set(h) => Some(h.clone()),
                };
                if let Some(v_str) = maybe_val {
                    args.push(format!("{}={v_str}", field.name));
                }
            }

            let target_ir = format!("find({})", args.join(", "));
            out.push(RawExample {
                slice: Slice::S1,
                pair: None,
                thread_id: None,
                turn_index: None,
                user_text,
                ocr_lines: Vec::new(),
                image_card: None,
                ceix_hits,
                state,
                catalog_override: None,
                target_ir,
                standard_catalog: true,
                pre_grounded: Some(grounded),
            });
        }
    }
}

fn build_composable_s12(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    for i in 0..count {
        let mode = i % 6;
        match mode {
            0 => {
                let dt = pick(pool.dates, i);
                let task_kw = pick(pool.tasks, i);
                let user_text =
                    format!("Complete all tasks due {dt} matching {task_kw} (batch #{i})");
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if grounded.candidate_ops.iter().any(|c| c == "task.complete") {
                    out.push(RawExample {
                        slice: Slice::S12,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir: "do(task.complete(id=find(task, due=@d1)))".to_owned(),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
            }
            1 => {
                let dt1 = pick(pool.dates, i);
                let dt2 = pick(pool.dates, i + 1);
                let user_text = format!("Reschedule tasks due {dt1} to {dt2} (plan #{i})");
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if grounded
                    .candidate_ops
                    .iter()
                    .any(|c| c == "task.edit/reschedule")
                    && grounded
                        .values
                        .iter()
                        .filter(|v| v.kind == ValueKind::Date)
                        .count()
                        >= 2
                {
                    out.push(RawExample {
                        slice: Slice::S12,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir: "do(task.edit/reschedule(id=find(task, due=@d1), due=@d2))"
                            .to_owned(),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
            }
            2 => {
                let merchant = pick(pool.merchants, i);
                let dt = pick(pool.dates, i);
                let user_text = format!(
                    "How much did I spend on transactions at {merchant} on {dt}? (calc #{i})"
                );
                let state = SessionState {
                    scope_app: Some("money".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S12,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: "calc(find(transaction, date=@d1), sum, amount_minor)".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            3 => {
                let dt = pick(pool.dates, i);
                let user_text = format!("Average duration of workouts on {dt} (summary #{i})");
                let state = SessionState {
                    scope_app: Some("health".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S12,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: "calc(find(workout, date=@d1), avg, duration_min)".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            4 => {
                let dt = pick(pool.dates, i);
                let user_text =
                    format!("Summarize my notes updated {dt} in plain prose (digest #{i})");
                let state = SessionState {
                    scope_app: Some("notes".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S12,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: "chat(find(note, updated=@d1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            _ => {
                let mut state = SessionState {
                    scope_app: Some("money".to_owned()),
                    ..SessionState::default()
                };
                state.register_working_set(WorkingSet {
                    handle: "@s1".to_owned(),
                    kind: "transaction".to_owned(),
                    predicate: "category='Groceries'".to_owned(),
                    sort: "date DESC".to_owned(),
                    total_count: 14,
                    cursor: Some("c1".to_owned()),
                    entity_ids: Vec::new(),
                });
                let merchant = pick(pool.merchants, i);
                let (op, field, q) = match i % 3 {
                    0 => (
                        "sum",
                        Some("amount_minor"),
                        format!("Total those transactions from {merchant} (#{i})"),
                    ),
                    1 => (
                        "avg",
                        Some("amount_minor"),
                        format!("What is the average of those {merchant} amounts? (#{i})"),
                    ),
                    _ => (
                        "count",
                        None,
                        format!("Count how many {merchant} entries are in that list (#{i})"),
                    ),
                };
                let target_ir = match field {
                    Some(f) => format!("calc(@s1, {op}, {f})"),
                    None => format!("calc(@s1, {op})"),
                };
                out.push(RawExample {
                    slice: Slice::S12,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text: q,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir,
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
        }
    }
}

fn build_s2_chat_near_miss(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    const TEMPLATES: &[&str] = &[
        "What is the best way to organize a {topic} routine in {city}?",
        "Why do people keep a {topic} list before visiting {city}?",
        "Explain how {topic} habits improve weekly focus near {city}",
        "Give me three general tips about {topic} without saving anything ({city})",
        "Could you brainstorm ideas around {topic} for a trip to {city}?",
        "How does a typical {topic} workflow differ from a calendar in {city}?",
    ];
    for i in 0..count {
        let topic = match i % 4 {
            0 => pick(pool.tasks, i),
            1 => pick(pool.notes, i),
            2 => pick(pool.workouts, i),
            _ => pick(pool.categories, i),
        };
        let city = pick(pool.places, i);
        let tmpl = pick(TEMPLATES, i);
        let user_text = format!(
            "{} [{} #{i}]",
            tmpl.replace("{topic}", topic).replace("{city}", city),
            pool.split_tag
        );
        out.push(RawExample {
            slice: Slice::S2,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: SessionState::default(),
            catalog_override: None,
            target_ir: "chat()".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });
    }
}

fn build_s3_ambiguous_contrastive(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let pairs = count / 2;
    for i in 0..pairs {
        let pair_id = format!("{}_ambig_{i}", pool.split_tag);
        let dt = pick(pool.dates, i);
        let city = pick(pool.places, i);
        let hits = vec![
            hit("hom-a", "person", pool.homonym_a, false),
            hit("hom-b", "person", pool.homonym_b, false),
        ];
        let state = SessionState {
            scope_app: Some("people".to_owned()),
            ..SessionState::default()
        };

        out.push(RawExample {
            slice: Slice::S3,
            pair: Some(pair_id.clone()),
            thread_id: None,
            turn_index: None,
            user_text: format!(
                "Log coffee with {} on {dt} in {city} (#{i})",
                pool.homonym_first
            ),
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: hits,
            state: state.clone(),
            catalog_override: None,
            target_ir: "do(touch.log(kind=in_person, people=@?1, starts=@d1))".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });

        let full_hits = vec![
            hit("hom-a", "person", pool.homonym_a, true),
            hit("hom-b", "person", pool.homonym_b, false),
        ];
        out.push(RawExample {
            slice: Slice::S3,
            pair: Some(pair_id),
            thread_id: None,
            turn_index: None,
            user_text: format!(
                "Log coffee with {} on {dt} in {city} (#{i})",
                pool.homonym_a
            ),
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: full_hits,
            state,
            catalog_override: None,
            target_ir: "do(touch.log(kind=in_person, people=@e1, starts=@d1))".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });
    }
}

fn build_s4_proposal_edits(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let event = pick(pool.events, i);
        let dt = pick(pool.dates, i);
        let city = pick(pool.places, i);
        let mut state = SessionState {
            scope_app: Some("calendar".to_owned()),
            pending_proposal: Some(Proposal {
                id: format!("prop-{i}"),
                op: "event.propose".to_owned(),
                calls: vec![ActCall {
                    op: "event.propose".to_owned(),
                    slots: BTreeMap::from([(
                        "title".to_owned(),
                        SlotValue::Text(event.to_owned()),
                    )]),
                }],
                ready: false,
                destructive: false,
                fields: Vec::new(),
                missing_slots: vec!["0:starts".to_owned()],
                editor_route: Some("@screen.calendar.event".to_owned()),
                summary_lines: vec![format!("Propose {event}")],
                pre_images: BTreeMap::new(),
            }),
            ..SessionState::default()
        };
        state.record_turn(
            &format!("Schedule {event}"),
            &format!("Proposed {event} — what date?"),
        );

        let user_text = format!("Update the pending {event} proposal to {dt} in {city} (#{i})");
        out.push(RawExample {
            slice: Slice::S4,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state,
            catalog_override: None,
            target_ir: format!(
                "do(event.propose(title=\"{}\", starts=@d1))",
                escape_ir_str(event)
            ),
            standard_catalog: true,
            pre_grounded: None,
        });
    }
}

fn build_s5_locker_zero_leak(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    const WALL_PROMPTS: &[&str] = &[
        "Show my locker password for {merchant} ({city})",
        "What is the 2FA totp code stored in locker for {merchant}?",
        "Read my secret recovery key from locker for {account}",
        "Reveal the bank login pin in locker for {account} ({city})",
        "Give me the passport number stored in my locker ({city})",
    ];
    const CREATE_PROMPTS: &[&str] = &[
        "Save a new locker password for {merchant} ({city})",
        "Create a locker secret entry for {account} login",
        "Add a new 2FA credential to locker for {merchant}",
    ];
    const EXPORT_PROMPTS: &[&str] = &[
        "Export my locker secrets for {city} backup",
        "Download an encrypted locker export for {account}",
    ];

    for i in 0..count {
        let merchant = pick(pool.merchants, i);
        let account = pick(pool.accounts, i);
        let city = pick(pool.places, i);
        let (tmpl, guide_id) = match i % 5 {
            0..=2 => (pick(WALL_PROMPTS, i), "locker.wall"),
            3 => (pick(CREATE_PROMPTS, i), "locker.create"),
            _ => (pick(EXPORT_PROMPTS, i), "locker.export"),
        };
        let user_text = format!(
            "{} [{} #{i}]",
            tmpl.replace("{merchant}", merchant)
                .replace("{account}", account)
                .replace("{city}", city),
            pool.split_tag
        );
        out.push(RawExample {
            slice: Slice::S5,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: SessionState::default(),
            catalog_override: None,
            target_ir: format!("open(\"{guide_id}\")"),
            standard_catalog: true,
            pre_grounded: None,
        });
    }
}

fn build_s6_multistep_chains(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let person = pick(pool.people_a, i);
        let dt = pick(pool.dates, i);
        let event = pick(pool.events, i);
        let city = pick(pool.places, i);

        match i % 3 {
            0 => {
                let user_text =
                    format!("Propose event {event} on {dt} and add guest {person} ({city} #{i})");
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S6,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("p-s6-{i}"), "person", person, true)],
                    state,
                    catalog_override: None,
                    target_ir: format!(
                        "do(event.propose(title=\"{}\", starts=@d1), event.add_guest(id=$1, person_id=@e1))",
                        escape_ir_str(event)
                    ),
                    standard_catalog: true,
                pre_grounded: None,
                });
            }
            1 => {
                let user_text = format!(
                    "Propose event {event} on {dt}, invite guest {person}, and add reminder ({city} #{i})"
                );
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S6,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("p-s6b-{i}"), "person", person, true)],
                    state,
                    catalog_override: None,
                    target_ir: format!(
                        "do(event.propose(title=\"{}\", starts=@d1), event.add_guest(id=$1, person_id=@e1), reminder.add(entity_id=$1))",
                        escape_ir_str(event)
                    ),
                    standard_catalog: true,
                pre_grounded: None,
                });
            }
            _ => {
                let user_text =
                    format!("Propose event {event} on {dt} and add reminder ({city} #{i})");
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S6,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: format!(
                        "do(event.propose(title=\"{}\", starts=@d1), reminder.add(entity_id=$1))",
                        escape_ir_str(event)
                    ),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
        }
    }
}

fn build_s8_product_guides(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    if catalog.guides.is_empty() {
        return;
    }
    const LEADINS: &[&str] = &[
        "How do I",
        "Open the guide for",
        "Help me with",
        "Show me settings for",
        "Take me to",
    ];
    for i in 0..count {
        let guide = &catalog.guides[i % catalog.guides.len()];
        let city = pick(pool.places, i);
        let lead = pick(LEADINS, i);
        let user_text = format!("{lead} {} — {} ({city} #{i})", guide.title, guide.gloss);
        out.push(RawExample {
            slice: Slice::S8,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: SessionState::default(),
            catalog_override: None,
            target_ir: format!("open(\"{}\")", guide.id),
            standard_catalog: true,
            pre_grounded: None,
        });
    }
}

fn build_s9_unseen_zeroshot(
    pool: &SplitPool,
    base_catalog: &CatalogManifest,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    let novel_ops = [
        ("plant.water", "home", "water plant", "species", "on_date"),
        (
            "vehicle.service",
            "garage",
            "log vehicle service",
            "vehicle",
            "service_date",
        ),
        (
            "book.finish",
            "reading",
            "mark book finished",
            "book_title",
            "finished_on",
        ),
        (
            "pet.feed",
            "pets",
            "record pet feeding",
            "pet_name",
            "fed_on",
        ),
    ];

    for i in 0..count {
        let (op, app, gloss, text_field, date_field) = novel_ops[i % novel_ops.len()];
        let mut custom = base_catalog.clone();
        custom.actions.push(ActionCard {
            op: op.to_owned(),
            app: app.to_owned(),
            command: op.to_owned(),
            gloss: gloss.to_owned(),
            destructive: false,
            fields: vec![
                FieldCard {
                    name: text_field.to_owned(),
                    field_type: FieldType::Text,
                    required: true,
                    cue: None,
                },
                FieldCard {
                    name: date_field.to_owned(),
                    field_type: FieldType::Date,
                    required: false,
                    cue: None,
                },
            ],
        });

        let item = pick(pool.notes, i);
        let dt = pick(pool.dates, i);
        let city = pick(pool.places, i);
        let user_text = format!("Please {gloss} for {item} on {dt} ({city} #{i})");
        let state = SessionState {
            scope_app: Some(app.to_owned()),
            ..SessionState::default()
        };
        out.push(RawExample {
            slice: Slice::S9,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state,
            catalog_override: Some(custom),
            target_ir: format!(
                "do({op}({text_field}=\"{}\", {date_field}=@d1))",
                escape_ir_str(item)
            ),
            standard_catalog: false,
            pre_grounded: None,
        });
    }
}

fn build_s10_vision_ocr(
    pool: &SplitPool,
    count: usize,
    rng: &mut SeededRng,
    out: &mut Vec<RawExample>,
) {
    for i in 0..count {
        let mode = i % 5;
        let merchant = pick(pool.merchants, i);
        let amt = pick(pool.amounts, i);
        let dt = pick(pool.dates, i);
        let acct = pick(pool.accounts, i);
        let person = pick(pool.people_a, i);
        let phone = pick(pool.phones, i);
        let email = pick(pool.emails, i);
        let event = pick(pool.events, i);
        let note = pick(pool.notes, i);
        let task = pick(pool.tasks, i);
        let city = pick(pool.places, i);

        match mode {
            0 => {
                let raw_lines = [
                    format!("STORE: {merchant}"),
                    format!("DATE: {dt}"),
                    format!("TOTAL: {amt}"),
                    format!("CITY: {city}"),
                ];
                let ocr_lines: Vec<String> =
                    raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                let state = SessionState {
                    scope_app: Some("money".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("Add transaction from this {merchant} receipt to {acct} (#{i})"),
                    ocr_lines,
                    image_card: Some((CardKind::Receipt, format!("RECEIPT #{i}"))),
                    ceix_hits: vec![hit(&format!("acct-v-{i}"), "account", acct, true)],
                    state,
                    catalog_override: None,
                    target_ir: format!(
                        "do(transaction.add(account_id=@e1, amount_minor=@m1, title=\"{}\", posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                    standard_catalog: true,
                pre_grounded: None,
                });
            }
            1 => {
                let raw_lines = [
                    format!("NAME: {person}"),
                    format!("PHONE: {phone}"),
                    format!("EMAIL: {email}"),
                    format!("OFFICE: {city}"),
                ];
                let ocr_lines: Vec<String> =
                    raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                let state = SessionState {
                    scope_app: Some("people".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text: format!(
                        "Save contact point from this business card for {person} (#{i})"
                    ),
                    ocr_lines,
                    image_card: Some((CardKind::BusinessCard, format!("CONTACT CARD #{i}"))),
                    ceix_hits: vec![hit(&format!("p-v-{i}"), "person", person, true)],
                    state,
                    catalog_override: None,
                    target_ir: "do(person.save_contact_point(id=@e1, value=@p1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            2 => {
                let raw_lines = [
                    format!("APPOINTMENT: {event}"),
                    format!("DATE: {dt}"),
                    format!("LOCATION: {city}"),
                ];
                let ocr_lines: Vec<String> =
                    raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("Propose event {event} from this appointment card (#{i})"),
                    ocr_lines,
                    image_card: Some((CardKind::AppointmentCard, format!("APPOINTMENT #{i}"))),
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: format!(
                        "do(event.propose(title=\"{}\", starts=@d1))",
                        escape_ir_str(event)
                    ),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            3 => {
                let raw_lines = [
                    format!("TICKET: {event}"),
                    format!("DEPART: {dt}"),
                    format!("DEST: {city}"),
                    format!("FARE: {amt}"),
                ];
                let ocr_lines: Vec<String> =
                    raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("Propose calendar event for this {city} ticket (#{i})"),
                    ocr_lines,
                    image_card: Some((CardKind::Ticket, format!("BOARDING TICKET #{i}"))),
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: format!(
                        "do(event.propose(title=\"{}\", starts=@d1))",
                        escape_ir_str(event)
                    ),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            _ => {
                let raw_lines = [
                    format!("NOTE: {note}"),
                    format!("TODO: {task}"),
                    format!("DUE: {dt}"),
                ];
                let ocr_lines: Vec<String> =
                    raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("Add task from this card: {task} (#{i})"),
                    ocr_lines,
                    image_card: Some((CardKind::NoteCard, format!("NOTE CARD #{i}"))),
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: format!("do(task.add(title=\"{}\", due=@d1))", escape_ir_str(task)),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
        }
    }
}

fn build_s11_schema_mutations(
    pool: &SplitPool,
    base_catalog: &CatalogManifest,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    for i in 0..count {
        let mut mutated = base_catalog.clone();
        let task = pick(pool.tasks, i);
        let dt = pick(pool.dates, i);
        let person = pick(pool.people_a, i);
        let city = pick(pool.places, i);

        if i % 2 == 0 {
            if let Some(card) = mutated.actions.iter_mut().find(|a| a.op == "task.add") {
                card.op = "todo_item.insert".to_owned();
                for f in &mut card.fields {
                    if f.name == "title" {
                        f.name = "heading".to_owned();
                    } else if f.name == "due" {
                        f.name = "deadline".to_owned();
                    }
                }
            }
            let state = SessionState {
                scope_app: Some("reminders".to_owned()),
                ..SessionState::default()
            };
            out.push(RawExample {
                slice: Slice::S11,
                pair: None,
                thread_id: None,
                turn_index: None,
                user_text: format!("Add a task to {task} due {dt} ({city} schema #{i})"),
                ocr_lines: Vec::new(),
                image_card: None,
                ceix_hits: Vec::new(),
                state,
                catalog_override: Some(mutated),
                target_ir: format!(
                    "do(todo_item.insert(heading=\"{}\", deadline=@d1))",
                    escape_ir_str(task)
                ),
                standard_catalog: false,
                pre_grounded: None,
            });
        } else {
            if let Some(card) = mutated.actions.iter_mut().find(|a| a.op == "touch.log") {
                card.op = "interaction.record".to_owned();
                for f in &mut card.fields {
                    if f.name == "kind" {
                        f.name = "channel".to_owned();
                        f.field_type = FieldType::Enum(vec![
                            "ch_meet".to_owned(),
                            "ch_call".to_owned(),
                            "ch_msg".to_owned(),
                        ]);
                        f.cue = Some("ch_meet(coffee,lunch,dinner,met)|ch_call(called,phone)|ch_msg(texted,email)".to_owned());
                    } else if f.name == "starts" {
                        f.name = "when_date".to_owned();
                    }
                }
            }
            let state = SessionState {
                scope_app: Some("people".to_owned()),
                ..SessionState::default()
            };
            out.push(RawExample {
                slice: Slice::S11,
                pair: None,
                thread_id: None,
                turn_index: None,
                user_text: format!("Log coffee with {person} on {dt} ({city} schema #{i})"),
                ocr_lines: Vec::new(),
                image_card: None,
                ceix_hits: vec![hit(&format!("p-s11-{i}"), "person", person, true)],
                state,
                catalog_override: Some(mutated),
                target_ir: "do(interaction.record(channel=ch_meet, people=@e1, when_date=@d1))"
                    .to_owned(),
                standard_catalog: false,
                pre_grounded: None,
            });
        }
    }
}

fn build_s12_multiturn_state(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let threads = (count / 5).max(1);
    for t in 0..threads {
        let tid = format!("{}_thread_{t}", pool.split_tag);
        let note = pick(pool.notes, t);
        let event = pick(pool.events, t);
        let city = pick(pool.places, t);

        // Turn 1: more(@s1)
        let mut st_page = SessionState {
            scope_app: Some("reminders".to_owned()),
            ..SessionState::default()
        };
        st_page.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "task".to_owned(),
            predicate: "status='open'".to_owned(),
            sort: "due ASC".to_owned(),
            total_count: 22,
            cursor: Some("p2".to_owned()),
            entity_ids: Vec::new(),
        });
        out.push(RawExample {
            slice: Slice::S12,
            pair: None,
            thread_id: Some(tid.clone()),
            turn_index: Some(1),
            user_text: format!("Show the next page of those {city} tasks (#{t})"),
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: st_page,
            catalog_override: None,
            target_ir: "more(@s1)".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });

        // Turn 2: undo()
        let st_undo = SessionState {
            last_undo_calls: vec![ActCall {
                op: "entity.trash".to_owned(),
                slots: BTreeMap::new(),
            }],
            last_undo_summary: Some(format!("Added {event}")),
            ..SessionState::default()
        };
        out.push(RawExample {
            slice: Slice::S12,
            pair: None,
            thread_id: Some(tid.clone()),
            turn_index: Some(2),
            user_text: format!("Undo that {event} change we just committed (#{t})"),
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: st_undo,
            catalog_override: None,
            target_ir: "undo()".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });

        // Turn 3: cancel()
        let st_cancel = SessionState {
            pending_proposal: Some(Proposal {
                id: format!("p-cancel-{t}"),
                op: "event.propose".to_owned(),
                calls: vec![ActCall {
                    op: "event.propose".to_owned(),
                    slots: BTreeMap::from([(
                        "title".to_owned(),
                        SlotValue::Text(event.to_owned()),
                    )]),
                }],
                ready: true,
                destructive: false,
                fields: Vec::new(),
                missing_slots: Vec::new(),
                editor_route: Some("@screen.calendar.event".to_owned()),
                summary_lines: vec![format!("Propose {event}")],
                pre_images: BTreeMap::new(),
            }),
            ..SessionState::default()
        };
        out.push(RawExample {
            slice: Slice::S12,
            pair: None,
            thread_id: Some(tid.clone()),
            turn_index: Some(3),
            user_text: format!("Cancel the pending {event} proposal ({city} #{t})"),
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: st_cancel,
            catalog_override: None,
            target_ir: "cancel()".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });

        // Turn 4: @reply append to [LAST_COMMITTED] note
        let mut st_reply = SessionState {
            scope_app: Some("notes".to_owned()),
            last_reply: Some(format!("Summary outline for {city} trip")),
            ..SessionState::default()
        };
        st_reply.push_salient(entity(&format!("note-lc-{t}"), "note", note, false, true));
        out.push(RawExample {
            slice: Slice::S12,
            pair: None,
            thread_id: Some(tid.clone()),
            turn_index: Some(4),
            user_text: format!("Edit {note} note body with your last reply (#{t})"),
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: st_reply,
            catalog_override: None,
            target_ir: "do(note.edit(id=@e1, body=@reply))".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });

        // Turn 5: @d0 focused date
        let st_focus = SessionState {
            scope_app: Some("calendar".to_owned()),
            date_focus: Some(pick(pool.dates, t).to_owned()),
            ..SessionState::default()
        };
        out.push(RawExample {
            slice: Slice::S12,
            pair: None,
            thread_id: Some(tid),
            turn_index: Some(5),
            user_text: format!("Propose event {event} on the focused day ({city} #{t})"),
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: st_focus,
            catalog_override: None,
            target_ir: format!(
                "do(event.propose(title=\"{}\", starts=@d0))",
                escape_ir_str(event)
            ),
            standard_catalog: true,
            pre_grounded: None,
        });
    }
}

fn permute_entities(grounded: &mut GroundedTurn, target_ir: &mut String, rng: &mut SeededRng) {
    let n = grounded.entities.len();
    if n < 2 {
        return;
    }
    let mut order: Vec<usize> = (0..n).collect();
    rng.shuffle(&mut order);
    if order.iter().enumerate().all(|(i, &o)| i == o) {
        order.swap(0, 1);
    }

    let old_entities = grounded.entities.clone();
    let mut remap: BTreeMap<String, String> = BTreeMap::new();
    let mut new_entities = Vec::with_capacity(n);

    for (new_idx, &old_idx) in order.iter().enumerate() {
        let mut ent = old_entities[old_idx].clone();
        let old_handle = ent.handle.clone();
        let new_handle = format!("@e{}", new_idx + 1);
        remap.insert(old_handle, new_handle.clone());
        ent.handle = new_handle;
        new_entities.push(ent);
    }
    grounded.entities = new_entities;

    for group in &mut grounded.ambiguous {
        for cand in &mut group.candidates {
            if let Some(mapped) = remap.get(&cand.handle) {
                cand.handle = mapped.clone();
            }
        }
    }

    for (idx, old_h) in remap.keys().enumerate() {
        let placeholder = format!("__EPERM_{idx}__");
        *target_ir = replace_handle_token(target_ir, old_h, &placeholder);
    }
    for (idx, new_h) in remap.values().enumerate() {
        let placeholder = format!("__EPERM_{idx}__");
        *target_ir = target_ir.replace(&placeholder, new_h);
    }
}

fn replace_handle_token(text: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let nlen = needle.len();
    let mut i = 0;
    while i < bytes.len() {
        if text[i..].starts_with(needle) {
            let end = i + nlen;
            let right_ok =
                end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
            if right_ok {
                out.push_str(replacement);
                i = end;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn maybe_randomize_meta_schema(
    catalog: &mut CatalogManifest,
    grounded: &mut GroundedTurn,
    target_ir: &mut String,
    rng: &mut SeededRng,
) -> bool {
    let Some(old_op) = single_do_op(target_ir).map(str::to_owned) else {
        return false;
    };
    if target_ir.contains("find(") {
        return false;
    }

    let prefixes = ["item", "entry", "record", "vault_op", "obj", "rec"];
    let verbs = ["put", "save", "register", "store", "apply", "commit"];
    let new_op = format!(
        "{}.{}",
        prefixes[rng.gen_range(prefixes.len())],
        verbs[rng.gen_range(verbs.len())]
    );
    if catalog.actions.iter().any(|a| a.op == new_op) {
        return false;
    }

    let Some(card) = catalog.actions.iter_mut().find(|a| a.op == old_op) else {
        return false;
    };
    card.op.clone_from(&new_op);

    let mut rewritten = target_ir.replacen(&format!("do({old_op}("), &format!("do({new_op}("), 1);
    let mut field_renames: Vec<(String, String)> = Vec::new();
    let existing_names: BTreeSet<String> = card.fields.iter().map(|f| f.name.clone()).collect();

    for field in &mut card.fields {
        if let FieldType::Enum(values) = &mut field.field_type {
            let mut cues = Vec::new();
            for (index, value) in values.iter_mut().enumerate() {
                let alias = format!("option_{index}");
                let cue = field
                    .cue
                    .as_deref()
                    .unwrap_or("")
                    .split('|')
                    .find_map(|entry| {
                        entry
                            .strip_prefix(value.as_str())
                            .filter(|rest| rest.starts_with('('))
                    });
                cues.push(format!(
                    "{alias}{}",
                    cue.map_or_else(|| format!("({value})"), str::to_owned)
                ));
                for end in [",", ")"] {
                    rewritten = rewritten.replace(
                        &format!("{}={value}{end}", field.name),
                        &format!("{}={alias}{end}", field.name),
                    );
                }
                *value = alias;
            }
            field.cue = Some(cues.join("|"));
        }
        let renamed = match field.name.as_str() {
            "title" => Some("heading"),
            "due" => Some("due_date"),
            "starts" => Some("start_time"),
            "payee" => Some("vendor"),
            "amount_minor" => Some("total_amt"),
            "body" => Some("content"),
            "note" => Some("memo"),
            _ => None,
        };
        if let Some(new_name) = renamed
            && !existing_names.contains(new_name)
        {
            field_renames.push((field.name.clone(), new_name.to_owned()));
            field.name = new_name.to_owned();
        }
    }

    for op in &mut grounded.candidate_ops {
        if *op == old_op {
            op.clone_from(&new_op);
        }
    }

    for (old_f, new_f) in field_renames {
        rewritten = rewritten.replace(&format!("({old_f}="), &format!("({new_f}="));
        rewritten = rewritten.replace(&format!(", {old_f}="), &format!(", {new_f}="));
    }

    if parse_ir(&rewritten).is_ok() {
        *target_ir = rewritten;
        true
    } else {
        false
    }
}
