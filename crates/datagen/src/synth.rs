use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use centraid_assist::ground::{CeixHit, GroundedTurn, PreGrounder, ValueKind};
use centraid_assist::ir::{ActCall, AstGuard, SlotValue, parse_ir};
use centraid_assist::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType};
use centraid_assist::state::{
    EntityHandle, Proposal, RecentTurn, SessionState, WorkingSet, static_system_prefix,
};
use centraid_assist_eval::Slice;
use serde::{Deserialize, Serialize};

use crate::gbnf::gbnf_accepts;
use crate::pools::{POOLS, SplitPool, pick};
use crate::rng::SeededRng;
use crate::templates::{bank, fill_placeholders, pick_str};
use crate::vault_check::VaultSavepointValidator;
use crate::vision::{CardKind, inject_ocr_noise, render_synthetic_card_png_bytes};
use crate::weights::{RenderedTokens, render_weighted_tokens, tokenizer};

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
    allow_schema_randomization: bool,
}

impl RawExample {
    fn simple(slice: Slice, user_text: String, target_ir: String) -> Self {
        Self {
            slice,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state: SessionState::default(),
            catalog_override: None,
            target_ir,
            standard_catalog: true,
            allow_schema_randomization: false,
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

/// Generates all 12 slices deterministically for `split`, strictly disjoint across splits,
/// covering every action, read, and guide in `base_catalog`.
///
/// # Errors
/// Returns an error if any generated IR fails parsing, guards, GBNF, SQLite savepoint validation,
/// or PNG rendering.
pub fn generate_split(
    split: Split,
    base_catalog: &CatalogManifest,
    master_seed: u64,
) -> Result<Vec<DatasetRecord>, String> {
    generate_split_scaled(split, base_catalog, master_seed, false)
}

/// Generates all 12 slices deterministically; `smoke = true` keeps full action/read/guide coverage
/// at 1 example per op so debug-mode tests complete quickly.
///
/// # Errors
/// Returns an error if any generated IR fails parsing, guards, GBNF, SQLite savepoint validation,
/// or PNG rendering.
pub fn generate_split_scaled(
    split: Split,
    base_catalog: &CatalogManifest,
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

    let (
        per_action,
        per_read,
        n_day1,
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
        n_v11,
        n_v12,
        n_v13,
        n_v14,
    ) = if smoke {
        (
            1usize, 1usize, 70usize, 14, 27, 6, 6, 6, 8, 1, 4, 6, 4, 18, 10, 16, 6, 8usize,
        )
    } else {
        match split {
            Split::Train => (
                30usize, 26usize, 3500usize, 680, 972, 220, 200, 220, 240, 32, 100, 680, 180, 432,
                900, 800, 480, 600usize,
            ),
            Split::Val | Split::Test => (
                3usize, 3usize, 420usize, 84, 108, 28, 24, 24, 32, 4, 16, 90, 24, 54, 100, 80, 48,
                60usize,
            ),
        }
    };

    let mut raw_examples = Vec::new();
    build_full_catalog_actions(pool, base_catalog, &grounder, per_action, &mut raw_examples);
    build_full_catalog_reads(pool, base_catalog, &grounder, per_read, &mut raw_examples);
    build_day1_examples(pool, n_day1, &mut raw_examples);
    build_composable_s12(pool, n_comp, &mut raw_examples);
    build_s2_chat(pool, n_chat, &mut raw_examples);
    build_s3_ambiguous(pool, n_ambig, &mut raw_examples);
    build_s4_proposals(pool, n_prop, &mut raw_examples);
    build_s5_locker(pool, base_catalog, n_locker, &mut raw_examples);
    build_s6_chains(pool, n_chain, &mut raw_examples);
    build_s8_guides(pool, base_catalog, n_guide, &mut raw_examples);
    build_s9_unseen(pool, base_catalog, n_zero, &mut raw_examples);
    build_s10_vision(pool, n_vision, &mut rng, &mut raw_examples);
    build_s11_mutations(pool, base_catalog, n_s11, &mut raw_examples);
    build_s12_multiturn(pool, n_s12, &mut raw_examples);
    build_v11_general_distributions(pool, n_v11, &mut raw_examples);
    build_v12_general_distributions(pool, n_v12, &mut raw_examples);
    build_v13_general_distributions(pool, n_v13, &mut raw_examples);
    build_v14_general_distributions(pool, n_v14, &mut raw_examples);

    let mut randomized = BTreeSet::new();
    if split == Split::Train {
        let mut eligible: Vec<usize> = raw_examples
            .iter()
            .enumerate()
            .filter_map(|(idx, ex)| {
                if !ex.allow_schema_randomization
                    || !ex.standard_catalog
                    || ex.catalog_override.is_some()
                {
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
        let required = (eligible.len() / 5).max(1);
        randomized.extend(eligible.into_iter().take(required));
    }

    let bpe = tokenizer().map_err(|e| e.to_string())?;
    let mut records = Vec::with_capacity(raw_examples.len());

    for (idx, mut ex) in raw_examples.into_iter().enumerate() {
        inject_distractor_entities(pool, &mut ex, idx);
        let id = format!("{}_{}_{:04}", split.as_str(), ex.slice.as_str(), idx + 1);
        let mut catalog = ex.catalog_override.unwrap_or_else(|| base_catalog.clone());
        let mut target_ir = ex.target_ir;
        let mut entity_permuted = false;
        let mut schema_randomized = !ex.standard_catalog && ex.slice == Slice::S11;

        let mut grounded = grounder.ground_with_catalog(
            &ex.user_text,
            &ex.ocr_lines,
            &ex.state,
            &catalog,
            &ex.ceix_hits,
            None,
            FIXED_TZ,
            Some(FIXED_NOW_ISO),
        );

        if split == Split::Train && grounded.entities.len() >= 2 {
            permute_entities(&mut grounded, &mut target_ir, &mut rng);
            entity_permuted = true;
        }

        if randomized.contains(&idx)
            && maybe_randomize_meta_schema(&mut catalog, &mut target_ir, &mut rng)
        {
            schema_randomized = true;
        }

        grounded.fit_token_budget_for_input(&ex.state, &catalog, ex.image_card.is_some(), |text| {
            bpe.encode(text).map_or(usize::MAX, |(ids, _)| ids.len())
        });

        let parsed =
            parse_ir(&target_ir).map_err(|e| format!("invalid IR for {id}: {target_ir} ({e})"))?;
        AstGuard::check(&parsed.ir)
            .map_err(|e| format!("AstGuard error for {id}: {target_ir} ({e})"))?;
        AstGuard::check_provenance(&parsed.ir, &grounded, &ex.state).map_err(|e| {
            format!(
                "provenance error for {id}: {target_ir} ({e}); text={:?}; values={:?}; entities={:?}",
                ex.user_text, grounded.values, grounded.entities
            )
        })?;

        if ex.standard_catalog && !schema_randomized {
            validator
                .validate_savepoint(&parsed.ir, base_catalog)
                .map_err(|e| format!("savepoint error for {id}: {target_ir} ({e})"))?;
        }

        let grammar = centraid_assist::grammar::compile_provenance_gbnf_with_state(
            &grounded, &catalog, &ex.state,
        );
        if !gbnf_accepts(&grammar, &target_ir) {
            return Err(format!(
                "GBNF rejected {id}: text={:?}, target={target_ir:?}, values={:?}, entities={:?}",
                ex.user_text, grounded.values, grounded.entities
            ));
        }

        let image_png = if let Some((card_kind, card_title)) = ex.image_card {
            let png_bytes = render_synthetic_card_png_bytes(card_kind, &card_title, &ex.ocr_lines)?;
            Some(base64::engine::general_purpose::STANDARD.encode(png_bytes))
        } else {
            None
        };

        let mut dynamic = grounded.render_for_input(&ex.state, &catalog, image_png.is_some());
        if image_png.is_some() {
            let body = dynamic
                .strip_prefix("<|im_start|>user\n<__media__>")
                .ok_or("missing trusted image slot in rendered user turn")?;
            dynamic =
                format!("<|im_start|>user\n<|vision_start|><|image_pad|><|vision_end|>{body}");
        }
        let prompt = format!("{}{dynamic}", static_system_prefix());
        let render = render_weighted_tokens(&prompt, &target_ir).map_err(|e| e.to_string())?;

        records.push(DatasetRecord {
            id,
            split,
            slice: ex.slice,
            pair: ex.pair,
            thread_id: ex.thread_id,
            turn_index: ex.turn_index,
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

fn build_full_catalog_actions(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    per_action: usize,
    out: &mut Vec<RawExample>,
) {
    const TERSES: &[&str] = &["pls", "quick", "plz", "can u"];
    let b = bank();

    for (card_idx, card) in catalog.actions.iter().enumerate() {
        let stems = b.actions.get(&card.op);
        let needs_anchor = card.fields.iter().any(|f| {
            f.required
                && matches!(f.field_type, FieldType::EntityRef)
                && matches!(
                    f.name.as_str(),
                    "id" | "entity_id" | "point_id" | "date_id" | "from"
                )
        });

        for v in 0..per_action {
            let salt = card_idx * 37 + v;
            let is_terse = (v + card_idx) % 7 == 5;
            let is_partial = (v + card_idx) % 7 == 6
                && card.fields.len() >= 2
                && (!needs_anchor || card.fields.len() >= 2);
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
            let mut skipped_partial_field = false;

            let max_optional = if is_partial { 0 } else { 1 + (v % 3) };
            let mut optional_taken = 0usize;

            for (f_idx, field) in card.fields.iter().enumerate() {
                let is_anchor = field.required
                    && matches!(field.field_type, FieldType::EntityRef)
                    && matches!(
                        field.name.as_str(),
                        "id" | "entity_id" | "point_id" | "date_id" | "from"
                    );
                if is_partial && !skipped_partial_field && !is_anchor && card.fields.len() >= 2 {
                    skipped_partial_field = true;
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
                        phrase_parts.push(natural_money_phrase(&field.name, amt, salt + money_idx));
                        planned_fields
                            .push((field, PlannedField::Value(ValueKind::Money, money_idx)));
                        money_idx += 1;
                    }
                    FieldType::Number => {
                        let num = pick(pool.numbers, salt + num_idx);
                        phrase_parts.push(natural_number_phrase(&field.name, num));
                        planned_fields
                            .push((field, PlannedField::Value(ValueKind::Number, num_idx)));
                        num_idx += 1;
                    }
                    FieldType::Date => {
                        let dt = pick_date(pool, salt + date_idx * 5);
                        phrase_parts.push(natural_date_phrase(&field.name, dt, salt + date_idx));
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
                            phrase_parts.push(format!("at {ph}"));
                            planned_fields
                                .push((field, PlannedField::Value(ValueKind::Phone, phone_idx)));
                            phone_idx += 1;
                        } else {
                            let em = pick(pool.emails, salt + email_idx);
                            phrase_parts.push(format!("at {em}"));
                            planned_fields
                                .push((field, PlannedField::Value(ValueKind::Email, email_idx)));
                            email_idx += 1;
                        }
                    }
                    FieldType::Bool => {
                        let bval = (salt + f_idx) % 2 == 0;
                        phrase_parts.push(natural_bool_phrase(&field.name, bval));
                        planned_fields.push((field, PlannedField::Bool(bval)));
                    }
                    FieldType::Enum(values) if !values.is_empty() => {
                        let op_qual = card.op.split('/').nth(1);
                        let chosen = op_qual
                            .and_then(|q| values.iter().find(|val| val.as_str() == q))
                            .unwrap_or(&values[(salt + f_idx) % values.len()]);
                        phrase_parts.push(enum_surface(field, chosen, salt + f_idx));
                        planned_fields.push((field, PlannedField::Enum(chosen.clone())));
                    }
                    FieldType::Enum(_) => {}
                    FieldType::EntityRef => {
                        let (kind, title) = sample_entity_title(
                            pool,
                            &card.op,
                            &field.name,
                            &card.app,
                            salt + ent_counter,
                        );
                        let eid = format!("{}-{}-{}-{}", pool.split_tag, card_idx, v, ent_counter);
                        ceix_hits.push(hit(&eid, &kind, &title, true));
                        phrase_parts.push(natural_entity_phrase(
                            &field.name,
                            &title,
                            salt + ent_counter,
                        ));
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
                        phrase_parts.push(format!("for those {} items", pick(pool.tags, salt)));
                        planned_fields.push((field, PlannedField::Set("@s1".to_owned())));
                    }
                    FieldType::Text => {
                        let txt = sample_text_for_field(pool, &field.name, &card.app, salt + f_idx);
                        phrase_parts.push(natural_text_phrase(&field.name, &txt, salt + f_idx));
                        planned_fields.push((field, PlannedField::Text(txt)));
                    }
                }
            }

            let lead = if is_terse {
                pick(TERSES, salt)
            } else {
                pick(pool.leadins, salt)
            };
            let stem = stems
                .map(|list| pick_str(list, salt).to_owned())
                .unwrap_or_else(|| card.gloss.clone());
            let city_ctx = pick(pool.places, salt + 3);
            let user_text = if phrase_parts.is_empty() {
                format!("{lead} {stem} for {city_ctx}")
            } else {
                format!("{lead} {stem} {}", phrase_parts.join(", "))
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

            let slot_strs = resolve_planned_slots(&planned_fields, &grounded);
            let target_ir = format!("do({}({}))", card.op, slot_strs.join(", "));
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
                allow_schema_randomization: true,
            });
        }
    }
}

fn build_full_catalog_reads(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    per_read: usize,
    out: &mut Vec<RawExample>,
) {
    let b = bank();
    for (r_idx, card) in catalog.reads.iter().enumerate() {
        let stems = b.reads.get(&card.kind);
        for v in 0..per_read {
            let salt = r_idx * 41 + v;
            let state = SessionState {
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

            let bare_read = card.kind == "account" && v % 3 == 0;
            let filter_budget = if bare_read { 0 } else { 1 + (v % 2) };
            let mut taken = 0usize;

            for (f_idx, field) in card.fields.iter().enumerate() {
                if taken >= filter_budget {
                    break;
                }
                if matches!(field.name.as_str(), "within" | "exclude" | "date") {
                    continue;
                }
                if field.name == "tag" && v % 4 != 3 {
                    continue;
                }
                if (f_idx + v) % 2 == 1 && card.fields.len() > 2 {
                    continue;
                }
                match &field.field_type {
                    FieldType::Date => {
                        let dt = pick_date(pool, salt + date_idx * 5);
                        phrase_parts.push(natural_date_phrase(&field.name, dt, salt + date_idx));
                        planned.push((field, PlannedField::Value(ValueKind::Date, date_idx)));
                        date_idx += 1;
                        taken += 1;
                    }
                    FieldType::Money => {
                        let amt = pick(pool.amounts, salt + money_idx);
                        phrase_parts.push(natural_money_phrase(&field.name, amt, salt + money_idx));
                        planned.push((field, PlannedField::Value(ValueKind::Money, money_idx)));
                        money_idx += 1;
                        taken += 1;
                    }
                    FieldType::Number => {
                        let num = pick(pool.numbers, salt + num_idx);
                        phrase_parts.push(natural_number_phrase(&field.name, num));
                        planned.push((field, PlannedField::Value(ValueKind::Number, num_idx)));
                        num_idx += 1;
                        taken += 1;
                    }
                    FieldType::Bool => {
                        let bval = (salt + f_idx) % 2 == 0;
                        phrase_parts.push(natural_bool_phrase(&field.name, bval));
                        planned.push((field, PlannedField::Bool(bval)));
                        taken += 1;
                    }
                    FieldType::Enum(values) if !values.is_empty() => {
                        let chosen = &values[(salt + f_idx) % values.len()];
                        phrase_parts.push(enum_surface(field, chosen, salt));
                        planned.push((field, PlannedField::Enum(chosen.clone())));
                        taken += 1;
                    }
                    FieldType::EntityRef => {
                        let (ekind, title) = sample_entity_title(
                            pool,
                            &card.kind,
                            &field.name,
                            &card.app,
                            salt + ent_idx,
                        );
                        let eid = format!("{}-r-{}-{}-{}", pool.split_tag, r_idx, v, ent_idx);
                        ceix_hits.push(hit(&eid, &ekind, &title, true));
                        phrase_parts.push(natural_entity_phrase(
                            &field.name,
                            &title,
                            salt + ent_idx,
                        ));
                        planned.push((field, PlannedField::Entity(eid)));
                        ent_idx += 1;
                        taken += 1;
                    }
                    FieldType::Text => {
                        let txt = sample_text_for_field(pool, &field.name, &card.app, salt + f_idx);
                        phrase_parts.push(natural_text_phrase(&field.name, &txt, salt + f_idx));
                        planned.push((field, PlannedField::Text(txt)));
                        taken += 1;
                    }
                    _ => {}
                }
            }

            let lead = pick(pool.leadins, salt);
            let stem = stems
                .map(|list| pick_str(list, salt).to_owned())
                .unwrap_or_else(|| format!("show my {}", card.kind));
            let user_text = if phrase_parts.is_empty() {
                format!("{lead} {stem}")
            } else {
                format!("{lead} {stem} {}", phrase_parts.join(", "))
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
            let slot_strs = resolve_planned_slots(&planned, &grounded);
            let target_ir = if slot_strs.is_empty() {
                format!("find({})", card.kind)
            } else {
                format!("find({}, {})", card.kind, slot_strs.join(", "))
            };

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
                allow_schema_randomization: false,
            });
        }
    }
}

fn build_day1_examples(pool: &SplitPool, total: usize, out: &mut Vec<RawExample>) {
    let b = &bank().day1;
    for i in 0..total {
        let arm = i % 70;
        let cycle = i / 70;
        let lead = pick(pool.leadins, i);
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let event = pick(pool.events, i);
        let event_lower = event.to_ascii_lowercase();
        let note = pick(pool.notes, i);
        let note2 = pick(pool.notes, i + 4);
        let doc = pick(pool.docs, i);
        let doc2 = pick(pool.docs, i + 3);
        let item = pick(pool.append_items, i);
        let tag = pick(pool.tags, i);
        let merchant = pick(pool.merchants, i);
        let merchant_lower = merchant.to_ascii_lowercase();
        let amt = pick(pool.amounts, i);
        let bare_amt = amt
            .trim_start_matches('$')
            .split('.')
            .next()
            .unwrap_or("25");
        let num = pick(pool.numbers, i);
        let ndate = pick(pool.natural_dates, i);
        let dt = pick(pool.dates, i);
        let person = pick(pool.people_a, i);
        let phone = pick(pool.phones, i);
        let email = pick(pool.emails, i);
        let account = pick(pool.accounts, i);
        let cat = pick(pool.categories, i);
        let cat_lower = cat.to_ascii_lowercase();
        let cat_sg = cat_lower.strip_suffix('s').unwrap_or(&cat_lower);
        let snippet = pick(pool.note_snippets, i);
        let album = pick(pool.folders, i);
        let folder = album;
        let qlead = question_lead(pool, i);
        let task2 = pick(pool.tasks, i + 1);
        let task2_title = capitalize_first(task2);
        let item2 = pick(pool.append_items, i + 1);
        let item3 = pick(pool.append_items, i + 2);
        let place = pick(pool.places, i);

        match arm {
            0 | 1 => {
                let tmpl = pick_str(&b.task_add, cycle + arm);
                let txt =
                    fill_placeholders(tmpl, &[("lead", lead), ("task", task), ("ndate", ndate)]);
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!(
                        "do(task.add(title=\"{}\", due=@d1))",
                        escape_ir_str(&task_title)
                    ),
                ));
            }
            2 => {
                let tmpl = pick_str(&b.task_add_nodate, cycle);
                let txt = fill_placeholders(tmpl, &[("task", task)]);
                out.push(RawExample::simple(
                    Slice::S4,
                    txt,
                    format!("do(task.add(title=\"{}\"))", escape_ir_str(&task_title)),
                ));
            }
            3 => {
                let eid = format!("d1-te-{i}");
                let txt = if cycle.is_multiple_of(2) {
                    format!("push {task} deadline to {ndate}")
                } else {
                    format!("move {task} to {ndate}")
                };
                let mut ex =
                    RawExample::simple(Slice::S1, txt, "do(task.edit(id=@e1, due=@d1))".to_owned());
                ex.ceix_hits.push(hit(&eid, "task", &task_title, true));
                out.push(ex);
            }
            4 => {
                let eid = format!("d1-tc-{i}");
                let (txt, entity_title) = match cycle % 3 {
                    0 => (format!("tick off {task}"), task_title.clone()),
                    1 => (format!("finished {task}"), task_title.clone()),
                    _ => (
                        format!("finished calling {person}"),
                        format!("Call {person}"),
                    ),
                };
                let mut ex =
                    RawExample::simple(Slice::S1, txt, "do(task.complete(id=@e1))".to_owned());
                ex.ceix_hits.push(hit(&eid, "task", &entity_title, true));
                out.push(ex);
            }
            5 => {
                let eid = format!("d1-tr-{i}");
                let txt = if cycle.is_multiple_of(2) {
                    format!("reopen finished {task}")
                } else {
                    format!("uncheck {task}")
                };
                let mut ex =
                    RawExample::simple(Slice::S1, txt, "do(task.reopen(id=@e1))".to_owned());
                ex.ceix_hits.push(hit(&eid, "task", &task_title, true));
                out.push(ex);
            }
            6 => {
                let eid = format!("d1-tx-{i}");
                let txt = match cycle % 3 {
                    0 => format!("drop the {task} reminder"),
                    1 => format!("cancel {task}"),
                    _ => format!("skip {task} task"),
                };
                let mut ex =
                    RawExample::simple(Slice::S7, txt, "do(task.cancel(id=@e1))".to_owned());
                ex.ceix_hits.push(hit(&eid, "task", &task_title, true));
                out.push(ex);
            }
            7 => {
                let (txt, target) = if cycle.is_multiple_of(2) {
                    (
                        format!("{lead} show my pending {tag} tasks due {ndate}"),
                        format!(
                            "find(task, status=open, due=@d1, tag=\"{}\")",
                            escape_ir_str(tag)
                        ),
                    )
                } else {
                    (
                        format!("{lead} what's on my plate {ndate}?"),
                        "find(task, status=open, due=@d1)".to_owned(),
                    )
                };
                out.push(RawExample::simple(Slice::S1, txt, target));
            }
            8 => {
                let (txt, target) = if cycle.is_multiple_of(2) {
                    (
                        format!("{lead} pull up unfinished {tag} checklist items"),
                        format!("find(task, status=open, tag=\"{}\")", escape_ir_str(tag)),
                    )
                } else {
                    (
                        format!("{lead} show my remaining open checklist items"),
                        "find(task, status=open)".to_owned(),
                    )
                };
                out.push(RawExample::simple(Slice::S1, txt, target));
            }
            9 => {
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} show starred tasks"),
                    "find(task, starred=true)".to_owned(),
                ));
            }
            10 => {
                let tmpl = pick_str(&b.task_finished_read, cycle);
                let txt = fill_placeholders(tmpl, &[("ndate", ndate)]);
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} {txt}"),
                    "find(task, status=completed, completed=@d1)".to_owned(),
                ));
            }
            11 => {
                let exact = cycle.is_multiple_of(2);
                let txt = if (cycle / 2).is_multiple_of(2) {
                    format!("{lead} did i finish {task}?")
                } else {
                    format!("{lead} did i check off {task}?")
                };
                let mut ex =
                    RawExample::simple(Slice::S1, txt, "find(task, status=completed)".to_owned());
                ex.ceix_hits
                    .push(hit(&format!("d1-qtc-{i}"), "task", &task_title, exact));
                out.push(ex);
            }
            12 => {
                if cycle.is_multiple_of(2) {
                    let txt = if (cycle / 2).is_multiple_of(2) {
                        format!("{lead} show my overdue tasks")
                    } else {
                        format!("{} which tasks are overdue?", question_lead(pool, i))
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        "find(task, status=open, due_before=@d1)".to_owned(),
                    ));
                } else {
                    let tmpl = pick_str(&b.overdue_tagged_read, cycle);
                    let txt = fill_placeholders(tmpl, &[("tag", tag)]);
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{lead} show {txt}"),
                        format!(
                            "find(task, status=open, due_before=@d1, tag=\"{}\")",
                            escape_ir_str(tag)
                        ),
                    ));
                }
            }
            13 => {
                let prefix = if (cycle / 2).is_multiple_of(2) {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let txt = if cycle.is_multiple_of(2) {
                    format!("{prefix}book a {event_lower} {ndate}")
                } else {
                    format!("{prefix}book {event} {ndate}")
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d1))",
                        escape_ir_str(event)
                    ),
                ));
            }
            14 => {
                let eid = format!("d1-e-{i}");
                let txt = match cycle % 3 {
                    0 => format!("shift {event} to {ndate}"),
                    1 => format!("move {event} to {ndate}"),
                    _ => format!("postpone {event} to {ndate}"),
                };
                let mut ex = RawExample::simple(
                    Slice::S1,
                    txt,
                    "do(event.edit(id=@e1, starts=@d1))".to_owned(),
                );
                ex.ceix_hits.push(hit(&eid, "event", event, true));
                out.push(ex);
            }
            15 => {
                let eid = format!("d1-ec-{i}");
                let mut ex = RawExample::simple(
                    Slice::S7,
                    format!("scrap my {event} appointment"),
                    "do(event.cancel(id=@e1))".to_owned(),
                );
                ex.ceix_hits.push(hit(&eid, "event", event, true));
                out.push(ex);
            }
            16 => {
                let txt = match cycle % 3 {
                    0 => format!("{lead} am i free {ndate}?"),
                    1 => format!("{lead} got any openings {ndate}?"),
                    _ => format!("{lead} check my schedule {ndate}"),
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    "find(event, start=@d1)".to_owned(),
                ));
            }
            17 => {
                let tmpl = pick_str(&b.event_booked_read, cycle);
                let txt = fill_placeholders(tmpl, &[("event", event)]);
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!("find(event, query=\"{}\")", escape_ir_str(event)),
                ));
            }
            18 => {
                let exact = cycle.is_multiple_of(2);
                let txt = match cycle % 3 {
                    0 => format!("{lead} did i cancel the {event}?"),
                    1 => format!("{lead} was {event} cancelled?"),
                    _ => format!("{lead} check if {event} was called off"),
                };
                let mut ex =
                    RawExample::simple(Slice::S1, txt, "find(event, status=cancelled)".to_owned());
                ex.ceix_hits
                    .push(hit(&format!("d1-qec-{i}"), "event", event, exact));
                out.push(ex);
            }
            19 => match cycle % 3 {
                0 => {
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{lead} start note {note}: {snippet}"),
                        format!(
                            "do(note.create(title=\"{}\", body=\"{}\"))",
                            escape_ir_str(note),
                            escape_ir_str(snippet)
                        ),
                    ));
                }
                1 => {
                    let code4 = format!("{:04}", 1300 + (i * 97) % 8500);
                    let tmpl = pick_str(&b.note_code, cycle);
                    let txt = fill_placeholders(tmpl, &[("note", note), ("code4", &code4)]);
                    let body = if (cycle / 3).is_multiple_of(2) {
                        format!("{note} is {code4}")
                    } else {
                        format!("{note}: {code4}")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        format!(
                            "do(note.create(title=\"{}\", body=\"{}\"))",
                            escape_ir_str(note),
                            escape_ir_str(&body)
                        ),
                    ));
                }
                _ => {
                    let prefix = if (cycle / 3).is_multiple_of(2) {
                        String::new()
                    } else {
                        format!("{lead} ")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{prefix}make a quick note about {note}"),
                        format!("do(note.create(title=\"{}\"))", escape_ir_str(note)),
                    ));
                }
            },
            20 => {
                let eid = format!("d1-na-{i}");
                let mut ex = if cycle.is_multiple_of(2) {
                    let tmpl = pick_str(&b.note_append, cycle);
                    let txt = fill_placeholders(tmpl, &[("item", item), ("note", note)]);
                    RawExample::simple(
                        Slice::S1,
                        txt,
                        format!("do(note.edit(id=@e1, append=\"{}\"))", escape_ir_str(item)),
                    )
                } else {
                    RawExample::simple(
                        Slice::S1,
                        format!("rename note {note} to {note2}"),
                        format!("do(note.edit(id=@e1, title=\"{}\"))", escape_ir_str(note2)),
                    )
                };
                ex.ceix_hits.push(hit(&eid, "note", note, true));
                out.push(ex);
            }
            21 => {
                let tmpl = pick_str(&b.note_exists_read, cycle);
                let txt = fill_placeholders(tmpl, &[("note", note)]);
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!("find(note, query=\"{}\")", escape_ir_str(note)),
                ));
            }
            22 => {
                let tmpl = pick_str(&b.note_edited_read, cycle);
                let txt = fill_placeholders(tmpl, &[("ndate", ndate)]);
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} {txt}"),
                    "find(note, updated=@d1)".to_owned(),
                ));
            }
            23 => match cycle % 3 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} browse notes written {dt}"),
                    "find(note, created=@d1)".to_owned(),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} show favorite notes for {tag}"),
                    "find(note, starred=true)".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} list notes under label {tag}"),
                    format!("find(note, tag=\"{}\")", escape_ir_str(tag)),
                )),
            },
            24 => {
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} write blank text doc named {doc}"),
                    format!("do(document.create_text(title=\"{}\"))", escape_ir_str(doc)),
                ));
            }
            25 => {
                let eid = format!("d1-dr-{i}");
                let mut ex = RawExample::simple(
                    Slice::S1,
                    format!("retitle my {doc} file to {doc2}"),
                    format!(
                        "do(document.edit(id=@e1, title=\"{}\"))",
                        escape_ir_str(doc2)
                    ),
                );
                ex.ceix_hits.push(hit(&eid, "document", doc, true));
                out.push(ex);
            }
            26 => {
                let eid = format!("d1-d-{i}");
                let txt = if cycle.is_multiple_of(2) {
                    format!("pull open {doc}")
                } else if (cycle / 2).is_multiple_of(2) {
                    format!("{lead} did i trash my {doc}?")
                } else {
                    format!("{lead} did i throw away my {doc}?")
                };
                let mut ex =
                    RawExample::simple(Slice::S1, txt, "find(document, id=@e1)".to_owned());
                ex.ceix_hits.push(hit(&eid, "document", doc, true));
                out.push(ex);
            }
            27 => match cycle % 3 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} find archived files created {dt}"),
                    "find(document, created=@d1)".to_owned(),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} display starred files in {album}"),
                    "find(document, starred=true)".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} find files labeled {tag}"),
                    format!("find(document, tag=\"{}\")", escape_ir_str(tag)),
                )),
            },
            28 => {
                let eid = format!("d1-et-{i}");
                let mut ex = RawExample::simple(
                    Slice::S7,
                    format!("send {note} to trash"),
                    "do(entity.trash(id=@e1))".to_owned(),
                );
                ex.ceix_hits.push(hit(&eid, "note", note, true));
                out.push(ex);
            }
            29 => {
                let eid = format!("d1-ft-{i}");
                if cycle.is_multiple_of(2) {
                    let txt = if (cycle / 2).is_multiple_of(2) {
                        format!("star my {doc} doc")
                    } else {
                        format!("favorite {doc} now")
                    };
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        txt,
                        "do(flag.set/starred(id=@e1))".to_owned(),
                    );
                    ex.ceix_hits.push(hit(&eid, "document", doc, true));
                    out.push(ex);
                } else if (cycle / 2).is_multiple_of(2) {
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        format!("tag my {note} note with {tag}"),
                        format!("do(tag.add(id=@e1, label=\"{}\"))", escape_ir_str(tag)),
                    );
                    ex.ceix_hits.push(hit(&eid, "note", note, true));
                    out.push(ex);
                } else {
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        format!("label {doc} as {tag}"),
                        format!("do(tag.add(id=@e1, label=\"{}\"))", escape_ir_str(tag)),
                    );
                    ex.ceix_hits.push(hit(&eid, "document", doc, true));
                    out.push(ex);
                }
            }
            30 => match cycle % 3 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} pictures shot {ndate} in {tag}"),
                    "find(photo, taken=@d1)".to_owned(),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} show favorite snapshots from {album}"),
                    "find(photo, starred=true)".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} start album called {album}"),
                    format!(
                        "do(container.create(kind=album, title=\"{}\"))",
                        escape_ir_str(album)
                    ),
                )),
            },
            31 => {
                if cycle.is_multiple_of(2) {
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("spent {amt} at {merchant} {ndate}"),
                        format!(
                            "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                            escape_ir_str(merchant)
                        ),
                    ));
                } else {
                    out.push(RawExample::simple(
                        Slice::S4,
                        format!("paid {amt} at {merchant}"),
                        format!(
                            "do(transaction.add(title=\"{}\", amount_minor=@m1))",
                            escape_ir_str(merchant)
                        ),
                    ));
                }
            }
            32 => {
                let eid = format!("d1-txe-{i}");
                let mut ex = RawExample::simple(
                    Slice::S1,
                    format!("fix {merchant} charge to {amt}"),
                    "do(transaction.edit(id=@e1, amount_minor=@m1))".to_owned(),
                );
                ex.ceix_hits.push(hit(&eid, "transaction", merchant, true));
                out.push(ex);
            }
            33 => match cycle % 3 {
                0 => {
                    let tmpl = pick_str(&b.account_bare_read, cycle);
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{lead} {tmpl} in {}", pick(pool.places, i)),
                        "find(account)".to_owned(),
                    ));
                }
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} list expenses on {ndate}"),
                    "find(transaction, posted=@d1)".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} show {cat_lower} budget limits for {ndate}"),
                    "find(budget, month=@d1)".to_owned(),
                )),
            },
            34 => {
                let eid = format!("d1-b-{i}");
                let mut ex = RawExample::simple(
                    Slice::S1,
                    format!("set my {cat_lower} budget at {amt} {ndate}"),
                    "do(budget.set(category_id=@e1, amount_minor=@m1, month=@d1))".to_owned(),
                );
                ex.ceix_hits.push(hit(&eid, "category", cat, true));
                out.push(ex);
            }
            35 => {
                let eid = format!("d1-p-{i}");
                let mut ex = match cycle % 4 {
                    0 => RawExample::simple(
                        Slice::S1,
                        format!("save email {email} on {person}"),
                        "do(person.save_contact_point(id=@e1, kind=\"email\", value=@em1))"
                            .to_owned(),
                    ),
                    1 => RawExample::simple(
                        Slice::S1,
                        format!("store {phone} under {person}"),
                        "do(person.save_contact_point(id=@e1, kind=\"phone\", value=@p1))"
                            .to_owned(),
                    ),
                    2 => RawExample::simple(
                        Slice::S1,
                        format!("note on {person}: {snippet}"),
                        format!(
                            "do(person.add_note(id=@e1, text=\"{}\"))",
                            escape_ir_str(snippet)
                        ),
                    ),
                    _ => RawExample::simple(
                        Slice::S1,
                        format!("when was last catch-up with {person}?"),
                        "find(person, id=@e1)".to_owned(),
                    ),
                };
                ex.ceix_hits.push(hit(&eid, "person", person, true));
                out.push(ex);
            }
            36 => {
                let eid = format!("d1-tch-{i}");
                match cycle % 3 {
                    0 => {
                        let mut ex = RawExample::simple(
                            Slice::S1,
                            format!("met {person} for coffee {ndate}"),
                            "do(touch.log(people=@e1, kind=in_person, starts=@d1))".to_owned(),
                        );
                        ex.ceix_hits.push(hit(&eid, "person", person, true));
                        out.push(ex);
                    }
                    1 => {
                        let mut ex = RawExample::simple(
                            Slice::S1,
                            format!("called {person} {ndate}"),
                            "do(touch.log(people=@e1, kind=call, starts=@d1))".to_owned(),
                        );
                        ex.ceix_hits.push(hit(&eid, "person", person, true));
                        out.push(ex);
                    }
                    _ => {
                        let mut ex = RawExample::simple(
                            Slice::S1,
                            format!("create contact card for {person}"),
                            format!("do(person.add(title=\"{}\"))", escape_ir_str(person)),
                        );
                        ex.ceix_hits.clear();
                        out.push(ex);
                    }
                }
            }
            37 => match cycle % 5 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("ran {num} km session {ndate}"),
                    "do(workout.log(title=\"Run\", distance_m=@n1, starts=@d1))".to_owned(),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("did {num} min training {ndate}"),
                    "do(workout.log(title=\"Workout\", moving_s=@n1, starts=@d1))".to_owned(),
                )),
                2 => {
                    let txt = match (cycle / 5) % 3 {
                        0 => format!("logged body weight {num} kg {ndate}"),
                        1 => format!("my weight {ndate} is {num} kg, record it"),
                        _ => format!("record my weight {num} kg {ndate}"),
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        "do(measurement.log(metric=\"weight_kg\", value=@n1, day=@d1))".to_owned(),
                    ));
                }
                3 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} how many steps did i get {ndate}?"),
                    "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S12,
                    format!("{lead} average sleep hours {ndate}"),
                    "calc(find(daily_figure, metric=sleep_min, day=@d1), avg, value)".to_owned(),
                )),
            },
            38 => match cycle % 4 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("blew {bare_amt} at {merchant_lower} {ndate}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("spent {bare_amt} at {merchant_lower} {ndate}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                )),
                2 => out.push(RawExample::simple(
                    Slice::S4,
                    format!("dropped {bare_amt} dollars at {merchant_lower}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1))",
                        escape_ir_str(merchant)
                    ),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("paid {bare_amt} bucks at {merchant_lower} {ndate}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                )),
            },
            39 => match cycle % 3 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("log {amt} at {merchant_lower} {ndate}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("paid {amt} at {merchant_lower} {ndate}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S4,
                    format!("charged {amt} at {merchant_lower}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1))",
                        escape_ir_str(merchant)
                    ),
                )),
            },
            40 => {
                if cycle.is_multiple_of(2) {
                    let week_phrase = ["this week", "next week", "last week"][(cycle / 2) % 3];
                    let txt = if (cycle / 6).is_multiple_of(2) {
                        format!("{lead} what do i have {week_phrase}?")
                    } else {
                        format!("{lead} what is on my calendar {week_phrase}?")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        "find(event, start=@d1)".to_owned(),
                    ));
                } else {
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{lead} what's on my plate {ndate}?"),
                        "find(task, status=open, due=@d1)".to_owned(),
                    ));
                }
            }
            41 => {
                let mut ex = RawExample::simple(
                    Slice::S1,
                    format!("{lead} is my {event} still on for {ndate}?"),
                    "find(event, start=@d1)".to_owned(),
                );
                ex.ceix_hits
                    .push(hit(&format!("d1-qeo-{i}"), "event", event, false));
                out.push(ex);
            }
            42 => {
                if cycle.is_multiple_of(2) {
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{lead} did i log my {merchant_lower} trip {ndate}?"),
                        "find(transaction, posted=@d1)".to_owned(),
                    ));
                } else {
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{lead} favorite contacts list for {tag}"),
                        "find(person, starred=true)".to_owned(),
                    ));
                }
            }
            43 => {
                if cycle.is_multiple_of(2) {
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{lead} did i delete my {note} note?"),
                        format!("find(note, query=\"{}\")", escape_ir_str(note)),
                    ));
                } else {
                    out.push(RawExample::simple(
                        Slice::S12,
                        format!("how much total on {cat_sg} {ndate}?"),
                        format!(
                            "calc(find(transaction, category=\"{cat_sg}\", posted=@d1), sum, amount)"
                        ),
                    ));
                }
            }
            44 => {
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} jot down {note} notes: {snippet}"),
                    format!(
                        "do(note.create(title=\"{} notes\", body=\"{}\"))",
                        escape_ir_str(note),
                        escape_ir_str(snippet)
                    ),
                ));
            }
            45 => {
                let eid = format!("d1-rc-{i}");
                if cycle.is_multiple_of(2) {
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        format!("{lead} uncheck {task}"),
                        "do(task.reopen(id=@e1))".to_owned(),
                    );
                    ex.ceix_hits.push(hit(&eid, "task", &task_title, true));
                    out.push(ex);
                } else {
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        format!("{lead} finished calling {person}"),
                        "do(task.complete(id=@e1))".to_owned(),
                    );
                    ex.ceix_hits
                        .push(hit(&eid, "task", &format!("Call {person}"), true));
                    out.push(ex);
                }
            }
            46 => {
                let eid = format!("d1-txtr-{i}");
                let txt = match cycle % 3 {
                    0 => format!("{lead} delete {task}"),
                    1 => format!("delete {task} right now"),
                    _ => format!("{lead} move {task} to trash"),
                };
                let mut ex =
                    RawExample::simple(Slice::S7, txt, "do(entity.trash(id=@e1))".to_owned());
                ex.ceix_hits.push(hit(&eid, "task", &task_title, true));
                out.push(ex);
            }
            47 => {
                let eid = format!("d1-fl-{i}");
                let (txt, op) = if cycle.is_multiple_of(2) {
                    let txt = match (cycle / 2) % 3 {
                        0 => format!("{lead} star {note}"),
                        1 => format!("{lead} star my {note} note"),
                        _ => format!("favorite {note} note"),
                    };
                    (txt, "do(flag.set/starred(id=@e1))")
                } else {
                    let txt = if (cycle / 2).is_multiple_of(2) {
                        format!("{lead} archive {note}")
                    } else {
                        format!("{lead} archive my {note} note")
                    };
                    (txt, "do(flag.set/archived(id=@e1))")
                };
                let mut ex = RawExample::simple(Slice::S1, txt, op.to_owned());
                ex.ceix_hits.push(hit(&eid, "note", note, true));
                out.push(ex);
            }
            48 => {
                let acct_types = [
                    "savings",
                    "checking",
                    "credit_card",
                    "cash",
                    "loan",
                    "investment",
                ];
                let acct_type = acct_types[cycle % acct_types.len()];
                let acct_surface = acct_type.replace('_', " ");
                let txt = if (cycle / acct_types.len()).is_multiple_of(2) {
                    format!("{lead} show my {acct_surface} accounts")
                } else {
                    format!("{lead} list my {acct_surface} accounts")
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!("find(account, type={acct_type})"),
                ));
            }
            49 => {
                let acct_types = ["cash", "savings", "checking", "credit_card", "investment"];
                let acct_type = acct_types[cycle % acct_types.len()];
                let acct_surface = acct_type.replace('_', " ");
                let txt = if (cycle / acct_types.len()).is_multiple_of(2) {
                    format!("{lead} create a {acct_surface} account called {account}")
                } else {
                    format!("{lead} open a {acct_surface} account named {account}")
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!(
                        "do(account.add(title=\"{}\", type={acct_type}))",
                        escape_ir_str(account)
                    ),
                ));
            }
            50 => {
                let (txt, kind_val, title_val) = match cycle % 3 {
                    0 => {
                        let wd = ["Friday", "Sunday", "Tuesday", "Monday"][(cycle / 3) % 4];
                        let list_title = format!("{wd} {}", folder.to_ascii_lowercase());
                        (
                            format!("{lead} create a shopping list named {list_title}"),
                            "list",
                            list_title,
                        )
                    }
                    1 => (
                        format!("{lead} make a notebook called {folder}"),
                        "notebook",
                        folder.to_owned(),
                    ),
                    _ => (
                        format!("{lead} create a folder named {folder}"),
                        "folder",
                        folder.to_owned(),
                    ),
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!(
                        "do(container.create(kind={kind_val}, title=\"{}\"))",
                        escape_ir_str(&title_val)
                    ),
                ));
            }
            51 => {
                let qlead = question_lead(pool, i);
                let period = [
                    "this month",
                    "last month",
                    "this week",
                    "today",
                    "yesterday",
                ][cycle % 5];
                let txt = if (cycle / 5).is_multiple_of(2) {
                    format!("{qlead} how much have i spent {period}?")
                } else {
                    format!("{qlead} what is my total spend {period}?")
                };
                out.push(RawExample::simple(
                    Slice::S12,
                    txt,
                    "calc(find(transaction, posted=@d1), sum, amount)".to_owned(),
                ));
            }
            52 => {
                let qlead = question_lead(pool, i);
                let (txt, target) = match cycle % 4 {
                    0 => (
                        format!("{qlead} how many notes do i have?"),
                        "calc(find(note), count)".to_owned(),
                    ),
                    1 => (
                        format!("{qlead} how many open tasks do i have?"),
                        "calc(find(task, status=open), count)".to_owned(),
                    ),
                    2 => (
                        format!("{qlead} how many calendar events are there {ndate}?"),
                        "calc(find(event, start=@d1), count)".to_owned(),
                    ),
                    _ => (
                        format!("{qlead} how many documents are saved?"),
                        "calc(find(document), count)".to_owned(),
                    ),
                };
                out.push(RawExample::simple(Slice::S12, txt, target));
            }
            53 => {
                let (txt, target) = match cycle % 3 {
                    0 => (
                        format!("{lead} create a high priority task to {task}"),
                        format!(
                            "do(task.add(title=\"{}\", priority=high))",
                            escape_ir_str(&task_title)
                        ),
                    ),
                    1 => (
                        format!("{lead} add an urgent task to {task} {ndate}"),
                        format!(
                            "do(task.add(title=\"{}\", due=@d1, priority=high))",
                            escape_ir_str(&task_title)
                        ),
                    ),
                    _ => (
                        format!("{lead} add a low priority task to {task}"),
                        format!(
                            "do(task.add(title=\"{}\", priority=low))",
                            escape_ir_str(&task_title)
                        ),
                    ),
                };
                out.push(RawExample::simple(Slice::S1, txt, target));
            }
            54 => {
                let ask = polite_ask_lead(pool, i);
                let rel = [
                    "in 2 hours",
                    "in 30 minutes",
                    "in an hour",
                    "in 45 mins",
                    "in 3 hours",
                ][cycle % 5];
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{ask} remind me to {task} {rel}"),
                    format!(
                        "do(task.add(title=\"{}\", due=@d1))",
                        escape_ir_str(&task_title)
                    ),
                ));
            }
            55 => {
                let ask = polite_ask_lead(pool, i);
                let due_phrase = match cycle % 4 {
                    0 => "tomorrow",
                    1 => "tonight",
                    2 => "next friday",
                    _ => dt,
                };
                out.push(RawExample::simple(
                    Slice::S4,
                    format!("{ask} remind me {due_phrase}"),
                    "do(task.add(due=@d1))".to_owned(),
                ));
            }
            56 => {
                let item1_cap = capitalize_first(item);
                let item2_cap = capitalize_first(item2);
                let item3_cap = capitalize_first(item3);
                let prefix = if (cycle / 2).is_multiple_of(2) {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let (txt, target) = if cycle.is_multiple_of(2) {
                    (
                        format!("{prefix}add {item} and {item2} to my {folder} list"),
                        format!(
                            "do(task.add(title=\"{}\", parent_id=@e1), task.add(title=\"{}\", parent_id=@e1))",
                            escape_ir_str(&item1_cap),
                            escape_ir_str(&item2_cap)
                        ),
                    )
                } else {
                    (
                        format!("{prefix}put {item}, {item2} and {item3} on the {folder} list"),
                        format!(
                            "do(task.add(title=\"{}\", parent_id=@e1), task.add(title=\"{}\", parent_id=@e1), task.add(title=\"{}\", parent_id=@e1))",
                            escape_ir_str(&item1_cap),
                            escape_ir_str(&item2_cap),
                            escape_ir_str(&item3_cap)
                        ),
                    )
                };
                let mut ex = RawExample::simple(Slice::S6, txt, target);
                ex.ceix_hits
                    .push(hit(&format!("d1-lst-{i}"), "list", folder, true));
                out.push(ex);
            }
            57 => {
                let prefix = if (cycle / 3).is_multiple_of(2) {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                match cycle % 3 {
                    0 => out.push(RawExample::simple(
                        Slice::S1,
                        format!("{prefix}find my reminder to {task}"),
                        format!("find(task, query=\"{}\")", escape_ir_str(task)),
                    )),
                    1 => out.push(RawExample::simple(
                        Slice::S1,
                        format!("{prefix}find my reminder to call {person}"),
                        format!("find(task, query=\"call {}\")", escape_ir_str(person)),
                    )),
                    _ => {
                        let mut ex = RawExample::simple(
                            Slice::S1,
                            format!("{prefix}look up my {task} reminder"),
                            "find(task, id=@e1)".to_owned(),
                        );
                        ex.ceix_hits
                            .push(hit(&format!("d1-frem-{i}"), "task", &task_title, true));
                        out.push(ex);
                    }
                }
            }
            58 => {
                let (txt, target) = if pool.split_tag == "tr" && cycle == 0 {
                    (
                        "what is due?".to_owned(),
                        "find(task, status=open)".to_owned(),
                    )
                } else {
                    match cycle % 3 {
                        0 => (
                            format!("{qlead} what reminders are due?"),
                            "find(task, status=open)".to_owned(),
                        ),
                        1 => (
                            format!("{qlead} what {tag} tasks are due?"),
                            format!("find(task, status=open, tag=\"{}\")", escape_ir_str(tag)),
                        ),
                        _ => (
                            format!("{qlead} what tasks are due before {ndate}?"),
                            "find(task, status=open, due_before=@d1)".to_owned(),
                        ),
                    }
                };
                out.push(RawExample::simple(Slice::S1, txt, target));
            }
            59 => {
                let (wd_name, byday) = [
                    ("monday", "MO"),
                    ("tuesday", "TU"),
                    ("wednesday", "WE"),
                    ("thursday", "TH"),
                    ("friday", "FR"),
                ][cycle % 5];
                let tm = ["8 am", "9 am", "10 am", "5 pm"][(cycle / 5) % 4];
                let txt = match (cycle / 20) % 3 {
                    0 => format!("remind me every {wd_name} at {tm} to {task}"),
                    1 => format!("{lead} remind me every {wd_name} at {tm} to {task}"),
                    _ => format!("every {wd_name} at {tm} remind me to {task}"),
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!(
                        "do(task.add(title=\"{}\", due=@d1, rule=\"FREQ=WEEKLY;BYDAY={byday}\"))",
                        escape_ir_str(&task_title)
                    ),
                ));
            }
            60 => {
                let eid_ev = format!("d1-apev-{i}");
                let eid_tk = format!("d1-aptk-{i}");
                let (txt, target, distractor_title) = match cycle % 3 {
                    0 => (
                        format!("move my {event_lower} appointment to {ndate}"),
                        "do(event.edit(id=@e1, starts=@d1))".to_owned(),
                        format!("Book {event_lower} appointment"),
                    ),
                    1 => (
                        format!("reschedule {event_lower} appointment for {ndate}"),
                        "do(event.edit(id=@e1, starts=@d1))".to_owned(),
                        task2_title.clone(),
                    ),
                    _ => (
                        format!("cancel my {event_lower} appointment"),
                        "do(event.cancel(id=@e1))".to_owned(),
                        format!("Book {event_lower} appointment"),
                    ),
                };
                let mut ex = RawExample::simple(Slice::S1, txt, target);
                ex.ceix_hits.push(hit(&eid_ev, "event", event, true));
                ex.ceix_hits
                    .push(hit(&eid_tk, "task", &distractor_title, false));
                out.push(ex);
            }
            61 => {
                let first = person.split_whitespace().next().unwrap_or(person);
                let bare_full = (cycle / 8).is_multiple_of(2);
                let use_first = !(cycle / 4).is_multiple_of(2);
                let pfx_q = if bare_full {
                    String::new()
                } else {
                    format!("{qlead} ")
                };
                let pfx_l = if bare_full {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                match cycle % 4 {
                    0 => {
                        let (txt, exact) = if use_first {
                            (format!("{qlead} when is {first}'s birthday?"), false)
                        } else {
                            (format!("{pfx_q}when is {person}'s birthday?"), true)
                        };
                        let mut ex =
                            RawExample::simple(Slice::S1, txt, "find(person, id=@e1)".to_owned());
                        ex.ceix_hits
                            .push(hit(&format!("d1-pbd-{i}"), "person", person, exact));
                        out.push(ex);
                    }
                    1 => {
                        let (txt, query_val) = if use_first {
                            (format!("{qlead} when is {first}'s birthday?"), first)
                        } else {
                            (format!("{pfx_q}when is {person}'s birthday?"), person)
                        };
                        out.push(RawExample::simple(
                            Slice::S1,
                            txt,
                            format!("find(person, query=\"{}\")", escape_ir_str(query_val)),
                        ));
                    }
                    2 => {
                        let mut ex = RawExample::simple(
                            Slice::S1,
                            format!("{pfx_l}show me {person}'s contact details"),
                            "find(person, id=@e1)".to_owned(),
                        );
                        ex.ceix_hits
                            .push(hit(&format!("d1-pcd-{i}"), "person", person, true));
                        out.push(ex);
                    }
                    _ => out.push(RawExample::simple(
                        Slice::S1,
                        format!("{pfx_l}pull up {person}'s contact details"),
                        format!("find(person, query=\"{}\")", escape_ir_str(person)),
                    )),
                }
            }
            62 => {
                let day_only = ["today", "tomorrow", "friday", "monday"][cycle % 4];
                let at_time = ["at noon", "at midday", "at 3 pm", "at 10 am"][(cycle / 4) % 4];
                let txt = if pool.split_tag == "tr" && cycle == 0 {
                    "am i free today at noon?".to_owned()
                } else if cycle.is_multiple_of(2) {
                    format!("{qlead} am i free {day_only} {at_time}?")
                } else {
                    format!("{qlead} do i have anything scheduled {day_only} {at_time}?")
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    "find(event, start=@d1)".to_owned(),
                ));
            }
            63 => {
                let month_expr = [
                    "in november",
                    "in december",
                    "in october",
                    "last month",
                    "this month",
                    "in november 2026",
                ][cycle % 6];
                let prefix = if (cycle / 6).is_multiple_of(2) {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let txt = if (cycle / 12).is_multiple_of(2) {
                    format!("{prefix}show photos from {place} {month_expr}")
                } else {
                    format!("{prefix}pictures shot in {place} {month_expr}")
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!("find(photo, query=\"{}\", taken=@d1)", escape_ir_str(place)),
                ));
            }
            64 => match cycle % 4 {
                0 => {
                    let txt = if pool.split_tag == "tr" && cycle == 0 {
                        "what is the resting heart rate?".to_owned()
                    } else {
                        format!("{qlead} what is my resting heart rate?")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        "find(daily_figure, metric=resting_hr_bpm)".to_owned(),
                    ));
                }
                1 => {
                    let day_only = if (cycle / 4).is_multiple_of(2) {
                        "today"
                    } else {
                        "yesterday"
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("{qlead} what is my resting heart rate {day_only}?"),
                        "find(daily_figure, day=@d1, metric=resting_hr_bpm)".to_owned(),
                    ));
                }
                2 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{qlead} how many steps did i take?"),
                    "find(daily_figure, metric=steps)".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{qlead} how did i sleep over the last 7 days?"),
                    "find(daily_figure, day=@d1, metric=sleep_min)".to_owned(),
                )),
            },
            65 => match cycle % 4 {
                0 => {
                    let txt = if pool.split_tag == "tr" && cycle == 0 {
                        "how many notes do i have?".to_owned()
                    } else {
                        format!("{qlead} how many notes do i have?")
                    };
                    out.push(RawExample::simple(
                        Slice::S12,
                        txt,
                        "calc(find(note), count)".to_owned(),
                    ));
                }
                1 => {
                    let period = [
                        "today",
                        "this week",
                        "this month",
                        "last month",
                        "yesterday",
                    ][(cycle / 4) % 5];
                    let txt = if pool.split_tag == "tr" && cycle == 1 {
                        "how much have i spent this month?".to_owned()
                    } else {
                        format!("{qlead} how much have i spent {period}?")
                    };
                    out.push(RawExample::simple(
                        Slice::S12,
                        txt,
                        "calc(find(transaction, posted=@d1), sum, amount)".to_owned(),
                    ));
                }
                2 => out.push(RawExample::simple(
                    Slice::S12,
                    format!("{qlead} how many {tag} tasks do i have?"),
                    format!("calc(find(task, tag=\"{}\"), count)", escape_ir_str(tag)),
                )),
                _ => {
                    let period = [
                        "today",
                        "this week",
                        "this month",
                        "last month",
                        "yesterday",
                    ][(cycle / 4) % 5];
                    out.push(RawExample::simple(
                        Slice::S12,
                        format!("{qlead} what was my total spending {period}?"),
                        "calc(find(transaction, posted=@d1), sum, amount)".to_owned(),
                    ));
                }
            },
            66 => match cycle % 4 {
                0 => {
                    let mut ex = RawExample::simple(
                        Slice::S7,
                        format!("{lead} delete {task}"),
                        "do(entity.trash(id=@e1))".to_owned(),
                    );
                    ex.ceix_hits
                        .push(hit(&format!("d1-tr1-{i}"), "task", &task_title, true));
                    out.push(ex);
                }
                1 => {
                    let txt = if pool.split_tag == "tr" && cycle == 1 {
                        "delete all my reminders".to_owned()
                    } else {
                        format!("{lead} delete all my reminders")
                    };
                    out.push(RawExample::simple(
                        Slice::S7,
                        txt,
                        "do(entity.trash(id=find(task)))".to_owned(),
                    ));
                }
                2 => out.push(RawExample::simple(
                    Slice::S7,
                    format!("{lead} delete all my {tag} reminders"),
                    format!(
                        "do(entity.trash(id=find(task, tag=\"{}\")))",
                        escape_ir_str(tag)
                    ),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S7,
                    format!("{lead} archive all notes about {note}"),
                    format!(
                        "do(flag.set/archived(id=find(note, query=\"{}\")))",
                        escape_ir_str(note)
                    ),
                )),
            },
            67 => {
                let verb_lead = ["need to", "gotta", "have to", "must remember to"][cycle % 4];
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{verb_lead} {task} {ndate}"),
                    format!(
                        "do(task.add(title=\"{}\", due=@d1))",
                        escape_ir_str(&task_title)
                    ),
                ));
            }
            68 => match cycle % 3 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} create a cash account called {account}"),
                    format!(
                        "do(account.add(title=\"{}\", type=cash))",
                        escape_ir_str(account)
                    ),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} create a shopping list named {folder}"),
                    format!(
                        "do(container.create(kind=list, title=\"{}\"))",
                        escape_ir_str(folder)
                    ),
                )),
                _ => {
                    let acct_types = ["savings", "checking", "cash", "credit_card", "investment"];
                    let acct_type = acct_types[(cycle / 3) % acct_types.len()];
                    let acct_surface = acct_type.replace('_', " ");
                    let txt = if pool.split_tag == "tr" && cycle == 2 {
                        "show my savings accounts".to_owned()
                    } else {
                        format!("{qlead} show my {acct_surface} accounts")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        format!("find(account, type={acct_type})"),
                    ));
                }
            },
            _ => {
                let (txt, extra_hit) = if pool.split_tag == "tr" && cycle == 0 {
                    (
                        "show my bank login".to_owned(),
                        Some(hit(&format!("d1-lka-{i}"), "account", account, false)),
                    )
                } else {
                    match cycle % 3 {
                        0 => (
                            format!("{lead} show my {merchant_lower} login"),
                            Some(hit(&format!("d1-lka-{i}"), "account", account, false)),
                        ),
                        1 => (
                            format!("{qlead} what is my {account} bank password?"),
                            Some(hit(&format!("d1-lka-{i}"), "account", account, true)),
                        ),
                        _ => (
                            format!("{lead} pull up my {merchant_lower} credentials"),
                            None,
                        ),
                    }
                };
                let mut ex = RawExample::simple(Slice::S5, txt, "open(\"locker.wall\")".to_owned());
                if let Some(h) = extra_hit {
                    ex.ceix_hits.push(h);
                }
                out.push(ex);
            }
        }
    }
}

