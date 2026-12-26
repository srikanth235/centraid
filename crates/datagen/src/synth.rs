use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use base64::Engine as _;
use centraid_assist::gbnf::compile_gbnf;
use centraid_assist::lex::LexedTurn;
use centraid_assist::manifest::{ActionCard, FieldCard, FieldType};
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::prompt::{PromptContext, render_dynamic_prompt, render_static_prefix};
use centraid_assist::schema::{AssistSchema, ColType, TableDef};
use centraid_assist_eval::Slice;
use centraid_domain::chat_dialect::{SELECT_KW, eval_expr, eval_with, select_cols, select_where};
use serde::{Deserialize, Serialize};

use crate::gbnf::gbnf_accepts;
use crate::pools::{POOLS, SplitPool, pick};
use crate::rng::SeededRng;
use crate::templates::{bank, pick_str};
use crate::vision::{CardKind, inject_ocr_noise, render_synthetic_card_png_bytes};
use crate::weights::{RenderedTokens, render_weighted_tokens};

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
}

pub(crate) const TODAY_LINE: &str = "2026-06-15 Mon 10:00";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetRecord {
    pub id: String,
    pub split: Split,
    pub slice: Slice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_png: Option<String>,
    pub grammar: String,
    pub user_text: String,
    pub prompt: String,
    pub target_ir: String,
    pub render: RenderedTokens,
}

#[derive(Clone)]
pub(crate) struct RawSample {
    pub slice: Slice,
    pub user_text: String,
    pub prev_stmt: Option<String>,
    pub focus: Option<(String, String)>,
    pub pending: Option<String>,
    pub undo: Option<String>,
    pub extra_actions: Vec<ActionCard>,
    pub matches: Vec<centraid_assist::ground::VaultMatch>,
    pub ocr_lines: Vec<String>,
    pub image_card: Option<(CardKind, String)>,
    pub target_stmt: String,
}

impl RawSample {
    fn simple(slice: Slice, user_text: String, target_stmt: String) -> Self {
        Self {
            slice,
            user_text,
            prev_stmt: None,
            focus: None,
            pending: None,
            undo: None,
            extra_actions: Vec::new(),
            matches: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_stmt,
        }
    }
}

pub fn build_dataset(
    out_dir: &Path,
    seed: u64,
    forbidden_prompts: &BTreeSet<String>,
) -> Result<BTreeMap<String, usize>, String> {
    build_dataset_scaled(out_dir, seed, forbidden_prompts, false)
}

pub fn build_dataset_scaled(
    out_dir: &Path,
    seed: u64,
    forbidden_prompts: &BTreeSet<String>,
    smoke: bool,
) -> Result<BTreeMap<String, usize>, String> {
    let schema = AssistSchema::compiled();
    let mut split_counts = BTreeMap::new();
    let mut seen_train_val: BTreeSet<String> = BTreeSet::new();

    for split in [Split::Train, Split::Val, Split::Test] {
        let recs = generate_split_scaled(split, schema, seed, forbidden_prompts, smoke)?;
        for rec in &recs {
            let norm = normalize(&rec.user_text);
            if matches!(split, Split::Train | Split::Val) && !seen_train_val.insert(norm.clone()) {
                // Allow multiturn/state-conditioned repeats only when prompt differs; exact dup check below.
            }
            if forbidden_prompts.contains(&norm) {
                return Err(format!(
                    "overlap with heldout benchmark prompt in {}: {:?}",
                    rec.id, rec.user_text
                ));
            }
        }
        let repo_dir = match split {
            Split::Train | Split::Val => out_dir.join("train-repo"),
            Split::Test => out_dir.join("heldout-repo"),
        };
        fs::create_dir_all(&repo_dir).map_err(|e| e.to_string())?;
        let out_path = repo_dir.join(format!("{}.jsonl.zst", split.as_str()));
        let file = File::create(&out_path).map_err(|e| e.to_string())?;
        let mut enc = zstd::stream::write::Encoder::new(file, 3).map_err(|e| e.to_string())?;
        for rec in &recs {
            let line = serde_json::to_string(rec).map_err(|e| e.to_string())?;
            writeln!(enc, "{line}").map_err(|e| e.to_string())?;
        }
        enc.finish().map_err(|e| e.to_string())?;
        split_counts.insert(split.as_str().to_owned(), recs.len());
    }

    // Verify zero normalized utterance overlap between train and val/test.
    let train_texts = read_norm_texts(&out_dir.join("train-repo/train.jsonl.zst"))?;
    let val_texts = read_norm_texts(&out_dir.join("train-repo/val.jsonl.zst"))?;
    let test_texts = read_norm_texts(&out_dir.join("heldout-repo/test.jsonl.zst"))?;
    let overlap_tv: usize = val_texts.intersection(&train_texts).count();
    let overlap_tt: usize = test_texts.intersection(&train_texts).count();
    if overlap_tv > 0 || overlap_tt > 0 {
        return Err(format!(
            "split overlap detected: train-val={overlap_tv}, train-test={overlap_tt}"
        ));
    }

    Ok(split_counts)
}

#[derive(Debug, Clone, Deserialize)]
pub struct EvalCaseInput {
    pub id: String,
    pub slice: String,
    pub user_text: String,
    pub today_line: String,
    #[serde(default)]
    pub prev_stmt: Option<String>,
    #[serde(default)]
    pub focus: Option<(String, String)>,
    #[serde(default)]
    pub pending: Option<String>,
    #[serde(default)]
    pub undo: Option<String>,
    #[serde(default)]
    pub extra_actions: Vec<ActionCard>,
    #[serde(default)]
    pub matches: Vec<centraid_assist::ground::VaultMatch>,
    #[serde(default)]
    pub ocr_lines: Vec<String>,
    #[serde(default)]
    pub image_png: Option<String>,
    pub gold_stmt: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvalReadyRow {
    pub id: String,
    pub slice: String,
    pub user_text: String,
    pub prompt: String,
    pub grammar: String,
    pub target_ir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_png: Option<String>,
}

pub fn eval_prep(input_path: &Path, output_path: &Path) -> Result<usize, String> {
    let schema = AssistSchema::compiled();
    let prefix = render_static_prefix();
    let raw = fs::read_to_string(input_path)
        .map_err(|e| format!("read {}: {e}", input_path.display()))?;
    let mut out_lines = Vec::new();

    for (line_no, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let case: EvalCaseInput = serde_json::from_str(trimmed)
            .map_err(|e| format!("parse line {}: {e}", line_no + 1))?;
        let parsed = parse_statement(&case.gold_stmt)
            .map_err(|e| format!("parse gold on {} ({}): {e}", case.id, case.gold_stmt))?;
        let mut temp_schema = schema.clone();
        temp_schema.actions.extend(case.extra_actions.clone());
        validate_statement(&parsed, &temp_schema).map_err(|e| {
            format!(
                "schema validate gold on {} ({}): {e}",
                case.id, case.gold_stmt
            )
        })?;
        let lexed = LexedTurn::extract(&case.user_text, &case.ocr_lines, case.prev_stmt.as_deref());
        let grammar = compile_gbnf(
            schema,
            &lexed,
            &case.extra_actions,
            case.focus.as_ref().map(|(k, _)| k.as_str()),
            &case.matches,
        );
        if !gbnf_accepts(&grammar, &case.gold_stmt) {
            return Err(format!(
                "GBNF rejected gold on {} ({}) | user={:?}",
                case.id, case.gold_stmt, case.user_text
            ));
        }
        let dyn_prompt = render_dynamic_prompt(&PromptContext {
            today_line: &case.today_line,
            prev_stmt: case.prev_stmt.as_deref(),
            focus: case.focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
            pending: case.pending.as_deref(),
            undo: case.undo.as_deref(),
            extra_actions: &case.extra_actions,
            matches: &case.matches,
            ocr_lines: &case.ocr_lines,
            user_text: &case.user_text,
            image: case.image_png.is_some(),
        });
        let row = EvalReadyRow {
            id: case.id,
            slice: case.slice,
            user_text: case.user_text,
            prompt: format!("{prefix}{dyn_prompt}"),
            grammar,
            target_ir: case.gold_stmt,
            image_png: case.image_png,
        };
        out_lines.push(serde_json::to_string(&row).map_err(|e| e.to_string())?);
    }

    fs::write(output_path, out_lines.join("\n") + "\n")
        .map_err(|e| format!("write {}: {e}", output_path.display()))?;
    Ok(out_lines.len())
}

fn read_norm_texts(path: &Path) -> Result<BTreeSet<String>, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let dec = zstd::stream::read::Decoder::new(f).map_err(|e| e.to_string())?;
    let mut set = BTreeSet::new();
    for line in BufReader::new(dec).lines() {
        let l = line.map_err(|e| e.to_string())?;
        if l.trim().is_empty() {
            continue;
        }
        let rec: DatasetRecord = serde_json::from_str(&l).map_err(|e| e.to_string())?;
        set.insert(normalize(&rec.user_text));
    }
    Ok(set)
}

pub(crate) fn normalize(s: &str) -> String {
    s.split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn generate_raw_examples(
    split: Split,
    schema: &AssistSchema,
    master_seed: u64,
    forbidden_prompts: &BTreeSet<String>,
    smoke: bool,
) -> Result<Vec<RawSample>, String> {
    let salt = match split {
        Split::Train => 0x51A1_1111_u64,
        Split::Val => 0x51A1_2222_u64,
        Split::Test => 0x51A1_3333_u64,
    };
    let mut rng = SeededRng::new(master_seed ^ salt);
    let pool = &POOLS[match split {
        Split::Train => 0,
        Split::Val => 1,
        Split::Test => 2,
    }];

    let (
        per_action,
        per_table,
        n_temporal,
        n_scalar,
        n_groupby,
        n_order,
        n_hints,
        n_notes,
        n_bulk,
        n_multi,
        n_chat,
        n_locker,
        n_guides,
        n_vision,
        n_s11,
        n_tier1,
        n_contrastives,
    ) = if smoke {
        (
            1usize, 1usize, 6usize, 5, 4, 5, 9, 5, 6, 16, 14, 3, 4, 4, 4, 8, 8,
        )
    } else {
        match split {
            Split::Train => (
                6usize, 25usize, 480usize, 144, 210, 200, 200, 150, 160, 600, 360, 150, 40, 180,
                160, 660, 630,
            ),
            Split::Val | Split::Test => (
                1usize, 3usize, 48usize, 18, 21, 20, 20, 15, 16, 64, 36, 20, 8, 24, 36, 66, 63,
            ),
        }
    };

    let mut raw = Vec::new();
    build_actions(pool, schema, per_action, &mut raw);
    build_tier1_casual_actions(pool, n_tier1, &mut raw);
    build_read_contrastives(pool, n_contrastives, &mut raw);
    build_tables(pool, schema, per_table, &mut raw);
    build_temporal_contrastives(pool, n_temporal, &mut raw);
    build_scalar_math_dates(pool, n_scalar, &mut raw);
    build_groupby_comparisons(pool, n_groupby, &mut raw);
    build_order_limit(pool, n_order, &mut raw);
    build_hint_resolution(pool, n_hints, &mut raw);
    build_note_ops(pool, n_notes, &mut raw);
    build_bulk_and_chains(pool, n_bulk, &mut raw);
    build_multiturn(pool, n_multi, &mut raw);
    build_chat_and_refusals(pool, n_chat, &mut raw);
    build_locker(pool, n_locker, &mut raw);
    build_guides(pool, schema, n_guides, &mut raw);
    build_vision(pool, n_vision, &mut rng, &mut raw);
    build_schema_mutations(pool, n_s11, &mut raw);
    let n_v24 = if smoke {
        36usize
    } else if matches!(split, Split::Train) {
        1200usize
    } else {
        144usize
    };
    build_v24_grounded_and_contrastives(pool, n_v24, &mut rng, &mut raw);
    let n_v25 = if smoke {
        36usize
    } else if matches!(split, Split::Train) {
        1200usize
    } else {
        144usize
    };
    build_v25_contrastives_and_paraphrases(pool, n_v25, &mut rng, &mut raw);
    let n_v26 = if smoke {
        48usize
    } else if matches!(split, Split::Train) {
        1600usize
    } else {
        192usize
    };
    build_v26_multi_turn_and_semantics(pool, n_v26, &mut rng, &mut raw);

    let mut out = Vec::with_capacity(raw.len());
    let mut seen_utterances = BTreeSet::new();
    for (idx, mut ex) in raw.into_iter().enumerate() {
        if ex.matches.is_empty() && ex.image_card.is_none() && idx % 100 < 35 {
            ex.matches = random_distractor_matches(pool, &mut rng, &ex.user_text);
        }
        diversify_style(pool, idx, &mut ex);
        if idx % 10 < 7 {
            ex.user_text = naturalize_casing(&ex.user_text);
        }
        let norm = normalize(&ex.user_text);
        if forbidden_prompts.contains(&norm) {
            continue;
        }
        if ex.prev_stmt.is_none() && ex.focus.is_none() && !seen_utterances.insert(norm) {
            for attempt in 0..8usize {
                let candidate = dedup_utterance(pool, &ex.user_text, idx + attempt * 13);
                let cased = if idx % 10 < 7 {
                    naturalize_casing(&candidate)
                } else {
                    candidate.to_ascii_lowercase()
                };
                let cand_norm = normalize(&cased);
                if !forbidden_prompts.contains(&cand_norm) && seen_utterances.insert(cand_norm) {
                    ex.user_text = cased;
                    break;
                }
                if attempt == 7 {
                    ex.user_text = cased;
                }
            }
        }
        let parsed = parse_statement(&ex.target_stmt).map_err(|e| {
            format!(
                "datagen parse fail on {} ({}): {e}",
                ex.user_text, ex.target_stmt
            )
        })?;
        let mut temp_schema = schema.clone();
        temp_schema.actions.extend(ex.extra_actions.clone());
        validate_statement(&parsed, &temp_schema).map_err(|e| {
            format!(
                "datagen schema fail on {} ({}): {e}",
                ex.user_text, ex.target_stmt
            )
        })?;
        out.push(ex);
    }
    Ok(out)
}

pub fn generate_split(
    split: Split,
    schema: &AssistSchema,
    master_seed: u64,
    forbidden_prompts: &BTreeSet<String>,
) -> Result<Vec<DatasetRecord>, String> {
    generate_split_scaled(split, schema, master_seed, forbidden_prompts, false)
}

pub fn generate_split_scaled(
    split: Split,
    schema: &AssistSchema,
    master_seed: u64,
    forbidden_prompts: &BTreeSet<String>,
    smoke: bool,
) -> Result<Vec<DatasetRecord>, String> {
    let raw = generate_raw_examples(split, schema, master_seed, forbidden_prompts, smoke)?;
    let prefix = render_static_prefix();
    let mut records = Vec::with_capacity(raw.len());

    for ex in raw {
        let lexed = LexedTurn::extract(&ex.user_text, &ex.ocr_lines, ex.prev_stmt.as_deref());
        let grammar = compile_gbnf(
            schema,
            &lexed,
            &ex.extra_actions,
            ex.focus.as_ref().map(|(k, _)| k.as_str()),
            &ex.matches,
        );
        if !gbnf_accepts(&grammar, &ex.target_stmt) {
            return Err(format!(
                "GBNF rejected {} | user={:?} | numbers={:?} money={:?}",
                ex.target_stmt, ex.user_text, lexed.numbers, lexed.money
            ));
        }

        let mut dyn_prompt = render_dynamic_prompt(&PromptContext {
            today_line: TODAY_LINE,
            prev_stmt: ex.prev_stmt.as_deref(),
            focus: ex.focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
            pending: ex.pending.as_deref(),
            undo: ex.undo.as_deref(),
            extra_actions: &ex.extra_actions,
            matches: &ex.matches,
            ocr_lines: &ex.ocr_lines,
            user_text: &ex.user_text,
            image: ex.image_card.is_some(),
        });
        if ex.image_card.is_some() {
            let body = dyn_prompt
                .strip_prefix("<|im_start|>user\n<__media__>")
                .ok_or("missing trusted image slot in rendered user turn")?;
            dyn_prompt =
                format!("<|im_start|>user\n<|vision_start|><|image_pad|><|vision_end|>{body}");
        }
        let prompt = format!("{prefix}{dyn_prompt}");
        let render = render_weighted_tokens(&prompt, &ex.target_stmt)
            .map_err(|e| format!("tokenize {}: {e}", ex.target_stmt))?;
        if render.input_ids.len() > 3850 {
            return Err(format!(
                "token length {} exceeds headroom on {}",
                render.input_ids.len(),
                ex.user_text
            ));
        }

        let image_png = ex.image_card.as_ref().map(|(kind, label)| {
            let bytes = render_synthetic_card_png_bytes(*kind, label, &ex.ocr_lines)
                .expect("synthetic card png");
            base64::engine::general_purpose::STANDARD.encode(bytes)
        });

        let id = format!(
            "assist_{}_{}_{:05}",
            split.as_str(),
            ex.slice.as_str(),
            records.len() + 1
        );
        records.push(DatasetRecord {
            id,
            split,
            slice: ex.slice,
            image_png,
            grammar,
            user_text: ex.user_text,
            prompt,
            target_ir: ex.target_stmt,
            render,
        });
    }

    Ok(records)
}

fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

fn build_actions(
    pool: &SplitPool,
    schema: &AssistSchema,
    per_action: usize,
    out: &mut Vec<RawSample>,
) {
    let b = bank();
    for (a_idx, card) in schema.actions.iter().enumerate() {
        let stems = b.actions.get(&card.op);
        for v in 0..per_action {
            let salt = a_idx * 31 + v;
            let lead = pick(pool.leadins, salt);
            let stem = stems
                .map(|s| pick_str(s, salt).to_owned())
                .unwrap_or_else(|| card.gloss.clone());
            let mut phrase = Vec::new();
            let mut args = Vec::new();

            for (f_idx, f) in card.fields.iter().enumerate() {
                if f.name == "shift" {
                    if v % 3 == 0 {
                        let hrs = pick(&["2", "3", "1"], salt);
                        phrase.push(format!("by {hrs} hours"));
                        args.push(("shift".to_owned(), format!("interval '{hrs} hours'")));
                    }
                    continue;
                }
                if f.name == "items" && matches!(f.field_type, FieldType::Set) {
                    let it1 = pick(pool.append_items, salt);
                    let it2 = pick(pool.append_items, salt + 3);
                    if v % 2 == 0 {
                        phrase.push(format!("{it1} and {it2}"));
                        args.push(("items".to_owned(), format!("[{}, {}]", sq(it1), sq(it2))));
                    } else {
                        phrase.push(it1.to_owned());
                        args.push(("items".to_owned(), format!("[{}]", sq(it1))));
                    }
                    continue;
                }
                if !f.required && (f_idx + v) % 2 == 1 {
                    continue;
                }
                match &f.field_type {
                    FieldType::EntityRef => {
                        let (_kind, title) =
                            sample_entity(pool, &card.op, &f.name, &card.app, salt + f_idx);
                        phrase.push(format!("for {title}"));
                        args.push((f.name.clone(), format!("ref({})", sq(&title))));
                    }
                    FieldType::Money => {
                        if (salt + f_idx) % 3 == 0 {
                            let num = pick(pool.numbers, salt + f_idx);
                            phrase.push(format!("{num} dollars"));
                            args.push((f.name.clone(), num.to_owned()));
                        } else {
                            let amt = pick(pool.amounts, salt + f_idx);
                            phrase.push(amt.to_owned());
                            args.push((f.name.clone(), sq(amt)));
                        }
                    }
                    FieldType::Number => {
                        let num = pick(pool.numbers, salt + f_idx);
                        phrase.push(format!("{} {num}", f.name.replace('_', " ")));
                        args.push((f.name.clone(), num.to_owned()));
                    }
                    FieldType::Date => {
                        let (nat, expr) = pick_temporal(salt + f_idx);
                        phrase.push(nat.to_owned());
                        args.push((f.name.clone(), format!("at({})", sq(expr))));
                    }
                    FieldType::Phone => {
                        let ph = pick(pool.phones, salt + f_idx);
                        phrase.push(format!("phone {ph}"));
                        args.push((f.name.clone(), sq(ph)));
                    }
                    FieldType::Email => {
                        let em = pick(pool.emails, salt + f_idx);
                        phrase.push(format!("email {em}"));
                        args.push((f.name.clone(), sq(em)));
                    }
                    FieldType::ContactValue => {
                        if (salt + f_idx) % 2 == 0 {
                            let ph = pick(pool.phones, salt + f_idx);
                            phrase.push(ph.to_owned());
                            args.push((f.name.clone(), sq(ph)));
                        } else {
                            let em = pick(pool.emails, salt + f_idx);
                            phrase.push(em.to_owned());
                            args.push((f.name.clone(), sq(em)));
                        }
                    }
                    FieldType::Bool => {
                        let b = (salt + f_idx) % 2 == 0;
                        phrase.push(if b {
                            format!("with {}", f.name)
                        } else {
                            format!("without {}", f.name)
                        });
                        args.push((f.name.clone(), b.to_string()));
                    }
                    FieldType::Enum(vals) if !vals.is_empty() => {
                        let chosen = &vals[(salt + f_idx) % vals.len()];
                        phrase.push(chosen.replace('_', " "));
                        args.push((f.name.clone(), chosen.clone()));
                    }
                    FieldType::Enum(_) => {}
                    FieldType::Set => {
                        let merch = pick(pool.merchants, salt + f_idx);
                        phrase.push(format!("at {merch}"));
                        args.push((
                            f.name.clone(),
                            format!(
                                "({SELECT_KW} id FROM transactions WHERE about({}))",
                                sq(merch)
                            ),
                        ));
                    }
                    FieldType::Text => {
                        let txt = sample_text(pool, &f.name, &card.app, salt + f_idx);
                        phrase.push(txt.clone());
                        args.push((f.name.clone(), sq(&txt)));
                    }
                }
            }

            if args.is_empty() && !card.fields.is_empty() {
                continue;
            }
            let arg_str: Vec<String> = args.iter().map(|(k, v)| format!("{k}={v}")).collect();
            let stmt = format!("do({}({}))", card.op, arg_str.join(", "));
            let user_text = if phrase.is_empty() {
                format!("{lead} {stem}")
            } else {
                format!("{lead} {stem} {}", phrase.join(" "))
            };
            let ex = RawSample::simple(Slice::S1, user_text, stmt);
            out.push(ex);
        }
    }

    let due_only_count = per_action * 2;
    for i in 0..due_only_count {
        let lead = pick(pool.leadins, i);
        let (nat, expr) = pick_temporal(i);
        let ask = split_phrase(
            pool,
            &["remind me", "set a reminder for"],
            &["ping me", "add a reminder"],
            &["alert me", "create a reminder for"],
            i,
        );
        out.push(RawSample::simple(
            Slice::S4,
            format!("{lead} {ask} {nat}"),
            format!("do(task.add(due=at({})))", sq(expr)),
        ));
    }
}

fn build_tables(
    pool: &SplitPool,
    schema: &AssistSchema,
    per_table: usize,
    out: &mut Vec<RawSample>,
) {
    for (t_idx, table) in schema.tables.iter().enumerate() {
        for v in 0..per_table {
            let salt = t_idx * 43 + v;
            let lead = pick(pool.leadins, salt);
            let target_noun = if table.name == "vault" {
                "anything"
            } else {
                table.name.as_str()
            };
            let (user_text, stmt) = if table.name == "vault" {
                let topic = sample_topic(pool, &table.kind_id, salt);
                let ask = split_phrase(
                    pool,
                    &["search everything about", "find anything about"],
                    &[
                        "anything across the vault about",
                        "where do things stand on",
                    ],
                    &["look everywhere for", "status across everything for"],
                    salt,
                );
                (
                    format!("{lead} {ask} {topic}"),
                    format!("{SELECT_KW} * FROM vault WHERE about({})", sq(&topic)),
                )
            } else {
                match v % 5 {
                    0 => (
                        format!("{lead} show my {target_noun}"),
                        format!("{SELECT_KW} * FROM {}", table.name),
                    ),
                    1 => (
                        format!("{lead} how many {target_noun} do i have"),
                        format!("{SELECT_KW} count(*) FROM {}", table.name),
                    ),
                    2 if table.searchable => {
                        let topic = sample_topic(pool, &table.kind_id, salt);
                        (
                            format!("{lead} find {target_noun} about {topic}"),
                            format!(
                                "{SELECT_KW} * FROM {} WHERE about({})",
                                table.name,
                                sq(&topic)
                            ),
                        )
                    }
                    3 if table.primary_date.is_some() => {
                        let (nat, expr) = pick_temporal(salt);
                        (
                            format!("{lead} show {target_noun} for {nat}"),
                            format!(
                                "{SELECT_KW} * FROM {} WHERE during({})",
                                table.name,
                                sq(expr)
                            ),
                        )
                    }
                    _ => build_table_typed_filter(pool, table, salt, lead),
                }
            };
            out.push(RawSample::simple(Slice::S1, user_text, stmt));
        }
    }
}

fn build_table_typed_filter(
    _pool: &SplitPool,
    table: &TableDef,
    salt: usize,
    lead: &str,
) -> (String, String) {
    for col in &table.columns {
        if let ColType::Enum(vals) = col.ty
            && !vals.is_empty()
        {
            let chosen = vals[salt % vals.len()];
            return (
                format!(
                    "{lead} show {} where {} is {}",
                    table.name,
                    col.name,
                    chosen.replace('_', " ")
                ),
                format!(
                    "{SELECT_KW} * FROM {} WHERE {} = {}",
                    table.name,
                    col.name,
                    sq(chosen)
                ),
            );
        }
    }
    if table.columns.iter().any(|c| c.name == "starred") {
        return (
            format!("{lead} show my starred {}", table.name),
            format!("{SELECT_KW} * FROM {} WHERE starred = true", table.name),
        );
    }
    (
        format!("{lead} list all {}", table.name),
        format!("{SELECT_KW} * FROM {}", table.name),
    )
}

fn build_temporal_contrastives(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    const PAST_WD: &[(&str, &str)] = &[
        ("monday", "last monday"),
        ("mon", "last monday"),
        ("tuesday", "last tuesday"),
        ("tues", "last tuesday"),
        ("wednesday", "last wednesday"),
        ("wed", "last wednesday"),
        ("thursday", "last thursday"),
        ("thurs", "last thursday"),
        ("friday", "last friday"),
        ("fri", "last friday"),
        ("saturday", "last saturday"),
        ("sunday", "last sunday"),
    ];
    const FUTURE_WD: &[(&str, &str)] = &[
        ("monday", "monday"),
        ("mon", "monday"),
        ("tuesday", "tuesday"),
        ("tues", "tuesday"),
        ("wednesday", "wednesday"),
        ("wed", "wednesday"),
        ("thursday", "thursday"),
        ("thurs", "thursday"),
        ("friday", "friday"),
        ("fri", "friday"),
        ("saturday", "saturday"),
        ("this sat", "saturday"),
        ("sunday", "sunday"),
    ];
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let task = cap_first(pick(pool.tasks, i));
        let event = pick(pool.events, i);
        let (u, s) = match i % 12 {
            0 => {
                let (w1, l1) = PAST_WD[i % PAST_WD.len()];
                let (w2, l2) = PAST_WD[(i + 2) % PAST_WD.len()];
                (
                    format!("{lead} did i walk more on {w1} or {w2}?"),
                    format!(
                        "{SELECT_KW} day, value FROM daily_figures WHERE metric = 'steps' AND (during({}) OR during({}))",
                        sq(l1),
                        sq(l2)
                    ),
                )
            }
            1 => {
                let (w, l) = PAST_WD[i % PAST_WD.len()];
                (
                    format!("{lead} how much did i spend on {w}?"),
                    format!(
                        "{SELECT_KW} sum(amount) FROM transactions WHERE flow = 'spending' AND during({})",
                        sq(l)
                    ),
                )
            }
            2 => {
                let (w, fut) = FUTURE_WD[i % FUTURE_WD.len()];
                (
                    format!("{lead} remind me to {task} on {w} morning"),
                    format!(
                        "do(task.add(title={}, due=at({})))",
                        sq(&task),
                        sq(&format!("{fut} morning"))
                    ),
                )
            }
            3 => {
                let (w, fut) = FUTURE_WD[i % FUTURE_WD.len()];
                let ex = RawSample::simple(
                    Slice::S1,
                    format!("{lead} move {event} to {w} at 3pm"),
                    format!(
                        "do(event.edit(id=ref({}), starts=at({})))",
                        sq(event),
                        sq(&format!("{fut} 15:00"))
                    ),
                );
                out.push(ex);
                continue;
            }
            4 => {
                let lead_opt = if i % 2 == 0 {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let ph = split_phrase(
                    pool,
                    &[
                        "whats on the day after tomorrow?",
                        "events for the day after tomorrow",
                        "anything on for the day after tomorrow?",
                    ],
                    &[
                        "plans on day after tomorrow?",
                        "schedule day after tomorrow",
                        "anything booked for the day after tomorrow?",
                    ],
                    &[
                        "show day after tomorrow calendar",
                        "busy day after tomorrow?",
                        "what do i have the day after tomorrow?",
                    ],
                    i,
                );
                (
                    format!("{lead_opt}{ph}"),
                    format!("{SELECT_KW} * FROM events WHERE during('day after tomorrow')"),
                )
            }
            5 => {
                let lead_opt = if i % 2 == 0 {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let ph = split_phrase(
                    pool,
                    &[
                        "what happened the day before yesterday?",
                        "events day before yesterday",
                    ],
                    &[
                        "schedule from day before yesterday",
                        "check day before yesterday",
                    ],
                    &[
                        "show day before yesterday calendar",
                        "what was on day before yesterday?",
                    ],
                    i,
                );
                (
                    format!("{lead_opt}{ph}"),
                    format!("{SELECT_KW} * FROM events WHERE during('day before yesterday')"),
                )
            }
            6 => {
                let lead_opt = if i % 2 == 0 {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let ph = split_phrase(
                    pool,
                    &[
                        "how much did i spend this year?",
                        "total spending this year",
                    ],
                    &["yearly spend so far?", "total expenses for this year"],
                    &[
                        "sum of outflows this year",
                        "how much spent across this year?",
                    ],
                    i,
                );
                (
                    format!("{lead_opt}{ph}"),
                    format!(
                        "{SELECT_KW} sum(amount) FROM transactions WHERE flow = 'spending' AND during('this year')"
                    ),
                )
            }
            7 => {
                let lead_opt = if i % 2 == 0 {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                if i % 24 < 12 {
                    let ph = split_phrase(
                        pool,
                        &[
                            "mean sleep over the past 7 days?",
                            "average sleep past 7 days",
                        ],
                        &["my average sleep last 7 days", "sleep avg for past 7 days"],
                        &[
                            "typical sleep past 7 days",
                            "how long did i sleep on average past 7 days?",
                        ],
                        i,
                    );
                    (
                        format!("{lead_opt}{ph}"),
                        format!(
                            "{SELECT_KW} avg(value) FROM daily_figures WHERE metric = 'sleep_min' AND during('past 7 days')"
                        ),
                    )
                } else {
                    let ph = split_phrase(
                        pool,
                        &[
                            "how much sleep did i average last week?",
                            "mean sleep over the last week",
                        ],
                        &[
                            "sleep average for last week",
                            "whats my average sleep last week?",
                        ],
                        &[
                            "avg sleep duration last week",
                            "average hours slept over last week?",
                        ],
                        i,
                    );
                    (
                        format!("{lead_opt}{ph}"),
                        format!(
                            "{SELECT_KW} avg(value) FROM daily_figures WHERE metric = 'sleep_min' AND during('last week')"
                        ),
                    )
                }
            }
            8 => {
                let lead_opt = if i % 2 == 0 {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let dom = 1 + (i % 28);
                let suf = match dom % 10 {
                    1 if dom != 11 => "st",
                    2 if dom != 12 => "nd",
                    3 if dom != 13 => "rd",
                    _ => "th",
                };
                let ph = split_phrase(
                    pool,
                    &[
                        "events on the",
                        "whats scheduled on the",
                        "do i have anything on the",
                    ],
                    &[
                        "plans for the",
                        "calendar on the",
                        "anything on my calendar on the",
                    ],
                    &[
                        "anything booked on the",
                        "meetings on the",
                        "anything happening on the",
                    ],
                    i,
                );
                (
                    format!("{lead_opt}{ph} {dom}{suf}?"),
                    format!("{SELECT_KW} * FROM events WHERE during('day {dom}')"),
                )
            }
            9 => {
                let (w, fut) = FUTURE_WD[i % FUTURE_WD.len()];
                let ph = split_phrase(
                    pool,
                    &["am i free on", "whats on my calendar"],
                    &["any meetings on", "do i have anything on"],
                    &["whats booked for", "schedule for"],
                    i,
                );
                (
                    format!("{lead} {ph} {w}?"),
                    format!("{SELECT_KW} * FROM events WHERE during({})", sq(fut)),
                )
            }
            10 => {
                let ph = split_phrase(
                    pool,
                    &["steps yesterday?", "step count yesterday"],
                    &["how far did i walk yesterday?", "steps logged yesterday"],
                    &["yesterday walking steps?", "total steps from yesterday"],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!(
                        "{SELECT_KW} day, value FROM daily_figures WHERE metric = 'steps' AND during('yesterday')"
                    ),
                )
            }
            _ => {
                let lead_opt = if i % 2 == 0 {
                    String::new()
                } else {
                    format!("{lead} ")
                };
                let ph = split_phrase(
                    pool,
                    &["show overdue tasks", "which tasks are overdue?"],
                    &["list past due reminders", "any overdue reminders?"],
                    &["overdue todos right now", "what reminders are late?"],
                    i,
                );
                (
                    format!("{lead_opt}{ph}"),
                    format!("{SELECT_KW} * FROM tasks WHERE status = 'open' AND during('overdue')"),
                )
            }
        };
        out.push(RawSample::simple(Slice::S1, u, s));
    }
}

fn build_scalar_math_dates(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    let split_off = match pool.split_tag {
        "tr" => 0usize,
        "va" => 1,
        _ => 2,
    };
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let lead_opt = if i % 2 == 0 {
            String::new()
        } else {
            format!("{lead} ")
        };
        let (u, s) = match i % 9 {
            0 => {
                let p = 4 + ((i * 3 + split_off) % 45);
                let w = 100 + ((i * 37 + split_off * 13) % 9000);
                let ph = split_phrase(
                    pool,
                    &["what is", "calculate", "compute"],
                    &["find", "work out", "how much is"],
                    &["whats", "figure out", "tell me"],
                    i,
                );
                let pct_word = split_phrase(
                    pool,
                    &["percent of", "% of", "percent on"],
                    &["pct of", "percent of", "per cent of"],
                    &["% out of", "percent out of", "percent of"],
                    i / 3,
                );
                (
                    format!("{lead_opt}{ph} {p} {pct_word} {w}?"),
                    eval_expr(&format!("{p}% * {w}")),
                )
            }
            1 => {
                let a = 200 + ((i * 41 + split_off * 17) % 5000);
                let b = 2 + ((i * 3 + split_off) % 8);
                let ph = split_phrase(pool, &["divide"], &["split"], &["what is"], i);
                let prep = split_phrase(pool, &["by"], &["into"], &["divided by"], i);
                (
                    format!("{lead_opt}{ph} {a} {prep} {b}"),
                    eval_expr(&format!("{a} / {b}")),
                )
            }
            2 => {
                let a = 150 + ((i * 19 + split_off * 11) % 2000);
                let b = 10 + ((i * 3 + split_off) % 25);
                let conj = split_phrase(
                    pool,
                    &["plus", "with"],
                    &["increased by", "add"],
                    &["and another", "plus extra"],
                    i,
                );
                let pct = split_phrase(
                    pool,
                    &["percent", "%"],
                    &["pct", "percent added"],
                    &["per cent", "percent more"],
                    i / 2,
                );
                (
                    format!("{lead_opt}{a} {conj} {b} {pct}"),
                    eval_expr(&format!("{a} + {b}% * {a}")),
                )
            }
            3 => {
                let (nat, expr) = match i % 5 {
                    0 => ("christmas day", "christmas"),
                    1 => ("christmas this year", "christmas"),
                    2 => ("new years day", "new year"),
                    3 => ("new years eve", "new years eve"),
                    _ => ("2026-12-31", "2026-12-31"),
                };
                let ask = split_phrase(
                    pool,
                    &["what day of week is", "what day falls on"],
                    &["which weekday does", "weekday of"],
                    &["day of the week for", "what weekday is"],
                    i,
                );
                let tail = if ask.contains("does") {
                    " fall on?"
                } else {
                    "?"
                };
                (
                    format!("{lead_opt}{ask} {nat}{tail}"),
                    eval_expr(&format!("weekday(date({}))", sq(expr))),
                )
            }
            4 => {
                let (nat, expr) = pick_clock_window(i);
                let ask = split_phrase(
                    pool,
                    &["am i open", "am i free"],
                    &["is my calendar clear", "any conflict"],
                    &["do i have a conflict", "is time free"],
                    i,
                );
                (
                    format!("{lead_opt}{ask} {nat}?"),
                    format!("{SELECT_KW} free_at({})", sq(expr)),
                )
            }
            5 => {
                let ask = split_phrase(
                    pool,
                    &["what is today's date", "what date is it today"],
                    &["tell me today's date", "what day and date is today"],
                    &["whats today's date", "what is the date today"],
                    i,
                );
                (format!("{lead_opt}{ask}?"), eval_expr("today()"))
            }
            6 => {
                let (nat, expr) = match i % 5 {
                    0 => ("christmas", "christmas"),
                    1 => ("christmas eve", "christmas eve"),
                    2 => ("new year's day", "new year"),
                    3 => ("new years eve", "new years eve"),
                    _ => ("2026-12-31", "2026-12-31"),
                };
                let ask = split_phrase(
                    pool,
                    &["how many days until", "days left until"],
                    &["how many days till", "count the days until"],
                    &["how many days away is", "days remaining to"],
                    i,
                );
                (
                    format!("{lead_opt}{ask} {nat}?"),
                    eval_expr(&format!("date({}) - today()", sq(expr))),
                )
            }
            7 => {
                let n = 2 + ((i * 5 + split_off) % 30);
                let (unit_nat, unit_sql) = match i % 2 {
                    0 => ("days", "days"),
                    _ => ("weeks", "weeks"),
                };
                let n_clamped = if unit_sql == "days" { n } else { 1 + (n % 6) };
                let (base_nat, base_sql) = match (i / 3) % 3 {
                    0 => ("today", "today"),
                    1 => ("tomorrow", "tomorrow"),
                    _ => ("monday", "monday"),
                };
                let ask = split_phrase(
                    pool,
                    &["what date is", "what day is"],
                    &["which date falls", "date for"],
                    &["tell me the date", "what will the date be"],
                    i,
                );
                let expr = if base_sql == "today" {
                    format!("today() + {n_clamped} {unit_sql}")
                } else {
                    format!("date({}) + {n_clamped} {unit_sql}", sq(base_sql))
                };
                (
                    format!("{lead_opt}{ask} {n_clamped} {unit_nat} from {base_nat}?"),
                    eval_expr(&expr),
                )
            }
            _ => {
                const PAIRS: &[(&str, &str, &str, &str)] = &[
                    ("km", "kilometers", "mi", "miles"),
                    ("mi", "miles", "km", "km"),
                    ("m", "meters", "ft", "feet"),
                    ("cm", "cm", "in", "inches"),
                    ("kg", "kg", "lb", "pounds"),
                    ("lb", "pounds", "kg", "kg"),
                    ("g", "grams", "oz", "ounces"),
                    ("l", "liters", "ml", "ml"),
                    ("cup", "cups", "ml", "ml"),
                    ("fl_oz", "fl oz", "ml", "ml"),
                    ("c", "celsius", "f", "fahrenheit"),
                    ("f", "fahrenheit", "c", "celsius"),
                ];
                let (from_u, from_w, to_u, to_w) = PAIRS[i % PAIRS.len()];
                let val = 2 + ((i * 7 + split_off * 3) % 120);
                let ask = split_phrase(
                    pool,
                    &["convert", "how much is"],
                    &["what is", "change"],
                    &["turn", "express"],
                    i,
                );
                let prep = if ask == "convert" || ask == "change" || ask == "turn" {
                    "to"
                } else {
                    "in"
                };
                (
                    format!("{lead_opt}{ask} {val} {from_w} {prep} {to_w}?"),
                    eval_expr(&format!("{val} {from_u} in {to_u}")),
                )
            }
        };
        out.push(RawSample::simple(Slice::S1, u, s));
    }
}

fn build_groupby_comparisons(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let c1 = pick(pool.categories, i);
        let c2 = pick(pool.categories, i + 3);
        let (nat, expr) = pick_temporal(i);
        let (u, s) = match i % 3 {
            0 => (
                format!("{lead} did i spend more on {c1} or {c2} {nat}?"),
                format!(
                    "{SELECT_KW} category, sum(amount) FROM transactions WHERE (about({}) OR about({})) AND during({}) GROUP BY category",
                    sq(c1),
                    sq(c2),
                    sq(expr)
                ),
            ),
            1 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "break down my spending by category",
                        "spending totals per category",
                    ],
                    &[
                        "group my expenses by category",
                        "category breakdown of spending",
                    ],
                    &[
                        "total spend for each category",
                        "summarize outflows by category",
                    ],
                    i,
                );
                (
                    format!("{lead} {ph} {nat}"),
                    format!(
                        "{SELECT_KW} category, sum(amount) FROM transactions WHERE flow = 'spending' AND during({}) GROUP BY category",
                        sq(expr)
                    ),
                )
            }
            _ => {
                let ph = split_phrase(
                    pool,
                    &[
                        "how many tasks in each status do i have?",
                        "count reminders grouped by status",
                    ],
                    &[
                        "break down my tasks by status",
                        "number of todos per status",
                    ],
                    &[
                        "summarize tasks by status",
                        "how many tasks per status right now?",
                    ],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!("{SELECT_KW} status, count(*) FROM tasks GROUP BY status"),
                )
            }
        };
        out.push(RawSample::simple(Slice::S1, u, s));
    }
}

