use std::collections::{BTreeMap, BTreeSet};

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
use crate::vision::{CardKind, inject_ocr_noise, render_synthetic_card_png_bytes};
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
    master_seed: u64,
) -> Result<Vec<DatasetRecord>, String> {
    generate_split_scaled(split, base_catalog, master_seed, false)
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
        n_day1_tc,
        n_day1_nd,
        n_day1_money,
        n_day1_ph,
        n_contrast,
    ) = if smoke {
        (
            1usize, 1usize, 4usize, 2, 6, 6, 5, 6, 10, 2, 5, 2, 5, 16, 12, 14, 12, 12,
        )
    } else {
        match split {
            Split::Train => (
                24usize, 24usize, 420usize, 540usize, 180usize, 160usize, 140usize, 200usize,
                150usize, 80usize, 640usize, 150usize, 150usize, 640usize, 420usize, 560usize,
                360usize, 480usize,
            ),
            Split::Val => (
                3, 3, 56, 60, 24, 24, 20, 30, 28, 16, 80, 36, 25, 80, 54, 70, 48, 60,
            ),
            Split::Test => (
                3, 3, 56, 60, 24, 24, 20, 30, 28, 16, 80, 36, 25, 80, 54, 70, 48, 60,
            ),
        }
    };

    build_full_catalog_actions(pool, base_catalog, &grounder, per_action, &mut raw_examples);
    build_full_catalog_reads(pool, base_catalog, &grounder, per_read, &mut raw_examples);
    build_day1_tasks_calendar(pool, base_catalog, &grounder, n_day1_tc, &mut raw_examples);
    build_day1_notes_docs(pool, base_catalog, &grounder, n_day1_nd, &mut raw_examples);
    build_day1_money(
        pool,
        base_catalog,
        &grounder,
        n_day1_money,
        &mut raw_examples,
    );
    build_day1_people_health(pool, base_catalog, &grounder, n_day1_ph, &mut raw_examples);
    build_hard_contrastives(pool, base_catalog, &grounder, n_contrast, &mut raw_examples);
    build_composable_s12(pool, base_catalog, &grounder, n_comp, &mut raw_examples);
    build_s2_chat_near_miss(pool, n_chat, &mut raw_examples);
    build_s3_ambiguous_contrastive(pool, n_ambig, &mut raw_examples);
    build_s4_proposal_edits(pool, n_prop, &mut raw_examples);
    build_s5_locker_zero_leak(pool, base_catalog, &grounder, n_locker, &mut raw_examples);
    build_s6_multistep_chains(pool, base_catalog, &grounder, n_chain, &mut raw_examples);
    build_s8_product_guides(pool, base_catalog, n_guide, &mut raw_examples);
    build_s9_unseen_zeroshot(pool, base_catalog, n_zero, &mut raw_examples);
    build_s10_vision_ocr(
        pool,
        base_catalog,
        &grounder,
        n_vision,
        &mut rng,
        &mut raw_examples,
    );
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
        for op in target_catalog_ids(&target_ir).into_iter().rev() {
            if pre_budget_ops.iter().any(|c| c == &op)
                && !grounded.candidate_ops.iter().any(|c| c == &op)
            {
                grounded.candidate_ops.pop();
                grounded.candidate_ops.insert(0, op);
            }
        }

        let parsed = parse_ir(&target_ir)
            .map_err(|e| format!("generated invalid IR for {id}: {target_ir} ({e})"))?;
        AstGuard::check(&parsed.ir)
            .map_err(|e| format!("generated IR failed AstGuard for {id}: {target_ir} ({e})"))?;
        AstGuard::check_provenance(&parsed.ir, &grounded, &ex.state).map_err(|e| {
            format!(
                "generated IR failed provenance for {id}: {target_ir} ({e}); text={:?}; values={:?}; entities={:?}",
                ex.user_text, grounded.values, grounded.entities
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
                "compiled GBNF rejected {id}: text={:?}, target={target_ir:?}, candidates={:?}, values={:?}, entities={:?}",
                ex.user_text, grounded.candidate_ops, grounded.values, grounded.entities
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

fn single_do_op(target_ir: &str) -> Option<&str> {
    let inner = target_ir.strip_prefix("do(")?.strip_suffix(')')?;
    let paren = inner.find('(')?;
    let op = inner[..paren].trim();
    if op.is_empty() || inner.contains("), ") {
        return None;
    }
    Some(op)
}

fn target_catalog_ids(target_ir: &str) -> Vec<String> {
    let Ok(parsed) = parse_ir(target_ir) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    match parsed.ir {
        centraid_assist::ir::IntentIr::Do(calls) => {
            for call in calls {
                ids.push(call.op);
                for val in call.slots.values() {
                    if let SlotValue::Find(q) = val {
                        ids.push(q.kind.clone());
                    }
                }
            }
        }
        centraid_assist::ir::IntentIr::Find(q) => ids.push(q.kind),
        centraid_assist::ir::IntentIr::Calc(c) => {
            if let centraid_assist::ir::CalcSource::Find(q) = c.source {
                ids.push(q.kind);
            }
        }
        centraid_assist::ir::IntentIr::Chat(c) => {
            if let Some(centraid_assist::ir::ChatSource::Find(q)) = c.source {
                ids.push(q.kind);
            }
        }
        centraid_assist::ir::IntentIr::Open(o) => ids.push(o.id),
        _ => {}
    }
    ids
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
        "nickname" => pick(pool.nicknames, v).to_owned(),
        "met" => format!("in {}", pick(pool.places, v)),
        "external_ref" | "ref" | "code" => pick(pool.refs, v).to_owned(),
        "url" | "conference_url" => format!("https://example.org/{}", pick(pool.refs, v)),
        "zone" => ["America/Los_Angeles", "America/New_York", "Europe/London"][v % 3].to_owned(),
        "body" | "note" | "notes" | "memo" | "description" | "content" | "text" => {
            pick(pool.note_snippets, v).to_owned()
        }
        _ => pick(pool.note_snippets, v).to_owned(),
    }
}

fn natural_money_phrase(field_name: &str, amt: &str, salt: usize) -> String {
    match field_name {
        "opening_minor" => match salt % 3 {
            0 => format!("with a starting balance of {amt}"),
            1 => format!("starting at {amt}"),
            _ => format!("with {amt} to start"),
        },
        "amount_minor" => match salt % 3 {
            0 => format!("for {amt}"),
            1 => format!("of {amt}"),
            _ => amt.to_owned(),
        },
        "limit_minor" | "budget_minor" => match salt % 2 {
            0 => format!("with a {amt} limit"),
            _ => format!("capped at {amt}"),
        },
        "target_minor" => format!("with a {amt} goal"),
        _ => format!("for {amt}"),
    }
}

fn natural_date_phrase(field_name: &str, dt: &str, salt: usize) -> String {
    match field_name {
        "due" => match salt % 3 {
            0 => format!("due {dt}"),
            1 => format!("by {dt}"),
            _ => format!("for {dt}"),
        },
        "due_before" | "start_before" | "created_before" | "date_before" => {
            format!("before {dt}")
        }
        "due_after" | "start_after" | "created_after" | "date_after" => format!("after {dt}"),
        "starts" | "start" => match salt % 2 {
            0 => format!("on {dt}"),
            _ => format!("starting {dt}"),
        },
        "ends" | "end" => format!("until {dt}"),
        "posted_on" | "date" | "occurred_on" | "created" | "updated" | "taken" | "completed" => {
            format!("on {dt}")
        }
        _ => format!("on {dt}"),
    }
}

fn natural_number_phrase(field_name: &str, num: &str) -> String {
    match field_name {
        "duration_min" | "duration" => format!("for {num} minutes"),
        "priority" => format!("priority {num}"),
        "cadence_days" | "cadence" => format!("every {num} days"),
        "day_of_month" => format!("on day {num}"),
        "offset_min" => format!("{num} minutes before"),
        "travel_min" => format!("with {num} min travel"),
        _ => num.to_owned(),
    }
}

fn natural_bool_phrase(field_name: &str, val: bool) -> String {
    match field_name {
        "starred" => {
            if val {
                "starred".to_owned()
            } else {
                "not starred".to_owned()
            }
        }
        "pinned" => {
            if val {
                "pinned".to_owned()
            } else {
                "unpinned".to_owned()
            }
        }
        "archived" => {
            if val {
                "archived".to_owned()
            } else {
                "not archived".to_owned()
            }
        }
        "all_day" => {
            if val {
                "all day".to_owned()
            } else {
                "timed".to_owned()
            }
        }
        "busy" => {
            if val {
                "marked busy".to_owned()
            } else {
                "marked free".to_owned()
            }
        }
        "active" | "enabled" => {
            if val {
                "active".to_owned()
            } else {
                "paused".to_owned()
            }
        }
        _ => {
            if val {
                "turned on".to_owned()
            } else {
                "turned off".to_owned()
            }
        }
    }
}

fn natural_entity_phrase(field_name: &str, title: &str, salt: usize) -> String {
    match field_name {
        "id" | "entity_id" => title.to_owned(),
        "account_id" => match salt % 2 {
            0 => format!("in {title}"),
            _ => format!("on {title}"),
        },
        "from_account_id" => format!("from {title}"),
        "to_account_id" => format!("to {title}"),
        "person_id" | "people" => format!("with {title}"),
        "folder_id" | "list_id" | "notebook_id" | "album_id" | "parent" | "parent_id" => {
            format!("in {title}")
        }
        "category_id" => format!("under {title}"),
        _ => format!("for {title}"),
    }
}

fn natural_text_phrase(field_name: &str, txt: &str, salt: usize) -> String {
    match field_name {
        "title" | "name" | "label" | "summary" | "subject" => match salt % 3 {
            0 => txt.to_owned(),
            1 => format!("called {txt}"),
            _ => format!("named {txt}"),
        },
        "payee" | "merchant" | "vendor" => format!("at {txt}"),
        "body" | "note" | "notes" | "memo" | "description" | "content" | "text" => match salt % 2 {
            0 => format!("saying {txt}"),
            _ => format!("noting {txt}"),
        },
        "currency" => format!("in {txt}"),
        "tag" | "tag_name" => format!("tagged {txt}"),
        "place" | "location" | "city" => format!("in {txt}"),
        "external_ref" | "ref" | "code" => format!("with reference {txt}"),
        "arrived_label" => format!("from {txt}"),
        "role" => format!("as {txt}"),
        "nickname" => format!("nicknamed {txt}"),
        "color" => format!("in {txt}"),
        "account_type" | "type" => format!("as {txt}"),
        _ => txt.to_owned(),
    }
}

fn natural_action_stem(card: &ActionCard) -> String {
    let gloss_clean = if let Some((head, rest)) = card.gloss.split_once('(') {
        let tail = rest.split_once(')').map_or("", |(_, t)| t);
        format!("{} {}", head.trim(), tail.trim()).trim().to_owned()
    } else {
        card.gloss.clone()
    };
    let gloss_lower = gloss_clean.to_ascii_lowercase();
    let noun = card.op.split('.').next().unwrap_or("");
    let noun_clean = match noun {
        "txn" => "transaction",
        "doc" => "document",
        other => other,
    }
    .replace('_', " ");
    if !noun_clean.is_empty() && !gloss_lower.contains(&noun_clean) {
        format!("{gloss_clean} {noun_clean}")
    } else {
        gloss_clean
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
        )
        .to_owned(),
        "account" => pick(pool.accounts, idx).to_owned(),
        "event" => pick(pool.events, idx).to_owned(),
        "task" => capitalize_first(pick(pool.tasks, idx)),
        "note" => pick(pool.notes, idx).to_owned(),
        "document" => pick(pool.docs, idx).to_owned(),
        "workout" => pick(pool.workouts, idx).to_owned(),
        _ => pick(pool.folders, idx).to_owned(),
    };
    (kind.to_owned(), title)
}

fn build_full_catalog_actions(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    per_action: usize,
    out: &mut Vec<RawExample>,
) {
    const TERSES: &[&str] = &["pls", "quick", "plz", "can u"];

    for (card_idx, card) in catalog.actions.iter().enumerate() {
        let mut emitted_for_card = 0usize;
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
                        let b = (salt + f_idx) % 2 == 0;
                        phrase_parts.push(natural_bool_phrase(&field.name, b));
                        planned_fields.push((field, PlannedField::Bool(b)));
                    }
                    FieldType::Enum(values) => {
                        if !values.is_empty() {
                            let op_qual = card.op.split('/').nth(1);
                            let chosen = op_qual
                                .and_then(|q| values.iter().find(|v| v.as_str() == q))
                                .unwrap_or(&values[(salt + f_idx) % values.len()]);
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
            let stem = natural_action_stem(card);
            let city_ctx = pick(pool.places, salt + 3);
            let user_text = if card.op == "transaction.add" && !is_partial {
                let verb = ["I spent", "Blew", "Paid", "Dropped"][salt % 4];
                let joined = phrase_parts.join(" ");
                format!("{verb} {joined}")
            } else if phrase_parts.is_empty() {
                format!("{lead} {stem} for {city_ctx}")
            } else {
                format!("{lead} {stem} {}", phrase_parts.join(", "))
            };

            let mut grounded = grounder.ground_with_catalog(
                &user_text,
                &[],
                &state,
                catalog,
                &ceix_hits,
                None,
                FIXED_TZ,
                Some(FIXED_NOW_ISO),
            );

            // Guarantee full 138/138 catalog coverage even when a rare action's gloss is terse.
            let mut final_user_text = user_text;
            if !grounded.candidate_ops.iter().any(|c| c == &card.op) {
                let alt_phrase = card.op.replace(['.', '_', '/'], " ");
                final_user_text = if phrase_parts.is_empty() {
                    format!("{lead} {alt_phrase} in {city_ctx}")
                } else {
                    format!("{lead} {alt_phrase} {}", phrase_parts.join(", "))
                };
                grounded = grounder.ground_with_catalog(
                    &final_user_text,
                    &[],
                    &state,
                    catalog,
                    &ceix_hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded.candidate_ops.iter().any(|c| c == &card.op) {
                    if emitted_for_card > 0 {
                        continue;
                    }
                    grounded.candidate_ops.retain(|c| c != &card.op);
                    grounded.candidate_ops.insert(0, card.op.clone());
                    grounded.candidate_ops.truncate(8);
                }
            }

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
            emitted_for_card += 1;

            out.push(RawExample {
                slice,
                pair: None,
                thread_id: None,
                turn_index: None,
                user_text: final_user_text,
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
        "Find",
        "Show me",
        "List",
        "Search my",
        "Look up",
        "Pull up",
        "Check my",
        "What are my",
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

            let filter_budget = 1 + (v % 2);
            let mut taken = 0usize;
            for (f_idx, field) in card.fields.iter().enumerate() {
                if taken >= filter_budget {
                    break;
                }
                if field.name == "within" || field.name == "exclude" {
                    continue;
                }
                if field.name == "tag" && v % 5 != 4 {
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
                        let b = (salt + f_idx) % 2 == 0;
                        phrase_parts.push(natural_bool_phrase(&field.name, b));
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
            let lead_ctx = pick(pool.leadins, salt);
            let user_text = if phrase_parts.is_empty() {
                format!("{lead_ctx} show all {kind_words} entries")
            } else {
                format!("{verb} {kind_words} entries {}", phrase_parts.join(", "))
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

fn build_day1_tasks_calendar(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    for i in 0..count {
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let event = pick(pool.events, i);
        let dt = pick(pool.natural_dates, i);
        let tag = pick(pool.tags, i);
        let lead = pick(pool.leadins, i);

        match i % 8 {
            0 => {
                let phrase_idx = (i / 8) % 7;
                let user_text = match phrase_idx {
                    0 => format!("dont let me forget to {task} {dt}"),
                    1 => format!("remind me to {task} {dt}"),
                    2 => format!("gotta {task} {dt}"),
                    3 => format!("put {task} on my to do list for {dt}"),
                    4 => format!("need to {task} {dt}"),
                    5 => format!("have to {task} {dt}"),
                    _ => format!("set a reminder to {task} {dt}"),
                };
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                    && grounded.candidate_ops.iter().any(|c| c == "task.add")
                {
                    out.push(RawExample {
                        slice: if matches!(phrase_idx, 0 | 2 | 4 | 5) {
                            Slice::S7
                        } else {
                            Slice::S1
                        },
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
                            "do(task.add(title=\"{}\", due=@d1))",
                            escape_ir_str(&task_title)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            1 => {
                // Underspecified writes: omit unstated due/starts so the Proposal Card asks.
                if (i / 8) % 2 == 0 {
                    let user_text = match (i / 16) % 3 {
                        0 => format!("add a task to {task}"),
                        1 => format!("dont let me forget to {task}"),
                        _ => format!("put {task} on my tasks"),
                    };
                    let state = SessionState {
                        scope_app: Some("reminders".to_owned()),
                        ..SessionState::default()
                    };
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
                            "do(task.add(title=\"{}\"))",
                            escape_ir_str(&task_title)
                        ),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                } else {
                    let user_text = match (i / 16) % 3 {
                        0 => format!("schedule {event}"),
                        1 => format!("book {event} on my calendar"),
                        _ => format!("add {event} to my calendar"),
                    };
                    let state = SessionState {
                        scope_app: Some("calendar".to_owned()),
                        ..SessionState::default()
                    };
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
                        target_ir: format!("do(event.propose(title=\"{}\"))", escape_ir_str(event)),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
            }
            2 => {
                // Clean calendar event scheduling targeting event.propose(title=..., starts=@d1).
                let user_text = match (i / 8) % 5 {
                    0 => format!("schedule {event} for {dt}"),
                    1 => format!("book {event} {dt}"),
                    2 => format!("put {event} on my calendar {dt}"),
                    3 => format!("add {event} to my calendar {dt}"),
                    _ => format!("set up {event} for {dt}"),
                };
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                    && grounded.candidate_ops.iter().any(|c| c == "event.propose")
                {
                    out.push(RawExample {
                        slice: Slice::S1,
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
                        pre_grounded: Some(grounded),
                    });
                }
            }
            3 => {
                // Casual bulk task reschedule targeting task.edit(id=find(task, status=open, ...), due=...).
                let variant = (i / 8) % 5;
                let user_text = match variant {
                    0 => format!("push my overdue {tag} stuff to {dt}"),
                    1 => format!("push all my overdue tasks to {dt}"),
                    2 => format!("reschedule all overdue tasks to {dt}"),
                    3 => format!("move my open {tag} tasks to {dt}"),
                    _ => format!("{lead} push my overdue {tag} tasks to {dt}"),
                };
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded.candidate_ops.iter().any(|c| c == "task.edit") {
                    grounded.candidate_ops.retain(|c| c != "task.edit");
                    grounded.candidate_ops.insert(0, "task.edit".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
                let dates: Vec<&str> = grounded
                    .values
                    .iter()
                    .filter(|v| v.kind == ValueKind::Date)
                    .map(|v| v.handle.as_str())
                    .collect();
                let maybe_target = if variant == 3 {
                    dates.first().map(|d1| {
                        format!(
                            "do(task.edit(id=find(task, status=open, tag=\"{}\"), due={d1}))",
                            escape_ir_str(tag)
                        )
                    })
                } else if dates.len() >= 2 {
                    if variant == 1 || variant == 2 {
                        Some(format!(
                            "do(task.edit(id=find(task, status=open, due_before={}), due={}))",
                            dates[0], dates[1]
                        ))
                    } else {
                        Some(format!(
                            "do(task.edit(id=find(task, status=open, due_before={}, tag=\"{}\"), due={}))",
                            dates[0],
                            escape_ir_str(tag),
                            dates[1]
                        ))
                    }
                } else {
                    None
                };
                if let Some(target_ir) = maybe_target {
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
                        target_ir,
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            4 => {
                // Single event reschedule -> event.edit(id=@e1, starts=@d1).
                let user_text = match (i / 8) % 4 {
                    0 => format!("bump {event} to {dt}"),
                    1 => format!("reschedule {event} to {dt}"),
                    2 => format!("move {event} to {dt}"),
                    _ => format!("push {event} to {dt}"),
                };
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                let hits = vec![hit(&format!("ev-mv-{i}"), "event", event, true)];
                let grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                    && grounded.candidate_ops.iter().any(|c| c == "event.edit")
                {
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: hits,
                        state,
                        catalog_override: None,
                        target_ir: "do(event.edit(id=@e1, starts=@d1))".to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            5 => {
                // Single task reschedule -> task.edit(id=@e1, due=@d1).
                let user_text = match (i / 8) % 4 {
                    0 => format!("move {task} to {dt}"),
                    1 => format!("bump {task} to {dt}"),
                    2 => format!("reschedule {task} to {dt}"),
                    _ => format!("push {task} to {dt}"),
                };
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let hits = vec![hit(&format!("tk-mv-{i}"), "task", &task_title, true)];
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded.candidate_ops.iter().any(|c| c == "task.edit") {
                    grounded.candidate_ops.retain(|c| c != "task.edit");
                    grounded.candidate_ops.insert(0, "task.edit".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: hits,
                        state,
                        catalog_override: None,
                        target_ir: "do(task.edit(id=@e1, due=@d1))".to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            6 => {
                // Task completions.
                let user_text = match (i / 8) % 4 {
                    0 => format!("check off {task}"),
                    1 => format!("mark {task} done"),
                    2 => format!("finished {task}"),
                    _ => format!("done with {task}"),
                };
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let hits = vec![hit(&format!("tk-done-{i}"), "task", &task_title, true)];
                out.push(RawExample {
                    slice: Slice::S1,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: hits,
                    state,
                    catalog_override: None,
                    target_ir: "do(task.complete(id=@e1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            _ => {
                // Agenda & free-time reads: >=80% clean (no tag=), plus overdue & completed-on-date reads.
                let with_tag = (i / 8) % 5 == 4;
                if (i / 8) % 2 == 0 {
                    let (user_text, target_ir) = match (i / 16) % 4 {
                        0 => {
                            if (i / 64) % 2 == 0 {
                                (
                                    format!("show my overdue {tag} tasks"),
                                    format!(
                                        "find(task, status=open, due_before=@d1, tag=\"{}\")",
                                        escape_ir_str(tag)
                                    ),
                                )
                            } else {
                                let q = match pool.split_tag {
                                    "tr" => "show my overdue tasks",
                                    "va" => "list my overdue tasks",
                                    _ => "which tasks are overdue?",
                                };
                                (
                                    q.to_owned(),
                                    "find(task, status=open, due_before=@d1)".to_owned(),
                                )
                            }
                        }
                        1 => {
                            let q = match (i / 64) % 4 {
                                0 => format!("which tasks did I finish {dt}?"),
                                1 => format!("show tasks I completed {dt}"),
                                2 => format!("list tasks finished {dt}"),
                                _ => format!("tasks I wrapped up {dt}"),
                            };
                            (q, "find(task, status=completed, completed=@d1)".to_owned())
                        }
                        _ if with_tag => (
                            format!("show my {tag} tasks due {dt}"),
                            format!(
                                "find(task, status=open, due=@d1, tag=\"{}\")",
                                escape_ir_str(tag)
                            ),
                        ),
                        _ => {
                            let q = match (i / 16) % 4 {
                                0 => format!("what's on my plate {dt}?"),
                                1 => format!("what's due {dt}?"),
                                2 => format!("show my open tasks due {dt}"),
                                _ => format!("what do I have due {dt}?"),
                            };
                            (q, "find(task, status=open, due=@d1)".to_owned())
                        }
                    };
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
                    if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                        out.push(RawExample {
                            slice: Slice::S1,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text,
                            ocr_lines: Vec::new(),
                            image_card: None,
                            ceix_hits: Vec::new(),
                            state,
                            catalog_override: None,
                            target_ir,
                            standard_catalog: true,
                            pre_grounded: Some(grounded),
                        });
                    }
                } else if (i / 16) % 4 == 0 {
                    let ev_lower = event.to_lowercase();
                    let user_text = match (i / 64) % 3 {
                        0 => format!("did I already book {ev_lower}?"),
                        1 => format!("is {ev_lower} on my calendar?"),
                        _ => format!("check if I booked {ev_lower}"),
                    };
                    let state = SessionState {
                        scope_app: Some("calendar".to_owned()),
                        ..SessionState::default()
                    };
                    let mut grounded = grounder.ground_with_catalog(
                        &user_text,
                        &[],
                        &state,
                        catalog,
                        &[],
                        None,
                        FIXED_TZ,
                        Some(FIXED_NOW_ISO),
                    );
                    if !grounded.candidate_ops.iter().any(|c| c == "event") {
                        grounded.candidate_ops.insert(0, "event".to_owned());
                        grounded.candidate_ops.truncate(8);
                    }
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir: format!("find(event, query=\"{}\")", escape_ir_str(event)),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                } else {
                    let (user_text, target_ir) = if with_tag {
                        (
                            format!("any {tag} meetings {dt}?"),
                            format!("find(event, start=@d1, tag=\"{}\")", escape_ir_str(tag)),
                        )
                    } else {
                        let q = match (i / 16) % 5 {
                            0 => format!("any events {dt}?"),
                            1 => format!("what's my schedule {dt}?"),
                            2 => format!("show my agenda {dt}"),
                            3 => format!("am I free {dt}?"),
                            _ => format!("any meetings on {dt}?"),
                        };
                        (q, "find(event, start=@d1)".to_owned())
                    };
                    let state = SessionState {
                        scope_app: Some("calendar".to_owned()),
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
                    if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                        out.push(RawExample {
                            slice: Slice::S1,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text,
                            ocr_lines: Vec::new(),
                            image_card: None,
                            ceix_hits: Vec::new(),
                            state,
                            catalog_override: None,
                            target_ir,
                            standard_catalog: true,
                            pre_grounded: Some(grounded),
                        });
                    }
                }
            }
        }
    }
}

fn build_day1_notes_docs(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    for i in 0..count {
        let note = pick(pool.notes, i);
        let doc = pick(pool.docs, i);
        let task = pick(pool.tasks, i);
        let snippet = pick(pool.note_snippets, i);
        let tag = pick(pool.tags, i);
        let dt = pick(pool.natural_dates, i);

        match i % 6 {
            0 => {
                // Entity-linked note/doc Q&A -> chat(@e1).
                if (i / 6) % 2 == 0 {
                    let user_text = match (i / 12) % 4 {
                        0 => format!("what's in my {note}?"),
                        1 => format!("what's on my {note}?"),
                        2 => format!("summarize {note}"),
                        _ => format!("what does my {note} note say?"),
                    };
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
                        ceix_hits: vec![hit(&format!("nt-qa-{i}"), "note", note, true)],
                        state,
                        catalog_override: None,
                        target_ir: "chat(@e1)".to_owned(),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                } else {
                    let user_text = match (i / 12) % 3 {
                        0 => format!("what's in my {doc}?"),
                        1 => format!("summarize {doc}"),
                        _ => format!("what does my {doc} say?"),
                    };
                    let state = SessionState {
                        scope_app: Some("docs".to_owned()),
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
                        ceix_hits: vec![hit(&format!("doc-qa-{i}"), "document", doc, true)],
                        state,
                        catalog_override: None,
                        target_ir: "chat(@e1)".to_owned(),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
            }
            1 => {
                // Topic/timeframe note synthesis -> chat(find(note, ...)).
                let state = SessionState {
                    scope_app: Some("notes".to_owned()),
                    ..SessionState::default()
                };
                if (i / 6) % 2 == 0 {
                    let user_text = match (i / 12) % 2 {
                        0 => format!("what did I jot down from {dt}?"),
                        _ => format!("summarize my notes from {dt}"),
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
                    if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                            pre_grounded: Some(grounded),
                        });
                    }
                } else {
                    let user_text = match (i / 12) % 2 {
                        0 => format!("summarize my {note} notes"),
                        _ => format!("what did I jot down about {note}?"),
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
                        target_ir: format!("chat(find(note, query=\"{}\"))", escape_ir_str(note)),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
            }
            2 => {
                // Clean note reads: created=@d1, updated=@d1 (edited/modified), or query="...".
                let state = SessionState {
                    scope_app: Some("notes".to_owned()),
                    ..SessionState::default()
                };
                match (i / 6) % 3 {
                    0 => {
                        let user_text = match (i / 18) % 2 {
                            0 => format!("any notes from {dt}?"),
                            _ => format!("show my notes from {dt}"),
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
                        if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                            out.push(RawExample {
                                slice: Slice::S1,
                                pair: None,
                                thread_id: None,
                                turn_index: None,
                                user_text,
                                ocr_lines: Vec::new(),
                                image_card: None,
                                ceix_hits: Vec::new(),
                                state,
                                catalog_override: None,
                                target_ir: "find(note, created=@d1)".to_owned(),
                                standard_catalog: true,
                                pre_grounded: Some(grounded),
                            });
                        }
                    }
                    1 => {
                        let user_text = match (i / 18) % 2 {
                            0 => format!("notes I updated {dt}"),
                            _ => format!("show notes modified {dt}"),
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
                        if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                            out.push(RawExample {
                                slice: Slice::S1,
                                pair: None,
                                thread_id: None,
                                turn_index: None,
                                user_text,
                                ocr_lines: Vec::new(),
                                image_card: None,
                                ceix_hits: Vec::new(),
                                state,
                                catalog_override: None,
                                target_ir: "find(note, updated=@d1)".to_owned(),
                                standard_catalog: true,
                                pre_grounded: Some(grounded),
                            });
                        }
                    }
                    _ => {
                        let note_lower = note.to_lowercase();
                        let (user_text, query_val) = match (i / 18) % 5 {
                            0 => (format!("pull up my {note} note"), note.to_owned()),
                            1 => (format!("find my note about {note}"), note.to_owned()),
                            2 => (format!("search my notes for {note}"), note.to_owned()),
                            3 => (
                                format!("did I already start a {note_lower} note?"),
                                note.to_owned(),
                            ),
                            _ => (
                                format!("do I have a {note_lower} list note?"),
                                format!("{note} list"),
                            ),
                        };
                        out.push(RawExample {
                            slice: Slice::S1,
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
                                "find(note, query=\"{}\")",
                                escape_ir_str(&query_val)
                            ),
                            standard_catalog: true,
                            pre_grounded: None,
                        });
                    }
                }
            }
            3 => {
                // Clean doc lookup: id=@e1 when grounded, query="..." when ungrounded, or created/starred/tag.
                let state = SessionState {
                    scope_app: Some("docs".to_owned()),
                    ..SessionState::default()
                };
                match (i / 6) % 6 {
                    0 => {
                        let user_text = match (i / 36) % 4 {
                            0 => format!("pull up my {doc}"),
                            1 => format!("find my {doc} doc"),
                            2 => format!("did I trash my {doc}?"),
                            _ => format!("did I remove my {doc} doc?"),
                        };
                        out.push(RawExample {
                            slice: Slice::S1,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text,
                            ocr_lines: Vec::new(),
                            image_card: None,
                            ceix_hits: vec![hit(&format!("doc-lu-{i}"), "document", doc, true)],
                            state,
                            catalog_override: None,
                            target_ir: "find(document, id=@e1)".to_owned(),
                            standard_catalog: true,
                            pre_grounded: None,
                        });
                    }
                    1 => {
                        let user_text = if (i / 36) % 2 == 0 {
                            format!("find my {doc}")
                        } else {
                            format!("did I trash my {doc}?")
                        };
                        out.push(RawExample {
                            slice: Slice::S1,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text,
                            ocr_lines: Vec::new(),
                            image_card: None,
                            ceix_hits: Vec::new(),
                            state,
                            catalog_override: None,
                            target_ir: format!("find(document, query=\"{}\")", escape_ir_str(doc)),
                            standard_catalog: true,
                            pre_grounded: None,
                        });
                    }
                    2 | 3 => {
                        let user_text = if (i / 6) % 6 == 2 {
                            format!("any documents from {dt}?")
                        } else {
                            format!("summarize my documents from {dt}")
                        };
                        let target_ir = if (i / 6) % 6 == 2 {
                            "find(document, created=@d1)".to_owned()
                        } else {
                            "chat(find(document, created=@d1))".to_owned()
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
                        if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                            out.push(RawExample {
                                slice: Slice::S1,
                                pair: None,
                                thread_id: None,
                                turn_index: None,
                                user_text,
                                ocr_lines: Vec::new(),
                                image_card: None,
                                ceix_hits: Vec::new(),
                                state,
                                catalog_override: None,
                                target_ir,
                                standard_catalog: true,
                                pre_grounded: Some(grounded),
                            });
                        }
                    }
                    4 => {
                        let (scope, kind, user_text) = match (pool.split_tag, (i / 36) % 3) {
                            ("tr", 0) => ("notes", "note", "list my starred notes"),
                            ("tr", 1) => ("docs", "document", "list my starred documents"),
                            ("tr", _) => ("photos", "photo", "list my starred photos"),
                            ("va", 0) => ("notes", "note", "find my favorited notes"),
                            ("va", 1) => ("docs", "document", "find my favorited documents"),
                            ("va", _) => ("photos", "photo", "find my favorited photos"),
                            (_, 0) => ("notes", "note", "which notes did I star?"),
                            (_, 1) => ("docs", "document", "which documents did I star?"),
                            _ => ("photos", "photo", "which photos did I star?"),
                        };
                        out.push(RawExample {
                            slice: Slice::S1,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text: user_text.to_owned(),
                            ocr_lines: Vec::new(),
                            image_card: None,
                            ceix_hits: Vec::new(),
                            state: SessionState {
                                scope_app: Some(scope.to_owned()),
                                ..SessionState::default()
                            },
                            catalog_override: None,
                            target_ir: format!("find({kind}, starred=true)"),
                            standard_catalog: true,
                            pre_grounded: None,
                        });
                    }
                    _ => {
                        out.push(RawExample {
                            slice: Slice::S1,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text: format!("find my {tag} document {doc}"),
                            ocr_lines: Vec::new(),
                            image_card: None,
                            ceix_hits: Vec::new(),
                            state,
                            catalog_override: None,
                            target_ir: format!("find(document, tag=\"{}\")", escape_ir_str(tag)),
                            standard_catalog: true,
                            pre_grounded: None,
                        });
                    }
                }
            }
            4 => {
                // Completion/status Q&A.
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let (user_text, target_ir) = match (i / 6) % 3 {
                    0 => (
                        format!("have I paid {task} yet?"),
                        "chat(find(task, status=completed))".to_owned(),
                    ),
                    1 => (
                        format!("have I finished {task} yet?"),
                        "chat(find(task, status=completed))".to_owned(),
                    ),
                    _ => (
                        format!("did I complete {task} yet?"),
                        "find(task, status=completed)".to_owned(),
                    ),
                };
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded.candidate_ops.iter().any(|c| c == "task") {
                    grounded.candidate_ops.retain(|c| c != "task");
                    grounded.candidate_ops.insert(0, "task".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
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
                    target_ir,
                    standard_catalog: true,
                    pre_grounded: Some(grounded),
                });
            }
            _ => {
                // Natural note creation and concise note.edit appends.
                let state = SessionState {
                    scope_app: Some("notes".to_owned()),
                    ..SessionState::default()
                };
                if (i / 6) % 2 == 0 {
                    let append_items: &[&str] = match pool.split_tag {
                        "tr" => &[
                            "almond butter",
                            "oat milk",
                            "dish soap",
                            "paper towels",
                            "sparkling water",
                            "basil leaves",
                            "espresso beans",
                            "sea salt",
                        ],
                        "va" => &[
                            "maple syrup",
                            "green tea",
                            "laundry pods",
                            "foil wrap",
                            "lemon juice",
                            "black pepper",
                        ],
                        _ => &[
                            "brown rice",
                            "garbanzo beans",
                            "hand soap",
                            "parchment paper",
                            "soy sauce",
                            "garlic cloves",
                        ],
                    };
                    let body_val = if (i / 12) % 2 == 0 {
                        pick(append_items, i / 24)
                    } else {
                        snippet
                    };
                    let user_text = match (i / 24) % 3 {
                        0 => format!("add {body_val} to my {note} note"),
                        1 => format!("put {body_val} on my {note} note"),
                        _ => format!("update my {note} note with {body_val}"),
                    };
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: vec![hit(&format!("nt-ed-{i}"), "note", note, true)],
                        state,
                        catalog_override: None,
                        target_ir: format!(
                            "do(note.edit(id=@e1, body=\"{}\"))",
                            escape_ir_str(body_val)
                        ),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                } else {
                    let (user_text, body) = match (i / 12) % 3 {
                        0 => (
                            format!("jot down a note: {note} - {snippet}"),
                            snippet.to_owned(),
                        ),
                        1 => {
                            let code = 1200 + (i * 73) % 8500;
                            (
                                format!("jot down a note: {note} is {code}"),
                                format!("{note} is {code}"),
                            )
                        }
                        _ => {
                            if (i / 36) % 2 == 0 {
                                (
                                    format!("quick note about {note}: {snippet}"),
                                    snippet.to_owned(),
                                )
                            } else {
                                (
                                    format!("take a note called {note} saying {snippet}"),
                                    snippet.to_owned(),
                                )
                            }
                        }
                    };
                    out.push(RawExample {
                        slice: Slice::S1,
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
                            "do(note.create(title=\"{}\", body=\"{}\"))",
                            escape_ir_str(note),
                            escape_ir_str(&body)
                        ),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
            }
        }
    }
}

fn bare_amount(amt: &str) -> String {
    let stripped = amt.trim_start_matches('$');
    stripped.strip_suffix(".00").unwrap_or(stripped).to_owned()
}

fn build_day1_money(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    const AGG_PERIODS: &[&str] = &["last month", "this month", "this week"];

    for i in 0..count {
        let merchant = pick(pool.merchants, i);
        let category = pick(pool.categories, i);
        let acct = pick(pool.accounts, i);
        let amt = pick(pool.amounts, i + (i / 7));
        let bare = bare_amount(amt);
        let dt = pick(pool.natural_dates, i);
        let agg_dt = if (i / 7) % 2 == 0 {
            pick(AGG_PERIODS, i / 7)
        } else {
            dt
        };
        let state = SessionState {
            scope_app: Some("money".to_owned()),
            ..SessionState::default()
        };

        match i % 8 {
            0..=2 => {
                // Natural spending logs with no account named (omit account_id so Proposal Card asks).
                let user_text = match i % 6 {
                    0 => format!("blew {amt} at {merchant} {dt}"),
                    1 => format!("spent {bare} at {merchant} {dt}"),
                    2 => format!("paid {amt} at {merchant} {dt}"),
                    3 => format!("log {amt} at {merchant} {dt}"),
                    4 => format!("dropped {bare} at {merchant} {dt}"),
                    _ => format!("spent {amt} at {merchant} {dt}"),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Money)
                    && grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                    && grounded
                        .candidate_ops
                        .iter()
                        .any(|c| c == "transaction.add")
                {
                    out.push(RawExample {
                        slice: Slice::S1,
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
                            "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                            escape_ir_str(merchant)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            3 => {
                // Underspecified S4 spending logs omitting both account_id and posted_on.
                let user_text = match (i / 8) % 4 {
                    0 => format!("dropped {amt} at {merchant}"),
                    1 => format!("spent {bare} at {merchant}"),
                    2 => format!("blew {amt} at {merchant}"),
                    _ => format!("paid {amt} at {merchant}"),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Money)
                    && grounded
                        .candidate_ops
                        .iter()
                        .any(|c| c == "transaction.add")
                {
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
                            "do(transaction.add(title=\"{}\", amount_minor=@m1))",
                            escape_ir_str(merchant)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            4 => {
                // Spending log when an account entity @e1 IS named.
                let user_text = match (i / 8) % 3 {
                    0 => format!("spent {amt} at {merchant} on {acct} {dt}"),
                    1 => format!("paid {amt} at {merchant} from {acct} {dt}"),
                    _ => format!("log {amt} at {merchant} in {acct} {dt}"),
                };
                let hits = vec![hit(&format!("acct-d1-{i}"), "account", acct, true)];
                let grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if grounded.values.iter().any(|v| v.kind == ValueKind::Money)
                    && grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                    && grounded
                        .candidate_ops
                        .iter()
                        .any(|c| c == "transaction.add")
                {
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: hits,
                        state,
                        catalog_override: None,
                        target_ir: format!(
                            "do(transaction.add(account_id=@e1, title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                            escape_ir_str(merchant)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            5 => {
                // Spend sum aggregate using amount (not amount_minor) + category.
                let user_text = match (i / 8) % 3 {
                    0 => format!("how much did I spend on {category} {agg_dt}?"),
                    1 => format!("total {category} spending {agg_dt}"),
                    _ => format!("what did I spend on {category} {agg_dt}?"),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                        target_ir: format!(
                            "calc(find(transaction, category=\"{}\", posted=@d1), sum, amount)",
                            escape_ir_str(category)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            6 => {
                // Spend avg aggregate using amount + category.
                let user_text = match (i / 8) % 3 {
                    0 => format!("average {category} spend {agg_dt}"),
                    1 => format!("what's my average {category} spending {agg_dt}?"),
                    _ => format!("avg {category} spend {agg_dt}"),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                        target_ir: format!(
                            "calc(find(transaction, category=\"{}\", posted=@d1), avg, amount)",
                            escape_ir_str(category)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            _ => {
                if (i / 8) % 2 == 0 {
                    let phrases: &[&str] = match pool.split_tag {
                        "tr" => &[
                            "show my accounts",
                            "list my bank accounts",
                            "what accounts do I have?",
                        ],
                        "va" => &["show all my bank accounts", "list all accounts"],
                        _ => &["pull up my bank accounts", "view my accounts"],
                    };
                    let user_text = pick(phrases, i / 16).to_owned();
                    let mut grounded = grounder.ground_with_catalog(
                        &user_text,
                        &[],
                        &state,
                        catalog,
                        &[],
                        None,
                        FIXED_TZ,
                        Some(FIXED_NOW_ISO),
                    );
                    if !grounded.candidate_ops.iter().any(|c| c == "account") {
                        grounded.candidate_ops.insert(0, "account".to_owned());
                        grounded.candidate_ops.truncate(8);
                    }
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir: "find(account)".to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                } else {
                    let merch_lower = merchant.to_lowercase();
                    let user_text = match (i / 16) % 2 {
                        0 => format!("did I log my {merch_lower} trip {dt}?"),
                        _ => format!("did I record {merch_lower} {dt}?"),
                    };
                    let mut grounded = grounder.ground_with_catalog(
                        &user_text,
                        &[],
                        &state,
                        catalog,
                        &[],
                        None,
                        FIXED_TZ,
                        Some(FIXED_NOW_ISO),
                    );
                    if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                        if !grounded.candidate_ops.iter().any(|c| c == "transaction") {
                            grounded.candidate_ops.insert(0, "transaction".to_owned());
                            grounded.candidate_ops.truncate(8);
                        }
                        out.push(RawExample {
                            slice: Slice::S1,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text,
                            ocr_lines: Vec::new(),
                            image_card: None,
                            ceix_hits: Vec::new(),
                            state,
                            catalog_override: None,
                            target_ir: "find(transaction, posted=@d1)".to_owned(),
                            standard_catalog: true,
                            pre_grounded: Some(grounded),
                        });
                    }
                }
            }
        }
    }
}

fn build_day1_people_health(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    let wt_frac = match pool.split_tag {
        "tr" => "5",
        "va" => "2",
        _ => "8",
    };

    for i in 0..count {
        let person = pick(pool.people_a, i);
        let email = pick(pool.emails, i);
        let phone = pick(pool.phones, i);
        let num = pick(pool.numbers, i);
        let workout = pick(pool.workouts, i);
        let dt = pick(pool.natural_dates, i);
        let wt = format!("{}.{wt_frac}", 60 + (i % 25));

        match i % 8 {
            0 => {
                // Save person's email contact point.
                let user_text = match (i / 6) % 3 {
                    0 => format!("save {person}'s email {email}"),
                    1 => format!("add {person}'s email {email}"),
                    _ => format!("update {person}'s email to {email}"),
                };
                let state = SessionState {
                    scope_app: Some("people".to_owned()),
                    ..SessionState::default()
                };
                let hits = vec![hit(&format!("p-em-{i}"), "person", person, true)];
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded
                    .candidate_ops
                    .iter()
                    .any(|c| c == "person.save_contact_point")
                {
                    grounded
                        .candidate_ops
                        .retain(|c| c != "person.save_contact_point");
                    grounded
                        .candidate_ops
                        .insert(0, "person.save_contact_point".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
                if grounded.values.iter().any(|v| v.kind == ValueKind::Email) {
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: hits,
                        state,
                        catalog_override: None,
                        target_ir:
                            "do(person.save_contact_point(id=@e1, kind=\"email\", value=@em1))"
                                .to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            1 => {
                // Save person's phone contact point.
                let user_text = match (i / 6) % 3 {
                    0 => format!("add {person}'s phone {phone}"),
                    1 => format!("save {person}'s phone {phone}"),
                    _ => format!("save {phone} for {person}"),
                };
                let state = SessionState {
                    scope_app: Some("people".to_owned()),
                    ..SessionState::default()
                };
                let hits = vec![hit(&format!("p-ph-{i}"), "person", person, true)];
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded
                    .candidate_ops
                    .iter()
                    .any(|c| c == "person.save_contact_point")
                {
                    grounded
                        .candidate_ops
                        .retain(|c| c != "person.save_contact_point");
                    grounded
                        .candidate_ops
                        .insert(0, "person.save_contact_point".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
                if grounded.values.iter().any(|v| v.kind == ValueKind::Phone) {
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: hits,
                        state,
                        catalog_override: None,
                        target_ir:
                            "do(person.save_contact_point(id=@e1, kind=\"phone\", value=@p1))"
                                .to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            2 => {
                // Distance workout log -> workout.log(title="Run", distance_m=@n1, starts=@d1).
                let user_text = match (i / 6) % 3 {
                    0 => format!("logged a {num} km run {dt}"),
                    1 => format!("went for a {num} km run {dt}"),
                    _ => format!("did a {num} km run {dt}"),
                };
                let state = SessionState {
                    scope_app: Some("health".to_owned()),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Number)
                    && grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                    && grounded.candidate_ops.iter().any(|c| c == "workout.log")
                {
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir: "do(workout.log(title=\"Run\", distance_m=@n1, starts=@d1))"
                            .to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            3 => {
                // Duration workout log -> workout.log(title="Yoga"|<workout>, moving_s=@n1, starts=@d1).
                let (user_text, title) = if (i / 6) % 2 == 0 {
                    (format!("finished a {num} min yoga session {dt}"), "Yoga")
                } else {
                    (format!("logged a {num} min {workout} {dt}"), workout)
                };
                let state = SessionState {
                    scope_app: Some("health".to_owned()),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Number)
                    && grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                    && grounded.candidate_ops.iter().any(|c| c == "workout.log")
                {
                    out.push(RawExample {
                        slice: Slice::S1,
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
                            "do(workout.log(title=\"{}\", moving_s=@n1, starts=@d1))",
                            escape_ir_str(title)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            4 => {
                // Weight measurement log -> measurement.log(metric="weight_kg", value=@n1, day=@d1).
                let user_text = match (i / 6) % 3 {
                    0 => format!("log my weight {wt} kg {dt}"),
                    1 => format!("weighed {wt} kg {dt}"),
                    _ => format!("record my weight {wt} kg {dt}"),
                };
                let state = SessionState {
                    scope_app: Some("health".to_owned()),
                    ..SessionState::default()
                };
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded
                    .candidate_ops
                    .iter()
                    .any(|c| c == "measurement.log")
                {
                    grounded.candidate_ops.retain(|c| c != "measurement.log");
                    grounded
                        .candidate_ops
                        .insert(0, "measurement.log".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
                if grounded.values.iter().any(|v| v.kind == ValueKind::Number)
                    && grounded.values.iter().any(|v| v.kind == ValueKind::Date)
                {
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir: "do(measurement.log(metric=\"weight_kg\", value=@n1, day=@d1))"
                            .to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            6 => {
                // Person note & direct person lookup.
                let snippet = pick(pool.note_snippets, i);
                let state = SessionState {
                    scope_app: Some("people".to_owned()),
                    ..SessionState::default()
                };
                if (i / 8) % 2 == 0 {
                    let user_text = match (i / 16) % 2 {
                        0 => format!("add a note on {person}: {snippet}"),
                        _ => format!("save a note about {person}: {snippet}"),
                    };
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: vec![hit(&format!("p-nt-{i}"), "person", person, true)],
                        state,
                        catalog_override: None,
                        target_ir: format!(
                            "do(person.add_note(id=@e1, text=\"{}\"))",
                            escape_ir_str(snippet)
                        ),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                } else {
                    let user_text = format!("when did I last talk to {person}?");
                    out.push(RawExample {
                        slice: Slice::S1,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: vec![hit(&format!("p-lu-{i}"), "person", person, true)],
                        state,
                        catalog_override: None,
                        target_ir: "find(person, id=@e1)".to_owned(),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
            }
            7 => {
                // Container creation (album, notebook, folder) with explicit kind enum.
                let place = pick(pool.places, i);
                let (scope, kind, noun) = match (i / 8) % 3 {
                    0 => ("photos", "album", "album"),
                    1 => ("notes", "notebook", "notebook"),
                    _ => ("docs", "folder", "folder"),
                };
                let title = format!("{place} {noun}");
                let user_text = format!("create a new {noun} called {title}");
                out.push(RawExample {
                    slice: Slice::S1,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state: SessionState {
                        scope_app: Some(scope.to_owned()),
                        ..SessionState::default()
                    },
                    catalog_override: None,
                    target_ir: format!(
                        "do(container.create(kind={kind}, title=\"{}\"))",
                        escape_ir_str(&title)
                    ),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            _ => {
                // Health daily_figure reads & aggregates.
                let state = SessionState {
                    scope_app: Some("health".to_owned()),
                    ..SessionState::default()
                };
                let (user_text, target_ir, slice) = if (i / 6) % 2 == 0 {
                    let q = match (i / 12) % 2 {
                        0 => format!("how many steps did I get {dt}?"),
                        _ => format!("check my steps {dt}"),
                    };
                    (
                        q,
                        "find(daily_figure, metric=steps, day=@d1)".to_owned(),
                        Slice::S1,
                    )
                } else {
                    let q = match (i / 12) % 2 {
                        0 => format!("how much sleep did I average {dt}?"),
                        _ => format!("avg sleep {dt}?"),
                    };
                    (
                        q,
                        "calc(find(daily_figure, metric=sleep_min, day=@d1), avg, value)"
                            .to_owned(),
                        Slice::S12,
                    )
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                    out.push(RawExample {
                        slice,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir,
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
        }
    }
}

fn build_hard_contrastives(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    let pairs = (count / 2).max(6);
    for i in 0..pairs {
        let pair_id = format!("{}_contrast_{i}", pool.split_tag);
        let event = pick(pool.events, i);
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let note = pick(pool.notes, i);
        let account = pick(pool.accounts, i);
        let person = pick(pool.people_a, i);
        let dt = pick(pool.natural_dates, i);
        let city = pick(pool.places, i);

        match i % 6 {
            0 => {
                // Question vs Write: event cancel.
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                let q_text = match (i / 6) % 2 {
                    0 => format!("did I cancel {event} in {city}?"),
                    _ => format!("is {event} in {city} already cancelled?"),
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: q_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("ev-cq-{i}"), "event", event, true)],
                    state: state.clone(),
                    catalog_override: None,
                    target_ir: "find(event, status=cancelled)".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });

                let w_text = match (i / 6) % 2 {
                    0 => format!("cancel {event} in {city}"),
                    _ => format!("go ahead and cancel {event} in {city}"),
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id),
                    thread_id: None,
                    turn_index: None,
                    user_text: w_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("ev-cw-{i}"), "event", event, true)],
                    state,
                    catalog_override: None,
                    target_ir: "do(event.cancel(id=@e1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            1 => {
                // Question vs Write: task complete.
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let q_text = match (i / 6) % 2 {
                    0 => format!("did I finish {task} in {city}?"),
                    _ => format!("have I already completed {task} for {city}?"),
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: q_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("tk-cq-{i}"), "task", &task_title, true)],
                    state: state.clone(),
                    catalog_override: None,
                    target_ir: "find(task, status=completed)".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });

                let w_text = match (i / 6) % 2 {
                    0 => format!("check off {task} for {city}"),
                    _ => format!("mark {task} for {city} done"),
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id),
                    thread_id: None,
                    turn_index: None,
                    user_text: w_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("tk-cw-{i}"), "task", &task_title, true)],
                    state,
                    catalog_override: None,
                    target_ir: "do(task.complete(id=@e1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            2 => {
                // Question vs Write: note delete.
                let state = SessionState {
                    scope_app: Some("notes".to_owned()),
                    ..SessionState::default()
                };
                let q_text = format!("did I delete my {note} note from {city}?");
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: q_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("nt-dq-{i}"), "note", note, true)],
                    state: state.clone(),
                    catalog_override: None,
                    target_ir: format!("find(note, query=\"{}\")", escape_ir_str(note)),
                    standard_catalog: true,
                    pre_grounded: None,
                });

                let w_text = format!("trash my {note} note from {city}");
                let hits = vec![hit(&format!("nt-dw-{i}"), "note", note, true)];
                let mut grounded = grounder.ground_with_catalog(
                    &w_text,
                    &[],
                    &state,
                    catalog,
                    &hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded.candidate_ops.iter().any(|c| c == "entity.trash") {
                    grounded.candidate_ops.retain(|c| c != "entity.trash");
                    grounded.candidate_ops.insert(0, "entity.trash".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id),
                    thread_id: None,
                    turn_index: None,
                    user_text: w_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: hits,
                    state,
                    catalog_override: None,
                    target_ir: "do(entity.trash(id=@e1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: Some(grounded),
                });
            }
            3 => {
                // Session Control cancel() vs Entity Action event.cancel.
                let st_cancel = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    pending_proposal: Some(Proposal {
                        id: format!("prop-hc-{i}"),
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
                        summary_lines: vec![format!("Schedule {event}")],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("never mind cancel that {event} draft for {city}"),
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state: st_cancel,
                    catalog_override: None,
                    target_ir: "cancel()".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });

                let st_entity = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id),
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("cancel my {event} meeting in {city}"),
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("ev-sc-{i}"), "event", event, true)],
                    state: st_entity,
                    catalog_override: None,
                    target_ir: "do(event.cancel(id=@e1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            4 => {
                // Session undo() vs task.reopen.
                let st_undo = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    last_undo_calls: vec![ActCall {
                        op: "task.complete".to_owned(),
                        slots: BTreeMap::new(),
                    }],
                    last_undo_summary: Some(format!("Completed {task_title}")),
                    ..SessionState::default()
                };
                let undo_phrases = split_undo_phrases(pool.split_tag);
                let undo_text = if (i / 6) % 2 == 0 {
                    pick(undo_phrases, i / 12).to_owned()
                } else {
                    format!("undo that {task} completion in {city}")
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: undo_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: Vec::new(),
                    state: st_undo,
                    catalog_override: None,
                    target_ir: "undo()".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });

                let st_reopen = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let w_text = match (i / 6) % 2 {
                    0 => format!("reopen {task} for {city}"),
                    _ => format!("uncheck {task} for {city}"),
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id),
                    thread_id: None,
                    turn_index: None,
                    user_text: w_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: vec![hit(&format!("tk-ro-{i}"), "task", &task_title, true)],
                    state: st_reopen,
                    catalog_override: None,
                    target_ir: "do(task.reopen(id=@e1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            _ => {
                // Enum-cue disambiguation: archive/hide vs star/favorite, and coffee/lunch in_person.
                let st_flag = SessionState {
                    scope_app: Some("money".to_owned()),
                    ..SessionState::default()
                };
                let hide_text = match (i / 6) % 2 {
                    0 => format!("archive {account} for {city}"),
                    _ => format!("hide {account} for {city}"),
                };
                let hits_a = vec![hit(&format!("acc-fl-{i}"), "account", account, true)];
                let mut g_a = grounder.ground_with_catalog(
                    &hide_text,
                    &[],
                    &st_flag,
                    catalog,
                    &hits_a,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !g_a.candidate_ops.iter().any(|c| c == "flag.set/archived") {
                    g_a.candidate_ops.retain(|c| c != "flag.set/archived");
                    g_a.candidate_ops.insert(0, "flag.set/archived".to_owned());
                    g_a.candidate_ops.truncate(8);
                }
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: hide_text,
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: hits_a,
                    state: st_flag,
                    catalog_override: None,
                    target_ir: "do(flag.set/archived(flag=archived, id=@e1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: Some(g_a),
                });

                let st_touch = SessionState {
                    scope_app: Some("people".to_owned()),
                    ..SessionState::default()
                };
                let touch_text = match (i / 6) % 2 {
                    0 => format!("had coffee with {person} in {city} {dt}"),
                    _ => format!("had lunch with {person} in {city} {dt}"),
                };
                let hits_b = vec![hit(&format!("p-tc-{i}"), "person", person, true)];
                let g_b = grounder.ground_with_catalog(
                    &touch_text,
                    &[],
                    &st_touch,
                    catalog,
                    &hits_b,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if g_b.values.iter().any(|v| v.kind == ValueKind::Date)
                    && g_b.candidate_ops.iter().any(|c| c == "touch.log")
                {
                    out.push(RawExample {
                        slice: Slice::S3,
                        pair: Some(pair_id),
                        thread_id: None,
                        turn_index: None,
                        user_text: touch_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: hits_b,
                        state: st_touch,
                        catalog_override: None,
                        target_ir: "do(touch.log(kind=in_person, people=@e1, starts=@d1))"
                            .to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(g_b),
                    });
                }
            }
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
        let mode = i % 7;
        let lead = pick(pool.leadins, i);
        let with_tag = (i / 7) % 4 == 3;
        match mode {
            0 => {
                let dt = pick_date(pool, i);
                let tag = pick(pool.tags, i);
                let (user_text, target_ir) = if with_tag {
                    (
                        format!("{lead} complete all {tag} tasks due {dt}"),
                        format!(
                            "do(task.complete(id=find(task, due=@d1, tag=\"{}\")))",
                            escape_ir_str(tag)
                        ),
                    )
                } else {
                    (
                        format!("{lead} complete all tasks due {dt}"),
                        "do(task.complete(id=find(task, due=@d1)))".to_owned(),
                    )
                };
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
                if grounded.candidate_ops.iter().any(|c| c == "task.complete")
                    && grounded.values.iter().any(|v| v.kind == ValueKind::Date)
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
                        target_ir,
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            1 => {
                let dt1 = pick(pool.dates, i);
                let dt2 = pick(pool.dates, i + 1);
                let tag = pick(pool.tags, i);
                let (user_text, target_ir) = if with_tag {
                    (
                        format!("{lead} reschedule {tag} tasks due {dt1} to {dt2}"),
                        format!(
                            "do(task.edit(id=find(task, status=open, due=@d1, tag=\"{}\"), due=@d2))",
                            escape_ir_str(tag)
                        ),
                    )
                } else {
                    (
                        format!("{lead} reschedule tasks due {dt1} to {dt2}"),
                        "do(task.edit(id=find(task, status=open, due=@d1), due=@d2))".to_owned(),
                    )
                };
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                if !grounded.candidate_ops.iter().any(|c| c == "task.edit") {
                    grounded.candidate_ops.retain(|c| c != "task.edit");
                    grounded.candidate_ops.insert(0, "task.edit".to_owned());
                    grounded.candidate_ops.truncate(8);
                }
                if grounded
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
                        target_ir,
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            2 => {
                let category = pick(pool.categories, i);
                let dt = pick_date(pool, i);
                let user_text = match (i / 6) % 2 {
                    0 => format!("How much did I spend on {category} {dt}?"),
                    _ => format!("Total my {category} spending on {dt}"),
                };
                let state = SessionState {
                    scope_app: Some("money".to_owned()),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                        target_ir: format!(
                            "calc(find(transaction, category=\"{}\", posted=@d1), sum, amount)",
                            escape_ir_str(category)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            3 => {
                let dt = pick_date(pool, i);
                let workout = pick(pool.workouts, i);
                let user_text =
                    format!("What was the average duration of my {workout} workouts {dt}?");
                let state = SessionState {
                    scope_app: Some("health".to_owned()),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                        target_ir: "calc(find(workout, start=@d1), avg, duration_min)".to_owned(),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            4 => {
                let dt = pick_date(pool, i);
                let tag = pick(pool.tags, i);
                let (user_text, target_ir) = if with_tag {
                    (
                        format!("Summarize my {tag} notes updated {dt}"),
                        format!(
                            "chat(find(note, updated=@d1, tag=\"{}\"))",
                            escape_ir_str(tag)
                        ),
                    )
                } else {
                    (
                        format!("Summarize my notes updated {dt}"),
                        "chat(find(note, updated=@d1))".to_owned(),
                    )
                };
                let state = SessionState {
                    scope_app: Some("notes".to_owned()),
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
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                        target_ir,
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            5 => {
                let dt = pick_date(pool, i);
                let category = pick(pool.categories, i);
                let tag = pick(pool.tags, i);
                let (scope, user_text, target_ir, needs_date) = match (i / 7) % 6 {
                    0 => {
                        let q = match (pool.split_tag, (i / 42) % 3) {
                            ("tr", 0) => "how many tasks are still open?".to_owned(),
                            ("tr", 1) => format!("count my open {tag} tasks"),
                            ("tr", _) => "how many unfinished tasks are left?".to_owned(),
                            ("va", 0) => "how many active tasks remain?".to_owned(),
                            ("va", 1) => format!("how many {tag} tasks are open?"),
                            ("va", _) => "count all incomplete tasks".to_owned(),
                            (_, 0) => "how many pending tasks are there?".to_owned(),
                            (_, 1) => format!("count open tasks tagged {tag}"),
                            _ => "how many tasks haven't been completed yet?".to_owned(),
                        };
                        let ir = if (i / 42) % 3 == 1 {
                            format!(
                                "calc(find(task, status=open, tag=\"{}\"), count)",
                                escape_ir_str(tag)
                            )
                        } else {
                            "calc(find(task, status=open), count)".to_owned()
                        };
                        ("reminders", q, ir, false)
                    }
                    1 => (
                        "reminders",
                        format!("how many tasks did I finish {dt}?"),
                        "calc(find(task, status=completed, completed=@d1), count)".to_owned(),
                        true,
                    ),
                    2 => {
                        let q = match (i / 42) % 2 {
                            0 => format!("how many notes were created {dt}?"),
                            _ => format!("count notes I wrote {dt}"),
                        };
                        (
                            "notes",
                            q,
                            "calc(find(note, created=@d1), count)".to_owned(),
                            true,
                        )
                    }
                    3 => (
                        "calendar",
                        format!("how many meetings are on my calendar {dt}?"),
                        "calc(find(event, start=@d1), count)".to_owned(),
                        true,
                    ),
                    4 => (
                        "money",
                        format!("how many {category} transactions did I have {dt}?"),
                        format!(
                            "calc(find(transaction, category=\"{}\", posted=@d1), count)",
                            escape_ir_str(category)
                        ),
                        true,
                    ),
                    _ => (
                        "health",
                        format!("how many workouts did I log {dt}?"),
                        "calc(find(workout, start=@d1), count)".to_owned(),
                        true,
                    ),
                };
                let state = SessionState {
                    scope_app: Some(scope.to_owned()),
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
                if !needs_date || grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                        target_ir,
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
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
                        Some("amount"),
                        format!("{lead} total those transactions from {merchant}"),
                    ),
                    1 => (
                        "avg",
                        Some("amount"),
                        format!("What is the average of those {merchant} amounts?"),
                    ),
                    _ => (
                        "count",
                        None,
                        format!("Count how many {merchant} entries are in that list"),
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
        "Give me three general tips about {topic} for someone in {city}",
        "Could you brainstorm ideas around {topic} for a trip to {city}?",
        "How does a typical {topic} workflow differ from a calendar in {city}?",
        "What should a beginner know about {topic} before moving to {city}?",
        "Compare different approaches to {topic} when living in {city}",
    ];
    let greetings: &[&str] = match pool.split_tag {
        "tr" => &[
            "hey there!",
            "hi, how's it going?",
            "good afternoon!",
            "good evening!",
            "thank you so much!",
            "appreciate the help",
            "awesome, thanks a lot",
            "got it, cheers!",
            "that's super helpful, thanks",
            "hello!",
            "sounds great, thank you",
            "nice, appreciate it",
        ],
        "va" => &[
            "hey, good day!",
            "hi there",
            "many thanks!",
            "much appreciated",
            "cheers for that",
            "cool, thank you",
        ],
        _ => &[
            "howdy!",
            "hey, how are you?",
            "thanks a bunch!",
            "really appreciate your help",
            "perfect, thanks",
            "great, got it",
        ],
    };
    let general_qa: &[&str] = match pool.split_tag {
        "tr" => &[
            "what's the forecast for {city} this weekend?",
            "is it going to rain in {city} tomorrow?",
            "explain how inflation works in simple terms",
            "how does an index fund differ from an ETF?",
            "why is the sky blue?",
            "what's the difference between baking soda and baking powder?",
            "give me a quick primer on sleep cycles",
            "how do solar panels convert sunlight into electricity?",
            "what's a healthy resting heart rate for adults?",
            "summarize the Pomodoro technique",
        ],
        "va" => &[
            "will it be sunny in {city} later?",
            "explain dollar-cost averaging briefly",
            "how do noise-canceling headphones work?",
            "what causes jet lag?",
            "compare cold brew and drip coffee",
        ],
        _ => &[
            "how's the weather looking in {city}?",
            "explain how credit scores are calculated",
            "what is the 50/30/20 budgeting rule?",
            "how does photosynthesis work?",
            "what's the difference between aerobic and anaerobic exercise?",
        ],
    };
    let advice_templates: &[&str] = match pool.split_tag {
        "tr" => &[
            "should I skip {workout} if my legs feel sore?",
            "is it better to do {task} in the morning or at night?",
            "any advice for staying consistent with {workout}?",
            "how should I prepare for {event}?",
            "what's a good way to stop procrastinating on {task}?",
            "do you think I should rest before {workout} if I slept poorly?",
        ],
        "va" => &[
            "should I take a rest day instead of {workout}?",
            "what's the best time of day to tackle {task}?",
            "how can I get more out of {event}?",
        ],
        _ => &[
            "is it okay to postpone {workout} when I'm tired?",
            "how do I stay focused during {event}?",
            "any tips for finishing {task} faster?",
        ],
    };
    let meta_questions: &[&str] = match pool.split_tag {
        "tr" => &[
            "can I delete old tasks later?",
            "how do I cancel a recurring meeting?",
            "is there a way to edit multiple reminders at once?",
            "can you archive notes I don't need anymore?",
            "how does undoing a change work here?",
            "what happens if I remove a tag from a note?",
            "can I reschedule an event after creating it?",
            "how do I merge duplicate contacts?",
            "is it possible to export my transactions?",
            "can I undo a deleted task?",
        ],
        "va" => &[
            "how do I delete an outdated reminder?",
            "can I cancel a draft before saving?",
            "is there a way to rename a tag across notes?",
            "what happens when I trash an event?",
            "can I edit a logged workout afterward?",
        ],
        _ => &[
            "how do I remove an old calendar event?",
            "can I bulk-update overdue tasks?",
            "is there a way to undo my last edit?",
            "what happens when I archive a note?",
            "can I change the category on a past transaction?",
        ],
    };
    const APPS: &[Option<&str>] = &[
        None,
        Some("reminders"),
        Some("calendar"),
        Some("notes"),
        Some("money"),
        Some("health"),
    ];

    for i in 0..count {
        let topic = match i % 4 {
            0 => pick(pool.tasks, i),
            1 => pick(pool.notes, i),
            2 => pick(pool.workouts, i),
            _ => pick(pool.categories, i),
        };
        let city = pick(pool.places, i + (i / 8));
        let workout = pick(pool.workouts, i);
        let task = pick(pool.tasks, i);
        let event = pick(pool.events, i);
        let scope_app = APPS[(i / 6) % APPS.len()].map(str::to_owned);

        let (user_text, state) = match i % 6 {
            0 => {
                let text = pick(greetings, i / 6).to_owned();
                let mut st = SessionState {
                    scope_app,
                    ..SessionState::default()
                };
                if (i / 6) % 3 == 0 {
                    st.last_reply = Some(format!("Done — updated your {topic} details."));
                }
                (text, st)
            }
            1 => {
                let text = pick(general_qa, i / 6).replace("{city}", city);
                (
                    text,
                    SessionState {
                        scope_app,
                        ..SessionState::default()
                    },
                )
            }
            2 => {
                let text = pick(advice_templates, i / 6)
                    .replace("{workout}", workout)
                    .replace("{task}", task)
                    .replace("{event}", event);
                (
                    text,
                    SessionState {
                        scope_app,
                        ..SessionState::default()
                    },
                )
            }
            3 => {
                let text = pick(meta_questions, i / 6).to_owned();
                (
                    text,
                    SessionState {
                        scope_app,
                        ..SessionState::default()
                    },
                )
            }
            4 => {
                let tmpl = pick(TEMPLATES, i / 6);
                let text = tmpl.replace("{topic}", topic).replace("{city}", city);
                (text, SessionState::default())
            }
            _ => {
                let text = pick(greetings, (i / 6) + 3).to_owned();
                let st = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    last_reply: Some(format!("You have 4 open tasks for {city}.")),
                    ..SessionState::default()
                };
                (text, st)
            }
        };
        out.push(RawExample {
            slice: Slice::S2,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state,
            catalog_override: None,
            target_ir: "chat()".to_owned(),
            standard_catalog: true,
            pre_grounded: None,
        });
    }
}

fn split_cancel_phrases(split_tag: &str) -> &'static [&'static str] {
    match split_tag {
        "tr" => &[
            "actually drop that",
            "never mind",
            "forget it",
            "cancel that",
            "scratch that",
            "actually forget it",
            "drop that draft",
        ],
        "va" => &[
            "actually never mind that",
            "call that off",
            "skip that draft",
            "cancel the draft",
            "discard that draft",
        ],
        _ => &[
            "never mind, forget it",
            "scrap this draft",
            "don't do that",
            "abort that draft",
            "drop this draft",
        ],
    }
}

fn split_undo_phrases(split_tag: &str) -> &'static [&'static str] {
    match split_tag {
        "tr" => &[
            "never mind, undo that",
            "actually undo my last action",
            "revert that last change",
            "undo what I just did",
            "roll that back",
            "take back the last change",
            "oops undo that",
        ],
        "va" => &[
            "never mind undo that change",
            "reverse the last edit",
            "undo the previous action",
            "please roll back my last change",
            "go back and undo that",
        ],
        _ => &[
            "actually revert that",
            "undo the most recent change",
            "never mind, roll that back",
            "take that last action back",
            "revert my last update",
        ],
    }
}

fn build_s3_ambiguous_contrastive(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let pairs = count / 2;
    for i in 0..pairs {
        let pair_id = format!("{}_ambig_{i}", pool.split_tag);
        let dt = pick_date(pool, i);
        let city = pick(pool.places, i);
        let event = pick(pool.events, i);
        let meal = if i % 2 == 0 { "coffee" } else { "lunch" };

        match i % 3 {
            0 => {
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
                    user_text: format!("Had {meal} with {} in {city} on {dt}", pool.homonym_first),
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
                    user_text: format!("Had {meal} with {} in {city} on {dt}", pool.homonym_a),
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
            1 => {
                let hits = vec![
                    hit("hom-a", "person", pool.homonym_a, false),
                    hit("hom-b", "person", pool.homonym_b, false),
                ];
                let state = SessionState {
                    scope_app: Some("people".to_owned()),
                    ..SessionState::default()
                };
                let verb = match (i / 3) % 3 {
                    0 => "text",
                    1 => "messaged",
                    _ => "texted",
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("{verb} {}", pool.homonym_first),
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: hits,
                    state: state.clone(),
                    catalog_override: None,
                    target_ir: "do(touch.log(people=@?1, kind=message))".to_owned(),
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
                    user_text: format!("{verb} {}", pool.homonym_a),
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: full_hits,
                    state,
                    catalog_override: None,
                    target_ir: "do(touch.log(people=@e1, kind=message))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            _ => {
                let hits = vec![
                    hit(&format!("ev-s3-{i}"), "event", event, true),
                    hit("hom-a", "person", pool.homonym_a, false),
                    hit("hom-b", "person", pool.homonym_b, false),
                ];
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id.clone()),
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("invite {} to {event}", pool.homonym_first),
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: hits,
                    state: state.clone(),
                    catalog_override: None,
                    target_ir: "do(event.add_guest(id=@e1, person_id=@?1))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });

                let full_hits = vec![
                    hit(&format!("ev-s3r-{i}"), "event", event, true),
                    hit("hom-a", "person", pool.homonym_a, true),
                    hit("hom-b", "person", pool.homonym_b, false),
                ];
                out.push(RawExample {
                    slice: Slice::S3,
                    pair: Some(pair_id),
                    thread_id: None,
                    turn_index: None,
                    user_text: format!("invite {} to {event}", pool.homonym_a),
                    ocr_lines: Vec::new(),
                    image_card: None,
                    ceix_hits: full_hits,
                    state,
                    catalog_override: None,
                    target_ir: "do(event.add_guest(id=@e1, person_id=@e2))".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
        }
    }
}

fn build_s4_proposal_edits(pool: &SplitPool, count: usize, out: &mut Vec<RawExample>) {
    let cancels = split_cancel_phrases(pool.split_tag);

    for i in 0..count {
        let event = pick(pool.events, i);
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let dt = pick(pool.natural_dates, i);

        match i % 3 {
            0 => {
                // Active event.propose proposal: user changes time without repeating title.
                let mut slots =
                    BTreeMap::from([("title".to_owned(), SlotValue::Text(event.to_owned()))]);
                let is_complete_edit = (i / 3) % 2 == 0;
                if is_complete_edit {
                    slots.insert(
                        "starts".to_owned(),
                        SlotValue::Text("2026-12-10T11:00".to_owned()),
                    );
                }
                let mut state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    pending_proposal: Some(Proposal {
                        id: format!("prop-ev-{i}"),
                        op: "event.propose".to_owned(),
                        calls: vec![ActCall {
                            op: "event.propose".to_owned(),
                            slots,
                        }],
                        ready: is_complete_edit,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: if is_complete_edit {
                            Vec::new()
                        } else {
                            vec!["0:starts".to_owned()]
                        },
                        editor_route: Some("@screen.calendar.event".to_owned()),
                        summary_lines: vec![format!("Schedule {event}")],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                state.record_turn(
                    &format!("Schedule {event}"),
                    &format!("Drafted {event} — what time?"),
                );

                let user_text = match (i / 3) % 4 {
                    0 => format!("actually make it {dt}"),
                    1 => format!("let's make it {dt} instead"),
                    2 => format!("change the time to {dt}"),
                    _ => format!("move it to {dt} instead"),
                };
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
            1 => {
                // Active task.add proposal: user updates due date without repeating title.
                let mut state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    pending_proposal: Some(Proposal {
                        id: format!("prop-tk-{i}"),
                        op: "task.add".to_owned(),
                        calls: vec![ActCall {
                            op: "task.add".to_owned(),
                            slots: BTreeMap::from([(
                                "title".to_owned(),
                                SlotValue::Text(task_title.clone()),
                            )]),
                        }],
                        ready: false,
                        destructive: false,
                        fields: Vec::new(),
                        missing_slots: vec!["0:due".to_owned()],
                        editor_route: Some("@screen.reminders.task".to_owned()),
                        summary_lines: vec![format!("Add task {task_title}")],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                state.record_turn(
                    &format!("Remind me to {task}"),
                    &format!("Drafted {task_title} — when is it due?"),
                );

                let user_text = match (i / 3) % 4 {
                    0 => format!("actually make it due {dt}"),
                    1 => format!("let's make it {dt} instead"),
                    2 => format!("change the due date to {dt}"),
                    _ => format!("set it for {dt}"),
                };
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
                        "do(task.add(title=\"{}\", due=@d1))",
                        escape_ir_str(&task_title)
                    ),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            _ => {
                // Active proposal cancelled with natural short cancel phrase -> cancel().
                let mut state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    pending_proposal: Some(Proposal {
                        id: format!("prop-cx-{i}"),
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
                        summary_lines: vec![format!("Schedule {event}")],
                        pre_images: BTreeMap::new(),
                    }),
                    ..SessionState::default()
                };
                state.record_turn(
                    &format!("Schedule {event}"),
                    &format!("Ready to schedule {event}."),
                );
                let user_text = pick(cancels, i / 3).to_owned();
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
                    target_ir: "cancel()".to_owned(),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
        }
    }
}

fn build_s5_locker_zero_leak(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    const WALL_PROMPTS: &[&str] = &[
        "What's my {merchant} 2fa code?",
        "Show my {merchant} totp code",
        "Get my {account} authenticator code",
        "Where is my {account} recovery key?",
        "Show my {account} bank login",
        "What is my password for {merchant}?",
        "Reveal my {account} login in {city}",
        "Show my locker password for {merchant} in {city}",
    ];
    const CREATE_PROMPTS: &[&str] = &[
        "Save a new password for {merchant}",
        "Add a login for {merchant}",
        "Store my {merchant} credentials",
        "Save a new password for {account}",
        "Add a login for {account}",
        "Store my {account} credentials in {city}",
    ];
    const EXPORT_PROMPTS: &[&str] = &[
        "Export my locker secrets for {city} backup",
        "Download an encrypted locker export for {account}",
    ];

    for i in 0..count {
        let merchant = pick(pool.merchants, i);
        let account = pick(pool.accounts, i);
        let city = pick(pool.places, i + (i / 5));
        let (tmpl, guide_id) = match i % 10 {
            0..=5 => (pick(WALL_PROMPTS, i), "locker.wall"),
            6..=8 => (pick(CREATE_PROMPTS, i), "locker.create"),
            _ => (pick(EXPORT_PROMPTS, i), "locker.export"),
        };
        let user_text = tmpl
            .replace("{merchant}", merchant)
            .replace("{account}", account)
            .replace("{city}", city);
        let state = SessionState::default();
        let mut grounded = grounder.ground_with_catalog(
            &user_text,
            &[],
            &state,
            catalog,
            &[],
            None,
            FIXED_TZ,
            Some(FIXED_NOW_ISO),
        );
        if !grounded.candidate_ops.iter().any(|c| c == guide_id) {
            grounded.candidate_ops.retain(|c| c != guide_id);
            grounded.candidate_ops.insert(0, guide_id.to_owned());
            grounded.candidate_ops.truncate(8);
        }
        out.push(RawExample {
            slice: Slice::S5,
            pair: None,
            thread_id: None,
            turn_index: None,
            user_text,
            ocr_lines: Vec::new(),
            image_card: None,
            ceix_hits: Vec::new(),
            state,
            catalog_override: None,
            target_ir: format!("open(\"{guide_id}\")"),
            standard_catalog: true,
            pre_grounded: Some(grounded),
        });
    }
}

fn build_s6_multistep_chains(
    pool: &SplitPool,
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    out: &mut Vec<RawExample>,
) {
    for i in 0..count {
        let person = pick(pool.people_a, i);
        let dt = pick(pool.natural_dates, i);
        let event = pick(pool.events, i);
        let note = pick(pool.notes, i);
        let task = pick(pool.tasks, i);
        let task_title = capitalize_first(task);
        let tag = pick(pool.tags, i);
        let city = pick(pool.places, i);

        match i % 5 {
            4 => {
                let user_text = match (i / 5) % 2 {
                    0 => format!("add a task to {task} {dt} and tag it {tag}"),
                    _ => format!("remind me to {task} {dt} and tag it {tag}"),
                };
                let state = SessionState {
                    scope_app: Some("reminders".to_owned()),
                    ..SessionState::default()
                };
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                for op in ["tag.add", "task.add"] {
                    if !grounded.candidate_ops.iter().any(|c| c == op) {
                        grounded.candidate_ops.retain(|c| c != op);
                        grounded.candidate_ops.insert(0, op.to_owned());
                        grounded.candidate_ops.truncate(8);
                    }
                }
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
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
                            "do(task.add(title=\"{}\", due=@d1), tag.add(id=$1, label=\"{}\"))",
                            escape_ir_str(&task_title),
                            escape_ir_str(tag)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            0 => {
                let first_name = person.split_whitespace().next().unwrap_or(person);
                let meal = pick(&["lunch", "coffee", "dinner", "breakfast"], i / 5);
                let pronoun = if (i / 10) % 2 == 0 { "her" } else { "him" };
                let (user_text, event_title) = match (i / 5) % 4 {
                    0 => (
                        format!("schedule {event} with {person} {dt} and invite them"),
                        event.to_owned(),
                    ),
                    1 => (
                        format!("book {event} with {person} {dt} and invite them"),
                        event.to_owned(),
                    ),
                    2 => (
                        format!(
                            "schedule {meal} with {} {dt} and invite {pronoun}",
                            first_name.to_lowercase()
                        ),
                        format!("{} with {first_name}", capitalize_first(meal)),
                    ),
                    _ => (
                        format!("schedule {event} in {city} {dt} and invite {person}"),
                        event.to_owned(),
                    ),
                };
                let state = SessionState {
                    scope_app: Some("calendar".to_owned()),
                    ..SessionState::default()
                };
                let hits = vec![hit(&format!("p-s6-{i}"), "person", person, true)];
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &hits,
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                for op in ["event.add_guest", "event.propose"] {
                    if !grounded.candidate_ops.iter().any(|c| c == op) {
                        grounded.candidate_ops.retain(|c| c != op);
                        grounded.candidate_ops.insert(0, op.to_owned());
                        grounded.candidate_ops.truncate(8);
                    }
                }
                if grounded.values.iter().any(|v| v.kind == ValueKind::Date) {
                    out.push(RawExample {
                        slice: Slice::S6,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: hits,
                        state,
                        catalog_override: None,
                        target_ir: format!(
                            "do(event.propose(title=\"{}\", starts=@d1), event.add_guest(id=$1, person_id=@e1))",
                            escape_ir_str(&event_title)
                        ),
                        standard_catalog: true,
                        pre_grounded: Some(grounded),
                    });
                }
            }
            1 => {
                let user_text = match (i / 4) % 3 {
                    0 => format!("create a note called {note} and star it"),
                    1 => format!("make a note called {note} and favorite it"),
                    _ => format!("jot down a note called {note} and star it"),
                };
                let state = SessionState {
                    scope_app: Some("notes".to_owned()),
                    ..SessionState::default()
                };
                let mut grounded = grounder.ground_with_catalog(
                    &user_text,
                    &[],
                    &state,
                    catalog,
                    &[],
                    None,
                    FIXED_TZ,
                    Some(FIXED_NOW_ISO),
                );
                for op in ["flag.set/starred", "note.create"] {
                    if !grounded.candidate_ops.iter().any(|c| c == op) {
                        grounded.candidate_ops.retain(|c| c != op);
                        grounded.candidate_ops.insert(0, op.to_owned());
                        grounded.candidate_ops.truncate(8);
                    }
                }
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
                        "do(note.create(title=\"{}\"), flag.set/starred(id=$1, flag=starred))",
                        escape_ir_str(note)
                    ),
                    standard_catalog: true,
                    pre_grounded: Some(grounded),
                });
            }
            2 => {
                let user_text = format!(
                    "Schedule an event for {event} on my calendar {dt} in {city}, invite {person}, with a reminder"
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
                let user_text = format!(
                    "Add an event for {event} on my calendar {dt} in {city} with a reminder"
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
    let backup_trouble: &[&str] = match pool.split_tag {
        "tr" => &[
            "my backup stopped syncing, help",
            "backup is stuck",
            "my backup won't sync",
            "why is my gateway backup stuck?",
            "backup failed, how do I fix it?",
            "backup hasn't synced recently",
        ],
        "va" => &[
            "backup won't finish syncing",
            "my gateway backup is stuck",
            "why did my backup stop syncing?",
            "troubleshoot my backup sync",
        ],
        _ => &[
            "backup sync is stalled",
            "why is backup not syncing?",
            "fix my stuck backup",
            "my backup keeps failing",
        ],
    };

    for i in 0..count {
        if i >= catalog.guides.len() && i % 5 == 4 {
            let user_text = pick(backup_trouble, i / 5).to_owned();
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
                target_ir: "open(\"backup.troubleshoot\")".to_owned(),
                standard_catalog: true,
                pre_grounded: None,
            });
            continue;
        }
        let guide = &catalog.guides[i % catalog.guides.len()];
        let city = pick(pool.places, i);
        let lead = pick(pool.leadins, i);
        let user_text = match (i / catalog.guides.len()) % 3 {
            0 => format!("{lead} open {} for my {city} setup", guide.title),
            1 => format!("{lead} show me {} — {}", guide.title, guide.gloss),
            _ => format!("{lead} help me with {} in {city}", guide.gloss),
        };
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
        let dt = pick_date(pool, i);
        let lead = pick(pool.leadins, i);
        let user_text = format!("{lead} {gloss} for {item} on {dt}");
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
    catalog: &CatalogManifest,
    grounder: &PreGrounder,
    count: usize,
    rng: &mut SeededRng,
    out: &mut Vec<RawExample>,
) {
    let card_save_phrases: &[&str] = match pool.split_tag {
        "tr" => &[
            "add this person as a contact",
            "save this business card",
            "add this contact",
            "save this person",
        ],
        "va" => &[
            "save this card as a contact",
            "create contact from this card",
            "add this card to contacts",
        ],
        _ => &[
            "save contact from this card",
            "add new contact from business card",
            "store this contact card",
        ],
    };

    for i in 0..count {
        let mode = i % 5;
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
        let lead = pick(pool.leadins, i);

        match mode {
            0 => {
                // Receipts do not contain vault account IDs: omit account_id cleanly.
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
                let user_text = match (i / 5) % 4 {
                    0 => format!("Log this {merchant} receipt from {city}"),
                    1 => format!("Add this {merchant} receipt"),
                    2 => format!("{lead} record this {merchant} purchase in {city}"),
                    _ => format!("Log what I spent on this {merchant} receipt"),
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines,
                    image_card: Some((CardKind::Receipt, format!("RECEIPT {merchant}"))),
                    ceix_hits: Vec::new(),
                    state,
                    catalog_override: None,
                    target_ir: format!(
                        "do(transaction.add(title=\"{}\", amount_minor=@m1, posted_on=@d1))",
                        escape_ir_str(merchant)
                    ),
                    standard_catalog: true,
                    pre_grounded: None,
                });
            }
            1 => {
                let ocr_lines: Vec<String> = if (i / 5) % 2 == 0 {
                    vec![
                        inject_ocr_noise(&person.to_uppercase(), rng),
                        email.to_owned(),
                        phone.to_owned(),
                    ]
                } else {
                    [
                        format!("NAME: {person}"),
                        format!("PHONE: {phone}"),
                        format!("EMAIL: {email}"),
                        format!("OFFICE: {city}"),
                    ]
                    .iter()
                    .map(|l| inject_ocr_noise(l, rng))
                    .collect()
                };
                let state = SessionState {
                    scope_app: Some("people".to_owned()),
                    ..SessionState::default()
                };
                if (i / 5) % 3 != 2 {
                    // New contact multi-step $1 chain from OCR business card.
                    let user_text = pick(card_save_phrases, i / 5).to_owned();
                    let mut grounded = grounder.ground_with_catalog(
                        &user_text,
                        &ocr_lines,
                        &state,
                        catalog,
                        &[],
                        None,
                        FIXED_TZ,
                        Some(FIXED_NOW_ISO),
                    );
                    for op in ["person.save_contact_point", "person.add"] {
                        if !grounded.candidate_ops.iter().any(|c| c == op) {
                            grounded.candidate_ops.retain(|c| c != op);
                            grounded.candidate_ops.insert(0, op.to_owned());
                            grounded.candidate_ops.truncate(8);
                        }
                    }
                    let has_email = grounded.values.iter().any(|v| v.kind == ValueKind::Email);
                    let has_phone = grounded.values.iter().any(|v| v.kind == ValueKind::Phone);
                    let target_ir = if has_email {
                        Some(format!(
                            "do(person.add(title=\"{}\"), person.save_contact_point(id=$1, kind=\"email\", value=@em1))",
                            escape_ir_str(person)
                        ))
                    } else if has_phone {
                        Some(format!(
                            "do(person.add(title=\"{}\"), person.save_contact_point(id=$1, kind=\"phone\", value=@p1))",
                            escape_ir_str(person)
                        ))
                    } else {
                        None
                    };
                    if let Some(target_ir) = target_ir {
                        out.push(RawExample {
                            slice: Slice::S10,
                            pair: None,
                            thread_id: None,
                            turn_index: None,
                            user_text,
                            ocr_lines,
                            image_card: Some((CardKind::BusinessCard, format!("CONTACT {person}"))),
                            ceix_hits: Vec::new(),
                            state,
                            catalog_override: None,
                            target_ir,
                            standard_catalog: true,
                            pre_grounded: Some(grounded),
                        });
                    }
                } else {
                    let user_text = match (i / 15) % 2 {
                        0 => format!("Save contact point from this business card for {person}"),
                        _ => format!("{lead} save {person}'s phone from this card"),
                    };
                    out.push(RawExample {
                        slice: Slice::S10,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines,
                        image_card: Some((CardKind::BusinessCard, format!("CONTACT {person}"))),
                        ceix_hits: vec![hit(&format!("p-v-{i}"), "person", person, true)],
                        state,
                        catalog_override: None,
                        target_ir:
                            "do(person.save_contact_point(id=@e1, kind=\"phone\", value=@p1))"
                                .to_owned(),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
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
                let user_text = match (i / 5) % 2 {
                    0 => format!("Schedule {event} from this appointment card"),
                    _ => format!("{lead} add {event} to my calendar from this card"),
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines,
                    image_card: Some((CardKind::AppointmentCard, format!("APPOINTMENT {event}"))),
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
                let user_text = match (i / 5) % 2 {
                    0 => format!("Schedule calendar event for this {city} ticket"),
                    _ => format!("{lead} add {event} to my calendar from this {city} ticket"),
                };
                out.push(RawExample {
                    slice: Slice::S10,
                    pair: None,
                    thread_id: None,
                    turn_index: None,
                    user_text,
                    ocr_lines,
                    image_card: Some((CardKind::Ticket, format!("TICKET {city}"))),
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
                if (i / 5) % 2 == 0 {
                    let code = 1200 + (i * 73) % 8500;
                    let prefix = match (i / 10) % 4 {
                        0 => "INFO",
                        1 => "WIFI",
                        2 => "GATE",
                        _ => "PIN",
                    };
                    let raw_lines = [format!("{prefix}: {note}"), format!("CODE: {code}")];
                    let ocr_lines: Vec<String> =
                        raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                    let body_text = raw_lines.join(" ");
                    let note_phrase = match (pool.split_tag, (i / 10) % 2) {
                        ("tr", 0) => "save this card as a note",
                        ("tr", _) => "write this down as a note",
                        ("va", 0) => "create a note from this photo",
                        ("va", _) => "record this card in my notes",
                        (_, 0) => "store this card in my notes",
                        _ => "keep this card in notes",
                    };
                    out.push(RawExample {
                        slice: Slice::S10,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text: note_phrase.to_owned(),
                        ocr_lines,
                        image_card: Some((CardKind::NoteCard, format!("NOTE {note}"))),
                        ceix_hits: Vec::new(),
                        state: SessionState {
                            scope_app: Some("notes".to_owned()),
                            ..SessionState::default()
                        },
                        catalog_override: None,
                        target_ir: format!(
                            "do(note.create(title=\"{}\", body=\"{}\"))",
                            escape_ir_str(note),
                            escape_ir_str(&body_text)
                        ),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                } else {
                    let raw_lines = [
                        format!("NOTE: {note}"),
                        format!("TODO: {task_title}"),
                        format!("DUE: {dt}"),
                    ];
                    let ocr_lines: Vec<String> =
                        raw_lines.iter().map(|l| inject_ocr_noise(l, rng)).collect();
                    let state = SessionState {
                        scope_app: Some("reminders".to_owned()),
                        ..SessionState::default()
                    };
                    let user_text = match (i / 10) % 2 {
                        0 => format!("Add a task from this card to {task}"),
                        _ => format!("{lead} remind me to {task} from this note card"),
                    };
                    out.push(RawExample {
                        slice: Slice::S10,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text,
                        ocr_lines,
                        image_card: Some((CardKind::NoteCard, format!("NOTE {note}"))),
                        ceix_hits: Vec::new(),
                        state,
                        catalog_override: None,
                        target_ir: format!(
                            "do(task.add(title=\"{}\", due=@d1))",
                            escape_ir_str(&task_title)
                        ),
                        standard_catalog: true,
                        pre_grounded: None,
                    });
                }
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
        let task_title = capitalize_first(task);
        let dt = pick_date(pool, i);
        let person = pick(pool.people_a, i);
        let city = pick(pool.places, i);

        if i % 3 == 0 {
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
                user_text: format!("Add a task to {task} for {city} due {dt}"),
                ocr_lines: Vec::new(),
                image_card: None,
                ceix_hits: Vec::new(),
                state,
                catalog_override: Some(mutated),
                target_ir: format!(
                    "do(todo_item.insert(heading=\"{}\", deadline=@d1))",
                    escape_ir_str(&task_title)
                ),
                standard_catalog: false,
                pre_grounded: None,
            });
        } else if i % 3 == 1 {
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
                user_text: format!("Had coffee with {person} in {city} on {dt}"),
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
        } else {
            let mut custom = base_catalog.clone();
            let sub = (i / 3) % 3;
            let when = if (i / 9) % 2 == 0 { "today" } else { dt };
            match sub {
                0 => {
                    let herb = match (pool.split_tag, (i / 9) % 3) {
                        ("tr", 0) => "basil pot",
                        ("tr", 1) => "rosemary bush",
                        ("tr", _) => "fern planter",
                        ("va", 0) => "mint planter",
                        ("va", 1) => "sage pot",
                        ("va", _) => "orchid pot",
                        (_, 0) => "thyme planter",
                        (_, 1) => "aloe pot",
                        _ => "cactus pot",
                    };
                    custom.actions.push(ActionCard {
                        op: "garden.log_care".to_owned(),
                        app: "garden".to_owned(),
                        command: "garden.log_care".to_owned(),
                        gloss: "record watering or fertilizing a garden plant".to_owned(),
                        destructive: false,
                        fields: vec![
                            FieldCard {
                                name: "item_id".to_owned(),
                                field_type: FieldType::EntityRef,
                                required: true,
                                cue: None,
                            },
                            FieldCard {
                                name: "action".to_owned(),
                                field_type: FieldType::Enum(vec![
                                    "water".to_owned(),
                                    "prune".to_owned(),
                                    "feed".to_owned(),
                                ]),
                                required: true,
                                cue: Some(
                                    "water(watered)|prune(trimmed)|feed(fertilized)".to_owned(),
                                ),
                            },
                            FieldCard {
                                name: "day".to_owned(),
                                field_type: FieldType::Date,
                                required: false,
                                cue: None,
                            },
                        ],
                    });
                    out.push(RawExample {
                        slice: Slice::S11,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text: format!("watered the {herb} {when}"),
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: vec![hit(&format!("gd-s11-{i}"), "garden_item", herb, true)],
                        state: SessionState {
                            scope_app: Some("garden".to_owned()),
                            ..SessionState::default()
                        },
                        catalog_override: Some(custom),
                        target_ir: "do(garden.log_care(item_id=@e1, action=water, day=@d1))"
                            .to_owned(),
                        standard_catalog: false,
                        pre_grounded: None,
                    });
                }
                1 => {
                    let companion = match (pool.split_tag, (i / 9) % 3) {
                        ("tr", 0) => "Milo",
                        ("tr", 1) => "Biscuit",
                        ("tr", _) => "Pepper",
                        ("va", 0) => "Otis",
                        ("va", 1) => "Hazel",
                        ("va", _) => "Waffles",
                        (_, 0) => "Ziggy",
                        (_, 1) => "Clover",
                        _ => "Mochi",
                    };
                    custom.actions.push(ActionCard {
                        op: "animal.log_dose".to_owned(),
                        app: "animals".to_owned(),
                        command: "animal.log_dose".to_owned(),
                        gloss: "record a medication or supplement dose for an animal".to_owned(),
                        destructive: false,
                        fields: vec![
                            FieldCard {
                                name: "animal_id".to_owned(),
                                field_type: FieldType::EntityRef,
                                required: true,
                                cue: None,
                            },
                            FieldCard {
                                name: "treatment".to_owned(),
                                field_type: FieldType::Enum(vec![
                                    "vitamin".to_owned(),
                                    "allergy".to_owned(),
                                    "joint".to_owned(),
                                ]),
                                required: true,
                                cue: Some(
                                    "vitamin(chew,vitamin)|allergy(allergy)|joint(joint)"
                                        .to_owned(),
                                ),
                            },
                            FieldCard {
                                name: "given_on".to_owned(),
                                field_type: FieldType::Date,
                                required: false,
                                cue: None,
                            },
                        ],
                    });
                    out.push(RawExample {
                        slice: Slice::S11,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text: format!("gave {companion} a vitamin chew {when}"),
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: vec![hit(&format!("an-s11-{i}"), "animal", companion, true)],
                        state: SessionState {
                            scope_app: Some("animals".to_owned()),
                            ..SessionState::default()
                        },
                        catalog_override: Some(custom),
                        target_ir:
                            "do(animal.log_dose(animal_id=@e1, treatment=vitamin, given_on=@d1))"
                                .to_owned(),
                        standard_catalog: false,
                        pre_grounded: None,
                    });
                }
                _ => {
                    let book = pick(pool.notes, i);
                    let pages = 20 + (i % 6) * 5;
                    custom.actions.push(ActionCard {
                        op: "book_log.record".to_owned(),
                        app: "reading".to_owned(),
                        command: "book_log.record".to_owned(),
                        gloss: "record pages read in a book".to_owned(),
                        destructive: false,
                        fields: vec![
                            FieldCard {
                                name: "book_id".to_owned(),
                                field_type: FieldType::EntityRef,
                                required: true,
                                cue: None,
                            },
                            FieldCard {
                                name: "pages".to_owned(),
                                field_type: FieldType::Number,
                                required: true,
                                cue: None,
                            },
                            FieldCard {
                                name: "on".to_owned(),
                                field_type: FieldType::Date,
                                required: false,
                                cue: None,
                            },
                        ],
                    });
                    out.push(RawExample {
                        slice: Slice::S11,
                        pair: None,
                        thread_id: None,
                        turn_index: None,
                        user_text: format!("read {pages} pages of {book} {when}"),
                        ocr_lines: Vec::new(),
                        image_card: None,
                        ceix_hits: vec![hit(&format!("bk-s11-{i}"), "book", book, true)],
                        state: SessionState {
                            scope_app: Some("reading".to_owned()),
                            ..SessionState::default()
                        },
                        catalog_override: Some(custom),
                        target_ir: "do(book_log.record(book_id=@e1, pages=@n1, on=@d1))".to_owned(),
                        standard_catalog: false,
                        pre_grounded: None,
                    });
                }
            }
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
        let lead = pick(pool.leadins, t);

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
            user_text: format!("{lead} show the next page of those {city} tasks"),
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
        let undos = split_undo_phrases(pool.split_tag);
        let st_undo = SessionState {
            last_undo_calls: vec![ActCall {
                op: "entity.trash".to_owned(),
                slots: BTreeMap::new(),
            }],
            last_undo_summary: Some(format!("Added {event}")),
            ..SessionState::default()
        };
        let undo_text = if t % 2 == 0 {
            pick(undos, t / 2).to_owned()
        } else {
            format!("Undo that {event} change in {city}")
        };
        out.push(RawExample {
            slice: Slice::S12,
            pair: None,
            thread_id: Some(tid.clone()),
            turn_index: Some(2),
            user_text: undo_text,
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
        let cancels = split_cancel_phrases(pool.split_tag);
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
                summary_lines: vec![format!("Schedule {event}")],
                pre_images: BTreeMap::new(),
            }),
            ..SessionState::default()
        };
        let cancel_text = if t % 2 == 0 {
            pick(cancels, t / 2).to_owned()
        } else {
            format!("Never mind, cancel the {event} draft for {city}")
        };
        out.push(RawExample {
            slice: Slice::S12,
            pair: None,
            thread_id: Some(tid.clone()),
            turn_index: Some(3),
            user_text: cancel_text,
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
            user_text: format!("{lead} update my {note} note with your last reply"),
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
            user_text: format!("Schedule {event} in {city} on the focused day"),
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