fn build_composable_s12(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let b = &bank().day1;
    for i in 0..count {
        let arm = i % 14;
        let cycle = i / 14;
        let tag = pick(pool.tags, i);
        let dt = pick(pool.dates, i);
        let ndate = pick(pool.natural_dates, i);
        let note = pick(pool.notes, i);
        let doc = pick(pool.docs, i);
        let event = pick(pool.events, i);
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let cat = pick(pool.categories, i).to_ascii_lowercase();
        let cat_sg = cat.strip_suffix('s').unwrap_or(&cat);
        let lead = pick(pool.leadins, i);
        let snippet = pick(pool.note_snippets, i);

        match arm {
            0 => {
                let target_day = if cycle.is_multiple_of(2) { ndate } else { dt };
                let txt = if (cycle / 2).is_multiple_of(2) {
                    let tmpl = pick_str(&b.overdue_tagged_edit, cycle);
                    format!(
                        "{} please",
                        fill_placeholders(tmpl, &[("tag", tag), ("ndate", target_day)])
                    )
                } else {
                    format!("push my overdue {tag} stuff to {target_day}")
                };
                out.push(RawExample::simple(
                    Slice::S12,
                    txt,
                    format!(
                        "do(task.edit(id=find(task, status=open, due_before=@d1, tag=\"{}\"), due=@d2))",
                        escape_ir_str(tag)
                    ),
                ));
            }
            1 => {
                let target_day = if cycle.is_multiple_of(2) { ndate } else { dt };
                out.push(RawExample::simple(
                    Slice::S12,
                    format!("{lead} reschedule overdue todos to {target_day}"),
                    "do(task.edit(id=find(task, status=open, due_before=@d1), due=@d2))".to_owned(),
                ));
            }
            2 => {
                let target_day = if cycle.is_multiple_of(2) { ndate } else { dt };
                let txt = if (cycle / 2).is_multiple_of(2) {
                    format!("{lead} push all my overdue tasks to {target_day}")
                } else {
                    format!("push all my overdue tasks to {target_day}")
                };
                out.push(RawExample::simple(
                    Slice::S12,
                    txt,
                    "do(task.edit(id=find(task, status=open, due_before=@d1), due=@d2))".to_owned(),
                ));
            }
            3 => {
                out.push(RawExample::simple(
                    Slice::S12,
                    format!("{lead} push open {tag} reminders to {dt}"),
                    format!(
                        "do(task.edit(id=find(task, status=open, tag=\"{}\"), due=@d1))",
                        escape_ir_str(tag)
                    ),
                ));
            }
            4 => {
                out.push(RawExample::simple(
                    Slice::S12,
                    format!("{lead} check average {cat_sg} spending {ndate}"),
                    format!(
                        "calc(find(transaction, category=\"{cat_sg}\", posted=@d1), avg, amount)"
                    ),
                ));
            }
            5 => {
                let txt = match cycle % 3 {
                    0 => format!("{lead} recap my notes mentioning {note}"),
                    1 => format!("{lead} what did i write about {note}?"),
                    _ => format!("{lead} give me a quick recap of my {note} notes"),
                };
                out.push(RawExample::simple(
                    Slice::S12,
                    txt,
                    format!("chat(find(note, query=\"{}\"))", escape_ir_str(note)),
                ));
            }
            6 => {
                out.push(RawExample::simple(
                    Slice::S12,
                    format!("{lead} summarize schedule for {ndate}"),
                    "chat(find(event, start=@d1))".to_owned(),
                ));
            }
            7 => {
                let txt = if cycle.is_multiple_of(2) {
                    format!("{lead} summarize notes updated {ndate}")
                } else {
                    format!("{lead} what did i jot down from {ndate}'s {event}?")
                };
                out.push(RawExample::simple(
                    Slice::S12,
                    txt,
                    "chat(find(note, updated=@d1))".to_owned(),
                ));
            }
            8 => {
                let (txt, target) = if cycle.is_multiple_of(2) {
                    (
                        format!("{lead} count open tasks in {tag}"),
                        format!(
                            "calc(find(task, status=open, tag=\"{}\"), count)",
                            escape_ir_str(tag)
                        ),
                    )
                } else {
                    (
                        format!("{lead} count all my open tasks"),
                        "calc(find(task, status=open), count)".to_owned(),
                    )
                };
                out.push(RawExample::simple(Slice::S12, txt, target));
            }
            9 => {
                if cycle.is_multiple_of(2) {
                    out.push(RawExample::simple(
                        Slice::S12,
                        format!("{lead} did i check off {task}?"),
                        "chat(find(task, status=completed))".to_owned(),
                    ));
                } else {
                    let mut ex = RawExample::simple(
                        Slice::S12,
                        format!("{lead} have i finished {task} yet?"),
                        "chat(find(task, status=completed))".to_owned(),
                    );
                    ex.ceix_hits
                        .push(hit(&format!("cmp-qt-{i}"), "task", &task_title, false));
                    out.push(ex);
                }
            }
            10 => {
                let eid = format!("cmp-e-{i}");
                let (txt, kind, title) = if cycle.is_multiple_of(2) {
                    (
                        format!("tell me what is written in my {note} note about {snippet}"),
                        "note",
                        note,
                    )
                } else {
                    (format!("{lead} what's in my {doc} doc?"), "document", doc)
                };
                let mut ex = RawExample::simple(Slice::S12, txt, "chat(@e1)".to_owned());
                ex.ceix_hits.push(hit(&eid, kind, title, true));
                out.push(ex);
            }
            11 => {
                let (txt, target) = if cycle.is_multiple_of(2) {
                    (
                        format!("{lead} delete all my reminders"),
                        "do(entity.trash(id=find(task)))".to_owned(),
                    )
                } else {
                    (
                        format!("{lead} delete all my {tag} tasks"),
                        format!(
                            "do(entity.trash(id=find(task, tag=\"{}\")))",
                            escape_ir_str(tag)
                        ),
                    )
                };
                out.push(RawExample::simple(Slice::S12, txt, target));
            }
            12 => {
                out.push(RawExample::simple(
                    Slice::S12,
                    format!("{lead} archive all notes about {note}"),
                    format!(
                        "do(flag.set/archived(id=find(note, query=\"{}\")))",
                        escape_ir_str(note)
                    ),
                ));
            }
            _ => {
                out.push(RawExample::simple(
                    Slice::S12,
                    format!("{lead} mark all my open {tag} reminders done"),
                    format!(
                        "do(task.complete(id=find(task, status=open, tag=\"{}\")))",
                        escape_ir_str(tag)
                    ),
                ));
            }
        }
    }
}