fn split_phrase<'a>(
    pool: &SplitPool,
    tr: &[&'a str],
    va: &[&'a str],
    te: &[&'a str],
    i: usize,
) -> &'a str {
    let slice = match pool.split_tag {
        "tr" => tr,
        "va" => va,
        _ => te,
    };
    slice[i % slice.len()]
}

fn build_order_limit(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let (u, s) = match i % 5 {
            0 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "what is my largest purchase this year?",
                        "show my priciest expense this year",
                    ],
                    &[
                        "which spending entry was highest this year?",
                        "find my biggest outflow this year",
                    ],
                    &[
                        "what was my top spend item this year?",
                        "show highest purchase this year",
                    ],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!(
                        "{SELECT_KW} * FROM transactions WHERE flow = 'spending' AND during('this year') ORDER BY amount DESC LIMIT 1"
                    ),
                )
            }
            1 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "show my top 3 expenses this month",
                        "list 3 highest purchases this month",
                    ],
                    &[
                        "which 3 items cost most this month?",
                        "find top 3 outgoings this month",
                    ],
                    &[
                        "3 biggest spends this month",
                        "show 3 costliest transactions this month",
                    ],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!(
                        "{SELECT_KW} * FROM transactions WHERE flow = 'spending' AND during('this month') ORDER BY amount DESC LIMIT 3"
                    ),
                )
            }
            2 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "show the newest picture i saved",
                        "what is the most recent photo?",
                    ],
                    &[
                        "find the latest picture in photos",
                        "which photo is newest?",
                    ],
                    &["most recent snapshot in gallery", "grab my newest photo"],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!("{SELECT_KW} * FROM photos ORDER BY taken DESC LIMIT 1"),
                )
            }
            3 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "list open tasks sorted by due date",
                        "order my pending reminders by deadline",
                        "show reminders in order of due date",
                    ],
                    &[
                        "sort open reminders earliest due first",
                        "arrange tasks by due date",
                        "reminders ordered by due date",
                    ],
                    &[
                        "rank open tasks by due date",
                        "display todos ordered by due date",
                        "list my reminders in due date order",
                    ],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!("{SELECT_KW} * FROM tasks WHERE status = 'open' ORDER BY due ASC"),
                )
            }
            _ => {
                let ev = pick(pool.events, i);
                let ph = split_phrase(
                    pool,
                    &["when is the upcoming"],
                    &["when is my next scheduled"],
                    &["next time i have"],
                    i,
                );
                (
                    format!("{lead} {ph} {ev}?"),
                    format!(
                        "{SELECT_KW} * FROM events WHERE about({}) AND start >= at('now') ORDER BY start ASC LIMIT 1",
                        sq(ev)
                    ),
                )
            }
        };
        out.push(RawSample::simple(Slice::S1, u, s));
    }
}

fn build_hint_resolution(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let task = cap_first(pick(pool.tasks, i));
        let event = pick(pool.events, i);
        let merch = pick(pool.merchants, i);
        let person = pick(pool.people_a, i);
        let ex = match i % 10 {
            0 => {
                let verb = split_phrase(
                    pool,
                    &["shift my", "move my"],
                    &["reschedule my", "bump my"],
                    &["push my", "change my"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {verb} {} to 5pm", event.to_ascii_lowercase()),
                    format!(
                        "do(event.edit(id=ref({}), starts=at('today 17:00')))",
                        sq(event)
                    ),
                )
            }
            1 => {
                let verb = split_phrase(
                    pool,
                    &["check off", "finish"],
                    &["mark done", "complete"],
                    &["cross off", "close out"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!(
                        "{lead} {verb} {}, already handled",
                        task.to_ascii_lowercase()
                    ),
                    format!("do(task.complete(id=ref({})))", sq(&task)),
                )
            }
            2 => {
                let ask = split_phrase(
                    pool,
                    &["how much went to"],
                    &["sum of payments for"],
                    &["total paid toward"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask} {merch} overall"),
                    format!(
                        "{SELECT_KW} sum(amount) FROM transactions WHERE flow = 'spending' AND about({})",
                        sq(merch)
                    ),
                )
            }
            3 => {
                let ask = split_phrase(
                    pool,
                    &["what is the status on"],
                    &["give me an update about"],
                    &["pull up everything for"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask} {task}"),
                    format!("{SELECT_KW} * FROM vault WHERE about({})", sq(&task)),
                )
            }
            4 => {
                let verb = split_phrase(pool, &["delete the"], &["trash the"], &["discard the"], i);

                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {verb} {} reminder", task.to_ascii_lowercase()),
                    format!("do(entity.trash(id=ref({})))", sq(&task)),
                )
            }
            5 => {
                let ask = split_phrase(
                    pool,
                    &["whats", "show"],
                    &["find", "get"],
                    &["pull up", "check"],
                    i,
                );
                let first = person.split_whitespace().next().unwrap_or(person);
                let mention = if i % 20 < 10 { first } else { person };

                RawSample::simple(
                    Slice::S1,
                    format!(
                        "{lead} {ask} {}'s phone number?",
                        mention.to_ascii_lowercase()
                    ),
                    format!("{SELECT_KW} * FROM people WHERE ref({})", sq(mention)),
                )
            }
            6 => {
                let ask = split_phrase(
                    pool,
                    &["who is", "tell me about"],
                    &["details on", "show contact for"],
                    &["lookup", "info on"],
                    i,
                );
                let first = person.split_whitespace().next().unwrap_or(person);
                let mention = if i % 20 < 10 { first } else { person };

                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask} {}?", mention.to_ascii_lowercase()),
                    format!("{SELECT_KW} * FROM people WHERE ref({})", sq(mention)),
                )
            }
            7 => {
                let ask = split_phrase(
                    pool,
                    &["when did i last talk to", "last time i spoke with"],
                    &["when was my last chat with", "last contact with"],
                    &["when did i reach out to", "last touch with"],
                    i,
                );
                let first = person.split_whitespace().next().unwrap_or(person);
                let mention = if i % 20 < 10 { first } else { person };

                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask} {}?", mention.to_ascii_lowercase()),
                    format!("{SELECT_KW} * FROM people WHERE ref({})", sq(mention)),
                )
            }
            8 => {
                let first_low = pool.homonym_first.to_ascii_lowercase();
                let (verb, kind_val) = if i % 16 < 8 {
                    (
                        split_phrase(
                            pool,
                            &["text", "messaged"],
                            &["texted", "message"],
                            &["pinged", "dm"],
                            i,
                        ),
                        "message",
                    )
                } else {
                    (
                        split_phrase(
                            pool,
                            &["call", "called"],
                            &["phoned", "ring"],
                            &["dialed", "called"],
                            i,
                        ),
                        "call",
                    )
                };

                RawSample::simple(
                    Slice::S3,
                    format!("{verb} {first_low}"),
                    format!(
                        "do(touch.log(people=ref({}), kind={kind_val}))",
                        sq(&first_low)
                    ),
                )
            }
            _ => {
                let ask = split_phrase(
                    pool,
                    &[
                        "total exercise minutes logged this week?",
                        "sum of active exercise minutes this week",
                    ],
                    &[
                        "how many minutes of exercise this week?",
                        "exercise time total for this week",
                    ],
                    &[
                        "calculate workout minutes this week",
                        "all exercise minutes recorded this week",
                    ],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask}"),
                    format!(
                        "{SELECT_KW} sum(value) FROM daily_figures WHERE metric = 'exercise_min' AND during('this week')"
                    ),
                )
            }
        };
        out.push(ex);
    }
}

fn build_note_ops(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let note = pick(pool.notes, i);
        let a = pick(pool.append_items, i);
        let b = pick(pool.append_items, i + 5);
        let c = pick(pool.append_items, i + 9);
        let ex = match i % 5 {
            0 => RawSample::simple(
                Slice::S1,
                format!("{lead} add {a} and {b} to the {note} note"),
                format!(
                    "do(note.append(id=ref({}), items=[{}, {}]))",
                    sq(note),
                    sq(a),
                    sq(b)
                ),
            ),
            1 => RawSample::simple(
                Slice::S1,
                format!("{lead} jot down in my {note} note that {a}"),
                format!("do(note.append(id=ref({}), items=[{}]))", sq(note), sq(a)),
            ),
            2 => RawSample::simple(
                Slice::S1,
                format!("{lead} remove {a} from the {note} note"),
                format!(
                    "do(note.remove_item(id=ref({}), items=[{}]))",
                    sq(note),
                    sq(a)
                ),
            ),
            3 => RawSample::simple(
                Slice::S1,
                format!("{lead} check off {a} on the {note} list"),
                format!(
                    "do(note.toggle_item(id=ref({}), items=[{}]))",
                    sq(note),
                    sq(a)
                ),
            ),
            _ => RawSample::simple(
                Slice::S1,
                format!("{lead} rename {note} note to {c}"),
                format!("do(note.edit(id=ref({}), title={}))", sq(note), sq(c)),
            ),
        };
        out.push(ex);
    }
}