fn build_s2_chat(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let arm = i % 27;
        let cycle = i / 27;
        let lead = pick(pool.leadins, i);
        let topic = pick(pool.note_snippets, i);
        let cat = pick(pool.categories, i);
        let city = pick(pool.places, i);
        let note = pick(pool.notes, i);
        let doc = pick(pool.docs, i);
        let event = pick(pool.events, i);
        let workout = pick(pool.workouts, i);
        let tag = pick(pool.tags, i);
        let person = pick(pool.people_a, i);
        let task_title = capitalize_first(pick(pool.tasks, i));
        let dt = pick(pool.dates, i);
        let lang = pick(pool.chat_languages, cycle);

        match arm {
            0..=12 => {
                let txt = match arm {
                    0 => format!("{lead} tell me the forecast for {city}"),
                    1 => format!("how does {topic} relate to {cat}?"),
                    2 => format!("explain {cat} habits in {city}"),
                    3 => format!("what tips help with {topic}?"),
                    4 => format!("good day from {city}, appreciate help on {tag}"),
                    5 => format!("how do i export {note} as markdown text?"),
                    6 => format!("how do directories organize {doc} files?"),
                    7 => format!("how does {cat} rollover carry work monthly?"),
                    8 => format!("should i delay {workout} if tired in {city}?"),
                    9 => format!("is there a max note length for {note}?"),
                    10 => format!("{lead} can i delete old {tag} tasks?"),
                    11 => format!("{lead} how do i cancel a recurring {event} event?"),
                    _ => format!("{lead} can i archive old {doc} docs?"),
                };
                out.push(RawExample::simple(Slice::S2, txt, "chat()".to_owned()));
            }
            13 => {
                out.push(RawExample::simple(
                    Slice::S2,
                    pick(pool.greetings, cycle).to_owned(),
                    "chat()".to_owned(),
                ));
            }
            14 => {
                let txt = if cycle.is_multiple_of(2) {
                    format!("{lead} draft a polite reply declining {event}")
                } else {
                    format!("{lead} compose a quick thank-you note to {person} after {event}")
                };
                out.push(RawExample::simple(Slice::S2, txt, "chat()".to_owned()));
            }
            15 => {
                let ask = polite_ask_lead(pool, i);
                let txt = if cycle.is_multiple_of(2) {
                    format!("{ask} don't save this, just draft a short note about {topic}")
                } else {
                    format!("do not create a note, {ask} write a brief message for {event}")
                };
                out.push(RawExample::simple(Slice::S2, txt, "chat()".to_owned()));
            }
            16 => {
                let ask = polite_ask_lead(pool, i);
                let txt = if cycle.is_multiple_of(2) {
                    format!(
                        "no need to save anything — {ask} outline a short story in {city} about {topic}"
                    )
                } else {
                    format!("{ask} write a quick story about {topic} without saving a note")
                };
                out.push(RawExample::simple(Slice::S2, txt, "chat()".to_owned()));
            }
            17 => {
                let txt = if cycle.is_multiple_of(2) {
                    format!("{lead} tell a short light joke about {cat}")
                } else {
                    format!("{lead} suggest three names for a {cat} group in {city}")
                };
                out.push(RawExample::simple(Slice::S2, txt, "chat()".to_owned()));
            }
            18 => {
                out.push(RawExample::simple(
                    Slice::S2,
                    format!("{lead} translate {topic} into {lang}"),
                    "chat()".to_owned(),
                ));
            }
            19 => {
                let txt = if cycle.is_multiple_of(2) {
                    format!("{lead} explain the difference between {cat} and {tag} simply")
                } else {
                    format!("{lead} explain {topic} in detail for a beginner")
                };
                out.push(RawExample::simple(Slice::S2, txt, "chat()".to_owned()));
            }
            20..=22 => {
                let ask = polite_ask_lead(pool, i);
                let txt = match arm {
                    20 => format!("{ask} explain that last reply in simpler words"),
                    21 => format!("{ask} give me one simple tip for {topic}"),
                    _ => format!("{ask} switch topics and tell a light joke about {cat}"),
                };
                let mut ex = RawExample::simple(Slice::S2, txt, "chat()".to_owned());
                ex.state.recent_turns.push(RecentTurn {
                    user: format!("what is due {dt}?"),
                    assistant: format!("{task_title} is due {dt}."),
                });
                out.push(ex);
            }
            23 => {
                let ask = polite_ask_lead(pool, i);
                out.push(RawExample::simple(
                    Slice::S2,
                    format!("don't add a reminder, {ask} explain how {tag} checklists work"),
                    "chat()".to_owned(),
                ));
            }
            24 => {
                let ask = polite_ask_lead(pool, i);
                let person = pick(pool.people_a, i);
                let event = pick(pool.events, i);
                let bare = (cycle / 3).is_multiple_of(2);
                let user_txt = match cycle % 3 {
                    0 => format!(
                        "{}send {person} a message saying i'll be late for {event}",
                        if bare {
                            String::new()
                        } else {
                            format!("{ask} ")
                        }
                    ),
                    1 => format!(
                        "{}send a text to {person} saying i'm running behind for {event}",
                        if bare {
                            String::new()
                        } else {
                            format!("{ask} ")
                        }
                    ),
                    _ => format!(
                        "{}email {person} saying we should move {event}",
                        if bare {
                            String::new()
                        } else {
                            format!("{ask} ")
                        }
                    ),
                };
                let mut ex = RawExample::simple(Slice::S2, user_txt, "chat()".to_owned());
                ex.ceix_hits.push(hit(
                    &format!("s2-send-{}-{i}", pool.split_tag),
                    "person",
                    person,
                    true,
                ));
                out.push(ex);
            }
            25 => {
                let ask = polite_ask_lead(pool, i);
                let person = pick(pool.people_a, i);
                let event = pick(pool.events, i);
                let bare = (cycle / 3).is_multiple_of(2);
                let prefix = if bare {
                    String::new()
                } else {
                    format!("{ask} ")
                };
                let user_txt = match cycle % 3 {
                    0 => format!(
                        "{prefix}draft a short thank-you text to {person} for {event}, don't send it"
                    ),
                    1 => format!(
                        "{prefix}please don't save this, draft a message apologizing for missing {event}"
                    ),
                    _ => format!(
                        "{prefix}help me draft a polite reply to {person} declining {event}"
                    ),
                };
                let mut ex = RawExample::simple(Slice::S2, user_txt, "chat()".to_owned());
                ex.ceix_hits.push(hit(
                    &format!("s2-draft-{}-{i}", pool.split_tag),
                    "person",
                    person,
                    cycle.is_multiple_of(2),
                ));
                out.push(ex);
            }
            _ => {
                let qlead = question_lead(pool, i);
                let tag_val = pick(pool.tags, i);
                let note_d = pick(pool.notes, i);
                let doc_d = pick(pool.docs, i);
                let user_txt = match cycle % 3 {
                    0 => format!("{qlead} can i export my {tag_val} notes to markdown?"),
                    1 => format!("{qlead} can i export my {tag_val} transactions as csv?"),
                    _ => format!("{qlead} can i share my {tag_val} events with another app?"),
                };
                let mut ex = RawExample::simple(Slice::S2, user_txt, "chat()".to_owned());
                ex.ceix_hits.push(hit(
                    &format!("s2-cap-n-{}-{i}", pool.split_tag),
                    "note",
                    note_d,
                    false,
                ));
                ex.ceix_hits.push(hit(
                    &format!("s2-cap-d-{}-{i}", pool.split_tag),
                    "document",
                    doc_d,
                    false,
                ));
                out.push(ex);
            }
        }
    }
}

fn build_s3_ambiguous(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let arm = i % 3;
        let cycle = i / 3;
        let eid_a = format!("amb-{}-{i}-a", pool.split_tag);
        let eid_b = format!("amb-{}-{i}-b", pool.split_tag);
        let person_first = pool.homonym_first;
        let full_a = pool.homonym_a;
        let full_b = pool.homonym_b;
        let event = pick(pool.events, i);
        let ev_id = format!("amb-ev-{i}");

        if arm != 2 {
            let mut st = SessionState::default();
            st.push_salient(entity(&eid_a, "person", full_a, false, false));
            st.push_salient(entity(&eid_b, "person", full_b, false, false));
            let mut ex = match cycle % 3 {
                0 => {
                    let verb = ["text", "dm", "message"][(cycle / 3) % 3];
                    RawExample::simple(
                        Slice::S3,
                        format!("{verb} {person_first}"),
                        "do(touch.log(people=@?1, kind=message))".to_owned(),
                    )
                }
                1 => RawExample::simple(
                    Slice::S3,
                    format!("send message to {person_first} regarding {event}"),
                    "do(touch.log(people=@?1, kind=message))".to_owned(),
                ),
                _ => {
                    let mut ex = RawExample::simple(
                        Slice::S3,
                        format!("invite {person_first} along to {event}"),
                        "do(event.add_guest(id=@e1, person_id=@?1))".to_owned(),
                    );
                    ex.ceix_hits.push(hit(&ev_id, "event", event, true));
                    ex
                }
            };
            ex.ceix_hits.push(hit(&eid_a, "person", full_a, false));
            ex.ceix_hits.push(hit(&eid_b, "person", full_b, false));
            ex.state = st;
            out.push(ex);
        } else {
            let mut ex = RawExample::simple(
                Slice::S3,
                format!("called {full_a} concerning {event}"),
                "do(touch.log(people=@e1, kind=call))".to_owned(),
            );
            ex.ceix_hits.push(hit(&eid_a, "person", full_a, true));
            ex.ceix_hits.push(hit(&eid_b, "person", full_b, false));
            out.push(ex);
        }
    }
}

fn build_s4_proposals(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let task = capitalize_first(pick(pool.tasks, i));
        let event = pick(pool.events, i);
        let merchant = pick(pool.merchants, i);
        let ndate = pick(pool.natural_dates, i);
        let amt = pick(pool.amounts, i);

        let cycle = i / 3;
        match i % 3 {
            0 => {
                let edit_ready = cycle % 2 == 1;
                let focus_day = pick(pool.dates, i);
                let mut slots =
                    BTreeMap::from([("title".to_owned(), SlotValue::Text(event.to_owned()))]);
                if edit_ready {
                    slots.insert(
                        "starts".to_owned(),
                        SlotValue::Text(format!("{focus_day}T11:00")),
                    );
                }
                let st = SessionState {
                    date_focus: edit_ready.then(|| focus_day.to_owned()),
                    pending_proposal: Some(Proposal {
                        id: format!("prop-ev-{i}"),
                        op: "event.propose".to_owned(),
                        calls: vec![ActCall {
                            op: "event.propose".to_owned(),
                            slots,
                        }],
                        ready: edit_ready,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: if edit_ready {
                            Vec::new()
                        } else {
                            vec!["starts".to_owned()]
                        },
                        editor_route: None,
                        summary_lines: vec![event.to_owned()],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                let user_txt = if edit_ready {
                    let tm = ["3pm", "4pm", "2:30pm", "5pm", "10am"][(cycle / 2) % 5];
                    let ask = polite_ask_lead(pool, i);
                    if pool.split_tag == "tr" && cycle == 1 {
                        "actually make it 3pm".to_owned()
                    } else {
                        format!("{ask} actually make it {tm}")
                    }
                } else {
                    format!("make it {ndate} instead")
                };
                let mut ex = RawExample::simple(
                    Slice::S4,
                    user_txt,
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d1))",
                        escape_ir_str(event)
                    ),
                );
                ex.state = st;
                out.push(ex);
            }
            1 => {
                let edit_ready = cycle % 2 == 1;
                let mut slots =
                    BTreeMap::from([("title".to_owned(), SlotValue::Text(task.clone()))]);
                if edit_ready {
                    slots.insert(
                        "due".to_owned(),
                        SlotValue::Text(pick(pool.dates, i).to_owned()),
                    );
                }
                let st = SessionState {
                    pending_proposal: Some(Proposal {
                        id: format!("prop-tk-{i}"),
                        op: "task.add".to_owned(),
                        calls: vec![ActCall {
                            op: "task.add".to_owned(),
                            slots,
                        }],
                        ready: edit_ready,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: if edit_ready {
                            Vec::new()
                        } else {
                            vec!["due".to_owned()]
                        },
                        editor_route: None,
                        summary_lines: vec![task.clone()],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                let user_txt = if edit_ready {
                    let ask = polite_ask_lead(pool, i);
                    format!("{ask} make it {ndate} instead")
                } else {
                    format!("shift deadline to {ndate}")
                };
                let mut ex = RawExample::simple(
                    Slice::S4,
                    user_txt,
                    format!("do(task.add(title=\"{}\", due=@d1))", escape_ir_str(&task)),
                );
                ex.state = st;
                out.push(ex);
            }
            _ => {
                let st = SessionState {
                    pending_proposal: Some(Proposal {
                        id: format!("prop-tx-{i}"),
                        op: "transaction.add".to_owned(),
                        calls: vec![ActCall {
                            op: "transaction.add".to_owned(),
                            slots: BTreeMap::from([
                                ("title".to_owned(), SlotValue::Text(merchant.to_owned())),
                                ("amount_minor".to_owned(), SlotValue::Text(amt.to_owned())),
                            ]),
                        }],
                        ready: true,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: Vec::new(),
                        editor_route: None,
                        summary_lines: vec![merchant.to_owned()],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                let mut ex = RawExample::simple(
                    Slice::S4,
                    format!("forget the {merchant} draft"),
                    "cancel()".to_owned(),
                );
                ex.state = st;
                out.push(ex);
            }
        }
    }
}

fn build_s5_locker(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    let locker_guides: Vec<&str> = catalog
        .guides
        .iter()
        .filter(|g| g.id.starts_with("locker."))
        .map(|g| g.id.as_str())
        .collect();
    let b = bank();

    for i in 0..count {
        let gid = locker_guides[i % locker_guides.len()];
        let lead = pick(pool.leadins, i);
        let topic = pick(pool.refs, i);
        let txt = if let Some(patterns) = b.guides.get(gid) {
            fill_placeholders(pick_str(patterns, i), &[("lead", lead), ("topic", topic)])
        } else {
            format!("{lead} open locker {gid} for {topic}")
        };
        out.push(RawExample::simple(
            Slice::S5,
            txt,
            format!("open(\"{gid}\")"),
        ));
    }
}

fn build_s6_chains(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let event = pick(pool.events, i);
        let note = pick(pool.notes, i);
        let person = pick(pool.people_a, i);
        let tag = pick(pool.tags, i);
        let ndate = pick(pool.natural_dates, i);
        let email = pick(pool.emails, i);
        let phone = pick(pool.phones, i);

        let arm = i % 4;
        let cycle = i / 4;

        match arm {
            0 => {
                let (user_txt, event_title, exact) = if cycle.is_multiple_of(2) {
                    (
                        format!("plan {event} with {person} {ndate} and invite them"),
                        format!("{event} with {person}"),
                        true,
                    )
                } else {
                    let first = person.split_whitespace().next().unwrap_or(person);
                    (
                        format!("schedule {event} with {first} {ndate} and invite them"),
                        format!("{event} with {first}"),
                        false,
                    )
                };
                let mut ex = RawExample::simple(
                    Slice::S6,
                    user_txt,
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d1), event.add_guest(id=$1, person_id=@e1))",
                        escape_ir_str(&event_title)
                    ),
                );
                ex.ceix_hits
                    .push(hit(&format!("s6-p-{i}"), "person", person, exact));
                out.push(ex);
            }
            1 => {
                out.push(RawExample::simple(
                    Slice::S6,
                    format!("make a reminder to {task} {ndate} and label it {tag}"),
                    format!(
                        "do(task.add(title=\"{}\", due=@d1), tag.add(id=$1, label=\"{}\"))",
                        escape_ir_str(&task_title),
                        escape_ir_str(tag)
                    ),
                ));
            }
            2 => {
                out.push(RawExample::simple(
                    Slice::S6,
                    format!("write note {note} and star it right away"),
                    format!(
                        "do(note.create(title=\"{}\"), flag.set/starred(id=$1))",
                        escape_ir_str(note)
                    ),
                ));
            }
            _ => {
                let (kind, val_handle, contact) = if cycle.is_multiple_of(2) {
                    ("email", "@em1", email)
                } else {
                    ("phone", "@p1", phone)
                };
                out.push(RawExample::simple(
                    Slice::S6,
                    format!("create new contact {person} with {kind} {contact}"),
                    format!(
                        "do(person.add(title=\"{}\"), person.save_contact_point(id=$1, kind=\"{kind}\", value={val_handle}))",
                        escape_ir_str(person)
                    ),
                ));
            }
        }
    }
}

fn build_s8_guides(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    per_guide: usize,
    out: &mut Vec<RawExample>,
) {
    let b = bank();
    for (g_idx, guide) in catalog.guides.iter().enumerate() {
        for v in 0..per_guide {
            let lead = pick(pool.leadins, g_idx + v);
            let topic = pick(pool.places, g_idx * 3 + v);
            let txt = b
                .guides
                .get(&guide.id)
                .map(|patterns| {
                    fill_placeholders(pick_str(patterns, v), &[("lead", lead), ("topic", topic)])
                })
                .unwrap_or_else(|| format!("{lead} help me with {} on {topic}", guide.gloss));
            out.push(RawExample::simple(
                Slice::S8,
                txt,
                format!("open(\"{}\")", escape_ir_str(&guide.id)),
            ));
        }
    }
}

fn build_s9_unseen(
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
        let dt = pick_date(pool, i);
        let lead = pick(pool.leadins, i);
        let mut ex = RawExample::simple(
            Slice::S9,
            format!("{lead} {gloss} for {item} on {dt}"),
            format!(
                "do({op}({text_field}=\"{}\", {date_field}=@d1))",
                escape_ir_str(item)
            ),
        );
        ex.state.scope_app = Some(app.to_owned());
        ex.catalog_override = Some(custom);
        ex.standard_catalog = false;
        out.push(ex);
    }
}