fn build_bulk_and_chains(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let task1 = cap_first(pick(pool.tasks, i));
        let task2 = cap_first(pick(pool.tasks, i + 2));
        let note = pick(pool.notes, i);
        let topic = pick(pool.tags, i);
        let person = pick(pool.people_a, i);
        let event = pick(pool.events, i);
        let (u, s) = match i % 8 {
            0 => {
                let ph = split_phrase(
                    pool,
                    &["clear all meetings tomorrow", "wipe every event tomorrow"],
                    &[
                        "drop all calendar events tomorrow",
                        "remove every event tomorrow",
                    ],
                    &[
                        "call off all events tomorrow",
                        "cancel every scheduled meeting tomorrow",
                    ],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!(
                        "do(event.cancel(id=({SELECT_KW} id FROM events WHERE during('tomorrow'))))"
                    ),
                )
            }
            1 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "finish all overdue tasks",
                        "complete every overdue reminder",
                    ],
                    &["mark all late tasks done", "clear all past-due reminders"],
                    &["tick off all overdue tasks", "close every overdue reminder"],
                    i,
                );
                (
                    format!("{lead} {ph}"),
                    format!(
                        "do(task.complete(id=({SELECT_KW} id FROM tasks WHERE status = 'open' AND during('overdue'))))"
                    ),
                )
            }
            2 => (
                format!("{lead} archive all notes about {topic}"),
                format!(
                    "do(flag.set/archived(id=({SELECT_KW} id FROM notes WHERE about({}))))",
                    sq(topic)
                ),
            ),
            3 => (
                format!("{lead} add two tasks: {task1} and {task2}"),
                format!(
                    "do(task.add(title={}), task.add(title={}))",
                    sq(&task1),
                    sq(&task2)
                ),
            ),
            4 => (
                format!("{lead} create a note called {note} and star it"),
                format!(
                    "do(note.create(title={}), flag.set/starred(id=$1))",
                    sq(note)
                ),
            ),
            5 => {
                let wd = pick(&["friday", "monday", "thursday", "fri", "mon"], i);
                let canon_wd = match wd {
                    "fri" => "friday",
                    "mon" => "monday",
                    other => other,
                };
                let ph = split_phrase(
                    pool,
                    &[
                        "push all overdue tasks to",
                        "move every overdue reminder to",
                    ],
                    &["reschedule my overdue stuff to", "bump overdue tasks to"],
                    &["defer all overdue tasks to", "shift overdue items to"],
                    i,
                );
                (
                    format!("{lead} {ph} {wd}"),
                    format!(
                        "do(task.edit(id=({SELECT_KW} id FROM tasks WHERE status = 'open' AND during('overdue')), due=at({})))",
                        sq(canon_wd)
                    ),
                )
            }
            6 => {
                let ph = split_phrase(
                    pool,
                    &["schedule", "book"],
                    &["set up", "put down"],
                    &["plan", "arrange"],
                    i,
                );
                let first = person.split_whitespace().next().unwrap_or(person);
                let r = RawSample::simple(
                    Slice::S6,
                    format!("{lead} {ph} {event} with {first} tmrw at 12:30pm and invite them"),
                    format!(
                        "do(event.propose(title={}, starts=at('tomorrow 12:30')), event.add_guest(id=$1, person_id=ref({})))",
                        sq(&format!("{event} with {first}")),
                        sq(first)
                    ),
                );
                out.push(r);
                continue;
            }
            _ => (
                format!("{lead} add a task to {task1} tmrw and tag it {topic}"),
                format!(
                    "do(task.add(title={}, due=at('tomorrow')), tag.add(id=$1, label={}))",
                    sq(&task1),
                    sq(topic)
                ),
            ),
        };
        out.push(RawSample::simple(Slice::S6, u, s));
    }
}

fn build_multiturn(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    const MONTHS: &[(&str, &str)] = &[
        ("January", "january"),
        ("February", "february"),
        ("March", "march"),
        ("April", "april"),
        ("May", "may"),
        ("June", "june"),
        ("July", "july"),
        ("August", "august"),
        ("September", "september"),
        ("October", "october"),
        ("November", "november"),
        ("December", "december"),
    ];
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let task = cap_first(pick(pool.tasks, i));
        let event = pick(pool.events, i);
        let person = pick(pool.people_a, i);
        let note = pick(pool.notes, i);
        let cat = pick(pool.categories, i);
        let merch = pick(pool.merchants, i);
        let (_m_disp, m_canon) = MONTHS[i % MONTHS.len()];
        let (m2_disp, m2_canon) = MONTHS[(i + 1) % MONTHS.len()];
        let amt = pick(pool.amounts, i);
        let ex = match i % 16 {
            0 => {
                let ph = split_phrase(
                    pool,
                    &["what about last month?", "and last month?"],
                    &["check last month instead", "same thing for last month"],
                    &["how did last month look?", "switch that to last month"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    format!("{lead} {ph}"),
                    select_where(
                        "sum(amount)",
                        "transactions",
                        "flow = 'spending' AND during('last month')",
                    ),
                );
                r.prev_stmt = Some(select_where(
                    "sum(amount)",
                    "transactions",
                    "flow = 'spending' AND during('this month')",
                ));
                r
            }
            1 => {
                let ph = split_phrase(
                    pool,
                    &["how many total items are there?", "count all of them"],
                    &["how many of those?", "whats the total number"],
                    &["tally those up", "how many match that"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    format!("{lead} {ph}"),
                    select_where("count(*)", "tasks", "status = 'open'"),
                );
                r.prev_stmt = Some(select_where("*", "tasks", "status = 'open'"));
                r
            }
            2 => {
                let ph = split_phrase(
                    pool,
                    &["mark that one done", "complete it"],
                    &["finish that reminder", "check that off"],
                    &["tick it off", "set it as completed"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    format!("{lead} {ph}"),
                    "do(task.complete(id=ref(it)))".to_owned(),
                );
                r.focus = Some(("task".to_owned(), task));
                r
            }
            3 => {
                let ph = split_phrase(
                    pool,
                    &["load more results", "show the rest"],
                    &["next batch please", "see more rows"],
                    &["page forward", "show next entries"],
                    i,
                );
                RawSample::simple(Slice::S12, format!("{lead} {ph}"), "MORE()".to_owned())
            }
            4 => {
                let ph = split_phrase(
                    pool,
                    &["undo that action", "revert that change"],
                    &["roll back the last edit", "take that back"],
                    &["undo my last update", "reverse that"],
                    i,
                );
                let mut r =
                    RawSample::simple(Slice::S12, format!("{lead} {ph}"), "UNDO()".to_owned());
                r.undo = Some(format!("Completed {task}"));
                r
            }
            5 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "cancel that pending change",
                        "never mind drop that draft",
                        "never mind cancel it",
                    ],
                    &[
                        "scrap that proposal",
                        "forget that update",
                        "never mind drop that",
                    ],
                    &[
                        "abort that pending edit",
                        "never mind cancel that draft",
                        "drop that",
                    ],
                    i,
                );
                let txt = if i % 32 < 16 {
                    ph.to_owned()
                } else {
                    format!("{lead} {ph}")
                };
                let mut r = RawSample::simple(Slice::S12, txt, "CANCEL()".to_owned());
                r.pending = Some(format!("do(task.add(title={}))", sq(&task)));
                r
            }
            6 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "actually cancel that draft",
                        "actually scrap it",
                        "never mind cancel the pending one",
                    ],
                    &[
                        "actually scrap that proposal",
                        "cancel that pending event",
                        "never mind abort that",
                    ],
                    &[
                        "forget it abort that",
                        "drop the pending meeting",
                        "actually cancel that",
                    ],
                    i,
                );
                let txt = if i % 32 < 16 {
                    ph.to_owned()
                } else {
                    format!("{lead} {ph}")
                };
                let mut r = RawSample::simple(Slice::S12, txt, "CANCEL()".to_owned());
                r.pending = Some(format!(
                    "do(event.propose(title={}, starts=at('2026-06-18 11:00')))",
                    sq(event)
                ));
                r
            }
            7 => {
                let ph = split_phrase(
                    pool,
                    &["make it tomorrow instead", "switch that to tomorrow"],
                    &["move that draft to tomorrow", "set it for tomorrow"],
                    &["change the pending date to tomorrow", "make that tomorrow"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{lead} {ph}"),
                    format!("do(task.add(title={}, due=at('tomorrow')))", sq(&task)),
                );
                r.pending = Some(format!("do(task.add(title={}))", sq(&task)));
                r
            }
            8 => {
                let ph = split_phrase(
                    pool,
                    &["actually make it 3pm", "switch it to 3pm"],
                    &["change that draft to 3pm", "make the pending one 3pm"],
                    &["bump it to 3pm instead", "set that proposal to 3pm"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{lead} {ph}"),
                    format!(
                        "do(event.propose(title={}, starts=at('2026-06-18 15:00')))",
                        sq(event)
                    ),
                );
                r.prev_stmt = Some(format!(
                    "do(event.propose(title={}, starts=at('2026-06-18 11:00')))",
                    sq(event)
                ));
                r.pending = Some(format!(
                    "do(event.propose(title={}, starts=at('2026-06-18 11:00')))",
                    sq(event)
                ));
                r.focus = Some(("date".to_owned(), "2026-06-18".to_owned()));
                r
            }
            9 => {
                let t0 = format!("now {m2_disp}");
                let t1 = format!("same for {m2_disp}?");
                let v0 = format!("make that {m2_disp}");
                let v1 = format!("and in {m2_disp}?");
                let s0 = format!("try {m2_disp} instead");
                let s1 = format!("what about {m2_disp}?");
                let ph = split_phrase(pool, &[&t0, &t1], &[&v0, &v1], &[&s0, &s1], i).to_owned();
                let mut r = RawSample::simple(
                    Slice::S12,
                    ph,
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!(
                            "flow = 'spending' AND about({}) AND during({})",
                            sq(cat),
                            sq(m2_canon)
                        ),
                    ),
                );
                r.prev_stmt = Some(select_where(
                    "sum(amount)",
                    "transactions",
                    &format!(
                        "flow = 'spending' AND about({}) AND during({})",
                        sq(cat),
                        sq(m_canon)
                    ),
                ));
                r
            }
            10 => {
                let ph = split_phrase(
                    pool,
                    &["what's his number?", "what's her phone number?"],
                    &["their email address?", "what are their digits?"],
                    &["where does he work?", "when is her birthday?"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    ph.to_owned(),
                    select_where("*", "people", "ref(it)"),
                );
                r.focus = Some(("person".to_owned(), person.to_owned()));
                r
            }
            11 => {
                let ph = split_phrase(
                    pool,
                    &["where will it be?", "what time does it end?"],
                    &["where is it happening?", "how long is it?"],
                    &["when does it start?", "details on that event"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    ph.to_owned(),
                    select_where("*", "events", "ref(it)"),
                );
                r.focus = Some(("event".to_owned(), event.to_owned()));
                r
            }
            12 => {
                let (ph, target) = if i % 32 < 16 {
                    (
                        split_phrase(
                            pool,
                            &["what does it say?", "open that note"],
                            &["read the rest of it", "show me that note"],
                            &["pull up that note", "read that note"],
                            i,
                        ),
                        select_where("*", "notes", "ref(it)"),
                    )
                } else {
                    (
                        split_phrase(
                            pool,
                            &["star that note", "add a star to it"],
                            &["star it", "mark that note starred"],
                            &["put a star on it", "star this note"],
                            i,
                        ),
                        "do(flag.set/starred(id=ref(it)))".to_owned(),
                    )
                };
                let mut r = RawSample::simple(Slice::S12, ph.to_owned(), target);
                r.focus = Some(("note".to_owned(), note.to_owned()));
                r
            }
            13 => {
                let ph = split_phrase(
                    pool,
                    &["only high priority ones", "just the important ones"],
                    &["filter to urgent ones", "show only priority 1"],
                    &["narrow to high priority", "only the urgent ones"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    ph.to_owned(),
                    select_where("*", "tasks", "status = 'open' AND priority = 1"),
                );
                r.prev_stmt = Some(select_where("*", "tasks", "status = 'open'"));
                r
            }
            14 => {
                let t0 = format!("actually {amt}");
                let t1 = format!("make it {amt} instead");
                let v0 = format!("change the amount to {amt}");
                let v1 = format!("set it to {amt}");
                let s0 = format!("no, {amt}");
                let s1 = format!("switch that amount to {amt}");
                let ph = split_phrase(pool, &[&t0, &t1], &[&v0, &v1], &[&s0, &s1], i).to_owned();
                let mut r = RawSample::simple(
                    Slice::S4,
                    ph,
                    format!(
                        "do(transaction.add(title={}, amount={}))",
                        sq(merch),
                        sq(amt)
                    ),
                );
                r.pending = Some(format!(
                    "do(transaction.add(title={}, amount=500))",
                    sq(merch)
                ));
                r
            }
            _ => {
                let mut r = RawSample::simple(
                    Slice::S12,
                    format!("{lead} put {event} on that date"),
                    format!("do(event.propose(title={}, starts=at('focus')))", sq(event)),
                );
                r.focus = Some(("date".to_owned(), "2026-07-04".to_owned()));
                r
            }
        };
        out.push(ex);
    }
}

fn build_chat_and_refusals(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let g = pick(pool.greetings, i);
        let person = pick(pool.people_a, i);
        let city = pick(pool.places, i);
        let topic = pick(pool.tags, i);
        let ex = match i % 17 {
            0 => {
                let ask = split_phrase(
                    pool,
                    &["hi there!", "hello, what can you help me with?"],
                    &[
                        "good morning, what can you do?",
                        "hey! how do i get started?",
                    ],
                    &["hey there, what can you help with?", "hello!"],
                    i,
                );
                let txt = if i % 34 == 0 {
                    g.to_owned()
                } else {
                    ask.to_owned()
                };
                RawSample::simple(Slice::S2, txt, "CHAT()".to_owned())
            }
            1 => RawSample::simple(
                Slice::S2,
                format!("{lead} what is the forecast in {city} tomorrow?"),
                "CHAT()".to_owned(),
            ),
            2 => {
                let ask = split_phrase(
                    pool,
                    &["will it rain in", "is it going to rain in"],
                    &["weather outlook for", "rain expected in"],
                    &["chance of rain in", "do i need an umbrella in"],
                    i,
                );
                RawSample::simple(
                    Slice::S2,
                    format!("{ask} {city} tomorrow?"),
                    "CHAT()".to_owned(),
                )
            }
            3 => RawSample::simple(
                Slice::S2,
                format!("{lead} email {person} that i will be late"),
                "CHAT()".to_owned(),
            ),
            4 => {
                let tm = pick(&["6am", "7:15am", "5:30am"], i);
                let ph = split_phrase(
                    pool,
                    &["set a morning alarm for"],
                    &["ring an alarm clock at"],
                    &["turn on an alarm for"],
                    i,
                );
                RawSample::simple(Slice::S2, format!("{lead} {ph} {tm}"), "CHAT()".to_owned())
            }
            5 => RawSample::simple(
                Slice::S2,
                format!("{lead} text {person} hello"),
                "CHAT()".to_owned(),
            ),
            6 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "dont save anything, explain",
                        "please dont save this, draft a note about",
                    ],
                    &[
                        "do not store this, write a draft about",
                        "without saving anything, draft a message about",
                    ],
                    &[
                        "no vault write needed, draft a note on",
                        "just draft a quick reply without saving about",
                    ],
                    i,
                );
                RawSample::simple(
                    Slice::S2,
                    format!("{lead} {ask} {topic}"),
                    "CHAT()".to_owned(),
                )
            }
            7 => {
                let feat = split_phrase(
                    pool,
                    &["folders work for documents", "budget rollovers work"],
                    &["tags work on notes", "recurring reminders repeat"],
                    &[
                        "categories organize transactions",
                        "shared lists work in tasks",
                    ],
                    i,
                );
                RawSample::simple(Slice::S2, format!("how do {feat}?"), "CHAT()".to_owned())
            }
            8 => {
                let pair = split_phrase(
                    pool,
                    &[
                        "debit card and a credit card",
                        "checking account and a savings account",
                    ],
                    &["note and a checklist", "folder and a tag"],
                    &["reminder and a calendar event", "budget and a transaction"],
                    i,
                );
                RawSample::simple(
                    Slice::S2,
                    format!("what is the difference between a {pair}?"),
                    "CHAT()".to_owned(),
                )
            }
            9 => {
                let noun = split_phrase(
                    pool,
                    &["a pet dog", "a pet cat"],
                    &["a small sailboat", "a neighborhood cafe"],
                    &["a house plant", "a weekend newsletter"],
                    i,
                );
                RawSample::simple(
                    Slice::S2,
                    format!("suggest three names for {noun}"),
                    "CHAT()".to_owned(),
                )
            }
            10 => {
                let occasion = split_phrase(
                    pool,
                    &[
                        "declining a dinner invitation",
                        "rescheduling a coffee chat",
                    ],
                    &["thanking a host for lunch", "declining a weekend invite"],
                    &[
                        "politely turning down an invitation",
                        "following up after an interview",
                    ],
                    i,
                );
                RawSample::simple(
                    Slice::S2,
                    format!("help me draft a polite message {occasion}"),
                    "CHAT()".to_owned(),
                )
            }
            11 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "can i delete old tasks?",
                        "can i export my notes as markdown?",
                    ],
                    &[
                        "can i archive completed tasks automatically?",
                        "can i print my notes to pdf?",
                    ],
                    &[
                        "is it possible to bulk restore deleted tasks?",
                        "how do i export notes?",
                    ],
                    i,
                );
                RawSample::simple(Slice::S2, ask.to_owned(), "CHAT()".to_owned())
            }
            12 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "should i reschedule yoga if my knee is sore?",
                        "how do i cancel a recurring event?",
                    ],
                    &[
                        "should i skip my workout when i have a fever?",
                        "how do i turn off weekly repeating tasks?",
                    ],
                    &[
                        "is it better to rest before a run if sore?",
                        "can repeating events auto-skip holidays?",
                    ],
                    i,
                );

                RawSample::simple(Slice::S2, ask.to_owned(), "CHAT()".to_owned())
            }
            13 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "how many minutes are in a day?",
                        "how many seconds in an hour?",
                    ],
                    &["how many weeks are in a year?", "how many hours in a week?"],
                    &[
                        "how many days in a leap year?",
                        "how many ounces in a pound?",
                    ],
                    i,
                );
                RawSample::simple(Slice::S2, ask.to_owned(), "CHAT()".to_owned())
            }
            14 => {
                let tip = split_phrase(
                    pool,
                    &[
                        "give me one simple tip for organizing my morning",
                        "share a quick productivity tip",
                    ],
                    &[
                        "give me a quick tip for staying focused",
                        "one tip for managing weekly tasks better",
                    ],
                    &[
                        "share one practical habit tip for busy days",
                        "quick advice for keeping track of chores",
                    ],
                    i,
                );
                RawSample::simple(Slice::S2, tip.to_owned(), "CHAT()".to_owned())
            }
            15 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "what is the weather forecast tomorrow?",
                        "will it rain tomorrow?",
                    ],
                    &[
                        "any chance of rain tomorrow?",
                        "is it supposed to rain tomorrow?",
                    ],
                    &[
                        "weather tomorrow morning?",
                        "do i need a raincoat tomorrow?",
                    ],
                    i,
                );
                RawSample::simple(Slice::S2, ask.to_owned(), "CHAT()".to_owned())
            }
            _ => {
                let ph = split_phrase(
                    pool,
                    &["tell me something funny about"],
                    &["write a short poem about"],
                    &["explain the history of"],
                    i,
                );
                RawSample::simple(
                    Slice::S2,
                    format!("{lead} {ph} {city}"),
                    "CHAT()".to_owned(),
                )
            }
        };
        out.push(ex);
    }
}

fn build_locker(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let p = split_phrase(
            pool,
            &[
                "save a new login password",
                "store a new totp secret",
                "add my new wifi password to locker",
                "create a locker entry for my bank login",
                "save this new card pin in locker",
                "store a new passport number",
            ],
            &[
                "add an api credential in locker",
                "create a new vault secret",
                "save a new router password",
                "store my new ssh key passphrase",
                "add a new online banking login",
                "create a locker item for my recovery codes",
            ],
            &[
                "save a new pin in locker",
                "store a new recovery passphrase",
                "add a new email password",
                "create a new passcode entry",
                "save my new backup codes",
                "add a secret key to locker",
            ],
            i,
        );
        out.push(RawSample::simple(
            Slice::S5,
            format!("{lead} {p}"),
            "OPEN(\"locker.create\")".to_owned(),
        ));
    }
}

fn build_guides(pool: &SplitPool, schema: &AssistSchema, count: usize, out: &mut Vec<RawSample>) {
    let b = bank();
    let guides: Vec<_> = schema
        .guides
        .iter()
        .filter(|g| g.id != "locker.wall")
        .collect();
    for i in 0..count {
        let g = guides[i % guides.len()];
        let phrases = b.guides.get(&g.id);
        let stem = phrases.map(|p| pick_str(p, i)).unwrap_or(g.gloss.as_str());
        let u = format!("{} {stem}", pick(pool.leadins, i));
        out.push(RawSample::simple(
            Slice::S8,
            u,
            format!("OPEN(\"{}\")", g.id),
        ));
    }
}