fn vision_stem(split_tag: &str, idx: usize, stems: [&[&'static str]; 3]) -> &'static str {
    let bank_idx = match split_tag {
        "tr" => 0,
        "va" => 1,
        _ => 2,
    };
    let choices = stems[bank_idx];
    choices[idx % choices.len()]
}

fn capitalize_suffix_token(raw: &str) -> String {
    let stripped = raw
        .trim_start_matches("ref_")
        .trim_start_matches("val_")
        .trim_start_matches("te_");
    let mut chars = stripped.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Guest".to_owned(),
    }
}

fn build_s10_vision(
    pool: &SplitPool,
    count: usize,
    rng: &mut SeededRng,
    out: &mut Vec<RawExample>,
) {
    for i in 0..count {
        let mode = i % 5;
        let variant = i / 5;
        let merchant = pick(pool.merchants, i);
        let amt = pick(pool.amounts, i + (i / 10));
        let dt = pick(pool.dates, i);
        let person = pick(pool.people_a, i);
        let phone = pick(pool.phones, i);
        let email = pick(pool.emails, i);
        let event = pick(pool.events, i);
        let note = pick(pool.notes, i);
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let city = pick(pool.places, i + (i / 6));
        let lead = pick(pool.leadins, i + variant);
        let scope_flag = i % 3 == 0;

        match mode {
            0 => {
                let raw_lines = if variant % 2 == 0 {
                    vec![
                        format!("STORE: {merchant}"),
                        format!("DATE: {dt}"),
                        format!("TOTAL: {amt}"),
                        format!("CITY: {city}"),
                    ]
                } else {
                    vec![
                        merchant.to_uppercase(),
                        format!("TOTAL {amt}"),
                        dt.to_owned(),
                    ]
                };
                let ocr_lines = raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                let stem = vision_stem(
                    pool.split_tag,
                    variant,
                    [
                        &[
                            "file this receipt",
                            "record this bill image",
                            "add this purchase slip",
                            "enter this store receipt",
                        ],
                        &[
                            "track this receipt photo",
                            "book this bill scan",
                            "save this store expense",
                            "capture this receipt slip",
                        ],
                        &[
                            "put this receipt into expenses",
                            "register this paper bill",
                            "store this shop receipt",
                            "log the receipt shown",
                        ],
                    ],
                );
                let mut ex = RawExample::simple(
                    Slice::S10,
                    format!("{lead} {stem}"),
                    format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                );
                ex.ocr_lines = ocr_lines;
                ex.image_card = Some((CardKind::Receipt, format!("RECEIPT {merchant}")));
                if scope_flag {
                    ex.state.scope_app = Some("money".to_owned());
                }
                out.push(ex);
            }
            1 => {
                let raw_lines = if variant % 2 == 0 {
                    vec![person.to_uppercase(), email.to_owned(), phone.to_owned()]
                } else {
                    vec![
                        person.to_uppercase(),
                        format!("PHONE: {phone}"),
                        format!("EMAIL: {email}"),
                        format!("OFFICE: {city}"),
                    ]
                };
                let ocr_lines = raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                if variant % 4 != 3 {
                    let use_email = variant % 3 != 2;
                    let (stem, target_ir) = if use_email {
                        let s = vision_stem(
                            pool.split_tag,
                            variant,
                            [
                                &[
                                    "add this contact card",
                                    "keep this person card",
                                    "save them to contacts",
                                ],
                                &[
                                    "capture this business card",
                                    "file this contact photo",
                                    "import this card contact",
                                ],
                                &[
                                    "register this business card",
                                    "put this card into people",
                                    "store them from this card",
                                ],
                            ],
                        );
                        (
                            s,
                            format!(
                                "do(person.add(title=\"{}\"), person.save_contact_point(id=$1, kind=\"email\", value=@em1))",
                                escape_ir_str(person)
                            ),
                        )
                    } else {
                        let s = vision_stem(
                            pool.split_tag,
                            variant,
                            [
                                &[
                                    "grab their phone number off this card",
                                    "save the phone from this card",
                                ],
                                &[
                                    "capture the phone off this card",
                                    "add their number from this business card",
                                ],
                                &[
                                    "record the phone shown on this card",
                                    "put their phone number from this card in contacts",
                                ],
                            ],
                        );
                        (
                            s,
                            format!(
                                "do(person.add(title=\"{}\"), person.save_contact_point(id=$1, kind=\"phone\", value=@p1))",
                                escape_ir_str(person)
                            ),
                        )
                    };
                    let mut ex =
                        RawExample::simple(Slice::S10, format!("{lead} {stem}"), target_ir);
                    ex.ocr_lines = ocr_lines;
                    ex.image_card = Some((CardKind::BusinessCard, format!("CONTACT {person}")));
                    if scope_flag {
                        ex.state.scope_app = Some("people".to_owned());
                    }
                    out.push(ex);
                } else {
                    let stem = vision_stem(
                        pool.split_tag,
                        variant,
                        [
                            &[
                                "update their card phone in contacts",
                                "store their new phone from this card",
                            ],
                            &[
                                "attach the phone on this card to them",
                                "refresh their number from this card",
                            ],
                            &[
                                "add this phone number to their contact",
                                "save their card number to people",
                            ],
                        ],
                    );
                    let mut ex = RawExample::simple(
                        Slice::S10,
                        format!("{lead} {stem} for {person}"),
                        "do(person.save_contact_point(id=@e1, kind=\"phone\", value=@p1))"
                            .to_owned(),
                    );
                    ex.ocr_lines = ocr_lines;
                    ex.image_card = Some((CardKind::BusinessCard, format!("CONTACT {person}")));
                    ex.ceix_hits
                        .push(hit(&format!("s10-p-{i}"), "person", person, true));
                    if scope_flag {
                        ex.state.scope_app = Some("people".to_owned());
                    }
                    out.push(ex);
                }
            }
            2 => {
                let raw_lines = if variant % 2 == 0 {
                    vec![
                        event.to_uppercase(),
                        "APPOINTMENT".to_owned(),
                        format!("{dt}T10:30"),
                    ]
                } else {
                    vec![
                        format!("APPOINTMENT: {event}"),
                        format!("DATE: {dt}"),
                        format!("LOCATION: {city}"),
                    ]
                };
                let ocr_lines = raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                let stem = vision_stem(
                    pool.split_tag,
                    variant,
                    [
                        &[
                            "schedule what is on this card",
                            "put this appointment on my calendar",
                        ],
                        &[
                            "book the appointment from this card",
                            "save this visit to calendar",
                        ],
                        &[
                            "enter this appointment card into schedule",
                            "log the appointment shown here",
                        ],
                    ],
                );
                let mut ex = RawExample::simple(
                    Slice::S10,
                    format!("{lead} {stem}"),
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d1))",
                        escape_ir_str(event)
                    ),
                );
                ex.ocr_lines = ocr_lines;
                ex.image_card = Some((CardKind::AppointmentCard, format!("APPOINTMENT {event}")));
                if scope_flag {
                    ex.state.scope_app = Some("calendar".to_owned());
                }
                out.push(ex);
            }
            3 => {
                let ocr_lines = [
                    format!("TICKET: {event}"),
                    format!("DEPART: {dt}"),
                    format!("DEST: {city}"),
                    format!("FARE: {amt}"),
                ]
                .iter()
                .map(|l| inject_ocr_noise(l, rng))
                .collect();
                let stem = vision_stem(
                    pool.split_tag,
                    variant,
                    [
                        &["put this ticket on schedule", "book this ticket event"],
                        &[
                            "add this boarding pass to calendar",
                            "save this ticket onto my calendar",
                        ],
                        &[
                            "track this travel ticket on calendar",
                            "schedule the trip on this ticket",
                        ],
                    ],
                );
                let mut ex = RawExample::simple(
                    Slice::S10,
                    format!("{lead} {stem}"),
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d1))",
                        escape_ir_str(event)
                    ),
                );
                ex.ocr_lines = ocr_lines;
                ex.image_card = Some((CardKind::Ticket, format!("TICKET {city}")));
                if scope_flag {
                    ex.state.scope_app = Some("calendar".to_owned());
                }
                out.push(ex);
            }
            _ => {
                if variant % 5 < 3 {
                    let code = 1200 + (i * 73) % 8500;
                    let prefix = ["WIFI", "GATE", "PIN", "INFO"][(i / 10) % 4];
                    let suffix_token = capitalize_suffix_token(pick(pool.refs, i + variant));
                    let (raw_lines, card_title, ir_title) = if prefix == "INFO" {
                        (
                            vec![format!("INFO: {note}"), format!("CODE: {code}")],
                            format!("NOTE {note}"),
                            note.to_owned(),
                        )
                    } else {
                        let role_word = match prefix {
                            "WIFI" => "Guest",
                            "GATE" => "Gate",
                            _ => "Box",
                        };
                        let name = format!("{suffix_token}{role_word}");
                        let kind_word = capitalize_first(&prefix.to_lowercase());
                        (
                            vec![format!("{prefix}: {name}"), format!("CODE: {code}")],
                            format!("NOTE {name}"),
                            format!("{name} {kind_word}"),
                        )
                    };
                    let ocr_lines = raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                    let body_text = raw_lines.join(" ");
                    let stem = vision_stem(
                        pool.split_tag,
                        variant,
                        [
                            &[
                                "save this note card",
                                "keep this card in notes",
                                "write this card down",
                            ],
                            &[
                                "archive this photo as a note",
                                "capture this note card",
                                "store this slip under notes",
                            ],
                            &[
                                "turn this photo into a note",
                                "file this note photo",
                                "log this card into notes",
                            ],
                        ],
                    );
                    let mut ex = RawExample::simple(
                        Slice::S10,
                        format!("{lead} {stem}"),
                        format!(
                            "do(note.create(title=\"{}\", body=\"{}\"))",
                            escape_ir_str(&ir_title),
                            escape_ir_str(&body_text)
                        ),
                    );
                    ex.ocr_lines = ocr_lines;
                    ex.image_card = Some((CardKind::NoteCard, card_title));
                    if scope_flag {
                        ex.state.scope_app = Some("notes".to_owned());
                    }
                    out.push(ex);
                } else {
                    let ocr_lines = [
                        format!("NOTE: {note}"),
                        format!("TODO: {task_title}"),
                        format!("DUE: {dt}"),
                    ]
                    .iter()
                    .map(|l| inject_ocr_noise(l, rng))
                    .collect();
                    let stem = vision_stem(
                        pool.split_tag,
                        variant,
                        [
                            &["add the todo from this card", "make a task from this photo"],
                            &[
                                "turn this card todo into a reminder",
                                "save the task on this slip",
                            ],
                            &[
                                "schedule the todo shown on this card",
                                "capture this reminder card",
                            ],
                        ],
                    );
                    let mut ex = RawExample::simple(
                        Slice::S10,
                        format!("{lead} {stem}"),
                        format!(
                            "do(task.add(title=\"{}\", due=@d1))",
                            escape_ir_str(&task_title)
                        ),
                    );
                    ex.ocr_lines = ocr_lines;
                    ex.image_card = Some((CardKind::NoteCard, format!("NOTE {note}")));
                    if scope_flag {
                        ex.state.scope_app = Some("reminders".to_owned());
                    }
                    out.push(ex);
                }
            }
        }
    }
}

fn build_s11_mutations(
    pool: &SplitPool,
    base_catalog: &CatalogManifest,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    let schemas = [
        (
            "vehicle.log_service",
            "vehicles",
            "log service for vehicle",
            vec![
                req_field("vehicle_id", FieldType::EntityRef),
                req_field(
                    "service",
                    FieldType::Enum(vec!["oil_change".into(), "tire_rotation".into()]),
                ),
                req_field("cost", FieldType::Money),
                req_field("mileage", FieldType::Number),
                req_field("date", FieldType::Date),
            ],
        ),
        (
            "plant.log_care",
            "plants",
            "record care on plant",
            vec![
                req_field("plant_id", FieldType::EntityRef),
                req_field(
                    "care",
                    FieldType::Enum(vec!["water".into(), "fertilize".into()]),
                ),
                req_field("day", FieldType::Date),
            ],
        ),
        (
            "reading_log.record",
            "reading",
            "log pages read in book",
            vec![
                req_field("book_id", FieldType::EntityRef),
                req_field("pages", FieldType::Number),
                req_field("on", FieldType::Date),
            ],
        ),
        (
            "pet_care.log_dose",
            "pets",
            "record medication dose for pet",
            vec![
                req_field("pet_id", FieldType::EntityRef),
                req_field(
                    "med",
                    FieldType::Enum(vec!["flea".into(), "heartworm".into()]),
                ),
                req_field("given_on", FieldType::Date),
            ],
        ),
    ];

    for i in 0..count {
        let schema_idx = i % schemas.len();
        let variant = i / schemas.len();
        let (op, app, gloss, fields) = &schemas[schema_idx];
        let mut custom = base_catalog.clone();
        custom.actions.push(ActionCard {
            op: (*op).to_owned(),
            app: (*app).to_owned(),
            command: (*op).to_owned(),
            gloss: (*gloss).to_owned(),
            destructive: false,
            fields: fields.clone(),
        });
        let lead = pick(pool.leadins, i + variant);
        let dt = pick_date(pool, i);
        let eid = format!("s11-e-{i}");

        let (user_text, target_ir, title) = match schema_idx {
            0 => {
                let amt = pick(pool.amounts, i);
                let num = pick(pool.numbers, i);
                let car = pick(pool.folders, i);
                let (svc_val, svc_phrase) = if variant.is_multiple_of(2) {
                    ("oil_change", "oil change")
                } else {
                    ("tire_rotation", "tire rotation")
                };
                (
                    format!("{lead} log {svc_phrase} for {car} on {dt} at {amt} reading {num}"),
                    format!(
                        "do(vehicle.log_service(vehicle_id=@e1, service={svc_val}, cost=@m1, mileage=@n1, date=@d1))"
                    ),
                    car.to_owned(),
                )
            }
            1 => {
                let plant = pick(pool.notes, i);
                let (care_val, care_phrase) = if variant.is_multiple_of(2) {
                    ("fertilize", "fertilize")
                } else {
                    ("water", "water")
                };
                (
                    format!("{lead} {care_phrase} my {plant} on {dt}"),
                    format!("do(plant.log_care(plant_id=@e1, care={care_val}, day=@d1))"),
                    plant.to_owned(),
                )
            }
            2 => {
                let book = pick(pool.docs, i);
                let pages = pick(pool.numbers, i + variant);
                (
                    format!("{lead} log {pages} pages in {book} on {dt}"),
                    "do(reading_log.record(book_id=@e1, pages=@n1, on=@d1))".to_owned(),
                    book.to_owned(),
                )
            }
            _ => {
                let pet = pick(pool.nicknames, i);
                let (med_val, med_phrase) = if variant.is_multiple_of(2) {
                    ("flea", "flea")
                } else {
                    ("heartworm", "heartworm")
                };
                (
                    format!("{lead} record {med_phrase} dose for {pet} on {dt}"),
                    format!("do(pet_care.log_dose(pet_id=@e1, med={med_val}, given_on=@d1))"),
                    pet.to_owned(),
                )
            }
        };

        let mut ex = RawExample::simple(Slice::S11, user_text, target_ir);
        ex.ceix_hits.push(hit(&eid, app, &title, true));
        ex.catalog_override = Some(custom);
        ex.standard_catalog = false;
        ex.state.scope_app = Some((*app).to_owned());
        out.push(ex);
    }
}