fn build_vision(pool: &SplitPool, count: usize, rng: &mut SeededRng, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let merch = pick(pool.merchants, i);
        let amt = pick(pool.amounts, i);
        let dt = pick(pool.dates, i);
        let person = pick(pool.people_a, i);
        let email = pick(pool.emails, i);
        let phone = pick(pool.phones, i);
        let ex = match i % 4 {
            0 | 2 => {
                let lines = vec![
                    format!("STORE: {merch}"),
                    format!("DATE: {dt}"),
                    format!("TOTAL: {amt}"),
                ]
                .into_iter()
                .map(|l| inject_ocr_noise(&l, rng))
                .collect();
                let ask = split_phrase(
                    pool,
                    &["log this receipt", "file this store slip"],
                    &["record this receipt image", "save this purchase photo"],
                    &["add this bill scan", "book this shop receipt"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S10,
                    format!("{lead} {ask}"),
                    format!(
                        "do(transaction.add(title={}, amount={}, posted_on=at({})))",
                        sq(merch),
                        sq(amt),
                        sq(dt)
                    ),
                );
                r.ocr_lines = lines;
                r.image_card = Some((CardKind::Receipt, format!("RECEIPT {merch}")));
                r
            }
            1 => {
                let (lines, kind_str, val_str) = if i % 8 == 1 {
                    (
                        vec![
                            person.to_uppercase(),
                            format!("EMAIL: {email}"),
                            format!("PHONE: {phone}"),
                        ]
                        .into_iter()
                        .map(|l| inject_ocr_noise(&l, rng))
                        .collect(),
                        "email",
                        email,
                    )
                } else {
                    (
                        vec![person.to_uppercase(), format!("PHONE: {phone}")]
                            .into_iter()
                            .map(|l| inject_ocr_noise(&l, rng))
                            .collect(),
                        "phone",
                        phone,
                    )
                };
                let ask = split_phrase(
                    pool,
                    &["add this contact card", "save this contact"],
                    &["import this business card", "store this person photo"],
                    &["register this contact slip", "keep them from this card"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S10,
                    format!("{lead} {ask}"),
                    format!(
                        "do(person.add(title={}), person.save_contact_point(id=$1, kind={}, value={}))",
                        sq(person),
                        sq(kind_str),
                        sq(val_str)
                    ),
                );
                r.ocr_lines = lines;
                r.image_card = Some((CardKind::BusinessCard, person.to_owned()));
                r
            }
            _ => {
                let net = split_phrase(
                    pool,
                    &["OakGuest", "PineNet"],
                    &["MapleWifi", "HarborGuest"],
                    &["CedarNet", "LarchGuest"],
                    i,
                );
                let code = 1200 + ((i * 37) % 8500);
                let body = format!("WIFI: {net} CODE: {code}");
                let ask = split_phrase(
                    pool,
                    &["jot this down as a note", "save this wifi code as a note"],
                    &["create a note from this image", "save this as a wifi note"],
                    &["turn this scan into a note", "save the wifi code as a note"],
                    i,
                );
                let user_text = if i % 8 < 4 {
                    ask.to_owned()
                } else {
                    format!("{lead} {ask}")
                };
                let mut r = RawSample::simple(
                    Slice::S10,
                    user_text,
                    format!(
                        "do(note.create(title={}, body={}))",
                        sq(&format!("{net} Wifi")),
                        sq(&body)
                    ),
                );
                r.ocr_lines = vec![body.clone()];
                r.image_card = Some((CardKind::Receipt, net.to_owned()));
                r
            }
        };
        out.push(ex);
    }
}

fn build_schema_mutations(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let amt = pick(pool.amounts, i);
        let num = pick(pool.numbers, i);
        let mut ex = match i % 4 {
            0 => {
                let card = ActionCard {
                    op: "device.log_charge".to_owned(),
                    app: "devices".to_owned(),
                    command: "device.log_charge".to_owned(),
                    gloss: "log device battery charge".to_owned(),
                    destructive: false,
                    fields: vec![
                        FieldCard {
                            name: "device_id".to_owned(),
                            field_type: FieldType::EntityRef,
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "mode".to_owned(),
                            field_type: FieldType::Enum(vec!["fast".into(), "standard".into()]),
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "percent".to_owned(),
                            field_type: FieldType::Number,
                            required: false,
                            cue: None,
                        },
                    ],
                };
                let dev = split_phrase(
                    pool,
                    &["Pixel 9", "iPad Air"],
                    &["MacBook Pro", "Kindle"],
                    &["Watch Ultra", "Switch"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S11,
                    format!(
                        "{} log fast charge for {dev} to {num}%",
                        pick(pool.leadins, i)
                    ),
                    format!(
                        "do(device.log_charge(device_id=ref({}), mode=fast, percent={num}))",
                        sq(dev)
                    ),
                );
                r.extra_actions = vec![card];
                r
            }
            1 => {
                let card = ActionCard {
                    op: "subscription.renew".to_owned(),
                    app: "bills".to_owned(),
                    command: "subscription.renew".to_owned(),
                    gloss: "renew subscription plan".to_owned(),
                    destructive: false,
                    fields: vec![
                        FieldCard {
                            name: "sub_id".to_owned(),
                            field_type: FieldType::EntityRef,
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "cycle".to_owned(),
                            field_type: FieldType::Enum(vec!["monthly".into(), "annual".into()]),
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "fee".to_owned(),
                            field_type: FieldType::Money,
                            required: false,
                            cue: None,
                        },
                    ],
                };
                let sub = split_phrase(
                    pool,
                    &["Cloud Drive", "Music Plus"],
                    &["News Daily", "Gym Pass"],
                    &["Backup Pro", "Domain Plan"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S11,
                    format!(
                        "{} renew {sub} on annual plan for {amt}",
                        pick(pool.leadins, i)
                    ),
                    format!(
                        "do(subscription.renew(sub_id=ref({}), cycle=annual, fee={}))",
                        sq(sub),
                        sq(amt)
                    ),
                );
                r.extra_actions = vec![card];
                r
            }
            2 => {
                let card = ActionCard {
                    op: "vehicle.log_service".to_owned(),
                    app: "vehicle".to_owned(),
                    command: "vehicle.log_service".to_owned(),
                    gloss: "log car service maintenance oil change tire rotation".to_owned(),
                    destructive: false,
                    fields: vec![
                        FieldCard {
                            name: "vehicle_id".to_owned(),
                            field_type: FieldType::EntityRef,
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "service".to_owned(),
                            field_type: FieldType::Enum(vec![
                                "oil_change".into(),
                                "tire_rotation".into(),
                                "inspection".into(),
                            ]),
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "cost".to_owned(),
                            field_type: FieldType::Money,
                            required: false,
                            cue: None,
                        },
                        FieldCard {
                            name: "mileage".to_owned(),
                            field_type: FieldType::Number,
                            required: false,
                            cue: None,
                        },
                        FieldCard {
                            name: "date".to_owned(),
                            field_type: FieldType::Date,
                            required: false,
                            cue: None,
                        },
                    ],
                };
                let car = split_phrase(
                    pool,
                    &["Honda Civic", "Toyota Camry"],
                    &["Mazda CX5", "Ford Bronco"],
                    &["Volvo XC60", "Kia Niro"],
                    i,
                );
                let (svc_nat, svc_val) = if i % 8 < 4 {
                    ("tire rotation", "tire_rotation")
                } else {
                    ("oil change", "oil_change")
                };
                let miles = 12000 + ((i * 750) % 60000);
                let mut r = RawSample::simple(
                    Slice::S11,
                    format!("log {svc_nat} for {car} today for {amt} at {miles} miles"),
                    format!(
                        "do(vehicle.log_service(vehicle_id=ref({}), service={svc_val}, cost={}, mileage={miles}, date=at('today')))",
                        sq(car),
                        sq(amt)
                    ),
                );
                r.extra_actions = vec![card];
                r
            }
            _ => {
                let card = ActionCard {
                    op: "pet_care.log_dose".to_owned(),
                    app: "pet_care".to_owned(),
                    command: "pet_care.log_dose".to_owned(),
                    gloss: "log pet medication pill heartworm dose vaccine".to_owned(),
                    destructive: false,
                    fields: vec![
                        FieldCard {
                            name: "pet_id".to_owned(),
                            field_type: FieldType::EntityRef,
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "med".to_owned(),
                            field_type: FieldType::Enum(vec![
                                "flea".into(),
                                "heartworm".into(),
                                "vaccine".into(),
                            ]),
                            required: true,
                            cue: None,
                        },
                        FieldCard {
                            name: "given_on".to_owned(),
                            field_type: FieldType::Date,
                            required: false,
                            cue: None,
                        },
                    ],
                };
                let pet = split_phrase(
                    pool,
                    &["Milo", "Bella"],
                    &["Charlie", "Coco"],
                    &["Oliver", "daisy"],
                    i,
                );
                let (med_nat, med_val) = if i % 8 < 4 {
                    ("flea pill", "flea")
                } else {
                    ("heartworm chew", "heartworm")
                };
                let mut r = RawSample::simple(
                    Slice::S11,
                    format!("gave {pet} her {med_nat} today"),
                    format!(
                        "do(pet_care.log_dose(pet_id=ref({}), med={med_val}, given_on=at('today')))",
                        sq(pet)
                    ),
                );
                r.extra_actions = vec![card];
                r
            }
        };
        let _ = &mut ex;
        out.push(ex);
    }
}

fn build_tier1_casual_actions(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    const CLOCKS: &[(&str, &str)] = &[
        ("8pm", "20:00"),
        ("at 11am", "11:00"),
        ("at 12:30pm", "12:30"),
        ("6:30pm", "18:30"),
        ("at 9am", "09:00"),
        ("at 5pm", "17:00"),
        ("7:30pm", "19:30"),
        ("at 3pm", "15:00"),
        ("at 2pm", "14:00"),
    ];
    const DAYS: &[(&str, &str)] = &[
        ("tmrw", "tomorrow"),
        ("tomorrow", "tomorrow"),
        ("today", "today"),
        ("tonight", "tonight"),
        ("mon", "monday"),
        ("tues", "tuesday"),
        ("wed", "wednesday"),
        ("thurs", "thursday"),
        ("fri", "friday"),
        ("this sat", "saturday"),
        ("next friday", "next friday"),
    ];
    const BYDAY: &[(&str, &str, &str)] = &[
        ("monday", "monday", "MO"),
        ("tuesday", "tuesday", "TU"),
        ("wednesday", "wednesday", "WE"),
        ("thursday", "thursday", "TH"),
        ("friday", "friday", "FR"),
        ("saturday", "saturday", "SA"),
        ("sunday", "sunday", "SU"),
    ];

    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let task = cap_first(pick(pool.tasks, i));
        let task_low = task.to_ascii_lowercase();
        let event = pick(pool.events, i);
        let note = pick(pool.notes, i);
        let snippet = pick(pool.note_snippets, i);
        let merch = pick(pool.merchants, i);
        let cat = pick(pool.categories, i);
        let person = pick(pool.people_a, i);
        let phone = pick(pool.phones, i);
        let email = pick(pool.emails, i);
        let doc = pick(pool.docs, i);
        let amt = pick(pool.amounts, i);
        let num = pick(pool.numbers, i);
        let (clk_nat, clk_24) = CLOCKS[i % CLOCKS.len()];
        let (day_nat, day_can) = DAYS[i % DAYS.len()];

        let task2 = cap_first(pick(pool.tasks, i + 5));
        let place = pick(pool.places, i);
        let tag = pick(pool.tags, i);
        let ex = match i % 22 {
            0 => {
                if i % 66 < 22 {
                    let role = split_phrase(
                        pool,
                        &["plumber", "electrician"],
                        &["mechanic", "contractor"],
                        &["vet", "handyman"],
                        i,
                    );
                    let verb = split_phrase(
                        pool,
                        &["remind me to call the", "set a reminder to call the"],
                        &["add a task to call the", "dont let me forget to call the"],
                        &["need to remember to call the", "remind me to ring the"],
                        i,
                    );
                    let title = format!("Call the {role}");
                    RawSample::simple(
                        Slice::S1,
                        format!("{verb} {role} {day_nat}"),
                        format!(
                            "do(task.add(title={}, due=at({})))",
                            sq(&title),
                            sq(day_can)
                        ),
                    )
                } else if i % 66 < 44 {
                    let item = split_phrase(
                        pool,
                        &["dry cleaning", "parcel"],
                        &["library books", "router"],
                        &["prescription", "spare keys"],
                        i,
                    );
                    let (act_nat, act_tit, due_nat, due_can) = if i % 132 < 66 {
                        (
                            "gotta pick up",
                            format!("Pick up {item}"),
                            "tonight",
                            "tonight",
                        )
                    } else {
                        ("need to return", format!("Return {item}"), day_nat, day_can)
                    };
                    RawSample::simple(
                        Slice::S1,
                        format!("{act_nat} {item} {due_nat}"),
                        format!(
                            "do(task.add(title={}, due=at({})))",
                            sq(&act_tit),
                            sq(due_can)
                        ),
                    )
                } else {
                    let starter = split_phrase(
                        pool,
                        &["dont let me forget to", "add a task to", "remind me to"],
                        &["gotta", "make a task to", "put"],
                        &["need to remember to", "set a reminder to", "jot a task to"],
                        i,
                    );
                    let suffix = if starter == "put" {
                        " on my to do list"
                    } else {
                        ""
                    };
                    let with_time = if day_can == "tonight" {
                        (day_nat.to_owned(), "tonight".to_owned())
                    } else if i % 44 < 22 {
                        (
                            format!("{day_nat} {clk_nat}"),
                            format!("{day_can} {clk_24}"),
                        )
                    } else {
                        (day_nat.to_owned(), day_can.to_owned())
                    };
                    RawSample::simple(
                        Slice::S1,
                        format!("{starter} {task_low}{suffix} {}", with_time.0),
                        format!(
                            "do(task.add(title={}, due=at({})))",
                            sq(&task),
                            sq(&with_time.1)
                        ),
                    )
                }
            }
            1 => {
                if i % 66 < 22 {
                    let pri = match (i / 22) % 3 {
                        0 => "high",
                        1 => "medium",
                        _ => "low",
                    };
                    let kind_noun = split_phrase(
                        pool,
                        &["create a", "add a"],
                        &["make a", "set a"],
                        &["start a", "new"],
                        i,
                    );
                    let noun = if i % 44 < 22 { "task" } else { "reminder" };
                    RawSample::simple(
                        Slice::S1,
                        format!("{kind_noun} {pri} priority {noun} to {task_low}"),
                        format!("do(task.add(title={}, priority={pri}))", sq(&task)),
                    )
                } else {
                    let starter = split_phrase(
                        pool,
                        &["add a task to", "put"],
                        &["dont let me forget to", "make a reminder for"],
                        &["add", "put down a task to"],
                        i,
                    );
                    let tail = if starter == "put" {
                        " on my to-do list"
                    } else if starter == "add" {
                        " to my tasks"
                    } else {
                        ""
                    };
                    RawSample::simple(
                        Slice::S1,
                        format!("{starter} {task_low}{tail}"),
                        format!("do(task.add(title={}))", sq(&task)),
                    )
                }
            }
            2 => {
                let (wd_nat, wd_can, byd) = BYDAY[i % BYDAY.len()];
                let ask = split_phrase(
                    pool,
                    &["remind me every", "set a weekly reminder every"],
                    &["repeat reminder every", "every"],
                    &["weekly reminder every", "make a repeating task every"],
                    i,
                );
                let mid = if ask == "every" {
                    " remind me to"
                } else {
                    " to"
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {wd_nat}{mid} {task_low}"),
                    format!(
                        "do(task.add(title={}, due=at({}), rule={}))",
                        sq(&task),
                        sq(wd_can),
                        sq(&format!("FREQ=WEEKLY;BYDAY={byd}"))
                    ),
                )
            }
            3 => {
                if i % 44 < 22 {
                    let hrs = pick(&["1", "2", "3"], i);
                    let verb = split_phrase(
                        pool,
                        &["push", "move"],
                        &["bump", "shift"],
                        &["delay", "push"],
                        i,
                    );

                    RawSample::simple(
                        Slice::S1,
                        format!("{lead} {verb} {task_low} back by {hrs} hours"),
                        format!(
                            "do(task.edit(id=ref({}), shift=interval '{hrs} hours'))",
                            sq(&task)
                        ),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("{lead} move {task_low} to {day_nat}"),
                        format!(
                            "do(task.edit(id=ref({}), due=at({})))",
                            sq(&task),
                            sq(day_can)
                        ),
                    )
                }
            }
            4 => match i % 66 {
                4 | 26 => {
                    let verb = split_phrase(
                        pool,
                        &["finished", "check off"],
                        &["completed", "tick off"],
                        &["just finished", "cross off"],
                        i,
                    );
                    let (ask_txt, ref_txt) = if i % 44 < 22 {
                        (format!("{verb} {task_low}"), task.clone())
                    } else {
                        let short = task_low
                            .split_whitespace()
                            .take(3)
                            .collect::<Vec<_>>()
                            .join(" ");
                        (format!("{verb} {short}"), short)
                    };
                    RawSample::simple(
                        Slice::S1,
                        ask_txt,
                        format!("do(task.complete(id=ref({})))", sq(&ref_txt)),
                    )
                }
                48 => {
                    let bill = split_phrase(
                        pool,
                        &["water bill", "internet bill"],
                        &["gas bill", "phone bill"],
                        &["utility bill", "cable bill"],
                        i,
                    );
                    let verb = split_phrase(
                        pool,
                        &["tick off the", "mark off the"],
                        &["check off the", "cross off the"],
                        &["finish up the", "complete the"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{verb} {bill} one, i paid it"),
                        format!("do(task.complete(id=ref({})))", sq(bill)),
                    )
                }
                20 => {
                    let verb = split_phrase(
                        pool,
                        &["uncheck", "reopen"],
                        &["mark incomplete", "undo done on"],
                        &["put back to open", "unmark"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{verb} {task_low}"),
                        format!("do(task.reopen(id=ref({})))", sq(&task)),
                    )
                }
                _ => {
                    let verb = split_phrase(
                        pool,
                        &["remove", "delete"],
                        &["trash", "get rid of"],
                        &["drop", "remove"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{verb} the {task_low} reminder"),
                        format!("do(entity.trash(id=ref({})))", sq(&task)),
                    )
                }
            },
            5 => {
                let verb = split_phrase(
                    pool,
                    &["book", "put"],
                    &["schedule", "add"],
                    &["set up", "create an event for"],
                    i,
                );
                let tail = if verb == "put" {
                    " on the calendar"
                } else {
                    ""
                };
                let starts_expr = if day_can == "tonight" {
                    format!("today {clk_24}")
                } else {
                    format!("{day_can} {clk_24}")
                };
                if i % 44 < 22 {
                    RawSample::simple(
                        Slice::S1,
                        format!("{verb} {event}{tail} {day_nat} {clk_nat}"),
                        format!(
                            "do(event.propose(title={}, starts=at({})))",
                            sq(event),
                            sq(&starts_expr)
                        ),
                    )
                } else {
                    let full_title = format!("{event} at {place}");
                    RawSample::simple(
                        Slice::S1,
                        format!("{verb} {full_title}{tail} {day_nat} {clk_nat}"),
                        format!(
                            "do(event.propose(title={}, starts=at({})))",
                            sq(&full_title),
                            sq(&starts_expr)
                        ),
                    )
                }
            }
            6 => {
                let first = person.split_whitespace().next().unwrap_or(person);

                RawSample::simple(
                    Slice::S1,
                    format!("{lead} invite {first} to {event}"),
                    format!(
                        "do(event.add_guest(id=ref({}), person_id=ref({})))",
                        sq(event),
                        sq(first)
                    ),
                )
            }
            7 => {
                if i % 66 < 22 {
                    let ph = split_phrase(
                        pool,
                        &["add a note called", "make a note titled"],
                        &["create a note named", "new note called"],
                        &["write a note called", "save a note named"],
                        i,
                    );
                    if i % 44 < 22 {
                        RawSample::simple(
                            Slice::S1,
                            format!("{ph} {note} saying {snippet}"),
                            format!("do(note.create(title={}, body={}))", sq(note), sq(snippet)),
                        )
                    } else {
                        let subj = split_phrase(
                            pool,
                            &["Gate code", "Locker pin"],
                            &["Spare key", "Door code"],
                            &["Guest pass", "Alarm pin"],
                            i,
                        );
                        let place_val = split_phrase(
                            pool,
                            &["in the drawer", "on the shelf"],
                            &["in the hallway", "by the door"],
                            &["under the mat", "in the desk"],
                            i / 2,
                        );
                        let body = format!("the {} is {place_val}", subj.to_ascii_lowercase());
                        RawSample::simple(
                            Slice::S1,
                            format!("{ph} {note} saying {body}"),
                            format!("do(note.create(title={}, body={}))", sq(note), sq(&body)),
                        )
                    }
                } else if i % 66 < 44 {
                    if i % 132 < 66 {
                        let ph = split_phrase(
                            pool,
                            &["save a note:", "jot down a note:"],
                            &["note:", "write down a note:"],
                            &["make a note:", "keep a note:"],
                            i,
                        );
                        let subj = split_phrase(
                            pool,
                            &["Gate code", "Locker pin"],
                            &["Router password", "Door code"],
                            &["Guest code", "Alarm pin"],
                            i,
                        );
                        let val = split_phrase(
                            pool,
                            &["in the drawer", "4821"],
                            &["in the hallway", "9310"],
                            &["under the mat", "2504"],
                            i / 2,
                        );
                        let body_full = format!("{subj} is {val}");
                        RawSample::simple(
                            Slice::S1,
                            format!("{ph} the {} is {val}", subj.to_ascii_lowercase()),
                            format!(
                                "do(note.create(title={}, body={}))",
                                sq(subj),
                                sq(&body_full)
                            ),
                        )
                    } else {
                        let first = person.split_whitespace().next().unwrap_or(person);
                        let topic = split_phrase(
                            pool,
                            &["podcast notes", "book club"],
                            &["team sync", "design review"],
                            &["study notes", "sprint notes"],
                            i,
                        );
                        let ask_verb = split_phrase(
                            pool,
                            &["jot down", "note down"],
                            &["write down", "save"],
                            &["log", "add"],
                            i,
                        );
                        let body_full =
                            format!("Ask {first} about {}", snippet.to_ascii_lowercase());
                        RawSample::simple(
                            Slice::S1,
                            format!(
                                "{ask_verb} {topic}: ask {first} about {}",
                                snippet.to_ascii_lowercase()
                            ),
                            format!(
                                "do(note.create(title={}, body={}))",
                                sq(&cap_first(topic)),
                                sq(&body_full)
                            ),
                        )
                    }
                } else {
                    let ph = split_phrase(
                        pool,
                        &["make a quick note about", "take a note for"],
                        &["jot down a quick note on", "new note about"],
                        &["save a quick note for", "note down"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {note}"),
                        format!("do(note.create(title={}))", sq(note)),
                    )
                }
            }
            8 => {
                let ph = split_phrase(
                    pool,
                    &["update my", "add to my"],
                    &["append to my", "jot down in my"],
                    &["put on my", "tack onto my"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{ph} {note} note with {snippet}"),
                    format!(
                        "do(note.append(id=ref({}), items=[{}]))",
                        sq(note),
                        sq(snippet)
                    ),
                )
            }
            9 => {
                let when_tok = if day_can == "today" || day_can == "yesterday" {
                    day_can
                } else if i % 44 < 22 {
                    "today"
                } else {
                    "yesterday"
                };
                if i % 66 < 22 {
                    let cat_low = cat.to_ascii_lowercase();
                    let rupee = format!("₹{num}");
                    let (phrase, title_tx) = if i % 132 < 66 {
                        (
                            format!("log a {rupee} {cat_low} purchase {when_tok}"),
                            cap_first(cat),
                        )
                    } else {
                        (
                            format!("spent {rupee} at {merch} {when_tok}"),
                            merch.to_owned(),
                        )
                    };
                    RawSample::simple(
                        Slice::S1,
                        phrase,
                        format!(
                            "do(transaction.add(title={}, amount={}, posted_on=at({})))",
                            sq(&title_tx),
                            sq(&rupee),
                            sq(when_tok)
                        ),
                    )
                } else {
                    let (amt_phrase, amt_val) = if i % 44 < 22 {
                        (format!("{num} bucks"), num.to_owned())
                    } else {
                        (amt.to_owned(), sq(amt))
                    };
                    let verb = split_phrase(
                        pool,
                        &["spent", "blew"],
                        &["paid", "dropped"],
                        &["log", "charged"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{verb} {amt_phrase} at {merch} {when_tok}"),
                        format!(
                            "do(transaction.add(title={}, amount={amt_val}, posted_on=at({})))",
                            sq(merch),
                            sq(when_tok)
                        ),
                    )
                }
            }
            10 => RawSample::simple(
                Slice::S1,
                format!("{lead} change the {merch} charge to {amt}"),
                format!(
                    "do(transaction.edit(id=ref({}), amount={}))",
                    sq(merch),
                    sq(amt)
                ),
            ),
            11 => {
                let first = person.split_whitespace().next().unwrap_or(person);
                let (phrase, kind_v, when_can) = match i % 66 {
                    11 => (format!("had coffee w {first} today"), "in_person", "today"),
                    33 => (
                        format!("called {first} this morning"),
                        "call",
                        "today morning",
                    ),
                    _ => (format!("met {first} yesterday"), "in_person", "yesterday"),
                };

                RawSample::simple(
                    Slice::S1,
                    phrase,
                    format!(
                        "do(touch.log(people=ref({}), kind={kind_v}, starts=at({})))",
                        sq(first),
                        sq(when_can)
                    ),
                )
            }
            12 => {
                if i % 44 < 22 {
                    RawSample::simple(
                        Slice::S1,
                        format!("save {person} email {email}"),
                        format!(
                            "do(person.save_contact_point(id=ref({}), kind='email', value={}))",
                            sq(person),
                            sq(email)
                        ),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("add {person} phone {phone}"),
                        format!(
                            "do(person.save_contact_point(id=ref({}), kind='phone', value={}))",
                            sq(person),
                            sq(phone)
                        ),
                    )
                }
            }
            13 => {
                if i % 44 < 22 {
                    let kind_c = pick(&["album", "notebook", "list", "folder"], i);
                    let ph = split_phrase(
                        pool,
                        &["create an", "make a new"],
                        &["create a", "start a"],
                        &["add a new", "open a new"],
                        i,
                    );
                    let title_c = if kind_c == "album" {
                        format!("{place} Trip")
                    } else {
                        note.to_owned()
                    };
                    let noun_phrase = if kind_c == "list" && i % 88 >= 44 {
                        "shopping list named"
                    } else {
                        ""
                    };
                    let txt = if noun_phrase.is_empty() {
                        format!("{ph} {kind_c} called {title_c}")
                    } else {
                        format!("create a {noun_phrase} {title_c}")
                    };
                    RawSample::simple(
                        Slice::S1,
                        txt,
                        format!(
                            "do(container.create(kind={kind_c}, title={}))",
                            sq(&title_c)
                        ),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("set my {cat} budget to {amt} this month"),
                        format!(
                            "do(budget.set(category_id=ref({}), amount={}, month=at('this month')))",
                            sq(cat),
                            sq(amt)
                        ),
                    )
                }
            }
            14 => {
                if i % 44 < 22 {
                    RawSample::simple(
                        Slice::S1,
                        format!("logged a {num} km run this morning"),
                        format!(
                            "do(workout.log(starts=at('today morning'), title='Run', distance_m={num}))"
                        ),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("did a {num} min yoga workout today"),
                        format!(
                            "do(workout.log(starts=at('today'), title='Yoga', moving_s={num}))"
                        ),
                    )
                }
            }
            15 => {
                if i % 44 < 22 {
                    let wt = format!("{num}.5");
                    let ask = if i % 88 < 22 {
                        format!("my weight today is {wt} kg, record it")
                    } else {
                        format!("log my weight {wt} kg today")
                    };
                    RawSample::simple(
                        Slice::S1,
                        ask,
                        format!(
                            "do(measurement.log(value={wt}, metric='weight_kg', day=at('today')))"
                        ),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("{lead} star my {doc}"),
                        format!("do(flag.set/starred(id=ref({})))", sq(doc)),
                    )
                }
            }
            16 => {
                let verb = split_phrase(
                    pool,
                    &["delete my", "trash my"],
                    &["trash my old", "remove my"],
                    &["delete my old", "discard my"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{verb} {note} note"),
                    format!("do(entity.trash(id=ref({})))", sq(note)),
                )
            }
            17 => {
                let hrs = pick(&["2", "3", "4", "15", "30"], i);
                let unit = if hrs == "15" || hrs == "30" {
                    "minutes"
                } else {
                    "hours"
                };
                RawSample::simple(
                    Slice::S1,
                    format!("could you remind me to {task_low} in {hrs} {unit}?"),
                    format!(
                        "do(task.add(title={}, due=at('in {hrs} {unit}')))",
                        sq(&task)
                    ),
                )
            }
            18 => {
                if i % 44 < 22 {
                    RawSample::simple(
                        Slice::S1,
                        format!("rename {task_low} to {}", task2.to_ascii_lowercase()),
                        format!("do(task.edit(id=ref({}), title={}))", sq(&task), sq(&task2)),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("rename {task_low} task to {}", task2.to_ascii_lowercase()),
                        format!("do(task.edit(id=ref({}), title={}))", sq(&task), sq(&task2)),
                    )
                }
            }
            19 => {
                if i % 44 < 22 {
                    RawSample::simple(
                        Slice::S1,
                        format!("change {event} to {clk_nat}"),
                        format!(
                            "do(event.edit(id=ref({}), starts=at('today {clk_24}')))",
                            sq(event)
                        ),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("postpone {event} to {day_nat} {clk_nat}"),
                        format!(
                            "do(event.edit(id=ref({}), starts=at('{day_can} {clk_24}')))",
                            sq(event)
                        ),
                    )
                }
            }
            20 => {
                if i % 44 < 22 {
                    let acct = split_phrase(
                        pool,
                        &["Petty cash", "Travel jar"],
                        &["Rainy day", "Wallet fund"],
                        &["Cash box", "Emergency fund"],
                        i,
                    );
                    let kind_a = pick(&["cash", "checking", "savings", "credit_card"], i);
                    RawSample::simple(
                        Slice::S1,
                        format!(
                            "create a {} account called {acct}",
                            kind_a.replace('_', " ")
                        ),
                        format!("do(account.add(title={}, type={kind_a}))", sq(acct)),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("move my open {tag} tasks to {day_nat}"),
                        format!(
                            "do(task.edit(id=({SELECT_KW} id FROM tasks WHERE status = 'open' AND about({})), due=at({})))",
                            sq(tag),
                            sq(day_can)
                        ),
                    )
                }
            }
            _ => RawSample::simple(
                Slice::S1,
                format!("push my overdue {tag} tasks to {day_nat}"),
                format!(
                    "do(task.edit(id=({SELECT_KW} id FROM tasks WHERE status = 'open' AND during('overdue') AND about({})), due=at({})))",
                    sq(tag),
                    sq(day_can)
                ),
            ),
        };
        out.push(ex);
    }
}

fn build_read_contrastives(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let task = cap_first(pick(pool.tasks, i));
        let event = pick(pool.events, i);
        let doc = pick(pool.docs, i);
        let note = pick(pool.notes, i);
        let merch = pick(pool.merchants, i);
        let cat = pick(pool.categories, i);
        let tag = pick(pool.tags, i);
        let person = pick(pool.people_a, i);

        let ex = match i % 21 {
            0 => {
                let ask = split_phrase(
                    pool,
                    &["did i cancel", "was"],
                    &["is", "did i call off"],
                    &["was", "did i drop"],
                    i,
                );
                let tail = if ask == "was" || ask == "is" {
                    " cancelled?"
                } else {
                    "?"
                };

                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {event}{tail}"),
                    format!("{SELECT_KW} * FROM events WHERE status = 'cancelled'"),
                )
            }
            1 => {
                let ask = split_phrase(
                    pool,
                    &["did i finish", "have i finished"],
                    &["did i check off", "is done:"],
                    &["did i complete", "have i paid"],
                    i,
                );
                let tail = if ask == "have i paid" { " yet?" } else { "?" };

                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {} {tail}", task.to_ascii_lowercase()),
                    format!("{SELECT_KW} * FROM tasks WHERE status = 'completed'"),
                )
            }
            2 => {
                let ask = split_phrase(
                    pool,
                    &["did i remove my", "did i delete my"],
                    &["summarize my", "check my"],
                    &["is my", "pull up my"],
                    i,
                );
                let tail = if ask == "is my" {
                    " doc still there?"
                } else if i % 36 < 18 {
                    " document"
                } else {
                    " doc"
                };

                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {doc}{tail}"),
                    format!("{SELECT_KW} * FROM documents WHERE ref({})", sq(doc)),
                )
            }
            3 => {
                if i % 36 < 18 {
                    RawSample::simple(
                        Slice::S1,
                        format!("summarize my notes about {note}"),
                        format!("{SELECT_KW} * FROM notes WHERE about({})", sq(note)),
                    )
                } else {
                    let ph = split_phrase(
                        pool,
                        &["recap of my", "summary of my"],
                        &["whats in my", "quick recap of my"],
                        &["summarize my", "show everything in my"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {note} notes"),
                        format!("{SELECT_KW} * FROM notes WHERE about({})", sq(note)),
                    )
                }
            }
            4 => {
                let ask = split_phrase(
                    pool,
                    &["when is my next", "next"],
                    &["when is the upcoming", "what time is my next"],
                    &["when do i next have", "upcoming"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {event}?"),
                    format!("{SELECT_KW} * FROM events WHERE ref({})", sq(event)),
                )
            }
            5 => {
                let ask = split_phrase(
                    pool,
                    &["how much did i spend at", "total spent at"],
                    &["what did i pay at", "spending at"],
                    &["sum of purchases at", "how much did i spend at"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {merch} this month?"),
                    format!(
                        "{SELECT_KW} sum(amount) FROM transactions WHERE flow = 'spending' AND about({}) AND during('this month')",
                        sq(merch)
                    ),
                )
            }
            6 => {
                let ask = split_phrase(
                    pool,
                    &["did i log my", "check if i logged"],
                    &["did i record my", "any transactions for"],
                    &["did i add my", "transactions at"],
                    i,
                );
                let tail = if ask.ends_with("my") {
                    " trip yesterday?"
                } else {
                    " yesterday?"
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {merch}{tail}"),
                    format!("{SELECT_KW} * FROM transactions WHERE during('yesterday')"),
                )
            }
            7 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "whats on my plate today?",
                        "whats left on my to do list today?",
                    ],
                    &["what tasks are due today?", "anything due today?"],
                    &["my open reminders today?", "todos on my plate today?"],
                    i,
                );
                let prompt = if i % 42 < 21 {
                    ask.to_owned()
                } else {
                    format!("{lead} {ask}")
                };
                RawSample::simple(
                    Slice::S1,
                    prompt,
                    format!("{SELECT_KW} * FROM tasks WHERE status = 'open' AND during('today')"),
                )
            }
            8 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "what do i have this week?",
                        "anything on my calendar this week?",
                    ],
                    &["whats on my schedule this week?", "events this week?"],
                    &["how busy is my week?", "show my week on calendar"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask}"),
                    format!("{SELECT_KW} * FROM events WHERE during('this week')"),
                )
            }
            9 => RawSample::simple(
                Slice::S1,
                format!("show my overdue {tag} tasks"),
                format!(
                    "{SELECT_KW} * FROM tasks WHERE status = 'open' AND during('overdue') AND about({})",
                    sq(tag)
                ),
            ),
            10 => RawSample::simple(
                Slice::S1,
                format!("whats my {cat} budget this month?"),
                format!("{SELECT_KW} * FROM budgets WHERE during('this month')"),
            ),
            11 => {
                let ask = split_phrase(
                    pool,
                    &["what's due this week?", "reminders due this week?"],
                    &["whats due this week?", "tasks due this week?"],
                    &["anything due this week?", "open tasks due this week?"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    ask.to_owned(),
                    format!(
                        "{SELECT_KW} * FROM tasks WHERE status = 'open' AND during('this week')"
                    ),
                )
            }
            12 => {
                let ask = split_phrase(
                    pool,
                    &["list my starred tasks", "show starred reminders"],
                    &["starred tasks please", "which reminders are starred?"],
                    &["show my flagged tasks", "starred to-dos"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    ask.to_owned(),
                    format!("{SELECT_KW} * FROM tasks WHERE starred = true"),
                )
            }
            13 => {
                let (nat, can) = if i % 36 < 18 {
                    ("yesterday", "yesterday")
                } else {
                    ("today", "today")
                };
                let ask = split_phrase(
                    pool,
                    &["what tasks did i finish", "which tasks did i complete"],
                    &["completed tasks from", "what did i check off"],
                    &["reminders i finished", "tasks finished"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {nat}?"),
                    format!(
                        "{SELECT_KW} * FROM tasks WHERE status = 'completed' AND completed = at({sq_can})",
                        sq_can = sq(can)
                    ),
                )
            }
            14 => {
                let ph = split_phrase(
                    pool,
                    &["whats my average", "average"],
                    &["avg spend on", "mean"],
                    &["average monthly spend on", "avg"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{ph} {cat} spend this month?"),
                    format!(
                        "{SELECT_KW} avg(amount) FROM transactions WHERE flow = 'spending' AND about({}) AND during('this month')",
                        sq(cat)
                    ),
                )
            }
            15 => {
                let ask = split_phrase(
                    pool,
                    &["did i already start a", "did i delete my"],
                    &["do i have a", "is there a"],
                    &["already started a", "removed my"],
                    i,
                );
                let tail = if ask.contains("delete") || ask.contains("removed") {
                    " note?"
                } else {
                    " checklist note?"
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {tag}{tail}"),
                    format!("{SELECT_KW} * FROM notes WHERE about({})", sq(tag)),
                )
            }
            16 => {
                let ask = split_phrase(
                    pool,
                    &["who is in my circle?", "list my circle"],
                    &["everyone in my circle", "who all are in my contacts?"],
                    &["show everyone in my circle", "members in my circle"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    ask.to_owned(),
                    format!("{SELECT_KW} * FROM people"),
                )
            }
            17 => {
                let topic = split_phrase(
                    pool,
                    &["visa application", "license renewal"],
                    &["insurance claim", "permit renewal"],
                    &["tax refund", "car warranty"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("where do things stand with my {topic}"),
                    format!("{SELECT_KW} * FROM vault WHERE about({})", sq(topic)),
                )
            }
            18 => {
                let ask = split_phrase(
                    pool,
                    &["show", "open"],
                    &["pull up", "who is"],
                    &["show me", "lookup"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {person}"),
                    format!("{SELECT_KW} * FROM people WHERE ref({})", sq(person)),
                )
            }
            19 => {
                let appt = split_phrase(
                    pool,
                    &["the dentist", "hotel"],
                    &["annual checkup", "flight"],
                    &["vet visit", "eye exam"],
                    i,
                );
                let ask = split_phrase(
                    pool,
                    &["did i already book", "is"],
                    &["have i booked", "did i schedule"],
                    &["have i scheduled", "is there an appointment for"],
                    i,
                );
                let prompt = if ask == "is" {
                    format!("is {appt} booked?")
                } else if ask == "have i scheduled" {
                    format!("have i scheduled {appt} yet?")
                } else {
                    format!("{ask} {appt}?")
                };
                RawSample::simple(
                    Slice::S1,
                    prompt,
                    format!("{SELECT_KW} * FROM events WHERE about({})", sq(appt)),
                )
            }
            _ => {
                let ask = split_phrase(
                    pool,
                    &["whats in my", "read my"],
                    &["summarize my", "check my"],
                    &["pull up my", "show whats in my"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {note} note?"),
                    format!("{SELECT_KW} * FROM notes WHERE ref({})", sq(note)),
                )
            }
        };
        out.push(ex);
    }
}

fn pick_temporal(salt: usize) -> (&'static str, &'static str) {
    const ITEMS: &[(&str, &str)] = &[
        ("today", "today"),
        ("tomorrow", "tomorrow"),
        ("yesterday", "yesterday"),
        ("day after tomorrow", "day after tomorrow"),
        ("this week", "this week"),
        ("last week", "last week"),
        ("this month", "this month"),
        ("last month", "last month"),
        ("this year", "this year"),
        ("monday morning", "monday morning"),
    ];
    ITEMS[salt % ITEMS.len()]
}

fn pick_clock_window(salt: usize) -> (&'static str, &'static str) {
    const ITEMS: &[(&str, &str)] = &[
        ("at 2:30pm tomorrow", "tomorrow 14:30"),
        ("tomorrow morning", "tomorrow morning"),
        ("friday afternoon", "friday afternoon"),
        ("at 10am monday", "monday 10:00"),
    ];
    ITEMS[salt % ITEMS.len()]
}

fn sample_entity(
    pool: &SplitPool,
    op: &str,
    field: &str,
    app: &str,
    salt: usize,
) -> (String, String) {
    let kind = if field.contains("category") || op.starts_with("budget") {
        "category"
    } else if field.contains("person") || field.contains("people") || app == "people" {
        "person"
    } else if op.starts_with("transaction") {
        "transaction"
    } else if op.starts_with("workout") {
        "workout"
    } else if op.starts_with("container") {
        "folder"
    } else if op.starts_with("album") {
        "album"
    } else if op.starts_with("task") || app == "reminders" {
        "task"
    } else if op.starts_with("event") || app == "calendar" {
        "event"
    } else if op.starts_with("note") || app == "notes" {
        "note"
    } else if op.starts_with("document") || app == "docs" {
        "document"
    } else if op.starts_with("account") || app == "money" {
        "account"
    } else {
        "task"
    };
    let title = match kind {
        "person" => pick(pool.people_a, salt).to_owned(),
        "event" => pick(pool.events, salt).to_owned(),
        "note" => pick(pool.notes, salt).to_owned(),
        "document" => pick(pool.docs, salt).to_owned(),
        "account" => pick(pool.accounts, salt).to_owned(),
        "category" => pick(pool.categories, salt).to_owned(),
        "transaction" => pick(pool.merchants, salt).to_owned(),
        "workout" => pick(pool.workouts, salt).to_owned(),
        "folder" | "album" => pick(pool.folders, salt).to_owned(),
        _ => cap_first(pick(pool.tasks, salt)),
    };
    (kind.to_owned(), title)
}

fn sample_text(pool: &SplitPool, field: &str, _app: &str, salt: usize) -> String {
    if field.contains("label") {
        pick(pool.tags, salt).to_owned()
    } else if field.contains("body") || field.contains("memo") || field.contains("description") {
        pick(pool.note_snippets, salt).to_owned()
    } else {
        cap_first(pick(pool.tasks, salt))
    }
}

fn sample_topic(pool: &SplitPool, kind: &str, salt: usize) -> String {
    match kind {
        "transaction" => pick(pool.merchants, salt).to_owned(),
        "document" => pick(pool.docs, salt).to_owned(),
        "note" => pick(pool.notes, salt).to_owned(),
        _ => pick(pool.tags, salt).to_owned(),
    }
}

fn eval_with_sample(user_text: String, bindings: &[String], expr: &str) -> RawSample {
    let refs: Vec<&str> = bindings.iter().map(String::as_str).collect();
    RawSample::simple(Slice::S1, user_text, eval_with(&refs, expr))
}

fn naturalize_casing(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_word = String::new();
    let mut seen_first_alpha = false;
    let mut chars = input.char_indices().peekable();

    while let Some((idx, ch)) = chars.peek().copied() {
        if !ch.is_ascii_alphabetic() {
            out.push(ch);
            chars.next();
            continue;
        }
        let start = idx;
        let mut end = idx;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_ascii_alphabetic() || c == '\'' {
                end = i + c.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let token = &input[start..end];
        let lower = token.to_ascii_lowercase();
        let next_word = input[end..]
            .split(|c: char| !c.is_alphanumeric())
            .find(|w| !w.is_empty())
            .map(str::to_ascii_lowercase);

        let is_day_or_yr = |w: &str| {
            let trimmed = w
                .strip_suffix("st")
                .or_else(|| w.strip_suffix("nd"))
                .or_else(|| w.strip_suffix("rd"))
                .or_else(|| w.strip_suffix("th"))
                .unwrap_or(w);
            trimmed
                .parse::<u16>()
                .is_ok_and(|n| (1..=31).contains(&n) || (1900..=2099).contains(&n))
        };
        let month_cue = matches!(
            prev_word.as_str(),
            "in" | "for"
                | "during"
                | "since"
                | "until"
                | "till"
                | "by"
                | "of"
                | "from"
                | "to"
                | "last"
                | "this"
                | "next"
                | "between"
                | "through"
        ) || next_word.as_deref().is_some_and(is_day_or_yr);

        let cased = match lower.as_str() {
            "i" => "I".to_owned(),
            "i'm" => "I'm".to_owned(),
            "i've" => "I've".to_owned(),
            "i'll" => "I'll".to_owned(),
            "i'd" => "I'd".to_owned(),
            "january" | "jan" | "february" | "feb" | "april" | "apr" | "june" | "jun" | "july"
            | "jul" | "august" | "aug" | "september" | "sep" | "sept" | "october" | "oct"
            | "november" | "nov" | "december" | "dec" | "monday" | "mon" | "tuesday" | "tue"
            | "tues" | "wednesday" | "wed" | "thursday" | "thu" | "thurs" | "friday" | "fri"
            | "saturday" | "sat" | "sunday" | "sun" => cap_first(&lower),
            "march" | "mar" | "may" if month_cue => cap_first(&lower),
            _ if !seen_first_alpha => cap_first(token),
            _ => token.to_owned(),
        };
        seen_first_alpha = true;
        out.push_str(&cased);
        prev_word = lower;
    }
    out
}

fn decap_starter(text: &str) -> String {
    let trimmed = text.trim_start();
    let Some(first_word_end) = trimmed.find(|c: char| !c.is_ascii_alphabetic() && c != '\'') else {
        return trimmed.to_owned();
    };
    let word = &trimmed[..first_word_end];
    let lower = word.to_ascii_lowercase();
    let safe_to_lower = matches!(
        lower.as_str(),
        "what"
            | "what's"
            | "which"
            | "who"
            | "when"
            | "where"
            | "how"
            | "am"
            | "is"
            | "are"
            | "do"
            | "did"
            | "does"
            | "can"
            | "could"
            | "will"
            | "would"
            | "may"
            | "should"
            | "show"
            | "list"
            | "tell"
            | "find"
            | "move"
            | "create"
            | "add"
            | "count"
            | "check"
            | "look"
            | "remind"
            | "set"
            | "make"
            | "schedule"
            | "please"
            | "go"
            | "help"
            | "need"
            | "let"
            | "total"
            | "spending"
            | "category"
            | "expenses"
            | "money"
            | "events"
            | "tasks"
            | "reminders"
            | "people"
            | "contacts"
            | "days"
            | "weeks"
            | "average"
            | "mean"
            | "daily"
            | "purchases"
            | "open"
            | "first"
            | "latest"
            | "next"
            | "closing"
            | "span"
            | "share"
            | "percent"
            | "give"
            | "log"
            | "rename"
            | "delete"
            | "cancel"
            | "complete"
            | "mark"
            | "my"
            | "any"
            | "anyone"
    );
    if safe_to_lower && word.starts_with(|c: char| c.is_ascii_uppercase()) {
        format!("{lower}{}", &trimmed[first_word_end..])
    } else {
        trimmed.to_owned()
    }
}

fn dedup_utterance(pool: &SplitPool, text: &str, salt: usize) -> String {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let starts_with_leadin = [
        "please ",
        "can you ",
        "go ahead and ",
        "help me ",
        "i want to ",
        "need to ",
        "could you ",
        "let us ",
        "let's ",
        "make sure to ",
        "i'd like to ",
    ]
    .iter()
    .any(|p| lower.starts_with(p));
    let starts_with_clause = [
        "what",
        "which",
        "who",
        "when",
        "where",
        "how",
        "am ",
        "is ",
        "are ",
        "do ",
        "did ",
        "does ",
        "can ",
        "could ",
        "will ",
        "would ",
        "may ",
        "should ",
        "show ",
        "list ",
        "tell ",
        "find ",
        "move ",
        "create ",
        "add ",
        "count ",
        "check ",
        "look ",
        "remind ",
        "set ",
        "make ",
        "schedule ",
        "i ",
        "i'm ",
        "i've ",
        "i'll ",
        "i'd ",
        "my ",
        "any",
        "anyone",
        "give ",
        "log ",
        "rename ",
        "delete ",
        "cancel ",
        "complete ",
        "mark ",
        "difference ",
        "compare ",
        "change ",
        "extra ",
    ]
    .iter()
    .any(|p| lower.starts_with(p));

    if starts_with_leadin || starts_with_clause {
        const OPENERS: &[&str] = &[
            "Hey,",
            "Quick check:",
            "By the way,",
            "Just checking,",
            "Also,",
            "One thing:",
            "Quick question:",
            "For me,",
        ];
        let opener = OPENERS[salt % OPENERS.len()];
        let body = decap_starter(trimmed);
        format!("{opener} {body}")
    } else {
        let lead = pick(pool.leadins, salt);
        format!("{lead} {}", decap_starter(trimmed))
    }
}

fn make_vault_match(kind: &str, title: &str, detail: &str) -> centraid_assist::ground::VaultMatch {
    centraid_assist::ground::VaultMatch {
        handle: String::new(),
        kind: kind.to_owned(),
        entity_id: String::new(),
        title: title.to_owned(),
        detail: detail.to_owned(),
        overlap_words: Vec::new(),
    }
}

fn assign_match_handles(matches: &mut [centraid_assist::ground::VaultMatch]) {
    for (idx, m) in matches.iter_mut().enumerate() {
        m.handle = format!("@m{}", idx + 1);
    }
}

fn distractor_pool_item(pool: &SplitPool, idx: usize) -> centraid_assist::ground::VaultMatch {
    match idx % 9 {
        0 => make_vault_match("person", pick(pool.people_a, idx), ""),
        1 => make_vault_match("task", &cap_first(pick(pool.tasks, idx)), "open"),
        2 => make_vault_match("event", pick(pool.events, idx), ""),
        3 => make_vault_match("note", pick(pool.notes, idx), ""),
        4 => make_vault_match("document", pick(pool.docs, idx), ""),
        5 => make_vault_match("transaction", pick(pool.merchants, idx), "merchant"),
        6 => make_vault_match("album", pick(pool.places, idx), ""),
        7 => make_vault_match("folder", pick(pool.folders, idx), ""),
        _ => make_vault_match("category", &cap_first(pick(pool.categories, idx)), ""),
    }
}

fn random_distractor_matches(
    pool: &SplitPool,
    rng: &mut SeededRng,
    user_text: &str,
) -> Vec<centraid_assist::ground::VaultMatch> {
    let lower = user_text.to_ascii_lowercase();
    let want = 1 + rng.gen_range(4);
    let mut out = Vec::with_capacity(want);
    for attempt in 0..(want * 4) {
        if out.len() >= want {
            break;
        }
        let d = distractor_pool_item(pool, rng.gen_range(97) + attempt);
        let title_lower = d.title.to_ascii_lowercase();
        let collides = title_lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.len() >= 3 && lower.contains(w));
        if !collides
            && !out.iter().any(|x: &centraid_assist::ground::VaultMatch| {
                x.kind == d.kind && x.title == d.title
            })
        {
            out.push(d);
        }
    }
    assign_match_handles(&mut out);
    out
}

fn build_matches_with_target(
    pool: &SplitPool,
    rng: &mut SeededRng,
    target: centraid_assist::ground::VaultMatch,
) -> (Vec<centraid_assist::ground::VaultMatch>, u8) {
    let n_dist = 1 + rng.gen_range(4);
    let mut items = Vec::with_capacity(n_dist + 1);
    for attempt in 0..(n_dist * 3) {
        if items.len() >= n_dist {
            break;
        }
        let d = distractor_pool_item(pool, rng.gen_range(113) + attempt);
        if d.title != target.title
            && !items.iter().any(|x: &centraid_assist::ground::VaultMatch| {
                x.kind == d.kind && x.title == d.title
            })
        {
            items.push(d);
        }
    }
    let pos = rng.gen_range(items.len() + 1).min(5);
    let mut all = items;
    if pos >= all.len() {
        all.push(target);
    } else {
        all.insert(pos, target);
    }
    if all.len() > 6 {
        all.truncate(6);
    }
    assign_match_handles(&mut all);
    (all, (pos + 1) as u8)
}

fn inject_mobile_typo(text: &str, seed: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 4 {
        return text.to_owned();
    }
    let mut best_word: Option<(usize, usize)> = None;
    let mut start = 0usize;
    for (idx, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphabetic() {
            if idx - start >= 4 && best_word.is_none_or(|(bs, be)| idx - start > be - bs) {
                best_word = Some((start, idx));
            }
            start = idx + 1;
        }
    }
    if chars.len() - start >= 4 && best_word.is_none_or(|(bs, be)| chars.len() - start > be - bs) {
        best_word = Some((start, chars.len()));
    }
    let Some((ws, we)) = best_word else {
        return text.to_owned();
    };
    let mut out = chars.clone();
    let mid = ws + 1 + (seed % (we - ws - 2).max(1));
    if seed.is_multiple_of(2)
        && mid + 1 < we
        && out[mid].is_ascii_alphabetic()
        && out[mid + 1].is_ascii_alphabetic()
    {
        out.swap(mid, mid + 1);
    } else if out.len() > 4 && mid < we {
        out.remove(mid);
    }
    out.into_iter().collect()
}

fn build_v24_grounded_and_contrastives(
    pool: &SplitPool,
    count: usize,
    rng: &mut SeededRng,
    out: &mut Vec<RawSample>,
) {
    const MONTHS: &[(&str, &str)] = &[
        ("January", "january"),
        ("February", "february"),
        ("March", "march"),
        ("April", "april"),
        ("May", "may"),
        ("June", "june"),
        ("July", "july"),
        ("August", "august"),
        ("September", "september"),
        ("October", "october"),
        ("November", "november"),
        ("December", "december"),
    ];
    const WEIGHTS: &[&str] = &["64.2", "68.5", "71.6", "72.4", "74.8", "79.3", "81.0"];
    const AGES: &[&str] = &["28", "31", "34", "37", "42", "45"];

    for i in 0..count {
        let step = i / 32;
        let person = pick(pool.people_a, step + 1);
        let person2 = pick(pool.people_a, step + 3);
        let task = pick(pool.tasks, step + 2);
        let task2 = pick(pool.tasks, step + 5);
        let event = pick(pool.events, step + 1);
        let note = pick(pool.notes, step + 4);
        let doc = pick(pool.docs, step + 2);
        let merch = pick(pool.merchants, step + 3);
        let cat = pick(pool.categories, step + 1);
        let place = pick(pool.places, step + 2);
        let folder = pick(pool.folders, step + 1);
        let workout = pick(pool.workouts, step + 1);
        let amt = pick(pool.amounts, step + 3);
        let (m_disp, m_canon) = MONTHS[(step * 7 + i) % MONTHS.len()];
        let (m2_disp, m2_canon) = MONTHS[(step * 7 + i + 1) % MONTHS.len()];
        let weight = WEIGHTS[step % WEIGHTS.len()];
        let age = AGES[step % AGES.len()];
        let use_typo = i % 32 < 3;

        let ex = match i % 32 {
            0 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("transaction", merch, "merchant"),
                );
                let merch_q = if use_typo {
                    inject_mobile_typo(merch, step)
                } else {
                    merch.to_owned()
                };
                let ask = format!("how much did I spend at {merch_q} in {m_disp}?");
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!(
                            "flow = 'spending' AND about(@m{slot}) AND during({})",
                            sq(m_canon)
                        ),
                    ),
                );
                r.matches = matches;
                r
            }
            1 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("transaction", merch, "merchant"),
                );
                let asc = step % 2 == 1;
                let ph = if asc {
                    split_phrase(
                        pool,
                        &["smallest purchase in", "lowest expense in"],
                        &["cheapest buy in", "tiniest purchase in"],
                        &["least spend during", "smallest charge in"],
                        step,
                    )
                } else {
                    split_phrase(
                        pool,
                        &["biggest purchase in", "largest expense in"],
                        &["highest buy in", "priciest purchase in"],
                        &["top spend during", "costliest charge in"],
                        step,
                    )
                };
                let ex_kw = split_phrase(
                    pool,
                    &["apart from", "excluding"],
                    &["other than", "except"],
                    &["leaving out", "skipping"],
                    step,
                );
                let merch_q = if use_typo {
                    inject_mobile_typo(merch, step + 1)
                } else {
                    merch.to_owned()
                };
                let dir = if asc { "ASC" } else { "DESC" };
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("{ph} {m_disp} {ex_kw} {merch_q}"),
                    format!(
                        "{} ORDER BY amount {dir} LIMIT 1",
                        select_where(
                            "*",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND during({}) AND NOT about(@m{slot})",
                                sq(m_canon)
                            ),
                        )
                    ),
                );
                r.matches = matches;
                r
            }
            2 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("album", place, ""));
                let place_q = if use_typo {
                    inject_mobile_typo(place, step)
                } else {
                    place.to_owned()
                };
                let ph = split_phrase(
                    pool,
                    &["show my", "pull up my"],
                    &["open my", "find my"],
                    &["list my", "bring up my"],
                    step,
                );
                let noun = split_phrase(pool, &["photos"], &["pics"], &["snaps"], step);
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("{ph} {place_q} album {noun}"),
                    select_where("*", "photos", &format!("in_album = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            3 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("notebook", place, ""));
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("notes in my {place} notebook"),
                    select_where("*", "notes", &format!("in_notebook = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            4 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("folder", folder, ""));
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("documents inside the {folder} folder"),
                    select_where("*", "documents", &format!("in_folder = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            5 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("task_list", folder, ""));
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("open reminders on my {folder} list"),
                    select_where(
                        "*",
                        "tasks",
                        &format!("status = 'open' AND in_list = ref(@m{slot})"),
                    ),
                );
                r.matches = matches;
                r
            }
            6 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("task", &cap_first(task), "open"),
                );
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("subtasks under {}", cap_first(task)),
                    select_where("*", "tasks", &format!("parent_task = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            7 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("reminders about {person}"),
                    select_where("*", "tasks", &format!("about_person = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            8 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("notes about {person}"),
                    select_where("*", "notes", &format!("about_person = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            9 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("events with {person} in {m_disp}"),
                    select_where(
                        "*",
                        "events",
                        &format!("with_person = ref(@m{slot}) AND during({})", sq(m_canon)),
                    ),
                );
                r.matches = matches;
                r
            }
            10 => {
                let topic = split_phrase(
                    pool,
                    &[
                        "snake plant",
                        "door buzzer",
                        "coffee grind",
                        "warranty code",
                    ],
                    &[
                        "fern watering",
                        "gate code hint",
                        "tea steep time",
                        "serial lookup",
                    ],
                    &[
                        "cactus care",
                        "intercom steps",
                        "filter size",
                        "return window",
                    ],
                    step,
                );
                let detail = split_phrase(
                    pool,
                    &[
                        "only when soil is dry",
                        "ring twice after 8pm",
                        "medium fine grind",
                        "valid next autumn",
                    ],
                    &[
                        "mist leaves weekly",
                        "press hash then 4",
                        "steep three minutes",
                        "stored on receipt",
                    ],
                    &[
                        "bright indirect light",
                        "hold buzzer button",
                        "use cone filter",
                        "thirty day return",
                    ],
                    step,
                );
                if step % 2 == 0 {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("note", note, detail),
                    );
                    let ask_lead = split_phrase(
                        pool,
                        &["what does my note say about", "check my note for"],
                        &["what did I jot down about", "read the note mentioning"],
                        &["find what I wrote on", "what's in my note regarding"],
                        step,
                    );
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("{ask_lead} {topic}?"),
                        select_where("*", "notes", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                } else {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("document", doc, detail),
                    );
                    let ask_lead = split_phrase(
                        pool,
                        &["what does the document say about", "which clause covers"],
                        &["check my scanned doc for", "what's in my PDF about"],
                        &["look up in my document", "find the doc mentioning"],
                        step,
                    );
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("{ask_lead} {topic}?"),
                        select_where("*", "documents", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                }
            }
            11 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("task", &cap_first(task), "open"),
                );
                let ph = split_phrase(
                    pool,
                    &["push", "move"],
                    &["reschedule", "shift"],
                    &["bump", "delay"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} the {task} reminder to Friday"),
                    format!("do(task.edit(id=ref(@m{slot}), due=at('friday')))"),
                );
                r.matches = matches;
                r
            }
            12 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("task", &cap_first(task2), "open"),
                );
                let ph = split_phrase(
                    pool,
                    &["tick off", "mark done"],
                    &["complete", "check off"],
                    &["finish up", "close out"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {task2}"),
                    format!("do(task.complete(id=ref(@m{slot})))"),
                );
                r.matches = matches;
                r
            }
            13 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("event", event, ""));
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("move {event} to tomorrow at 3pm"),
                    format!("do(event.edit(id=ref(@m{slot}), starts=at('tomorrow 15:00')))"),
                );
                r.matches = matches;
                r
            }
            14 => {
                let mut r = match step % 4 {
                    0 => {
                        let ph = split_phrase(
                            pool,
                            &["set that to", "switch that to", "change it to"],
                            &["try that for", "update it to"],
                            &["show that for", "rerun for"],
                            step,
                        );
                        let mut s = RawSample::simple(
                            Slice::S12,
                            format!("{ph} {m2_disp}"),
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!(
                                    "flow = 'spending' AND about({}) AND during({})",
                                    sq(merch),
                                    sq(m2_canon)
                                ),
                            ),
                        );
                        s.prev_stmt = Some(select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(merch),
                                sq(m_canon)
                            ),
                        ));
                        s
                    }
                    1 => {
                        let ph = split_phrase(
                            pool,
                            &["and the month after?", "what about the following month?"],
                            &[
                                "same for the next month?",
                                "how about the month after that?",
                            ],
                            &["and one month later?", "check the month right after?"],
                            step,
                        );
                        let mut s = RawSample::simple(
                            Slice::S12,
                            ph.to_owned(),
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!(
                                    "flow = 'spending' AND about({}) AND during({})",
                                    sq(cat),
                                    sq(m2_canon)
                                ),
                            ),
                        );
                        s.prev_stmt = Some(select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(cat),
                                sq(m_canon)
                            ),
                        ));
                        s
                    }
                    2 => {
                        let ph = split_phrase(
                            pool,
                            &["where is it?", "what's the location for it?"],
                            &["where is that happening?", "where do we meet for it?"],
                            &["what place is that at?", "where is that one?"],
                            step,
                        );
                        let mut s = RawSample::simple(
                            Slice::S12,
                            ph.to_owned(),
                            select_where("*", "events", "ref(it)"),
                        );
                        s.focus = Some(("event".to_owned(), event.to_owned()));
                        s
                    }
                    _ => {
                        let ph = split_phrase(
                            pool,
                            &["push it an hour later", "move it 1 hour later"],
                            &["shift that back by 1 hour", "bump it by an hour"],
                            &["delay that one by an hour", "slide it 1 hour later"],
                            step,
                        );
                        let mut s = RawSample::simple(
                            Slice::S12,
                            ph.to_owned(),
                            "do(event.edit(id=ref(it), shift=interval '1 hour'))".to_owned(),
                        );
                        s.focus = Some(("event".to_owned(), event.to_owned()));
                        s
                    }
                };
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            15 => {
                let ask = match pool.split_tag {
                    "tr" => {
                        if step % 2 == 0 {
                            format!("i was {weight} kg on the scales today")
                        } else {
                            format!("weighed {weight} kg this morning")
                        }
                    }
                    "va" => {
                        if step % 2 == 0 {
                            format!("scales read {weight} kg today")
                        } else {
                            format!("my weight was {weight} kg today")
                        }
                    }
                    _ => {
                        if step % 2 == 0 {
                            format!("stepped on the scale at {weight} kg today")
                        } else {
                            format!("logged scale weight {weight} kg today")
                        }
                    }
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    format!(
                        "do(measurement.log(value={weight}, metric='weight_kg', day=at('today')))"
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            16 => {
                let (period_txt, period_ir) = if step % 2 == 0 {
                    ("this week", "this week")
                } else {
                    ("next week", "next week")
                };
                let ask = match pool.split_tag {
                    "tr" => {
                        if step % 2 == 0 {
                            format!("which day {period_txt} am I busiest?")
                        } else {
                            format!("busiest day {period_txt}")
                        }
                    }
                    "va" => {
                        if step % 2 == 0 {
                            format!("what's my packed day {period_txt}?")
                        } else {
                            format!("most crowded day {period_txt}")
                        }
                    }
                    _ => {
                        if step % 2 == 0 {
                            format!("which day has the most on {period_txt}?")
                        } else {
                            format!("heaviest calendar day {period_txt}")
                        }
                    }
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where(
                        "day, count(*)",
                        "events",
                        &format!("during({}) GROUP BY day", sq(period_ir)),
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            17 => {
                let ask = match step % 4 {
                    0 => format!("email {person} that the {doc} is done"),
                    1 => format!("text {person2} that dinner is sorted"),
                    2 => format!("send {person} a message saying the {task} is finished"),
                    _ => format!("whatsapp {person2} that the {folder} is ready"),
                };
                let mut r = RawSample::simple(Slice::S2, ask, "CHAT()".to_owned());
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            18 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "how do i connect my printer to the wifi?",
                        "why does my wifi take so long to connect?",
                        "tips for improving home wifi signal",
                    ],
                    &[
                        "how can i stop my laptop dropping wifi?",
                        "why is my wifi connection unstable?",
                        "how to troubleshoot slow wifi at home",
                    ],
                    &[
                        "why won't my tablet stay on wifi?",
                        "how to fix weak wifi in the bedroom?",
                        "reasons a router keeps losing wifi",
                    ],
                    step,
                )
                .to_owned();
                let mut r = RawSample::simple(Slice::S2, ask, "CHAT()".to_owned());
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            19 => {
                let mut r = match step % 3 {
                    0 => {
                        let ask = split_phrase(
                            pool,
                            &[
                                "show high priority open reminders",
                                "which open tasks are high priority?",
                            ],
                            &[
                                "list top priority unfinished reminders",
                                "which pending reminders are marked urgent?",
                            ],
                            &[
                                "find priority 1 open reminders",
                                "what urgent open tasks do I have?",
                            ],
                            step,
                        )
                        .to_owned();
                        RawSample::simple(
                            Slice::S1,
                            ask,
                            select_where("*", "tasks", "status = 'open' AND priority = 1"),
                        )
                    }
                    1 => {
                        let (matches, slot) = build_matches_with_target(
                            pool,
                            rng,
                            make_vault_match("category", &cap_first(cat), ""),
                        );
                        let mut s = RawSample::simple(
                            Slice::S1,
                            format!("what's my budget for {cat}?"),
                            select_where("*", "budgets", &format!("about(@m{slot})")),
                        );
                        s.matches = matches;
                        s
                    }
                    _ => {
                        let (matches, slot) = build_matches_with_target(
                            pool,
                            rng,
                            make_vault_match("document", doc, ""),
                        );
                        let mut s = RawSample::simple(
                            Slice::S1,
                            format!("find {doc} in my documents"),
                            select_where("*", "documents", &format!("about(@m{slot})")),
                        );
                        s.matches = matches;
                        s
                    }
                };
                if r.matches.is_empty() {
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                }
                r
            }
            20 => match step % 3 {
                0 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "what's my average daily steps this month?",
                            "average steps per day this month",
                        ],
                        &[
                            "mean daily steps for this month",
                            "how many steps a day am I averaging this month?",
                        ],
                        &[
                            "daily step average this month?",
                            "steps averaged per day this month",
                        ],
                        step,
                    )
                    .to_owned();
                    let mut r = eval_with_sample(
                        ask,
                        &[select_where(
                            "sum(value)",
                            "daily_figures",
                            "metric = 'steps' AND during('this month')",
                        )],
                        "$1 / days('this month')",
                    );
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
                1 => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("category", &cap_first(cat), ""),
                    );
                    let prompt = match step % 3 {
                        0 => {
                            let ph = split_phrase(
                                pool,
                                &[
                                    "how much more did I spend on",
                                    "how much extra did I spend on",
                                ],
                                &["extra spent on", "more spent on"],
                                &["how much extra went to", "what more went to"],
                                step,
                            );
                            format!("{ph} {cat} in {m_disp} than {m2_disp}?")
                        }
                        1 => {
                            let ph = split_phrase(
                                pool,
                                &["difference in spending on", "gap in spending on"],
                                &["change in spending on", "spending difference for"],
                                &["spend delta for", "difference for"],
                                step,
                            );
                            format!("{ph} {cat} between {m_disp} and {m2_disp}")
                        }
                        _ => {
                            let ph = split_phrase(
                                pool,
                                &["compare spending on", "compare spend on"],
                                &["compare spend difference for", "compare costs for"],
                                &["compare outlay on", "check difference on"],
                                step,
                            );
                            format!("{ph} {cat} in {m_disp} vs {m2_disp}")
                        }
                    };
                    let mut r = eval_with_sample(
                        prompt,
                        &[
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!(
                                    "flow = 'spending' AND about(@m{slot}) AND during({})",
                                    sq(m_canon)
                                ),
                            ),
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!(
                                    "flow = 'spending' AND about(@m{slot}) AND during({})",
                                    sq(m2_canon)
                                ),
                            ),
                        ],
                        "$1 - $2",
                    );
                    r.matches = matches;
                    r
                }
                _ => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("category", &cap_first(cat), ""),
                    );
                    let ph = split_phrase(
                        pool,
                        &[
                            "what percent of my income went to",
                            "share of income spent on",
                        ],
                        &["percentage of income for", "income percent spent on"],
                        &["what % of earnings went toward", "fraction of income on"],
                        step,
                    );
                    let mut r = eval_with_sample(
                        format!("{ph} {cat} in {m_disp}?"),
                        &[
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!("flow = 'income' AND during({})", sq(m_canon)),
                            ),
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!(
                                    "flow = 'spending' AND about(@m{slot}) AND during({})",
                                    sq(m_canon)
                                ),
                            ),
                        ],
                        "($2 / $1) in %",
                    );
                    r.matches = matches;
                    r
                }
            },
            21 => match step % 5 {
                0 => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("transaction", merch, "merchant"),
                    );
                    let ph = split_phrase(
                        pool,
                        &["how much is my monthly", "what's my subscription cost for"],
                        &["latest monthly charge for", "recurring bill for"],
                        &["price per month of", "what does my plan charge for"],
                        step,
                    );
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("{ph} {merch}?"),
                        format!(
                            "{} ORDER BY posted DESC LIMIT 1",
                            select_where(
                                "*",
                                "transactions",
                                &format!("flow = 'spending' AND about(@m{slot})"),
                            )
                        ),
                    );
                    r.matches = matches;
                    r
                }
                1 => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("transaction", merch, "merchant"),
                    );
                    let ph = split_phrase(
                        pool,
                        &["how many times did I buy from", "count my visits to"],
                        &["how often did I visit", "number of purchases at"],
                        &["total trips to", "how many charges at"],
                        step,
                    );
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("{ph} {merch} this year?"),
                        select_where(
                            "count(*)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about(@m{slot}) AND during('this year')"
                            ),
                        ),
                    );
                    r.matches = matches;
                    r
                }
                2 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "how much money do I have across all accounts?",
                            "total balance of my accounts",
                        ],
                        &[
                            "show all account balances",
                            "what's sitting in my accounts combined?",
                        ],
                        &[
                            "list balances across accounts",
                            "combined balance of all my accounts",
                        ],
                        step,
                    )
                    .to_owned();
                    let mut r =
                        RawSample::simple(Slice::S1, ask, format!("{SELECT_KW} * FROM accounts"));
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
                3 => {
                    let asc = step % 2 == 1;
                    let ph = if asc {
                        split_phrase(
                            pool,
                            &["smallest purchase in", "lowest spend in"],
                            &["cheapest expense during", "lowest charge in"],
                            &["least purchase in", "smallest buy during"],
                            step,
                        )
                    } else {
                        split_phrase(
                            pool,
                            &["biggest purchase in", "largest spend in"],
                            &["top expense during", "highest charge in"],
                            &["priciest purchase in", "costliest buy during"],
                            step,
                        )
                    };
                    let ex_kw = split_phrase(
                        pool,
                        &["apart from", "excluding"],
                        &["other than", "except"],
                        &["without counting", "skipping"],
                        step,
                    );
                    let dir = if asc { "ASC" } else { "DESC" };
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {m_disp} {ex_kw} {cat}"),
                        format!(
                            "{} ORDER BY amount {dir} LIMIT 1",
                            select_where(
                                "*",
                                "transactions",
                                &format!(
                                    "flow = 'spending' AND during({}) AND NOT about({})",
                                    sq(m_canon),
                                    sq(cat)
                                ),
                            )
                        ),
                    )
                }
                _ => {
                    let ph = split_phrase(
                        pool,
                        &["what did I buy on the 21st?", "my spending on day 21"],
                        &["purchases made on the 21st", "what I spent on the 21st?"],
                        &["expenses from the 21st", "show spending on day 21"],
                        step,
                    )
                    .to_owned();
                    let mut r = RawSample::simple(
                        Slice::S1,
                        ph,
                        select_where(
                            "*",
                            "transactions",
                            "flow = 'spending' AND during('day 21')",
                        ),
                    );
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
            },
            22 => {
                let (ask, target) = match step % 4 {
                    0 => (
                        split_phrase(
                            pool,
                            &["how many reminders are overdue?", "count my overdue tasks"],
                            &["number of late reminders?", "how many tasks are past due?"],
                            &["overdue task count?", "total unfinished late reminders"],
                            step,
                        ),
                        select_where("count(*)", "tasks", "status = 'open' AND during('overdue')"),
                    ),
                    1 => (
                        split_phrase(
                            pool,
                            &[
                                "how long did I sleep last night?",
                                "last night's sleep total",
                            ],
                            &["my sleep duration last night?", "sleep time last night"],
                            &["hours slept last night?", "total sleep recorded last night"],
                            step,
                        ),
                        select_where(
                            "avg(value)",
                            "daily_figures",
                            "metric = 'sleep_min' AND during('last night')",
                        ),
                    ),
                    2 => {
                        let asc = step % 2 == 1;
                        let dir = if asc { "ASC" } else { "DESC" };
                        let ph = if asc {
                            split_phrase(
                                pool,
                                &["what's my earliest weight?", "oldest weight reading"],
                                &["first logged weight?", "earliest weight entry"],
                                &["show my first body weight", "oldest recorded weight"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &["what's my latest weight?", "most recent weight reading"],
                                &["last logged weight?", "newest weight entry"],
                                &["show my latest body weight", "latest recorded weight"],
                                step,
                            )
                        };
                        (
                            ph,
                            format!(
                                "{} ORDER BY day {dir} LIMIT 1",
                                select_where("*", "daily_figures", "metric = 'weight_kg'")
                            ),
                        )
                    }
                    _ => {
                        let asc = step % 2 == 1;
                        let dir = if asc { "ASC" } else { "DESC" };
                        let ph = if asc {
                            split_phrase(
                                pool,
                                &["show my first 3 notes", "oldest 3 notes"],
                                &["my 3 earliest notes", "earliest 3 notes please"],
                                &["display the 3 oldest notes", "pull up my oldest 3 notes"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &["show my last 3 notes", "latest 3 notes"],
                                &["my 3 newest notes", "recent 3 notes please"],
                                &[
                                    "display the 3 most recent notes",
                                    "pull up my newest 3 notes",
                                ],
                                step,
                            )
                        };
                        (
                            ph,
                            format!("{SELECT_KW} * FROM notes ORDER BY created {dir} LIMIT 3"),
                        )
                    }
                };
                let mut r = RawSample::simple(Slice::S1, ask.to_owned(), target);
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            23 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "delete it",
                        "move that to tomorrow",
                        "mark it done",
                        "log an expense",
                        "schedule a meeting",
                        "export my transactions to CSV",
                    ],
                    &[
                        "remove that item",
                        "reschedule that for tomorrow",
                        "tick that off",
                        "add a purchase",
                        "book an event",
                        "save my ledger as spreadsheet",
                    ],
                    &[
                        "erase that one",
                        "bump that to tomorrow",
                        "finish it now",
                        "record a spend",
                        "create an appointment",
                        "dump transactions into CSV",
                    ],
                    step,
                )
                .to_owned();
                RawSample::simple(Slice::S2, ask, "CLARIFY()".to_owned())
            }
            24 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("place", place, ""));
                let (ask, target) = match step % 3 {
                    0 => {
                        let ph = split_phrase(
                            pool,
                            &["shots taken in", "photos taken at"],
                            &["pictures from", "pics snapped at"],
                            &["what I photographed in", "photos captured at"],
                            step,
                        );
                        (
                            format!("{ph} {place}"),
                            select_where("*", "photos", &format!("at_place = ref(@m{slot})")),
                        )
                    }
                    1 => {
                        let ph = split_phrase(
                            pool,
                            &["photos from", "pictures in"],
                            &["shots in", "pics taken at"],
                            &["snaps from", "images at"],
                            step,
                        );
                        (
                            format!("{ph} {place} in {m_disp}"),
                            select_where(
                                "*",
                                "photos",
                                &format!("at_place = ref(@m{slot}) AND during({})", sq(m_canon)),
                            ),
                        )
                    }
                    _ => {
                        let ph = split_phrase(
                            pool,
                            &["events at", "meetings at"],
                            &["what's happening at", "calendar items at"],
                            &["anything scheduled at", "appointments at"],
                            step,
                        );
                        (
                            format!("{ph} {place}"),
                            select_where("*", "events", &format!("at_place = ref(@m{slot})")),
                        )
                    }
                };
                let mut r = RawSample::simple(Slice::S1, ask, target);
                r.matches = matches;
                r
            }
            25 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let (ask, target) = if step % 2 == 0 {
                    let ph = split_phrase(
                        pool,
                        &["photos with", "pictures of"],
                        &["shots featuring", "pics with"],
                        &["snaps of", "photos showing"],
                        step,
                    );
                    (
                        format!("{ph} {person}"),
                        select_where("*", "photos", &format!("with_person = ref(@m{slot})")),
                    )
                } else {
                    (
                        format!("pictures of {person} in {m_disp}"),
                        select_where(
                            "*",
                            "photos",
                            &format!("with_person = ref(@m{slot}) AND during({})", sq(m_canon)),
                        ),
                    )
                };
                let mut r = RawSample::simple(Slice::S1, ask, target);
                r.matches = matches;
                r
            }
            26 => {
                let asc = step % 2 == 0;
                let dir = if asc { "ASC" } else { "DESC" };
                let (ask, target) = match (step / 2) % 6 {
                    0 => (
                        if asc {
                            split_phrase(
                                pool,
                                &["show me the oldest photo", "earliest photo in my library"],
                                &["what is my oldest picture?", "first photo I took"],
                                &["pull up my earliest snap", "oldest picture on file"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &["show me the newest photo", "latest photo in my library"],
                                &["what is my newest picture?", "last photo I took"],
                                &["pull up my latest snap", "most recent picture on file"],
                                step,
                            )
                        },
                        format!("{SELECT_KW} * FROM photos ORDER BY taken {dir} LIMIT 1"),
                    ),
                    1 => (
                        if asc {
                            split_phrase(
                                pool,
                                &["what was my smallest expense?", "cheapest purchase I made"],
                                &["lowest spend overall?", "smallest spending item"],
                                &["least expensive purchase?", "minimum expense recorded"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &["what was my biggest expense?", "largest purchase I made"],
                                &["highest spend overall?", "priciest spending item"],
                                &["most expensive purchase?", "maximum expense recorded"],
                                step,
                            )
                        },
                        format!(
                            "{} ORDER BY amount {dir} LIMIT 1",
                            select_where("*", "transactions", "flow = 'spending'")
                        ),
                    ),
                    2 => (
                        if asc {
                            split_phrase(
                                pool,
                                &[
                                    "what was my first transaction?",
                                    "earliest transaction recorded",
                                ],
                                &["oldest ledger entry?", "first payment in my log"],
                                &["initial transaction on record?", "earliest money entry"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &[
                                    "what was my latest transaction?",
                                    "most recent transaction recorded",
                                ],
                                &["newest ledger entry?", "last payment in my log"],
                                &["final transaction on record?", "latest money entry"],
                                step,
                            )
                        },
                        format!("{SELECT_KW} * FROM transactions ORDER BY posted {dir} LIMIT 1"),
                    ),
                    3 => (
                        if asc {
                            split_phrase(
                                pool,
                                &["what's my next event?", "earliest event on my calendar"],
                                &["first scheduled event?", "earliest appointment"],
                                &["oldest calendar event?", "first thing on my calendar"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &["what was my last event?", "latest event on my calendar"],
                                &["most recent scheduled event?", "furthest appointment"],
                                &["newest calendar event?", "last thing on my calendar"],
                                step,
                            )
                        },
                        format!("{SELECT_KW} * FROM events ORDER BY start {dir} LIMIT 1"),
                    ),
                    4 => (
                        if asc {
                            split_phrase(
                                pool,
                                &["what was my lowest steps day?", "fewest steps in a day"],
                                &["worst step count day?", "minimum daily steps"],
                                &["day with the least steps?", "lowest step day recorded"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &["what was my best steps day?", "most steps in a day"],
                                &["highest step count day?", "maximum daily steps"],
                                &["day with the most steps?", "top step day recorded"],
                                step,
                            )
                        },
                        format!(
                            "{} ORDER BY value {dir} LIMIT 1",
                            select_where("*", "daily_figures", "metric = 'steps'")
                        ),
                    ),
                    _ => (
                        if asc {
                            split_phrase(
                                pool,
                                &["what's my oldest note?", "first note I wrote"],
                                &["earliest saved note?", "oldest note on file"],
                                &["initial note created?", "first note in my vault"],
                                step,
                            )
                        } else {
                            split_phrase(
                                pool,
                                &["what's my newest note?", "last note I wrote"],
                                &["latest saved note?", "most recent note on file"],
                                &["newest note created?", "latest note in my vault"],
                                step,
                            )
                        },
                        format!("{SELECT_KW} * FROM notes ORDER BY created {dir} LIMIT 1"),
                    ),
                };
                let mut r = RawSample::simple(Slice::S1, ask.to_owned(), target);
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            27 => {
                if step % 2 == 0 {
                    let (matches, slot) =
                        build_matches_with_target(pool, rng, make_vault_match("event", event, ""));
                    let ph = split_phrase(
                        pool,
                        &["when does", "what time does"],
                        &["how long is", "end time for"],
                        &["duration of", "when will"],
                        step,
                    );
                    let suffix = if step % 4 == 0 { " end?" } else { "?" };
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("{ph} {event}{suffix}"),
                        select_where("*", "events", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                } else {
                    let when = match (step / 2) % 4 {
                        0 => "today",
                        1 => "tomorrow",
                        2 => "this week",
                        _ => "friday",
                    };
                    let ph = split_phrase(
                        pool,
                        &["any clashes", "do I have overlapping meetings"],
                        &["anything double booked", "schedule conflicts"],
                        &["any event overlaps", "clashing events"],
                        step,
                    );
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("{ph} {when}?"),
                        format!("{SELECT_KW} clashes_at({})", sq(when)),
                    );
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
            }
            28 => {
                let (ask, target) = match step % 3 {
                    0 => (
                        split_phrase(
                            pool,
                            &["reminders with no due date", "unscheduled open tasks"],
                            &["open tasks without a date", "tasks that have no deadline"],
                            &["reminders missing a due date", "undated open reminders"],
                            step,
                        ),
                        select_where("*", "tasks", "status = 'open' AND due IS NULL"),
                    ),
                    1 => (
                        split_phrase(
                            pool,
                            &["photos not in any album", "unfiled pictures"],
                            &["photos with no album", "images outside any album"],
                            &["pictures missing an album", "unsorted photos"],
                            step,
                        ),
                        select_where("*", "photos", "in_album IS NULL"),
                    ),
                    _ => {
                        if step % 6 < 3 {
                            (
                                split_phrase(
                                    pool,
                                    &[
                                        "open tasks that have a due date",
                                        "scheduled open reminders",
                                    ],
                                    &["open reminders with a deadline", "dated open tasks"],
                                    &[
                                        "tasks that already have a due date",
                                        "open items with due dates",
                                    ],
                                    step,
                                ),
                                select_where("*", "tasks", "status = 'open' AND due IS NOT NULL"),
                            )
                        } else {
                            (
                                split_phrase(
                                    pool,
                                    &["photos already in an album", "filed pictures"],
                                    &["images inside an album", "photos that belong to an album"],
                                    &["sorted photos in albums", "pictures assigned to an album"],
                                    step,
                                ),
                                select_where("*", "photos", "in_album IS NOT NULL"),
                            )
                        }
                    }
                };
                let mut r = RawSample::simple(Slice::S1, ask.to_owned(), target);
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            29 => {
                let (slice, ask, target) = match step % 3 {
                    0 => (
                        Slice::S1,
                        split_phrase(
                            pool,
                            &[
                                "what's on the week after next?",
                                "events for the week after next",
                            ],
                            &["calendar the week after next", "plans week after next"],
                            &[
                                "anything scheduled the week after next?",
                                "schedule for week after next",
                            ],
                            step,
                        )
                        .to_owned(),
                        select_where("*", "events", "during('week after next')"),
                    ),
                    1 => (
                        Slice::S1,
                        split_phrase(
                            pool,
                            &[
                                "reminders due the month after next",
                                "tasks for the month after next",
                            ],
                            &["what's due month after next?", "todos the month after next"],
                            &[
                                "open tasks month after next",
                                "deadlines the month after next",
                            ],
                            step,
                        )
                        .to_owned(),
                        select_where("*", "tasks", "during('month after next')"),
                    ),
                    _ => {
                        if step % 6 < 3 {
                            (
                                Slice::S4,
                                format!("add {event} next monday at 2:30pm"),
                                format!(
                                    "do(event.propose(title={}, starts=at('next monday 14:30')))",
                                    sq(event)
                                ),
                            )
                        } else {
                            (
                                Slice::S4,
                                format!("schedule {event} tomorrow at 9am"),
                                format!(
                                    "do(event.propose(title={}, starts=at('tomorrow 09:00')))",
                                    sq(event)
                                ),
                            )
                        }
                    }
                };
                let mut r = RawSample::simple(slice, ask, target);
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            30 => match step % 4 {
                0 => {
                    let (r_kind, r_title) = match (step / 4) % 3 {
                        0 => ("person", person.to_owned()),
                        1 => ("note", note.to_owned()),
                        _ => ("task", cap_first(task)),
                    };
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match(r_kind, &r_title, "in trash"),
                    );
                    let ph = split_phrase(
                        pool,
                        &["restore", "recover"],
                        &["bring back", "undelete"],
                        &["pull back", "put back"],
                        step,
                    );
                    let bin = if step % 8 == 0 {
                        "from trash"
                    } else {
                        "from the bin"
                    };
                    let mut r = RawSample::simple(
                        Slice::S4,
                        format!("{ph} {r_title} {bin}"),
                        format!("do(entity.restore(id=ref(@m{slot})))"),
                    );
                    r.matches = matches;
                    r
                }
                1 => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("person", person, ""),
                    );
                    let t0 = format!("what company does {person} work at?");
                    let t1 = format!("which firm does {person} work for?");
                    let v0 = format!("where does {person} work?");
                    let v1 = format!("what org is {person} with?");
                    let s0 = format!("who is {person}'s employer?");
                    let s1 = format!("which clinic or office is {person} at?");
                    let ph =
                        split_phrase(pool, &[&t0, &t1], &[&v0, &v1], &[&s0, &s1], step).to_owned();
                    let mut r = RawSample::simple(
                        Slice::S1,
                        ph,
                        select_where("*", "people", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                }
                2 => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("person", person, ""),
                    );
                    let t0 = format!("what are {person}'s digits?");
                    let t1 = format!("best number to reach {person}?");
                    let v0 = format!("phne numbr for {person}");
                    let v1 = format!("how can I call {person}?");
                    let s0 = format!("{person} contact number");
                    let s1 = format!("phone digits for {person}");
                    let ph =
                        split_phrase(pool, &[&t0, &t1], &[&v0, &v1], &[&s0, &s1], step).to_owned();
                    let mut r = RawSample::simple(
                        Slice::S1,
                        ph,
                        select_where("*", "people", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                }
                _ => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("person", person, ""),
                    );
                    let ask = match (step / 4) % 3 {
                        0 => format!("where does {person} live?"),
                        1 => format!("when does {person} turn {age}?"),
                        _ => format!("when is {person}'s birthday?"),
                    };
                    let mut r = RawSample::simple(
                        Slice::S1,
                        ask,
                        select_where("*", "people", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                }
            },
            _ => match step % 4 {
                0 => {
                    let item = cap_first(cat);
                    let ask = if step % 8 < 4 {
                        format!("{amt} gone on {item}")
                    } else {
                        format!("{merch}, {amt}, spent today")
                    };
                    let title = if step % 8 < 4 { item } else { merch.to_owned() };
                    let mut r = RawSample::simple(
                        Slice::S4,
                        ask,
                        format!(
                            "do(transaction.add(title={}, amount={}))",
                            sq(&title),
                            sq(amt)
                        ),
                    );
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
                1 => {
                    let ask = format!("{task}, saturday, don't let me forget");
                    let mut r = RawSample::simple(
                        Slice::S4,
                        ask,
                        format!(
                            "do(task.add(title={}, due=at('saturday')))",
                            sq(&cap_first(task))
                        ),
                    );
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
                2 => {
                    let (ask, title, body) = match pool.split_tag {
                        "tr" => {
                            if step % 8 < 4 {
                                (
                                    "car's on level 3, note that",
                                    "Parking",
                                    "Car is on level 3",
                                )
                            } else {
                                (
                                    "gate hint is north lobby, jot that down",
                                    "Gate hint",
                                    "North lobby",
                                )
                            }
                        }
                        "va" => {
                            if step % 8 < 4 {
                                (
                                    "parked on deck 4, save a note",
                                    "Parking",
                                    "Parked on deck 4",
                                )
                            } else {
                                (
                                    "storage bay is east wing, write that down",
                                    "Storage bay",
                                    "East wing",
                                )
                            }
                        }
                        _ => {
                            if step % 8 < 4 {
                                ("bike is in bay 2, make a note", "Bike parking", "Bay 2")
                            } else {
                                (
                                    "entry door is south side, note that down",
                                    "Entry door",
                                    "South side",
                                )
                            }
                        }
                    };
                    let mut r = RawSample::simple(
                        Slice::S4,
                        ask.to_owned(),
                        format!("do(note.create(title={}, body={}))", sq(title), sq(body)),
                    );
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
                _ => {
                    if step % 8 < 4 {
                        let mut r = RawSample::simple(
                            Slice::S4,
                            format!("pencil in a {workout} tomorrow at 7am"),
                            format!(
                                "do(event.propose(title={}, starts=at('tomorrow 07:00')))",
                                sq(&cap_first(workout))
                            ),
                        );
                        r.matches = random_distractor_matches(pool, rng, &r.user_text);
                        r
                    } else {
                        let mut r = RawSample::simple(
                            Slice::S4,
                            format!("did a {workout} yesterday"),
                            format!(
                                "do(workout.log(starts=at('yesterday'), title={}))",
                                sq(&cap_first(workout))
                            ),
                        );
                        r.matches = random_distractor_matches(pool, rng, &r.user_text);
                        r
                    }
                }
            },
        };
        out.push(ex);
    }
}

fn collect_raw_ref_words(stmt: &centraid_assist::ast::Statement) -> BTreeSet<String> {
    use centraid_assist::ast::{BoolExpr, DoValue, PredValue, RefTarget, SelectStmt, Statement};

    let mut words = BTreeSet::new();
    let mut add = |text: &str| {
        let folded = centraid_domain::fold_like_index(text);
        for tok in folded.split(|c: char| !c.is_alphanumeric()) {
            if tok.chars().count() >= 2 {
                words.insert(tok.to_owned());
            }
        }
    };
    fn visit_bool(expr: &BoolExpr, add: &mut dyn FnMut(&str)) {
        match expr {
            BoolExpr::Ref(RefTarget::Name(n)) | BoolExpr::About(n) => add(n),
            BoolExpr::Cmp {
                value: PredValue::Ref(RefTarget::Name(n)),
                ..
            } => add(n),
            BoolExpr::Not(inner) => visit_bool(inner, add),
            BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
                visit_bool(l, add);
                visit_bool(r, add);
            }
            _ => {}
        }
    }
    match stmt {
        Statement::Select(SelectStmt::Table(t)) => {
            if let Some(f) = &t.filter {
                visit_bool(f, &mut add);
            }
        }
        Statement::Eval(prog) => {
            for b in &prog.bindings {
                if let Some(f) = &b.filter {
                    visit_bool(f, &mut add);
                }
            }
        }
        Statement::Do(steps) => {
            for step in steps {
                for (_, v) in &step.args {
                    match v {
                        DoValue::Ref(RefTarget::Name(n)) => add(n),
                        DoValue::SelectIds(subq) => {
                            if let Some(f) = &subq.filter {
                                visit_bool(f, &mut add);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
    words
}

fn is_protected_typo_word(lower: &str) -> bool {
    matches!(
        lower,
        "january"
            | "february"
            | "march"
            | "april"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "monday"
            | "tuesday"
            | "wednesday"
            | "thursday"
            | "friday"
            | "saturday"
            | "sunday"
            | "today"
            | "tomorrow"
            | "yesterday"
            | "morning"
            | "afternoon"
            | "evening"
            | "night"
            | "every"
            | "daily"
            | "weekly"
            | "monthly"
            | "yearly"
            | "repeat"
            | "repeats"
            | "recurring"
            | "delete"
            | "remove"
            | "trash"
            | "cancel"
            | "restore"
            | "recover"
            | "locker"
            | "secret"
            | "password"
            | "passcode"
            | "email"
            | "phone"
            | "never"
            | "apart"
            | "excluding"
            | "except"
            | "without"
            | "other"
            | "compare"
            | "between"
            | "before"
            | "after"
            | "since"
            | "until"
            | "during"
            | "first"
            | "second"
            | "third"
            | "oldest"
            | "newest"
            | "latest"
            | "biggest"
            | "largest"
            | "smallest"
            | "cheapest"
            | "highest"
            | "lowest"
            | "average"
            | "total"
            | "count"
            | "spent"
            | "spend"
            | "spending"
            | "bought"
            | "expense"
            | "income"
            | "salary"
            | "budget"
            | "clash"
            | "clashes"
            | "overlap"
            | "overdue"
            | "important"
            | "urgent"
            | "starred"
            | "water"
            | "scales"
            | "scale"
            | "weight"
            | "weighed"
    )
}

fn inject_safe_mobile_typo(text: &str, protected: &BTreeSet<String>, seed: usize) -> String {
    let bytes = text.as_bytes();
    let mut candidates = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i <= bytes.len() {
        let is_alpha = i < bytes.len() && bytes[i].is_ascii_alphabetic();
        if !is_alpha {
            if i - start >= 5 {
                let prev_ok = start == 0 || bytes[start - 1] != b'\'';
                let next_ok = i == bytes.len() || bytes[i] != b'\'';
                if prev_ok && next_ok {
                    let word = &text[start..i];
                    let lower = word.to_ascii_lowercase();
                    let folded = centraid_domain::fold_like_index(&lower);
                    if !is_protected_typo_word(&lower)
                        && !protected.contains(&lower)
                        && !protected.contains(&folded)
                    {
                        candidates.push((start, i));
                    }
                }
            }
            start = i + 1;
        }
        i += 1;
    }
    if candidates.is_empty() {
        return text.to_owned();
    }
    let (ws, we) = candidates[seed % candidates.len()];
    let mut out = text.as_bytes().to_vec();
    let mid = ws + 1 + (seed % (we - ws - 2).max(1));
    if seed.is_multiple_of(2) && mid + 1 < we {
        out.swap(mid, mid + 1);
    } else if mid < we {
        out.remove(mid);
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn diversify_style(pool: &SplitPool, idx: usize, ex: &mut RawSample) {
    if ex.prev_stmt.is_some()
        || ex.focus.is_some()
        || ex.pending.is_some()
        || ex.image_card.is_some()
        || ex.slice == Slice::S11
        || ex.slice == Slice::S5
        || ex.slice == Slice::S10
        || ex.user_text.contains('"')
    {
        return;
    }
    let Ok(parsed) = parse_statement(&ex.target_stmt) else {
        return;
    };
    let is_write = match parsed {
        centraid_assist::ast::Statement::Do(_) => true,
        centraid_assist::ast::Statement::Select(
            centraid_assist::ast::SelectStmt::Table(_)
            | centraid_assist::ast::SelectStmt::FreeAt(_)
            | centraid_assist::ast::SelectStmt::ClashesAt(_),
        ) => false,
        _ => return,
    };
    let bucket = (idx.wrapping_mul(37).wrapping_add(11)) % 100;
    if bucket < 18 {
        let mut s = ex.user_text.trim().to_ascii_lowercase();
        if pool.split_tag == "tr" {
            for prefix in [
                "please ",
                "can you ",
                "could you ",
                "go ahead and ",
                "help me ",
                "show me ",
                "tell me ",
                "find me ",
            ] {
                if let Some(rest) = s.strip_prefix(prefix) {
                    s = rest.trim_start().to_owned();
                    break;
                }
            }
        }
        s = s.trim_end_matches(['?', '.']).trim().to_owned();
        if s.chars().count() >= 4 {
            ex.user_text = s;
        }
    } else if bucket < 33 {
        let wrapper = if is_write {
            split_phrase(
                pool,
                &["hey real quick,", "when you get a chance,"],
                &["just so I don't forget,", "if you can,"],
                &["quick favor,", "when you have a second,"],
                idx,
            )
        } else {
            split_phrase(
                pool,
                &[
                    "hey can you quickly check",
                    "real quick,",
                    "mind checking",
                    "just curious,",
                ],
                &[
                    "just wondering,",
                    "when you get a sec,",
                    "quick question for you,",
                    "could you peek at",
                ],
                &[
                    "hey quick favor,",
                    "curious to know,",
                    "do me a favor and check",
                    "by any chance,",
                ],
                idx,
            )
        };
        let body = decap_starter(ex.user_text.trim());
        if !body.is_empty() && body.split_whitespace().count() <= 14 {
            ex.user_text = format!("{wrapper} {body}");
        }
    } else if bucket < 45 && ex.user_text.split_whitespace().count() >= 3 {
        let protected = collect_raw_ref_words(&parsed);
        ex.user_text = inject_safe_mobile_typo(&ex.user_text, &protected, idx);
    }
}

fn build_v25_contrastives_and_paraphrases(
    pool: &SplitPool,
    count: usize,
    rng: &mut SeededRng,
    out: &mut Vec<RawSample>,
) {
    const MONTHS: &[(&str, &str)] = &[
        ("January", "january"),
        ("February", "february"),
        ("March", "march"),
        ("April", "april"),
        ("May", "may"),
        ("June", "june"),
        ("July", "july"),
        ("August", "august"),
        ("September", "september"),
        ("October", "october"),
        ("November", "november"),
        ("December", "december"),
    ];
    const WEEKDAYS: &[(&str, &str)] = &[
        ("Monday", "monday"),
        ("Tuesday", "tuesday"),
        ("Wednesday", "wednesday"),
        ("Thursday", "thursday"),
        ("Friday", "friday"),
        ("Saturday", "saturday"),
        ("Sunday", "sunday"),
    ];
    const DAYS: &[(u8, &str)] = &[
        (5, "5th"),
        (9, "9th"),
        (12, "12th"),
        (15, "15th"),
        (19, "19th"),
        (22, "22nd"),
        (27, "27th"),
        (31, "31st"),
    ];
    const KMS: &[u32] = &[3, 5, 6, 8, 10, 12];

    for i in 0..count {
        let step = i / 24;
        let person = pick(pool.people_a, step + 1);
        let person2 = pick(pool.people_a, step + 4);
        let task = pick(pool.tasks, step + 2);
        let event = pick(pool.events, step + 1);
        let event2 = pick(pool.events, step + 3);
        let note = pick(pool.notes, step + 2);
        let cat = pick(pool.categories, step + 1);
        let place = pick(pool.places, step + 2);
        let folder = pick(pool.folders, step + 1);
        let item = pick(pool.append_items, step + 3);
        let (m_disp, m_canon) = MONTHS[(step * 5 + i) % MONTHS.len()];
        let (m2_disp, m2_canon) = MONTHS[(step * 5 + i + 1) % MONTHS.len()];
        let (wd_disp, wd_canon) = WEEKDAYS[(step * 3 + i) % WEEKDAYS.len()];
        let (day_num, day_ord) = DAYS[step % DAYS.len()];
        let km = KMS[step % KMS.len()];

        let ex = match i % 24 {
            0 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let ph = split_phrase(
                    pool,
                    &["add a meeting with", "schedule a meeting with"],
                    &["put a meeting with", "set up a meeting with"],
                    &["book a meeting with", "plan a meeting with"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {person} on {wd_disp} at 11am"),
                    format!(
                        "do(event.propose(title={}, starts=at('{} 11:00'), guests=ref(@m{slot})))",
                        sq(&format!("Meeting with {person}")),
                        wd_canon
                    ),
                );
                r.matches = matches;
                r
            }
            1 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let ph = split_phrase(
                    pool,
                    &["add a call with", "schedule a call with"],
                    &["put a call with", "set up a call with"],
                    &["book a call with", "pencil in a call with"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {person} on {wd_disp} at 3pm"),
                    format!(
                        "do(event.propose(title={}, starts=at('{} 15:00'), guests=ref(@m{slot})))",
                        sq(&format!("Call with {person}")),
                        wd_canon
                    ),
                );
                r.matches = matches;
                r
            }
            2 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let ph = split_phrase(
                    pool,
                    &["book coffee with", "add coffee with"],
                    &["set up coffee with", "schedule coffee with"],
                    &["plan coffee with", "put coffee with"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {person} tomorrow at 4pm"),
                    format!(
                        "do(event.propose(title={}, starts=at('tomorrow 16:00'), guests=ref(@m{slot})))",
                        sq(&format!("Coffee with {person}"))
                    ),
                );
                r.matches = matches;
                r
            }
            3 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let (ask, kind_v, when_can) = match step % 3 {
                    0 => {
                        let ph = split_phrase(
                            pool,
                            &["met", "caught up with"],
                            &["grabbed coffee with", "met up with"],
                            &["visited with", "saw"],
                            step,
                        );
                        (
                            format!("{ph} {person} yesterday"),
                            "in_person",
                            "yesterday".to_owned(),
                        )
                    }
                    1 => {
                        let ph = split_phrase(
                            pool,
                            &["called", "rang"],
                            &["phoned", "spoke on the phone with"],
                            &["talked by phone with", "had a quick call with"],
                            step,
                        );
                        (
                            format!("{ph} {person} last {wd_disp}"),
                            "call",
                            format!("last {wd_canon}"),
                        )
                    }
                    _ => {
                        let ph = split_phrase(
                            pool,
                            &["had lunch with", "ate lunch with"],
                            &["got lunch with", "grabbed lunch with"],
                            &["met for lunch with", "lunched with"],
                            step,
                        );
                        (
                            format!("{ph} {person} on {wd_disp}"),
                            "in_person",
                            wd_canon.to_owned(),
                        )
                    }
                };
                let mut r = RawSample::simple(
                    Slice::S4,
                    ask,
                    format!(
                        "do(touch.log(people=ref(@m{slot}), kind={kind_v}, starts=at({})))",
                        sq(&when_can)
                    ),
                );
                r.matches = matches;
                r
            }
            4 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("category", &cap_first(cat), ""),
                );
                let asc = step % 2 == 1;
                let dir = if asc { "ASC" } else { "DESC" };
                let ph = if asc {
                    split_phrase(
                        pool,
                        &["smallest", "cheapest"],
                        &["lowest", "least expensive"],
                        &["tiniest", "minimum"],
                        step,
                    )
                } else {
                    split_phrase(
                        pool,
                        &["biggest", "largest"],
                        &["priciest", "highest"],
                        &["costliest", "top"],
                        step,
                    )
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("{ph} {cat} purchase in {m_disp}"),
                    format!(
                        "{} ORDER BY amount {dir} LIMIT 1",
                        select_where(
                            "*",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about(@m{slot}) AND during({})",
                                sq(m_canon)
                            ),
                        )
                    ),
                );
                r.matches = matches;
                r
            }
            5 => {
                let (ask, term, dir) = match step % 3 {
                    0 => (
                        format!(
                            "{} in {m_disp}",
                            split_phrase(
                                pool,
                                &["priciest restaurant bill", "biggest restaurant tab"],
                                &["costliest restaurant bill", "highest restaurant charge"],
                                &["most expensive restaurant bill", "top restaurant spend"],
                                step,
                            )
                        ),
                        "restaurant",
                        "DESC",
                    ),
                    1 => (
                        format!(
                            "{} in {m_disp}",
                            split_phrase(
                                pool,
                                &["cheapest restaurant meal", "smallest restaurant bill"],
                                &["lowest restaurant meal", "least expensive restaurant tab"],
                                &["tiniest restaurant charge", "minimum restaurant spend"],
                                step,
                            )
                        ),
                        "restaurant",
                        "ASC",
                    ),
                    _ => (
                        format!(
                            "{} in {m_disp}",
                            split_phrase(
                                pool,
                                &[
                                    "biggest getting around cost",
                                    "largest getting around spend"
                                ],
                                &[
                                    "highest getting around charge",
                                    "priciest getting around cost"
                                ],
                                &[
                                    "top getting around expense",
                                    "costliest getting around bill"
                                ],
                                step,
                            )
                        ),
                        "getting around",
                        "DESC",
                    ),
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    format!(
                        "{} ORDER BY amount {dir} LIMIT 1",
                        select_where(
                            "*",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(term),
                                sq(m_canon)
                            ),
                        )
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            6 => {
                let (ask, term) = if step % 2 == 0 {
                    let ph = split_phrase(
                        pool,
                        &[
                            "what did getting around cost me in",
                            "total for getting around in",
                        ],
                        &[
                            "how much went on getting around in",
                            "spend on getting around in",
                        ],
                        &[
                            "cost of getting around during",
                            "getting around expenses in",
                        ],
                        step,
                    );
                    (format!("{ph} {m_disp}"), "getting around")
                } else {
                    let ph = split_phrase(
                        pool,
                        &[
                            "how much did I spend on eating out in",
                            "eating out total in",
                        ],
                        &["cost of eating out during", "total eating out spend in"],
                        &["what went towards eating out in", "eating out expenses in"],
                        step,
                    );
                    (format!("{ph} {m_disp}"), "eating out")
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!(
                            "flow = 'spending' AND about({}) AND during({})",
                            sq(term),
                            sq(m_canon)
                        ),
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            7 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("album", place, ""));
                let (ask, proj) = if step % 2 == 0 {
                    let ph = split_phrase(
                        pool,
                        &["show the", "open the"],
                        &["pull up the", "display the"],
                        &["view the", "browse the"],
                        step,
                    );
                    (format!("{ph} {place} album"), "*")
                } else {
                    let ph = split_phrase(
                        pool,
                        &["how many photos are in the", "count photos in the"],
                        &["number of pictures in the", "total shots in the"],
                        &["how many pics in the", "photo count for the"],
                        step,
                    );
                    (format!("{ph} {place} album"), "count(*)")
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where(proj, "photos", &format!("in_album = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            8 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("task_list", folder, ""));
                let (ask, target) = if step % 2 == 0 {
                    let ph = split_phrase(
                        pool,
                        &["read me the", "show me the"],
                        &["what is on the", "open the"],
                        &["pull up the", "read out the"],
                        step,
                    );
                    (
                        format!("{ph} {folder} list"),
                        select_where("*", "lists", &format!("ref(@m{slot})")),
                    )
                } else {
                    let ph = split_phrase(
                        pool,
                        &["what's on my", "items left on my"],
                        &["check my", "open tasks on my"],
                        &["remaining items in my", "todo entries on my"],
                        step,
                    );
                    (
                        format!("{ph} {folder} list"),
                        select_where(
                            "*",
                            "tasks",
                            &format!("status = 'open' AND in_list = ref(@m{slot})"),
                        ),
                    )
                };
                let mut r = RawSample::simple(Slice::S1, ask, target);
                r.matches = matches;
                r
            }
            9 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("folder", folder, ""));
                let (ask, proj) = if step % 2 == 0 {
                    let ph = split_phrase(
                        pool,
                        &["how many files are in my", "count documents in my"],
                        &["number of docs in my", "total files inside my"],
                        &["file count in my", "how many docs inside my"],
                        step,
                    );
                    (format!("{ph} {folder} folder"), "count(*)")
                } else {
                    let ph = split_phrase(
                        pool,
                        &["show my", "open my"],
                        &["browse my", "list files in my"],
                        &["pull up my", "display contents of my"],
                        step,
                    );
                    (format!("{ph} {folder} folder"), "*")
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where(proj, "documents", &format!("in_folder = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            10 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("notebook", folder, ""));
                let (ask, proj) = if step % 2 == 0 {
                    (format!("notes in my {folder} notebook"), "*")
                } else {
                    (
                        format!("how many notes in the {folder} notebook"),
                        "count(*)",
                    )
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where(proj, "notes", &format!("in_notebook = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            11 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let ph = split_phrase(
                    pool,
                    &["when am I next seeing", "anything in the diary with"],
                    &["upcoming plans with", "next calendar entry with"],
                    &["when do I meet", "next scheduled time with"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("{ph} {person}"),
                    select_where("*", "events", &format!("with_person = ref(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            12 => {
                let ph = split_phrase(
                    pool,
                    &["am I free on", "is my schedule open on"],
                    &["do I have anything on", "free slot on"],
                    &["check availability on", "any conflict on"],
                    step,
                );
                let free_day = if day_num == 31
                    && matches!(
                        m_canon,
                        "february" | "april" | "june" | "september" | "november"
                    ) {
                    28
                } else {
                    day_num
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("{ph} {free_day} {m_disp} at 9am"),
                    format!(
                        "{SELECT_KW} free_at({})",
                        sq(&format!("{m_canon} {free_day} 09:00"))
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            13 => {
                let ph = split_phrase(
                    pool,
                    &[
                        "what's on the weekend after next",
                        "plans for the weekend after next",
                    ],
                    &[
                        "events the weekend after next",
                        "calendar on weekend after next",
                    ],
                    &[
                        "anything scheduled weekend after next",
                        "schedule weekend after next",
                    ],
                    step,
                )
                .to_owned();
                let mut r = RawSample::simple(
                    Slice::S1,
                    ph,
                    select_where("*", "events", "during('weekend after next')"),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            14 => {
                let ph = split_phrase(
                    pool,
                    &["remind me at 7am on the", "set a reminder at 7am on the"],
                    &["add a task at 7am on the", "ping me at 7am on the"],
                    &[
                        "put a reminder for 7am on the",
                        "create a task for 7am on the",
                    ],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {day_ord} to {task}"),
                    format!(
                        "do(task.add(title={}, due=at('day {day_num} 07:00')))",
                        sq(&cap_first(task))
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            15 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("note", note, ""));
                let ph = split_phrase(
                    pool,
                    &["add", "append"],
                    &["tack on", "slip"],
                    &["put", "drop"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {item} to {note}"),
                    format!("do(note.append(id=ref(@m{slot}), items=[{}]))", sq(item)),
                );
                r.matches = matches;
                r
            }
            16 => {
                let (verb, when_can) = if step % 2 == 0 {
                    (
                        split_phrase(
                            pool,
                            &["logged a", "log my"],
                            &["recorded a", "save a"],
                            &["completed a", "track my"],
                            step,
                        ),
                        "today",
                    )
                } else {
                    (
                        split_phrase(
                            pool,
                            &["did a", "went for a"],
                            &["finished a", "put in a"],
                            &["ran through a", "knocked out a"],
                            step,
                        ),
                        "yesterday",
                    )
                };
                let activity = if step % 3 == 0 { "jog" } else { "run" };
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{verb} {km} km {activity} {when_can}"),
                    format!(
                        "do(workout.log(starts=at({}), type='run', distance_m={km}))",
                        sq(when_can)
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            17 => {
                let (ask, shift) = match step % 3 {
                    0 => (
                        split_phrase(
                            pool,
                            &["push that an hour later", "shift that 1 hour later"],
                            &["bump that forward an hour", "slide it an hour later"],
                            &["delay that by one hour", "move that an hour back"],
                            step,
                        ),
                        "1 hour",
                    ),
                    1 => (
                        split_phrase(
                            pool,
                            &["bump it 30 minutes later", "push it half an hour later"],
                            &["shift it 30 min later", "slide that 30 minutes later"],
                            &["delay it 30 minutes", "move it 30 min back"],
                            step,
                        ),
                        "30 minutes",
                    ),
                    _ => (
                        split_phrase(
                            pool,
                            &["move it back a day", "push that one day later"],
                            &["bump that to the next day", "shift it by 1 day"],
                            &["delay that by a day", "slide it forward one day"],
                            step,
                        ),
                        "1 day",
                    ),
                };
                let mut r = RawSample::simple(
                    Slice::S12,
                    ask.to_owned(),
                    format!("do(event.edit(id=ref(it), shift=interval '{shift}'))"),
                );
                r.pending = Some(format!(
                    "do(event.propose(title={}, starts=at('2026-06-18 11:00')))",
                    sq(event)
                ));
                r.focus = Some(("event".to_owned(), event.to_owned()));
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            18 => {
                let ph = split_phrase(
                    pool,
                    &["actually call it", "rename that to"],
                    &["change the title to", "label it"],
                    &["switch the name to", "call that"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    format!("{ph} {event2}"),
                    format!("do(event.edit(id=ref(it), title={}))", sq(event2)),
                );
                r.pending = Some(format!(
                    "do(event.propose(title={}, starts=at('2026-06-18 11:00')))",
                    sq(event)
                ));
                r.focus = Some(("event".to_owned(), event.to_owned()));
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            19 => {
                let ph = split_phrase(
                    pool,
                    &["and the month after", "month after that?"],
                    &["next month after that", "the following month?"],
                    &["how about the month after", "one month later?"],
                    step,
                );
                let m_sw = split_phrase(
                    pool,
                    &["flip that to", "switch that to"],
                    &["change that to", "try"],
                    &["swap that for", "instead show"],
                    step,
                );
                let ask = if step % 2 == 0 {
                    ph.to_owned()
                } else {
                    format!("{m_sw} {m2_disp}")
                };
                let mut r = RawSample::simple(
                    Slice::S12,
                    ask,
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!(
                            "flow = 'spending' AND about({}) AND during({})",
                            sq(cat),
                            sq(m2_canon)
                        ),
                    ),
                );
                r.prev_stmt = Some(select_where(
                    "sum(amount)",
                    "transactions",
                    &format!(
                        "flow = 'spending' AND about({}) AND during({})",
                        sq(cat),
                        sq(m_canon)
                    ),
                ));
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            20 => {
                if step % 2 == 0 {
                    let ph = split_phrase(
                        pool,
                        &["where is it?", "what's the spot for it?"],
                        &["where is that held?", "location of that one?"],
                        &["which venue for it?", "address for that?"],
                        step,
                    );
                    let mut r = RawSample::simple(
                        Slice::S12,
                        ph.to_owned(),
                        select_where("*", "events", "ref(it)"),
                    );
                    r.focus = Some(("event".to_owned(), event.to_owned()));
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                } else {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("person", person2, ""),
                    );
                    let mut r = RawSample::simple(
                        Slice::S12,
                        format!("and {person2}'s?"),
                        select_where("*", "people", &format!("about(@m{slot})")),
                    );
                    r.prev_stmt = Some(select_where(
                        "*",
                        "people",
                        &format!("about({})", sq(person)),
                    ));
                    r.matches = matches;
                    r
                }
            }
            21 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "push it back a bit",
                        "how's that looking",
                        "check the thing from earlier",
                        "add it to the list",
                        "what about the other one",
                        "send them a quick note",
                    ],
                    &[
                        "slide that back slightly",
                        "status on that one",
                        "look up that item from before",
                        "put it on the list",
                        "how about the next one",
                        "drop them a line",
                    ],
                    &[
                        "nudge it back later",
                        "where does that stand",
                        "pull up what we talked about",
                        "stick it on my list",
                        "check the other entry",
                        "ping them about it",
                    ],
                    step,
                )
                .to_owned();
                RawSample::simple(Slice::S2, ask, "CLARIFY()".to_owned())
            }
            22 => {
                let first = pool.homonym_first;
                let first_low = first.to_ascii_lowercase();
                let mut m1 = make_vault_match("person", &format!("{first} Chen"), "");
                m1.handle = "@m1".to_owned();
                m1.entity_id = "11111111111111111111111111111111".to_owned();
                m1.overlap_words = vec![first_low.clone()];
                let mut m2 = make_vault_match("person", &format!("{first} Patel"), "");
                m2.handle = "@m2".to_owned();
                m2.entity_id = "22222222222222222222222222222222".to_owned();
                m2.overlap_words = vec![first_low];
                let mut r = if step % 2 == 0 {
                    let ask = match (step / 2) % 3 {
                        0 => format!("change {first}'s details"),
                        1 => format!("update something for {first}"),
                        _ => format!("move that plan with {first}"),
                    };
                    RawSample::simple(Slice::S2, ask, "CLARIFY()".to_owned())
                } else {
                    let (ask, table) = match (step / 2) % 3 {
                        0 => (format!("photos with {first}"), "photos"),
                        1 => (format!("find pictures with {first}"), "photos"),
                        _ => (format!("events with {first}"), "events"),
                    };
                    RawSample::simple(
                        Slice::S1,
                        ask,
                        select_where("*", table, "with_person = ref(@m1)"),
                    )
                };
                r.matches = vec![m1, m2];
                r
            }
            _ => match step % 4 {
                0 => {
                    let ph = split_phrase(
                        pool,
                        &["what do I weigh", "my current weight"],
                        &["latest weight reading", "how much do I weigh"],
                        &["most recent body weight", "weight on file"],
                        step,
                    )
                    .to_owned();
                    let mut r = RawSample::simple(
                        Slice::S1,
                        ph,
                        format!(
                            "{} ORDER BY day DESC LIMIT 1",
                            select_where("*", "daily_figures", "metric = 'weight_kg'")
                        ),
                    );
                    r.matches = random_distractor_matches(pool, rng, &r.user_text);
                    r
                }
                1 => {
                    let (matches, slot) =
                        build_matches_with_target(pool, rng, make_vault_match("event", event, ""));
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("how long is {event}"),
                        select_where("*", "events", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                }
                2 => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("task", &cap_first(task), "open"),
                    );
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("did I finish {task}"),
                        select_where("*", "tasks", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                }
                _ => {
                    let (matches, slot) = build_matches_with_target(
                        pool,
                        rng,
                        make_vault_match("person", person, ""),
                    );
                    let mut r = RawSample::simple(
                        Slice::S1,
                        format!("what's the best number to reach {person} on"),
                        select_where("*", "people", &format!("about(@m{slot})")),
                    );
                    r.matches = matches;
                    r
                }
            },
        };
        out.push(ex);
    }
}

fn build_v26_multi_turn_and_semantics(
    pool: &SplitPool,
    count: usize,
    rng: &mut SeededRng,
    out: &mut Vec<RawSample>,
) {
    const WEEKDAYS: &[(&str, &str, &str)] = &[
        ("Monday", "monday", "MO"),
        ("Tuesday", "tuesday", "TU"),
        ("Wednesday", "wednesday", "WE"),
        ("Thursday", "thursday", "TH"),
        ("Friday", "friday", "FR"),
        ("Saturday", "saturday", "SA"),
        ("Sunday", "sunday", "SU"),
    ];
    const PODS: &[&str] = &["morning", "afternoon", "evening"];
    const CASH_AMOUNTS: &[&str] = &[
        "120", "150", "250", "320", "380", "450", "540", "600", "750", "900",
    ];
    const CASH_ACCOUNTS: &[&str] = &["Cash", "Cash Wallet", "Cash Envelope"];
    const PERSON_FACTS: &[(&str, &str, &str)] = &[
        (
            "allergic to peanuts",
            "Peanut allergy",
            "Allergic to peanuts",
        ),
        (
            "allergic to shellfish",
            "Shellfish allergy",
            "Allergic to shellfish",
        ),
        ("prefers green tea", "Tea preference", "Prefers green tea"),
        ("holds the spare key", "Spare key", "Holds the spare key"),
        ("lactose intolerant", "Dietary note", "Lactose intolerant"),
        (
            "works remote on fridays",
            "Schedule note",
            "Works remote on Fridays",
        ),
        ("likes mystery novels", "Gift idea", "Likes mystery novels"),
        (
            "uses a standing desk",
            "Office note",
            "Uses a standing desk",
        ),
    ];
    const SUB_TERMS: &[&str] = &["gym", "fitness", "membership", "streaming", "cloud storage"];

    for i in 0..count {
        let step = i / 18;
        let person = pick(pool.people_a, step + 2);
        let task = pick(pool.tasks, step + 3);
        let event = pick(pool.events, step + 4);
        let note = pick(pool.notes, step + 1);
        let doc = pick(pool.docs, step + 2);
        let cat = pick(pool.categories, step + 3);
        let merchant = pick(pool.merchants, step + 2);
        let place = pick(pool.places, step + 1);
        let (wd_disp, wd_canon, byd) = WEEKDAYS[(step * 3 + i) % WEEKDAYS.len()];
        let pod = PODS[(step + i) % PODS.len()];
        let amt = CASH_AMOUNTS[(step * 7 + i) % CASH_AMOUNTS.len()];
        let cash_acct = CASH_ACCOUNTS[step % CASH_ACCOUNTS.len()];
        let (fact_phrase, fact_title, fact_body) = PERSON_FACTS[step % PERSON_FACTS.len()];
        let sub_term = if step % 2 == 0 {
            SUB_TERMS[step % SUB_TERMS.len()]
        } else {
            merchant
        };

        let ex = match i % 18 {
            0 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let ph = split_phrase(
                    pool,
                    &["save that", "note down that"],
                    &["jot down that", "remember that"],
                    &["keep a note that", "record that"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {person} {fact_phrase}"),
                    format!(
                        "do(person.add_note(id=ref(@m{slot}), title={}, body={}))",
                        sq(fact_title),
                        sq(fact_body)
                    ),
                );
                r.matches = matches;
                r
            }
            1 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("person", person, ""));
                let ask = if step % 2 == 0 {
                    let ph = split_phrase(
                        pool,
                        &["what did I note about", "what did I save about"],
                        &["any note I saved on", "check my note for"],
                        &["what's noted down for", "pull up notes on"],
                        step,
                    );
                    format!("{ph} {person}?")
                } else {
                    let ph = split_phrase(
                        pool,
                        &["what allergy does", "what preference did I save for"],
                        &["what key or note goes with", "what did I jot down for"],
                        &["remind me of the note for", "what's on file for"],
                        step,
                    );
                    format!("{ph} {person}?")
                };
                let mut r = RawSample::simple(
                    Slice::S12,
                    ask,
                    select_where("*", "people", &format!("about(@m{slot})")),
                );
                r.prev_stmt = Some(format!(
                    "do(person.add_note(id=ref({}), title={}, body={}))",
                    sq(person),
                    sq(fact_title),
                    sq(fact_body)
                ));
                r.focus = Some(("person".to_owned(), person.to_owned()));
                r.matches = matches;
                r
            }
            2 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("category", &cap_first(cat), ""),
                );
                let ph = split_phrase(
                    pool,
                    &[
                        "how much can I still spend on",
                        "how much budget is left for",
                    ],
                    &["remaining budget for", "budget headroom on"],
                    &["what's left in my budget for", "leftover budget for"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("{ph} {cat} this month"),
                    select_where(
                        "*",
                        "budgets",
                        &format!("about(@m{slot}) AND during('this month')"),
                    ),
                );
                r.matches = matches;
                r
            }
            3 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("category", &cap_first(cat), ""),
                );
                let ph = split_phrase(
                    pool,
                    &["which shop do I buy", "where do I shop for"],
                    &["which store do I visit most for", "most visited shop for"],
                    &["top merchant by visits for", "place I buy"],
                    step,
                );
                let suffix = if ph == "place I buy" {
                    format!("{ph} {cat} most often")
                } else {
                    format!("{ph} {cat} from the most")
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    suffix,
                    format!(
                        "{} GROUP BY title LIMIT 1",
                        select_where(
                            "count(*)",
                            "transactions",
                            &format!("flow = 'spending' AND about(@m{slot})"),
                        )
                    ),
                );
                r.matches = matches;
                r
            }
            4 => {
                let ph = split_phrase(
                    pool,
                    &["what does my", "how much does my"],
                    &["monthly cost for my", "what am I paying for my"],
                    &["recurring monthly bill for", "monthly spend on my"],
                    step,
                );
                let ask = if ph.starts_with("monthly") || ph.starts_with("recurring") {
                    format!("{ph} {sub_term}")
                } else {
                    format!("{ph} {sub_term} cost me a month")
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!(
                            "flow = 'spending' AND about({}) AND during('this month')",
                            sq(sub_term)
                        ),
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            5 => {
                let ask = split_phrase(
                    pool,
                    &["and the month before?", "what about the previous month?"],
                    &["how about the month prior?", "and one month earlier?"],
                    &["month before that?", "earlier month too?"],
                    step,
                )
                .to_owned();
                let mut r = RawSample::simple(
                    Slice::S12,
                    ask,
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!(
                            "flow = 'spending' AND about({}) AND during('last month')",
                            sq(cat)
                        ),
                    ),
                );
                r.prev_stmt = Some(select_where(
                    "sum(amount)",
                    "transactions",
                    &format!(
                        "flow = 'spending' AND about({}) AND during('this month')",
                        sq(cat)
                    ),
                ));
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            6 => {
                let ask = split_phrase(
                    pool,
                    &["what's the difference?", "how much difference?"],
                    &["what is the gap between them?", "how much more or less?"],
                    &["difference between those months?", "compare those two?"],
                    step,
                )
                .to_owned();
                let q1 = select_where(
                    "sum(amount)",
                    "transactions",
                    &format!(
                        "flow = 'spending' AND about({}) AND during('this month')",
                        sq(cat)
                    ),
                );
                let q2 = select_where(
                    "sum(amount)",
                    "transactions",
                    &format!(
                        "flow = 'spending' AND about({}) AND during('last month')",
                        sq(cat)
                    ),
                );
                let mut r = RawSample::simple(Slice::S12, ask, eval_with(&[&q1, &q2], "$1 - $2"));
                r.prev_stmt = Some(q2);
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            7 => {
                let ask = split_phrase(
                    pool,
                    &["make it funnier", "make it shorter", "make it more formal"],
                    &["rewrite that warmer", "keep it brief", "sound more casual"],
                    &[
                        "tone it down a bit",
                        "say it in one line",
                        "add a bit of humor",
                    ],
                    step,
                )
                .to_owned();
                let mut r = RawSample::simple(Slice::S12, ask, "CHAT()".to_owned());
                r.prev_stmt = Some("CHAT()".to_owned());
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            8 => {
                let ask = split_phrase(
                    pool,
                    &["who else is coming?", "who's invited?"],
                    &["who is attending?", "anyone else joining?"],
                    &["which guests are on that?", "who's going with me?"],
                    step,
                )
                .to_owned();
                let mut r =
                    RawSample::simple(Slice::S12, ask, select_where("*", "events", "ref(it)"));
                r.focus = Some(("event".to_owned(), event.to_owned()));
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            9 => {
                let ph = split_phrase(
                    pool,
                    &["remind me every", "set a weekly reminder every"],
                    &["add a repeating task every", "every"],
                    &["weekly task every", "ping me every"],
                    step,
                );
                let ask = if ph == "every" {
                    format!("{ph} {wd_disp} {pod} remind me to {task}")
                } else {
                    format!("{ph} {wd_disp} {pod} to {task}")
                };
                let mut r = RawSample::simple(
                    Slice::S4,
                    ask,
                    format!(
                        "do(task.add(title={}, due=at('{wd_canon} {pod}'), rule={}))",
                        sq(&cap_first(task)),
                        sq(&format!("FREQ=WEEKLY;BYDAY={byd}"))
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            10 => {
                let (when_disp, when_can) = if step % 2 == 0 {
                    ("today's", "today")
                } else {
                    ("yesterday's", "yesterday")
                };
                let ph = split_phrase(
                    pool,
                    &["what's in", "read my"],
                    &["show my", "open my"],
                    &["pull up", "check what I wrote in"],
                    step,
                );
                let noun = if step % 3 == 0 {
                    "journal"
                } else {
                    "diary entry"
                };
                let mut r = RawSample::simple(
                    Slice::S1,
                    format!("{ph} {when_disp} {noun}"),
                    select_where("*", "notes", &format!("during({})", sq(when_can))),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            11 => {
                let (table, kind, target_title, ask) = match step % 4 {
                    0 => {
                        let t = format!("{merchant} menu");
                        let a = format!("what's the price on the {t}");
                        ("documents", "document", t, a)
                    }
                    1 => {
                        let t = format!("{place} itinerary");
                        let a = format!("what's the plan for day 1 in {t}");
                        ("notes", "note", t, a)
                    }
                    2 => {
                        let t = note.to_owned();
                        let a = format!("what did I write in {t}");
                        ("notes", "note", t, a)
                    }
                    _ => {
                        let t = doc.to_owned();
                        let a = format!("what percentage is mentioned in {t}");
                        ("documents", "document", t, a)
                    }
                };
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match(kind, &target_title, ""));
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    select_where("*", table, &format!("about(@m{slot})")),
                );
                r.matches = matches;
                r
            }
            12 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("account", cash_acct, "cash"),
                );
                let ph = split_phrase(
                    pool,
                    &["paid", "spent"],
                    &["dropped", "put"],
                    &["log", "recorded"],
                    step,
                );
                let ask = match ph {
                    "paid" => format!("paid {amt} cash for {merchant} today"),
                    "spent" => format!("spent {amt} in cash at {merchant} today"),
                    "dropped" => format!("dropped {amt} cash for {merchant} today"),
                    "put" => format!("put {amt} cash down for {merchant} today"),
                    "log" => format!("log {amt} cash expense for {merchant} today"),
                    _ => format!("recorded {amt} cash for {merchant} today"),
                };
                let mut r = RawSample::simple(
                    Slice::S4,
                    ask,
                    format!(
                        "do(transaction.add(title={}, amount={amt}, posted_on=at('today'), account_id=ref(@m{slot})))",
                        sq(merchant)
                    ),
                );
                r.matches = matches;
                r
            }
            13 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "what's the most urgent thing on my plate",
                        "highest priority open task",
                    ],
                    &[
                        "what task is most urgent right now",
                        "top priority reminder left",
                    ],
                    &[
                        "most critical thing to do",
                        "which open task needs attention first",
                    ],
                    step,
                )
                .to_owned();
                let mut r = RawSample::simple(
                    Slice::S1,
                    ask,
                    format!(
                        "{} ORDER BY priority ASC LIMIT 1",
                        select_where("*", "tasks", "status = 'open'")
                    ),
                );
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            14 => {
                let ask = split_phrase(
                    pool,
                    &["whose birthday is coming up next", "next upcoming birthday"],
                    &["whose birthday is soonest", "who has a birthday coming up"],
                    &["any birthday coming up next", "whose birthday is next"],
                    step,
                )
                .to_owned();
                let mut r = RawSample::simple(Slice::S1, ask, select_cols("*", "people"));
                r.matches = random_distractor_matches(pool, rng, &r.user_text);
                r
            }
            15 => {
                let (matches, slot) =
                    build_matches_with_target(pool, rng, make_vault_match("event", event, ""));
                let ph = split_phrase(
                    pool,
                    &["cancel my", "scrap"],
                    &["call off my", "drop my"],
                    &["remove", "cancel"],
                    step,
                );
                let ask = if ph == "remove" {
                    format!("{ph} {event} from my calendar")
                } else {
                    format!("{ph} {event}")
                };
                let mut r = RawSample::simple(
                    Slice::S4,
                    ask,
                    format!("do(event.cancel(id=ref(@m{slot})))"),
                );
                r.matches = matches;
                r
            }
            16 => {
                let (matches, slot) = build_matches_with_target(
                    pool,
                    rng,
                    make_vault_match("task", &cap_first(task), "open"),
                );
                let ph = split_phrase(
                    pool,
                    &["collected", "finished"],
                    &["sorted", "took_care"],
                    &["check_off", "wrapped"],
                    step,
                );
                let ask = match ph {
                    "collected" => format!("{task} is collected, tick it off"),
                    "finished" => format!("finished {task}"),
                    "sorted" => format!("{task} is sorted, mark it done"),
                    "took_care" => format!("already took care of {task}"),
                    "check_off" => format!("check off {task}"),
                    _ => format!("wrapped up {task}"),
                };
                let mut r = RawSample::simple(
                    Slice::S4,
                    ask,
                    format!("do(task.complete(id=ref(@m{slot})))"),
                );
                r.matches = matches;
                r
            }
            _ => {
                let ph = split_phrase(
                    pool,
                    &["book a table at", "reserve dinner at"],
                    &["put dinner at", "table for dinner at"],
                    &["schedule dinner at", "grab a table at"],
                    step,
                );
                let mut r = RawSample::simple(
                    Slice::S4,
                    format!("{ph} {merchant} for {wd_disp} at 8pm"),
                    format!(
                        "do(event.propose(title={}, starts=at('{wd_canon} 20:00')))",
                        sq(&format!("Dinner at {merchant}"))
                    ),
                );
                let mut distractor = make_vault_match("person", person, "");
                distractor.handle = "@m1".to_owned();
                distractor.entity_id = "33333333333333333333333333333333".to_owned();
                r.matches = vec![distractor];
                r
            }
        };
        out.push(ex);
    }
}