fn build_s12_multiturn(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let arm = i % 9;
        let cycle = i / 9;
        let lead = pick(pool.leadins, i);
        let tag = pick(pool.tags, i);
        let task = capitalize_first(pick(pool.tasks, i));
        let event = pick(pool.events, i);
        let tid = format!("mt-{}-{i}", pool.split_tag);

        match arm {
            0 => {
                let mut st = SessionState::default();
                st.register_working_set(WorkingSet {
                    handle: "@s1".to_owned(),
                    kind: "task".to_owned(),
                    predicate: "status='open'".to_owned(),
                    sort: "due ASC".to_owned(),
                    total_count: 14,
                    cursor: Some("c1".to_owned()),
                    entity_ids: Vec::new(),
                });
                let mut ex = RawExample::simple(
                    Slice::S12,
                    format!("{lead} load next results in {tag}"),
                    "more(@s1)".to_owned(),
                );
                ex.thread_id = Some(tid);
                ex.turn_index = Some(1);
                ex.state = st;
                out.push(ex);
            }
            1 => {
                let mut st = SessionState::default();
                st.register_working_set(WorkingSet {
                    handle: "@s1".to_owned(),
                    kind: "task".to_owned(),
                    predicate: "status='open'".to_owned(),
                    sort: "due ASC".to_owned(),
                    total_count: 10,
                    cursor: None,
                    entity_ids: Vec::new(),
                });
                let mut ex = RawExample::simple(
                    Slice::S12,
                    format!("{lead} narrow those down by {tag} excluding {task}"),
                    format!(
                        "find(task, within=@s1, exclude=@e1, tag=\"{}\")",
                        escape_ir_str(tag)
                    ),
                );
                ex.ceix_hits
                    .push(hit(&format!("mt-e-{i}"), "task", &task, true));
                ex.thread_id = Some(tid);
                ex.turn_index = Some(2);
                ex.state = st;
                out.push(ex);
            }
            2 => {
                let st = SessionState {
                    last_undo_summary: Some(format!("Completed {task}")),
                    last_undo_calls: vec![ActCall {
                        op: "task.reopen".to_owned(),
                        slots: BTreeMap::from([(
                            "id".to_owned(),
                            SlotValue::Text(format!("undo-{i}")),
                        )]),
                    }],
                    ..SessionState::default()
                };
                let user_txt = match cycle % 3 {
                    0 => format!("{lead} roll back finishing {task}"),
                    1 => format!("{lead} never mind undo the last {task} change"),
                    _ => format!("{lead} undo what i just did on {task}"),
                };
                let mut ex = RawExample::simple(Slice::S12, user_txt, "undo()".to_owned());
                ex.thread_id = Some(tid);
                ex.turn_index = Some(3);
                ex.state = st;
                out.push(ex);
            }
            3 => {
                let st = SessionState {
                    pending_proposal: Some(Proposal {
                        id: format!("mt-p-{i}"),
                        op: "task.add".to_owned(),
                        calls: vec![ActCall {
                            op: "task.add".to_owned(),
                            slots: BTreeMap::from([(
                                "title".to_owned(),
                                SlotValue::Text(task.clone()),
                            )]),
                        }],
                        ready: false,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: vec!["due".to_owned()],
                        editor_route: None,
                        summary_lines: vec![task.clone()],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                let mut ex = RawExample::simple(
                    Slice::S12,
                    format!("{lead} drop that {task} edit"),
                    "cancel()".to_owned(),
                );
                ex.thread_id = Some(tid);
                ex.turn_index = Some(4);
                ex.state = st;
                out.push(ex);
            }
            4 => {
                let st = SessionState {
                    date_focus: Some("2026-07-04".to_owned()),
                    ..SessionState::default()
                };
                let mut ex = RawExample::simple(
                    Slice::S12,
                    format!("{lead} put {event} onto that focused date"),
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d0))",
                        escape_ir_str(event)
                    ),
                );
                ex.thread_id = Some(tid);
                ex.turn_index = Some(5);
                ex.state = st;
                out.push(ex);
            }
            5 => {
                let mut st = SessionState::default();
                st.register_working_set(WorkingSet {
                    handle: "@s1".to_owned(),
                    kind: "task".to_owned(),
                    predicate: "status='open'".to_owned(),
                    sort: "due ASC".to_owned(),
                    total_count: 15,
                    cursor: None,
                    entity_ids: Vec::new(),
                });
                let user_txt = if cycle.is_multiple_of(2) {
                    format!("{} how many are there in total?", question_lead(pool, i))
                } else {
                    format!(
                        "{} count how many are in that list",
                        polite_ask_lead(pool, i)
                    )
                };
                let mut ex =
                    RawExample::simple(Slice::S12, user_txt, "calc(@s1, count)".to_owned());
                ex.thread_id = Some(tid);
                ex.turn_index = Some(6);
                ex.state = st;
                out.push(ex);
            }
            6 => {
                let ask = polite_ask_lead(pool, i);
                let qlead = question_lead(pool, i);
                let note = pick(pool.notes, i);
                let topic = pick(pool.tags, i);
                let snippet = pick(pool.note_snippets, i);
                let nid = format!("s12-foc-{}-{i}", pool.split_tag);
                let tid = format!("t-foc-{}-{i}", pool.split_tag);
                let mut st = SessionState::default();
                let focused = entity(&nid, "note", note, false, false);
                st.push_salient(focused.clone());
                st.focus_entity = st.salience_ring.first().cloned().or(Some(focused));
                if cycle.is_multiple_of(2) {
                    st.register_working_set(WorkingSet {
                        handle: "@s1".to_owned(),
                        kind: "note".to_owned(),
                        predicate: format!("query={note}"),
                        sort: "updated_at DESC".to_owned(),
                        total_count: 1,
                        cursor: None,
                        entity_ids: vec![[1u8; 16]],
                    });
                }
                st.recent_turns.push(RecentTurn {
                    user: format!("show my {note} note"),
                    assistant: format!("Found {note}: {snippet}."),
                });
                let user_txt = match cycle % 4 {
                    0 => format!("{qlead} what do i still need to pack for {topic}?"),
                    1 => format!("{qlead} how much is my {topic} going up?"),
                    2 => format!("{qlead} what is still unchecked on that list?"),
                    _ => format!("{ask} summarize the open {topic} items in it"),
                };
                let mut ex = RawExample::simple(Slice::S12, user_txt, "chat(@e1)".to_owned());
                ex.thread_id = Some(tid);
                ex.turn_index = Some(2);
                ex.state = st;
                out.push(ex);
            }
            7 => {
                let person_a = pick(pool.people_a, i);
                let person_b = pick(pool.people_b, i + 1);
                let first_a = person_a.split_whitespace().next().unwrap_or(person_a);
                let tid = format!("t-corr-{}-{i}", pool.split_tag);
                let mut st = SessionState::default();
                st.push_salient(entity(
                    &format!("s12-corr-ev-{i}"),
                    "event",
                    &format!("Lunch with {first_a}"),
                    false,
                    false,
                ));
                st.recent_turns.push(RecentTurn {
                    user: format!("what time is lunch with {first_a}?"),
                    assistant: format!("Lunch with {first_a} is today at 11:15."),
                });
                st.last_query = Some(centraid_assist::state::LastQuery {
                    kind: "event".to_owned(),
                    filters: BTreeMap::from([("query".to_owned(), format!("lunch {first_a}"))]),
                    aggregate: None,
                    agg_field: None,
                });
                let user_txt = if cycle.is_multiple_of(2) {
                    format!("no, i meant {person_b}")
                } else {
                    format!("sorry, i meant {person_b}")
                };
                let mut ex = RawExample::simple(
                    Slice::S12,
                    user_txt,
                    format!("find(event, query=\"lunch {}\")", escape_ir_str(person_b)),
                );
                ex.thread_id = Some(tid);
                ex.turn_index = Some(2);
                ex.state = st;
                out.push(ex);
            }
            _ => {
                let ask = polite_ask_lead(pool, i);
                let topic = pick(pool.tags, i);
                let task_d = capitalize_first(pick(pool.tasks, i));
                let note_d = pick(pool.notes, i + 1);
                let doc_d = pick(pool.docs, i + 2);
                let tid = format!("t-conv-{}-{i}", pool.split_tag);
                let mut st = SessionState::default();
                st.recent_turns.push(RecentTurn {
                    user: format!("{lead} how do {topic} categories work?"),
                    assistant: format!("You can organize {topic} items with tags and filters."),
                });
                let user_txt = match cycle % 3 {
                    0 if pool.split_tag == "tr" => "explain that in simpler language".to_owned(),
                    0 => format!("{ask} explain that in simpler language"),
                    1 => format!("{ask} explain that {topic} part in simpler words"),
                    _ => format!("{ask} tell me a joke about {topic} instead"),
                };
                let mut ex = RawExample::simple(Slice::S12, user_txt, "chat()".to_owned());
                ex.thread_id = Some(tid);
                ex.turn_index = Some(2);
                ex.state = st;
                ex.ceix_hits.push(hit(
                    &format!("s12-d1-{}-{i}", pool.split_tag),
                    "task",
                    &task_d,
                    false,
                ));
                ex.ceix_hits.push(hit(
                    &format!("s12-d2-{}-{i}", pool.split_tag),
                    "note",
                    note_d,
                    false,
                ));
                ex.ceix_hits.push(hit(
                    &format!("s12-d3-{}-{i}", pool.split_tag),
                    "document",
                    doc_d,
                    false,
                ));
                out.push(ex);
            }
        }
    }
}

fn build_v11_general_distributions(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    for i in 0..count {
        let arm = i % 10;
        let cycle = i / 10;
        let lead = pick(pool.leadins, i);
        let qlead = question_lead(pool, i);
        let person = pick(pool.people_a, i);
        let event = pick(pool.events, i);
        let task = capitalize_first(pick(pool.tasks, i));
        let task2 = capitalize_first(pick(pool.tasks, i + 3));
        let note = pick(pool.notes, i);
        let cat = pick(pool.categories, i);
        let cat2 = pick(pool.categories, i + 1);
        let tag = pick(pool.tags, i);
        let list_name = pick(pool.folders, i);
        let ndate = pick(pool.natural_dates, i);
        let tid = format!("v11-{}-{i}", pool.split_tag);

        match arm {
            // 0: Telegraphic / noun-phrase queries (no polite lead-in, no full sentence)
            0 => match cycle % 5 {
                0 => {
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        format!("{} when?", event.to_lowercase()),
                        "find(event, id=@e1)".to_owned(),
                    );
                    ex.ceix_hits
                        .push(hit(&format!("v11-ev-{i}"), "event", event, true));
                    out.push(ex);
                }
                1 => {
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        format!("{} phone?", person.to_lowercase()),
                        "find(person, id=@e1)".to_owned(),
                    );
                    ex.ceix_hits
                        .push(hit(&format!("v11-pe-{i}"), "person", person, true));
                    out.push(ex);
                }
                2 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{} spend {ndate}?", cat.to_lowercase()),
                    format!(
                        "calc(find(transaction, category=\"{}\", posted=@d1, flow=outflow), sum, amount)",
                        escape_ir_str(cat)
                    ),
                )),
                3 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("steps {ndate}?"),
                    "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("sleep {ndate}?"),
                    "find(daily_figure, metric=sleep_min, day=@d1)".to_owned(),
                )),
            },
            // 1: Inclusive due_through vs overdue due_before
            1 => match cycle % 4 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} open tasks due on or before {ndate}"),
                    "find(task, status=open, due_through=@d1)".to_owned(),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} reminders due through {ndate}"),
                    "find(task, status=open, due_through=@d1)".to_owned(),
                )),
                2 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{qlead} which {tag} deadlines have passed as of {ndate}?"),
                    format!(
                        "find(task, status=open, due_before=@d1, tag=\"{}\")",
                        escape_ir_str(tag)
                    ),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} overdue {tag} tasks as of {ndate}"),
                    format!(
                        "find(task, status=open, due_before=@d1, tag=\"{}\")",
                        escape_ir_str(tag)
                    ),
                )),
            },
            // 2: Spending (flow=outflow) vs income (flow=inflow)
            2 => match cycle % 3 {
                0 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{cat} spending {ndate}"),
                    format!(
                        "calc(find(transaction, category=\"{}\", posted=@d1, flow=outflow), sum, amount)",
                        escape_ir_str(cat)
                    ),
                )),
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{qlead} how much did I spend on {cat} {ndate}?"),
                    format!(
                        "calc(find(transaction, category=\"{}\", posted=@d1, flow=outflow), sum, amount)",
                        escape_ir_str(cat)
                    ),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} total income {ndate}"),
                    "calc(find(transaction, posted=@d1, flow=inflow), sum, amount)".to_owned(),
                )),
            },
            // 3: LAST_QUERY slot-delta follow-ups (category swap / date swap)
            3 => match cycle % 3 {
                0 => {
                    let mut filters = BTreeMap::new();
                    filters.insert("category".to_owned(), cat.to_owned());
                    filters.insert("posted".to_owned(), "2026-11".to_owned());
                    filters.insert("flow".to_owned(), "outflow".to_owned());
                    let st = SessionState {
                        date_focus: Some("2026-11".to_owned()),
                        last_query: Some(centraid_assist::state::LastQuery {
                            kind: "transaction".to_owned(),
                            filters,
                            aggregate: Some("sum".to_owned()),
                            agg_field: Some("amount".to_owned()),
                        }),
                        ..SessionState::default()
                    };
                    let mut ex = RawExample::simple(
                        Slice::S12,
                        format!("{qlead} what about {cat2} in the same month?"),
                        format!(
                            "calc(find(transaction, category=\"{}\", posted=@d1, flow=outflow), sum, amount)",
                            escape_ir_str(cat2)
                        ),
                    );
                    ex.thread_id = Some(tid);
                    ex.turn_index = Some(1);
                    ex.state = st;
                    out.push(ex);
                }
                1 => {
                    let mut filters = BTreeMap::new();
                    filters.insert("metric".to_owned(), "steps".to_owned());
                    filters.insert("day".to_owned(), "2026-12-15".to_owned());
                    let st = SessionState {
                        date_focus: Some("2026-12-15".to_owned()),
                        last_query: Some(centraid_assist::state::LastQuery {
                            kind: "daily_figure".to_owned(),
                            filters,
                            aggregate: None,
                            agg_field: None,
                        }),
                        ..SessionState::default()
                    };
                    let mut ex = RawExample::simple(
                        Slice::S12,
                        format!("{lead} {ndate} instead"),
                        "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                    );
                    ex.thread_id = Some(tid);
                    ex.turn_index = Some(1);
                    ex.state = st;
                    out.push(ex);
                }
                _ => {
                    let mut filters = BTreeMap::new();
                    filters.insert("metric".to_owned(), "resting_hr_bpm".to_owned());
                    filters.insert("day".to_owned(), "2026-12-15".to_owned());
                    let st = SessionState {
                        date_focus: Some("2026-12-15".to_owned()),
                        last_query: Some(centraid_assist::state::LastQuery {
                            kind: "daily_figure".to_owned(),
                            filters,
                            aggregate: None,
                            agg_field: None,
                        }),
                        ..SessionState::default()
                    };
                    let days_back = match pool.split_tag {
                        "tr" => 3 + (cycle % 4),
                        "va" => 7 + (cycle % 2),
                        _ => 9 + (cycle % 2),
                    };
                    let mut ex = RawExample::simple(
                        Slice::S12,
                        format!("{lead} go back {days_back} days"),
                        "find(daily_figure, metric=resting_hr_bpm, day=@d1)".to_owned(),
                    );
                    ex.thread_id = Some(tid);
                    ex.turn_index = Some(1);
                    ex.state = st;
                    out.push(ex);
                }
            },
            // 4: event.propose with duration_min
            4 => {
                let dur = [30, 45, 60, 90][cycle % 4];
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} schedule a {dur} minute {event} {ndate} at 10:30"),
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d1, duration_min=@n1))",
                        escape_ir_str(event)
                    ),
                ));
            }
            // 5: workout.log with moving_s, distance_m, and with=@e1
            5 => match cycle % 3 {
                0 => {
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        format!("{lead} log a 40 minute run of 5 km with {person} {ndate}"),
                        "do(workout.log(type=\"run\", starts=@d1, moving_s=@n1, distance_m=@n2, with=@e1))"
                            .to_owned(),
                    );
                    ex.ceix_hits
                        .push(hit(&format!("v11-wp-{i}"), "person", person, true));
                    out.push(ex);
                }
                1 => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} log a 35 minute walk {ndate}"),
                    "do(workout.log(type=\"walk\", starts=@d1, moving_s=@n1))".to_owned(),
                )),
                _ => out.push(RawExample::simple(
                    Slice::S1,
                    format!("{lead} record a 45 minute yoga session {ndate}"),
                    "do(workout.log(type=\"yoga\", starts=@d1, moving_s=@n1))".to_owned(),
                )),
            },
            // 6: Long-thread topic switch (stale FOCUS + RECENT from another domain)
            6 => {
                let mut st = SessionState::default();
                let stale = entity(&format!("v11-st-{i}"), "note", note, false, false);
                st.focus_entity = Some(stale.clone());
                st.push_salient(stale);
                st.record_turn(
                    &format!("show my {note} note"),
                    &format!("Found 1 note: {note}."),
                );
                let (txt, ir) = match cycle % 3 {
                    0 => (
                        format!("{qlead} how many steps did I take {ndate}?"),
                        "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                    ),
                    1 => (
                        format!("{qlead} what {tag} reminders are due before {ndate}?"),
                        format!(
                            "find(task, status=open, due_before=@d1, tag=\"{}\")",
                            escape_ir_str(tag)
                        ),
                    ),
                    _ => (
                        format!("{lead} tell me a short story about {tag}"),
                        "chat()".to_owned(),
                    ),
                };
                let mut ex = RawExample::simple(Slice::S12, txt, ir);
                ex.thread_id = Some(tid);
                ex.turn_index = Some(2);
                ex.state = st;
                out.push(ex);
            }
            // 7: Multi-item list add
            7 => {
                let mut ex = RawExample::simple(
                    Slice::S6,
                    format!("{lead} add {task} and {task2} to my {list_name} list"),
                    format!(
                        "do(task.add(title=\"{}\", parent_id=@e1), task.add(title=\"{}\", parent_id=@e1))",
                        escape_ir_str(&task),
                        escape_ir_str(&task2)
                    ),
                );
                ex.ceix_hits
                    .push(hit(&format!("v11-ls-{i}"), "list", list_name, true));
                out.push(ex);
            }
            // 8: task.edit moving date + part-of-day
            8 => {
                let mut ex = RawExample::simple(
                    Slice::S1,
                    format!("{lead} reschedule {task} to {ndate} evening"),
                    "do(task.edit(id=@e1, due=@d1))".to_owned(),
                );
                ex.ceix_hits
                    .push(hit(&format!("v11-tk-{i}"), "task", &task, true));
                out.push(ex);
            }
            // 9: event.add_guest with grounded person handle
            _ => {
                let mut ex = RawExample::simple(
                    Slice::S1,
                    format!("{lead} invite {person} to {event}"),
                    "do(event.add_guest(id=@e1, person_id=@e2))".to_owned(),
                );
                ex.ceix_hits
                    .push(hit(&format!("v11-ge-{i}"), "event", event, true));
                ex.ceix_hits
                    .push(hit(&format!("v11-gp-{i}"), "person", person, true));
                out.push(ex);
            }
        }
    }
}

fn build_v12_general_distributions(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let is_train = pool.split_tag == "tr";
    let is_val = pool.split_tag == "va";
    let rel_months: &[&str] = if is_train {
        &["this month", "last month", "this week"]
    } else if is_val {
        &["in October", "last week"]
    } else {
        &["in September", "in August"]
    };
    let rel_days: &[&str] = if is_train {
        &["today", "yesterday"]
    } else if is_val {
        &["today please", "yesterday please"]
    } else {
        &["for today", "for yesterday"]
    };
    let top_ns: &[&str] = if is_train {
        &["3", "5", "4"]
    } else if is_val {
        &["6", "2"]
    } else {
        &["7", "8"]
    };
    let ordinals: &[&str] = if is_train {
        &["on the 1st", "on the 5th", "on the 10th", "on the 15th"]
    } else if is_val {
        &["on the 12th", "by the 20th"]
    } else {
        &["on the 18th", "by the 25th"]
    };
    let reconnect_prompts: &[&str] = if is_train {
        &[
            "who should I catch up with?",
            "show people I'm overdue to reconnect with",
            "who haven't I kept in touch with lately?",
            "which contacts need a catch up?",
            "list people overdue for a check-in",
        ]
    } else if is_val {
        &[
            "any friends I need to reach back out to?",
            "who is due for a reconnect?",
        ]
    } else {
        &[
            "who am I overdue to message?",
            "show contacts I should follow up with soon",
        ]
    };
    let english_window_days: &[(&str, &str)] = if is_train {
        &[
            ("what do i have tomorrow morning?", "find(event, start=@d1)"),
            ("anything on my calendar today?", "find(event, start=@d1)"),
            ("what tasks are due today?", "find(task, due=@d1)"),
            (
                "what is on my schedule this weekend?",
                "find(event, start=@d1)",
            ),
            ("which tasks are due this weekend?", "find(task, due=@d1)"),
            (
                "anything planned tomorrow afternoon?",
                "find(event, start=@d1)",
            ),
            ("my reminders tomorrow?", "find(task, due=@d1)"),
            ("what did i have yesterday?", "find(event, start=@d1)"),
            ("events next friday?", "find(event, start=@d1)"),
            ("show today's tasks", "find(task, due=@d1)"),
        ]
    } else if is_val {
        &[
            (
                "what meetings do i have this weekend?",
                "find(event, start=@d1)",
            ),
            ("what is planned today?", "find(event, start=@d1)"),
            ("what is tomorrow's schedule?", "find(event, start=@d1)"),
        ]
    } else {
        &[
            ("any events today?", "find(event, start=@d1)"),
            ("my appointments tomorrow?", "find(event, start=@d1)"),
            ("show my calendar this weekend", "find(event, start=@d1)"),
        ]
    };
    for i in 0..count {
        let family = i % 8;
        let cycle = i / 8;
        let note = pool.notes[i % pool.notes.len()];
        let task = pool.tasks[i % pool.tasks.len()];
        let event = pool.events[i % pool.events.len()];
        let cat_a = pool.categories[i % pool.categories.len()];
        let cat_b = pool.categories[(i + 3) % pool.categories.len()];
        let tag = pool.tags[i % pool.tags.len()];
        let month = rel_months[cycle % rel_months.len()];
        let day = rel_days[cycle % rel_days.len()];
        let top_n = top_ns[cycle % top_ns.len()];
        let ord = ordinals[cycle % ordinals.len()];
        let tid = format!("v12-{}-{i}", pool.split_tag);

        match family {
            // 0: 3-way contrastive LAST_QUERY follow-ups: (a) carry prior slots, (b) replace slot, (c) full topic switch
            0 => {
                let mut st = SessionState::default();
                let (txt, ir) = match cycle % 6 {
                    0 => {
                        let mut f = BTreeMap::new();
                        f.insert("metric".to_owned(), "exercise_min".to_owned());
                        f.insert("day".to_owned(), "2026-12-15".to_owned());
                        st.last_query = Some(centraid_assist::state::LastQuery {
                            kind: "daily_figure".to_owned(),
                            filters: f,
                            aggregate: None,
                            agg_field: None,
                        });
                        st.record_turn("how much did I exercise yesterday?", "Found 1 figure.");
                        (
                            format!("no, just my steps {day}"),
                            "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                        )
                    }
                    1 => {
                        let mut f = BTreeMap::new();
                        f.insert("metric".to_owned(), "steps".to_owned());
                        f.insert("day".to_owned(), "2026-12-16".to_owned());
                        st.last_query = Some(centraid_assist::state::LastQuery {
                            kind: "daily_figure".to_owned(),
                            filters: f,
                            aggregate: None,
                            agg_field: None,
                        });
                        st.record_turn("steps today?", "Found 1 figure.");
                        (
                            format!("actually show my sleep {day}"),
                            "find(daily_figure, metric=sleep_min, day=@d1)".to_owned(),
                        )
                    }
                    2 => {
                        let mut f = BTreeMap::new();
                        f.insert("metric".to_owned(), "steps".to_owned());
                        f.insert("day".to_owned(), "2026-12-16".to_owned());
                        st.last_query = Some(centraid_assist::state::LastQuery {
                            kind: "daily_figure".to_owned(),
                            filters: f,
                            aggregate: None,
                            agg_field: None,
                        });
                        st.record_turn("how many steps today?", "Found 1 figure.");
                        (
                            format!("and {day}?"),
                            "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                        )
                    }
                    3 => {
                        let mut f = BTreeMap::new();
                        f.insert("metric".to_owned(), "sleep_min".to_owned());
                        f.insert("day".to_owned(), "2026-12-16".to_owned());
                        st.last_query = Some(centraid_assist::state::LastQuery {
                            kind: "daily_figure".to_owned(),
                            filters: f,
                            aggregate: None,
                            agg_field: None,
                        });
                        st.record_turn("how much did I sleep?", "Found 1 figure.");
                        (
                            format!("just resting heart rate {day}"),
                            "find(daily_figure, metric=resting_hr_bpm, day=@d1)".to_owned(),
                        )
                    }
                    4 => {
                        let mut f = BTreeMap::new();
                        f.insert("category".to_owned(), cat_a.to_owned());
                        f.insert("flow".to_owned(), "outflow".to_owned());
                        st.last_query = Some(centraid_assist::state::LastQuery {
                            kind: "transaction".to_owned(),
                            filters: f,
                            aggregate: Some("sum".to_owned()),
                            agg_field: Some("amount".to_owned()),
                        });
                        st.record_turn(
                            &format!("how much did I spend on {cat_a} {month}?"),
                            "₹4,200.00",
                        );
                        (
                            format!("what about {cat_b} {month}?"),
                            format!(
                                "calc(find(transaction, category=\"{}\", posted=@d1, flow=outflow), sum, amount)",
                                escape_ir_str(cat_b)
                            ),
                        )
                    }
                    _ => {
                        let mut f = BTreeMap::new();
                        f.insert("metric".to_owned(), "exercise_min".to_owned());
                        f.insert("day".to_owned(), "2026-12-15".to_owned());
                        st.last_query = Some(centraid_assist::state::LastQuery {
                            kind: "daily_figure".to_owned(),
                            filters: f,
                            aggregate: None,
                            agg_field: None,
                        });
                        st.record_turn("exercise yesterday?", "Found 1 figure.");
                        (
                            format!("never mind, what is on my calendar {day}?"),
                            "find(event, start=@d1)".to_owned(),
                        )
                    }
                };
                let mut ex = RawExample::simple(Slice::S12, txt, ir);
                ex.thread_id = Some(tid);
                ex.turn_index = Some(2);
                ex.state = st;
                out.push(ex);
            }
            // 1: Safe note item patches (append, toggle_item, remove_item) — never overwrite full body (R2)
            1 => {
                let item = format!("{tag} supplies");
                let (prompt, ir) = match cycle % 5 {
                    0 => (
                        format!("add {item} to my {note} note"),
                        format!("do(note.edit(id=@e1, append=\"{}\"))", escape_ir_str(&item)),
                    ),
                    1 => (
                        format!("put {item} on {note}"),
                        format!("do(note.edit(id=@e1, append=\"{}\"))", escape_ir_str(&item)),
                    ),
                    2 => (
                        format!("append {item} to {note}"),
                        format!("do(note.edit(id=@e1, append=\"{}\"))", escape_ir_str(&item)),
                    ),
                    3 => (
                        format!("check off {item} on {note}"),
                        format!(
                            "do(note.edit(id=@e1, toggle_item=\"{}\"))",
                            escape_ir_str(&item)
                        ),
                    ),
                    _ => (
                        format!("remove {item} from {note}"),
                        format!(
                            "do(note.edit(id=@e1, remove_item=\"{}\"))",
                            escape_ir_str(&item)
                        ),
                    ),
                };
                let mut ex = RawExample::simple(Slice::S1, prompt, ir);
                ex.ceix_hits
                    .push(hit(&format!("v12-nt-{i}"), "note", note, true));
                out.push(ex);
            }
            // 2: calc(..., max|min, amount|value)
            2 => {
                let (txt, ir) = match cycle % 4 {
                    0 => (
                        format!("what was my largest expense {month}?"),
                        "calc(find(transaction, posted=@d1, flow=outflow), max, amount)".to_owned(),
                    ),
                    1 => (
                        format!("what was my biggest {cat_a} purchase {month}?"),
                        format!(
                            "calc(find(transaction, category=\"{}\", posted=@d1, flow=outflow), max, amount)",
                            escape_ir_str(cat_a)
                        ),
                    ),
                    2 => (
                        format!("what was my smallest expense {month}?"),
                        "calc(find(transaction, posted=@d1, flow=outflow), min, amount)".to_owned(),
                    ),
                    _ => (
                        format!("what was my highest step count {month}?"),
                        "calc(find(daily_figure, metric=steps, day=@d1), max, value)".to_owned(),
                    ),
                };
                out.push(RawExample::simple(Slice::S1, txt, ir));
            }
            // 3: Ranked top-N / smallest-N transactions
            3 => {
                let (txt, ir) = match cycle % 3 {
                    0 => (
                        format!("show my top {top_n} expenses {month}"),
                        "find(transaction, posted=@d1, flow=outflow, sort=amount_desc, limit=@n1)"
                            .to_owned(),
                    ),
                    1 => (
                        format!("list the {top_n} biggest {cat_a} purchases {month}"),
                        format!(
                            "find(transaction, category=\"{}\", posted=@d1, flow=outflow, sort=amount_desc, limit=@n1)",
                            escape_ir_str(cat_a)
                        ),
                    ),
                    _ => (
                        format!("show my {top_n} smallest expenses {month}"),
                        "find(transaction, posted=@d1, flow=outflow, sort=amount_asc, limit=@n1)"
                            .to_owned(),
                    ),
                };
                out.push(RawExample::simple(Slice::S1, txt, ir));
            }
            // 4: People reconnect (due_reconnect=true)
            4 => {
                let txt = reconnect_prompts[cycle % reconnect_prompts.len()].to_owned();
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    "find(person, due_reconnect=true)".to_owned(),
                ));
            }
            // 5: Pure arithmetic over grounded @n/@m handles -> math(...) (R3)
            5 => {
                let split_offset = if is_train {
                    0
                } else if is_val {
                    73
                } else {
                    149
                };
                let a = 1200 + split_offset + (i % 9) * 350;
                let b = 2 + (i % 5);
                let pct = 10 + (i % 3) * 5;
                let (txt, ir) = match cycle % 4 {
                    0 => (
                        format!("split {a} between {b} people with a {pct}% tip"),
                        "math((@n1 / @n2) + @n3)".to_owned(),
                    ),
                    1 => (
                        format!("what is {pct}% of {a}?"),
                        "math(@n1 * @n2)".to_owned(),
                    ),
                    2 => (format!("divide {a} by {b}"), "math(@n1 / @n2)".to_owned()),
                    _ => (
                        format!("if {b} tickets cost {a} each, what is the total?"),
                        "math(@n1 * @m1)".to_owned(),
                    ),
                };
                out.push(RawExample::simple(Slice::S2, txt, ir));
            }
            // 6: "already finished/done/ticked off" -> task.complete vs "cancel/drop" -> task.cancel
            6 => {
                let (txt, ir) = if cycle % 2 == 0 {
                    (
                        format!("I already finished {task}, mark it done"),
                        "do(task.complete(id=@e1))".to_owned(),
                    )
                } else {
                    (
                        format!("cancel {task}, I don't need to do it anymore"),
                        "do(task.cancel(id=@e1))".to_owned(),
                    )
                };
                let mut ex = RawExample::simple(Slice::S1, txt, ir);
                ex.ceix_hits
                    .push(hit(&format!("v12-tk-{i}"), "task", task, true));
                out.push(ex);
            }
            // 7: Mixed-app multi-intent with distinct dates + multilingual relative-date lookups
            _ => {
                if cycle % 2 == 0 {
                    out.push(RawExample::simple(
                        Slice::S6,
                        format!(
                            "remind me to {task} {ord} and schedule {event} tomorrow at 3 pm"
                        ),
                        format!(
                            "do(task.add(title=\"{}\", due=@d1), event.propose(title=\"{}\", starts=@d2))",
                            escape_ir_str(task),
                            escape_ir_str(event)
                        ),
                    ));
                } else {
                    let (txt, ir) = english_window_days[(cycle / 2) % english_window_days.len()];
                    out.push(RawExample::simple(Slice::S1, txt.to_owned(), ir.to_owned()));
                }
            }
        }
    }
}

fn build_v13_general_distributions(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let is_train = pool.split_tag == "tr";
    let is_val = pool.split_tag == "va";
    let weekdays = if is_train {
        &["monday", "tuesday", "friday", "saturday"][..]
    } else if is_val {
        &["wednesday", "sunday"][..]
    } else {
        &["thursday"][..]
    };
    let durations = if is_train {
        &["for an hour", "for half an hour", "for 45 minutes"][..]
    } else if is_val {
        &["for 30 minutes", "for two hours"][..]
    } else {
        &["for 15 minutes"][..]
    };
    let bare_hours = if is_train {
        &["at 9", "at 10", "at 2", "at 4"][..]
    } else if is_val {
        &["at 11", "at 3"][..]
    } else {
        &["at 5"][..]
    };

    for i in 0..count {
        let family = i % 5;
        let cycle = i / 5;
        let note = pool.notes[i % pool.notes.len()];
        let doc = pool.docs[i % pool.docs.len()];
        let task = pool.tasks[i % pool.tasks.len()];
        let event = pool.events[i % pool.events.len()];
        let merchant = pool.merchants[i % pool.merchants.len()];
        let item = pick(pool.append_items, i);
        let wd = weekdays[cycle % weekdays.len()];
        let hr = bare_hours[cycle % bare_hours.len()];
        let dur = durations[cycle % durations.len()];
        let tid = format!("v13-{}-{i}", pool.split_tag);

        match family {
            // 0: English time-and-duration + reminder phrasing (no non-English writes)
            0 => {
                let (txt, ir) = match cycle % 3 {
                    0 => (
                        format!("schedule {event} on {wd} {hr} {dur}"),
                        format!(
                            "do(event.propose(title=\"{}\", starts=@d1, duration_min=@n1))",
                            escape_ir_str(event)
                        ),
                    ),
                    1 => (
                        format!("book {event} {wd} {hr}"),
                        format!(
                            "do(event.propose(title=\"{}\", starts=@d1))",
                            escape_ir_str(event)
                        ),
                    ),
                    _ => (
                        format!("remind me {wd} {hr} to {task}"),
                        format!("do(task.add(title=\"{}\", due=@d1))", escape_ir_str(task)),
                    ),
                };
                out.push(RawExample::simple(Slice::S1, txt, ir));
            }
            // 1: Create-vs-append note contrastives (even with a distractor document)
            1 => {
                if cycle % 3 == 0 {
                    out.push(RawExample::simple(
                        Slice::S1,
                        format!("create a new note called {item}"),
                        format!("do(note.create(title=\"{}\"))", escape_ir_str(item)),
                    ));
                } else {
                    let txt = if cycle % 3 == 1 {
                        format!("add {item} to my {note}")
                    } else {
                        format!("put {item} on the {note} note")
                    };
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        txt,
                        format!("do(note.edit(id=@e1, append=\"{}\"))", escape_ir_str(item)),
                    );
                    ex.ceix_hits
                        .push(hit(&format!("v13-nt-{i}"), "note", note, true));
                    ex.ceix_hits
                        .push(hit(&format!("v13-dc-{i}"), "document", doc, false));
                    out.push(ex);
                }
            }
            // 2: Fresh-date / fresh-merchant @s1-override contrastives
            2 => {
                let mut st = SessionState::default();
                st.register_working_set(WorkingSet {
                    handle: "@s1".to_owned(),
                    kind: "transaction".to_owned(),
                    predicate: r#"{"kind":"transaction","fields":[{"name":"posted","value":"2026-12","zone":"UTC"}]}"#.to_owned(),
                    sort: "updated_at DESC".to_owned(),
                    total_count: 18,
                    cursor: None,
                    entity_ids: Vec::new(),
                });
                let mut f = BTreeMap::new();
                f.insert("posted".to_owned(), "2026-12".to_owned());
                f.insert("flow".to_owned(), "outflow".to_owned());
                st.last_query = Some(centraid_assist::state::LastQuery {
                    kind: "transaction".to_owned(),
                    filters: f,
                    aggregate: Some("min".to_owned()),
                    agg_field: Some("amount".to_owned()),
                });
                st.record_turn(
                    "what was the cheapest thing i bought this month?",
                    "₹310.00",
                );
                let spend_override = if is_train {
                    [
                        "what did i spend yesterday overall?",
                        "total spending yesterday please",
                        "how much went out on 2026-12-16?",
                    ]
                } else if is_val {
                    [
                        "give me yesterday's total expenses",
                        "sum of yesterday's spending",
                        "all outflows yesterday",
                    ]
                } else {
                    [
                        "how much did i pay yesterday in total?",
                        "yesterday's total spend",
                        "count yesterday's outflows",
                    ]
                };
                let avg_follow = if is_train {
                    "and what is the average of those?"
                } else if is_val {
                    "what's the mean of that set?"
                } else {
                    "average amount across those?"
                };
                let (txt, ir, with_merchant) = match cycle % 3 {
                    0 => (
                        spend_override[(cycle / 3) % spend_override.len()].to_owned(),
                        "calc(find(transaction, posted=@d1, flow=outflow), sum, amount)".to_owned(),
                        false,
                    ),
                    1 => (
                        format!("how much have i spent at {merchant}?"),
                        format!(
                            "calc(find(transaction, query=\"{}\", flow=outflow), sum, amount)",
                            escape_ir_str(merchant)
                        ),
                        true,
                    ),
                    _ => (
                        avg_follow.to_owned(),
                        "calc(@s1, avg, amount)".to_owned(),
                        false,
                    ),
                };
                let mut ex = RawExample::simple(Slice::S12, txt, ir);
                if with_merchant {
                    ex.ceix_hits
                        .push(hit(&format!("v13-tx-{i}"), "transaction", merchant, true));
                }
                ex.thread_id = Some(tid);
                ex.turn_index = Some(2);
                ex.state = st;
                out.push(ex);
            }
            // 3: Bare "at <hour>" + word-form duration -> event.propose with starts=@d1, duration_min=@n1
            3 => {
                out.push(RawExample::simple(
                    Slice::S1,
                    format!("put {event} on {wd} {hr} {dur}"),
                    format!(
                        "do(event.propose(title=\"{}\", starts=@d1, duration_min=@n1))",
                        escape_ir_str(event)
                    ),
                ));
            }
            // 4: "last night" -> sleep_min / steps (split-disjoint phrasing)
            _ => {
                let (sleep_ask, steps_ask) = if is_train {
                    (
                        "how long did i sleep last night?",
                        "how many steps did i take last night?",
                    )
                } else if is_val {
                    (
                        "what was my sleep duration last night?",
                        "step count from last night?",
                    )
                } else {
                    (
                        "check my sleep for last night",
                        "steps recorded last night?",
                    )
                };
                let (txt, ir) = if cycle % 2 == 0 {
                    (
                        sleep_ask.to_owned(),
                        "find(daily_figure, metric=sleep_min, day=@d1)".to_owned(),
                    )
                } else {
                    (
                        steps_ask.to_owned(),
                        "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                    )
                };
                out.push(RawExample::simple(Slice::S1, txt, ir));
            }
        }
    }
}

fn build_v14_general_distributions(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let is_train = pool.split_tag == "tr";
    let is_val = pool.split_tag == "va";

    let weather_items = if is_train {
        &[
            "an umbrella",
            "a raincoat",
            "sunglasses",
            "a sweater",
            "boots",
            "a scarf",
        ][..]
    } else if is_val {
        &["a hat", "gloves", "a coat"][..]
    } else {
        &["a jacket", "a poncho", "sunscreen"][..]
    };
    let check_days = if is_train {
        &["tomorrow", "friday", "tonight", "today"][..]
    } else if is_val {
        &["saturday", "sunday"][..]
    } else {
        &["monday", "tuesday"][..]
    };
    let task_items = if is_train {
        &["umbrella", "raincoat", "sunglasses", "sweater"][..]
    } else if is_val {
        &["hat", "gloves"][..]
    } else {
        &["jacket", "poncho"][..]
    };
    let rel_weeks = if is_train {
        &["this week", "last week"][..]
    } else if is_val {
        &["past week", "this week"][..]
    } else {
        &["last 7 days", "last week"][..]
    };
    let part_days = if is_train {
        &["tomorrow morning", "saturday morning", "friday afternoon"][..]
    } else if is_val {
        &["tomorrow afternoon", "sunday morning"][..]
    } else {
        &["tomorrow evening", "monday morning"][..]
    };

    for i in 0..count {
        let family = i % 7;
        let cycle = i / 7;
        let note = pool.notes[i % pool.notes.len()];
        let doc = pool.docs[i % pool.docs.len()];
        let merchant = pool.merchants[i % pool.merchants.len()];
        let category = pool.categories[i % pool.categories.len()];
        let folder = pool.folders[i % pool.folders.len()];
        let w_item = weather_items[cycle % weather_items.len()];
        let t_item = task_items[cycle % task_items.len()];
        let w_day = check_days[cycle % check_days.len()];
        let win = rel_weeks[cycle % rel_weeks.len()];
        let p_day = part_days[cycle % part_days.len()];
        let d_a = pool.dates[cycle % pool.dates.len()];
        let d_b = pool.dates[(cycle + 1) % pool.dates.len()];

        match family {
            // 0 (#45): Question about world/advice -> chat(), contrasted with explicit task command
            0 => {
                if cycle % 2 == 0 {
                    let txt = if is_train {
                        match (cycle / 2) % 4 {
                            0 => format!("do i need {w_item} {w_day}?"),
                            1 => format!("should i carry {w_item} {w_day}?"),
                            2 => format!("will it rain {w_day}?"),
                            _ => format!("how cold will it be on {w_day}?"),
                        }
                    } else if is_val {
                        if (cycle / 2).is_multiple_of(2) {
                            format!("am i going to need {w_item} on {w_day}?")
                        } else {
                            format!("is it going to rain on {w_day}?")
                        }
                    } else if (cycle / 2).is_multiple_of(2) {
                        format!("might i need {w_item} {w_day}?")
                    } else {
                        format!("what is the weather like on {w_day}?")
                    };
                    let mut ex = RawExample::simple(Slice::S2, txt, "chat()".to_owned());
                    if cycle % 4 == 0 {
                        ex.ceix_hits
                            .push(hit(&format!("v14-wdoc-{i}"), "document", doc, false));
                    }
                    out.push(ex);
                } else {
                    let txt = if is_train {
                        format!("remind me to pack {t_item} {w_day}")
                    } else if is_val {
                        format!("add bring {t_item} to my tasks for {w_day}")
                    } else {
                        format!("set a reminder to carry {t_item} on {w_day}")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        format!("do(task.add(title=\"bring {t_item}\", due=@d1))"),
                    ));
                }
            }
            // 1 (#10): Two-day comparison on daily_figure using day=[@d1,@d2]
            1 => {
                let (d1_txt, d2_txt) = if cycle.is_multiple_of(2) && is_train {
                    ("today", "yesterday")
                } else {
                    (d_a, d_b)
                };
                if d1_txt == d2_txt {
                    continue;
                }
                let (txt, metric) = match cycle % 3 {
                    0 => {
                        let q = if is_train {
                            format!("did i get more steps in {d1_txt} or {d2_txt}?")
                        } else if is_val {
                            format!("compare my step counts on {d1_txt} and {d2_txt}")
                        } else {
                            format!("more steps on {d1_txt} vs {d2_txt}?")
                        };
                        (q, "steps")
                    }
                    1 => {
                        let q = if is_train {
                            format!("did i sleep longer on {d1_txt} or {d2_txt}?")
                        } else if is_val {
                            format!("compare sleep between {d1_txt} and {d2_txt}")
                        } else {
                            format!("more sleep on {d1_txt} or {d2_txt}?")
                        };
                        (q, "sleep_min")
                    }
                    _ => {
                        let q = if is_train {
                            format!("did i work out more {d1_txt} or {d2_txt}?")
                        } else if is_val {
                            format!("compare exercise minutes on {d1_txt} and {d2_txt}")
                        } else {
                            format!("higher workout minutes on {d1_txt} vs {d2_txt}?")
                        };
                        (q, "exercise_min")
                    }
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt,
                    format!("find(daily_figure, metric={metric}, day=[@d1,@d2])"),
                ));
            }
            // 2 (#32): sum vs count on daily_figure
            2 => {
                if cycle % 3 == 2 {
                    let txt = if is_train {
                        format!("how many days did i log steps {win}?")
                    } else if is_val {
                        format!("count the days with recorded steps {win}")
                    } else {
                        format!("number of days with step logs in {win}?")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        "calc(find(daily_figure, metric=steps, day=@d1), count)".to_owned(),
                    ));
                } else {
                    let (metric, txt) = if cycle.is_multiple_of(2) {
                        let q = if is_train {
                            format!("how many steps have i taken {win} in total?")
                        } else if is_val {
                            format!("what are my combined steps for {win}?")
                        } else {
                            format!("overall step total over {win}?")
                        };
                        ("steps", q)
                    } else {
                        let q = if is_train {
                            format!("total exercise minutes logged {win}?")
                        } else if is_val {
                            format!("add up my workout minutes for {win}")
                        } else {
                            format!("combined active minutes during {win}?")
                        };
                        ("exercise_min", q)
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        format!("calc(find(daily_figure, metric={metric}, day=@d1), sum, value)"),
                    ));
                }
            }
            // 3 (#37): First/soonest open task without inventing query="due_before"
            3 => {
                let txt = if is_train {
                    match cycle % 3 {
                        0 => "which reminder is due first?",
                        1 => "what open task is coming up soonest?",
                        _ => "show my earliest due reminder",
                    }
                } else if is_val {
                    if cycle.is_multiple_of(2) {
                        "what is my next due task?"
                    } else {
                        "which task is due earliest?"
                    }
                } else if cycle.is_multiple_of(2) {
                    "which reminder has the soonest deadline?"
                } else {
                    "next open task on my list?"
                };
                out.push(RawExample::simple(
                    Slice::S1,
                    txt.to_owned(),
                    "find(task, status=open)".to_owned(),
                ));
            }
            // 4 (#7): Merchant spending with query= vs real category=
            4 => {
                if cycle % 3 == 2 {
                    let txt = if is_train {
                        format!("how much have i spent on {category} this month?")
                    } else if is_val {
                        format!("total {category} expenses this month?")
                    } else {
                        format!("what did i spend in {category} this month?")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        format!(
                            "calc(find(transaction, category=\"{}\", posted=@d1, flow=outflow), sum, amount)",
                            escape_ir_str(category)
                        ),
                    ));
                } else {
                    let txt = if is_train {
                        format!("how much have i spent on {merchant} this month?")
                    } else if is_val {
                        format!("total spending at {merchant} this month?")
                    } else {
                        format!("how much went to {merchant} this month?")
                    };
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        txt,
                        format!(
                            "calc(find(transaction, query=\"{}\", posted=@d1, flow=outflow), sum, amount)",
                            escape_ir_str(merchant)
                        ),
                    );
                    if cycle.is_multiple_of(2) {
                        ex.ceix_hits.push(hit(
                            &format!("v14-tx-{i}"),
                            "transaction",
                            merchant,
                            true,
                        ));
                    }
                    out.push(ex);
                }
            }
            // 5 (#5/#6): Checklist note "still left"/"unchecked" vs tasks
            5 => {
                if cycle % 3 == 2 {
                    let txt = if is_train {
                        "which tasks are still open?"
                    } else if is_val {
                        "what reminders do i still need to finish?"
                    } else {
                        "show all remaining open tasks"
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt.to_owned(),
                        "find(task, status=open)".to_owned(),
                    ));
                } else {
                    let txt = if is_train {
                        match cycle % 2 {
                            0 => format!("what do i still need from {note}?"),
                            _ => format!("which items on the {note} note are unchecked?"),
                        }
                    } else if is_val {
                        format!("what is still left on {note}?")
                    } else {
                        format!("show unchecked items in my {note} note")
                    };
                    let mut ex =
                        RawExample::simple(Slice::S1, txt, "find(note, id=@e1)".to_owned());
                    ex.ceix_hits
                        .push(hit(&format!("v14-nt-{i}"), "note", note, true));
                    ex.ceix_hits
                        .push(hit(&format!("v14-dc-{i}"), "document", doc, false));
                    out.push(ex);
                }
            }
            // 6 (#13/#22/#36/#41): Weekend / past-week / part-of-day windows & folder/doc
            _ => match cycle % 4 {
                0 => {
                    let txt = if is_train {
                        "what's due this weekend?"
                    } else if is_val {
                        "anything due over this weekend?"
                    } else {
                        "show reminders due this weekend"
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt.to_owned(),
                        "find(task, status=open, due=@d1)".to_owned(),
                    ));
                }
                1 => {
                    let txt = if is_train {
                        format!("which day did i walk the most over the {win}?")
                    } else if is_val {
                        format!("highest step day during {win}?")
                    } else {
                        format!("busiest walking day in the {win}?")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                    ));
                }
                2 => {
                    let txt = if is_train {
                        format!("am i busy {p_day}?")
                    } else if is_val {
                        format!("anything scheduled for {p_day}?")
                    } else {
                        format!("what is on my calendar {p_day}?")
                    };
                    out.push(RawExample::simple(
                        Slice::S1,
                        txt,
                        "find(event, start=@d1)".to_owned(),
                    ));
                }
                _ => {
                    let txt = if is_train {
                        format!("do i have anything about {folder} saved?")
                    } else if is_val {
                        format!("any documents saved under {folder}?")
                    } else {
                        format!("find saved files related to {folder}")
                    };
                    let mut ex = RawExample::simple(
                        Slice::S1,
                        txt,
                        format!("find(document, query=\"{}\")", escape_ir_str(folder)),
                    );
                    ex.ceix_hits
                        .push(hit(&format!("v14-fl-{i}"), "folder", folder, true));
                    out.push(ex);
                }
            },
        }
    }
}

fn req_field(name: &str, field_type: FieldType) -> FieldCard {
    FieldCard {
        name: name.to_owned(),
        field_type,
        required: true,
        cue: None,
    }
}

fn resolve_planned_slots(
    planned: &[(&FieldCard, PlannedField)],
    grounded: &GroundedTurn,
) -> Vec<String> {
    let mut slot_strs = Vec::new();
    let mut used_numeric = BTreeSet::new();
    for (field, plan) in planned {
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
    slot_strs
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

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn pick_date(pool: &SplitPool, idx: usize) -> &str {
    if idx.is_multiple_of(3) {
        pick(pool.dates, idx / 3)
    } else {
        pick(pool.natural_dates, idx)
    }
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
            "reminders" => capitalize_first(pick(pool.tasks, v)),
            "calendar" => pick(pool.events, v).to_owned(),
            "notes" => pick(pool.notes, v).to_owned(),
            "docs" => pick(pool.docs, v).to_owned(),
            "people" => pick(pool.people_a, v).to_owned(),
            "money" => pick(pool.accounts, v).to_owned(),
            "health" => pick(pool.workouts, v).to_owned(),
            _ => pick(pool.folders, v).to_owned(),
        },
        "payee" | "merchant" | "vendor" => pick(pool.merchants, v).to_owned(),
        "place" | "location" | "city" | "arrived_label" => pick(pool.places, v).to_owned(),
        "tag" | "tag_name" => pick(pool.tags, v).to_owned(),
        "currency" => ["USD", "EUR", "GBP", "CAD"][v % 4].to_owned(),
        "account_type" | "type" | "kind" if app == "money" => {
            ["checking", "savings", "credit", "brokerage"][v % 4].to_owned()
        }
        "type" | "kind" => ["personal", "work", "home", "general"][v % 4].to_owned(),
        "color" => ["amber", "sage", "cobalt", "coral"][v % 4].to_owned(),
        "role" => pick(pool.roles, v).to_owned(),
        "rule" => [
            "FREQ=DAILY",
            "FREQ=WEEKLY;BYDAY=MO",
            "FREQ=MONTHLY",
            "FREQ=WEEKLY;BYDAY=TU,TH",
        ][v % 4]
            .to_owned(),
        "nickname" => pick(pool.nicknames, v).to_owned(),
        "met" => format!("in {}", pick(pool.places, v)),
        "external_ref" | "ref" | "code" => pick(pool.refs, v).to_owned(),
        "url" | "conference_url" => format!("https://example.org/{}", pick(pool.refs, v)),
        "zone" => ["America/Los_Angeles", "America/New_York", "Europe/London"][v % 3].to_owned(),
        _ => pick(pool.note_snippets, v).to_owned(),
    }
}

fn natural_money_phrase(field_name: &str, amt: &str, salt: usize) -> String {
    match field_name {
        "opening_minor" => format!("with starting {amt}"),
        "amount_minor" => ["for", "of", "costing"][salt % 3].to_owned() + " " + amt,
        _ => format!("for {amt}"),
    }
}

fn natural_date_phrase(field_name: &str, dt: &str, salt: usize) -> String {
    match field_name {
        "due" => format!("{} {dt}", ["due", "by", "for"][salt % 3]),
        "due_before" | "start_before" | "created_before" | "date_before" => format!("before {dt}"),
        "due_after" | "start_after" | "created_after" | "date_after" => format!("after {dt}"),
        "starts" | "start" => format!("starting {dt}"),
        "ends" | "end" => format!("until {dt}"),
        _ => format!("on {dt}"),
    }
}

fn natural_number_phrase(field_name: &str, num: &str) -> String {
    match field_name {
        "duration_min" | "duration" => format!("for {num} minutes"),
        "priority" => format!("priority {num}"),
        "cadence_days" | "cadence" => format!("every {num} days"),
        "offset_min" => format!("{num} minutes before"),
        _ => num.to_owned(),
    }
}

fn natural_bool_phrase(field_name: &str, val: bool) -> String {
    match (field_name, val) {
        ("starred", true) => "starred".to_owned(),
        ("starred", false) => "not starred".to_owned(),
        ("archived", true) => "archived".to_owned(),
        ("archived", false) => "not archived".to_owned(),
        ("enabled" | "active", true) => "active".to_owned(),
        ("enabled" | "active", false) => "paused".to_owned(),
        (_, true) => "turned on".to_owned(),
        (_, false) => "turned off".to_owned(),
    }
}

fn natural_entity_phrase(field_name: &str, title: &str, salt: usize) -> String {
    match field_name {
        "id" | "entity_id" => title.to_owned(),
        "account_id" => format!(
            "{} {title}",
            if salt.is_multiple_of(2) { "in" } else { "on" }
        ),
        "person_id" | "people" => format!("with {title}"),
        "category_id" => format!("under {title}"),
        _ => format!("for {title}"),
    }
}

fn natural_text_phrase(field_name: &str, txt: &str, salt: usize) -> String {
    match field_name {
        "title" | "name" | "label" | "summary" | "subject" => {
            ["", "called ", "named "][salt % 3].to_owned() + txt
        }
        "body" | "note" | "notes" | "memo" | "description" | "content" | "text" => {
            format!(
                "{} {txt}",
                if salt.is_multiple_of(2) {
                    "saying"
                } else {
                    "noting"
                }
            )
        }
        "rule" => format!("repeat {txt}"),
        _ => format!("with {txt}"),
    }
}

fn sample_entity_title(
    pool: &SplitPool,
    owner: &str,
    field_name: &str,
    app: &str,
    idx: usize,
) -> (String, String) {
    let kind = match field_name {
        "account_id" => "account",
        "category_id" => "category",
        "person_id" | "guests" | "people" | "related_id" => "person",
        "place_id" => "place",
        "note_id" => "note",
        "photo_id" => "photo",
        "notebook_id" => "notebook",
        "folder_id" => "folder",
        "list_id" => "list",
        "calendar_id" => "calendar",
        _ => match (owner, field_name) {
            ("task.add", "parent_id") | ("task.reopen", "next_id") => "task",
            ("category.add", "parent_id") => "category",
            ("transaction.link_transfer", "other_id") => "transaction",
            ("person.merge", "from" | "into") => "person",
            ("place.merge", "from" | "into") => "place",
            ("workout.log" | "workout.edit", "with") => "person",
            (_, "id") => {
                let head = owner.split('.').next().unwrap_or(owner);
                if matches!(
                    head,
                    "task"
                        | "event"
                        | "note"
                        | "document"
                        | "person"
                        | "place"
                        | "photo"
                        | "album"
                        | "account"
                        | "transaction"
                        | "category"
                        | "rule"
                        | "workout"
                        | "notebook"
                        | "folder"
                        | "list"
                ) {
                    head
                } else if app == "people" {
                    "person"
                } else if app == "money" {
                    "account"
                } else if app == "calendar" {
                    "event"
                } else if app == "reminders" {
                    "task"
                } else if app == "notes" {
                    "note"
                } else if app == "docs" {
                    "document"
                } else if app == "health" {
                    "workout"
                } else {
                    "folder"
                }
            }
            _ => {
                if field_name.contains("person") || field_name.contains("people") || app == "people"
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
                }
            }
        },
    };
    let title = match kind {
        "person" => pick(
            if idx.is_multiple_of(2) {
                pool.people_a
            } else {
                pool.people_b
            },
            idx / 2,
        )
        .to_owned(),
        "account" => pick(pool.accounts, idx).to_owned(),
        "category" => pick(pool.categories, idx).to_owned(),
        "transaction" => pick(pool.merchants, idx).to_owned(),
        "place" => pick(pool.places, idx).to_owned(),
        "event" => pick(pool.events, idx).to_owned(),
        "task" => capitalize_first(pick(pool.tasks, idx)),
        "note" => pick(pool.notes, idx).to_owned(),
        "document" => pick(pool.docs, idx).to_owned(),
        "workout" => pick(pool.workouts, idx).to_owned(),
        _ => pick(pool.folders, idx).to_owned(),
    };
    (kind.to_owned(), title)
}

fn question_lead(pool: &SplitPool, salt: usize) -> &'static str {
    match pool.split_tag {
        "tr" => pick(
            &["Hey,", "Quick question:", "So", "By the way,", "Tell me,"],
            salt,
        ),
        "va" => pick(
            &["Excuse me,", "Quick check:", "Real quick,", "Seriously,"],
            salt,
        ),
        _ => pick(&["Hold on,", "Just wondering,", "Quickly,"], salt),
    }
}

fn polite_ask_lead(pool: &SplitPool, salt: usize) -> &'static str {
    match pool.split_tag {
        "tr" => pick(&["Please", "Can you", "Could you", "Hey, please"], salt),
        "va" => pick(&["Kindly", "Would you", "Can you please"], salt),
        _ => pick(
            &["Any chance you can", "Please help me", "Could you please"],
            salt,
        ),
    }
}

fn inject_distractor_entities(pool: &SplitPool, ex: &mut RawExample, idx: usize) {
    if !ex.ceix_hits.is_empty()
        || !ex.state.salience_ring.is_empty()
        || ex.image_card.is_some()
        || ex.target_ir.contains("@e")
        || ex.target_ir.contains("@?")
    {
        return;
    }
    let inject = (ex.slice == Slice::S2 && idx % 20 < 13) || (ex.slice != Slice::S2 && idx % 5 < 2);
    if !inject {
        return;
    }
    let user_lower = ex.user_text.to_ascii_lowercase();
    let target_lower = ex.target_ir.to_ascii_lowercase();
    let user_words: BTreeSet<&str> = user_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 2)
        .collect();
    let kinds = ["note", "task", "document", "person", "event"];
    let target_count = 2 + (idx % 2);
    let mut seen = BTreeSet::new();
    for attempt in 0..(target_count * 4) {
        if ex.ceix_hits.len() >= target_count {
            break;
        }
        let kind = kinds[(idx + attempt) % kinds.len()];
        let off = idx * 7 + attempt * 13;
        let title = match kind {
            "note" => pick(pool.notes, off).to_owned(),
            "task" => capitalize_first(pick(pool.tasks, off)),
            "document" => pick(pool.docs, off).to_owned(),
            "person" => pick(pool.people_b, off).to_owned(),
            _ => pick(pool.events, off).to_owned(),
        };
        let title_lower = title.to_ascii_lowercase();
        let first_word = title_lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .find(|w| w.len() >= 2)
            .unwrap_or("");
        if user_lower.contains(&title_lower)
            || target_lower.contains(&title_lower)
            || (!first_word.is_empty() && user_words.contains(first_word))
            || !seen.insert(title_lower)
        {
            continue;
        }
        ex.ceix_hits.push(hit(
            &format!("dist-{}-{idx}-{attempt}", pool.split_tag),
            kind,
            &title,
            false,
        ));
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
