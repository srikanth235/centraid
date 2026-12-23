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
use centraid_domain::chat_dialect::{SELECT_KW, eval_expr, eval_with, select_where};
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
        let grammar = compile_gbnf(schema, &lexed, &case.extra_actions, case.focus.is_some());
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
            1usize, 1usize, 6usize, 5, 4, 5, 9, 5, 6, 10, 14, 3, 4, 4, 4, 8, 8,
        )
    } else {
        match split {
            Split::Train => (
                20usize, 32usize, 1200usize, 1000, 500, 500, 900, 550, 480, 720, 1000, 300, 56,
                550, 360, 2600, 1500,
            ),
            Split::Val | Split::Test => (
                2usize, 4usize, 120usize, 100, 50, 50, 90, 55, 48, 72, 100, 30, 8, 60, 36, 260, 150,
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
    let n_r6 = if smoke {
        8usize
    } else if matches!(split, Split::Train) {
        1200usize
    } else {
        120usize
    };
    build_round6_contrastives(pool, n_r6, &mut raw);
    let n_v17 = if smoke {
        10usize
    } else if matches!(split, Split::Train) {
        1400usize
    } else {
        140usize
    };
    build_v17_contrastives(pool, n_v17, &mut raw);
    let n_r10 = if smoke {
        10usize
    } else if matches!(split, Split::Train) {
        1200usize
    } else {
        120usize
    };
    build_round10_contrastives(pool, n_r10, &mut raw);
    let n_v20 = if smoke {
        10usize
    } else if matches!(split, Split::Train) {
        1400usize
    } else {
        140usize
    };
    build_v20_contrastives(pool, n_v20, &mut raw);
    let n_v21 = if smoke {
        24usize
    } else if matches!(split, Split::Train) {
        2400usize
    } else {
        240usize
    };
    build_v21_clarify_and_contrastives(pool, n_v21, &mut raw);

    let mut out = Vec::with_capacity(raw.len());
    let mut seen_utterances = BTreeSet::new();
    for (idx, mut ex) in raw.into_iter().enumerate() {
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
        let grammar = compile_gbnf(schema, &lexed, &ex.extra_actions, ex.focus.is_some());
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
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let task = cap_first(pick(pool.tasks, i));
        let event = pick(pool.events, i);
        let ex = match i % 10 {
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
                    format!(
                        "{SELECT_KW} sum(amount) FROM transactions WHERE flow = 'spending' AND during('last month')"
                    ),
                );
                r.prev_stmt = Some(format!(
                    "{SELECT_KW} sum(amount) FROM transactions WHERE flow = 'spending' AND during('this month')"
                ));
                r
            }
            1 => {
                let ph = split_phrase(
                    pool,
                    &["how many total items are there?", "count all of them"],
                    &["give me the total count of those", "whats the total number"],
                    &["tally those up", "how many match that"],
                    i,
                );
                let mut r = RawSample::simple(
                    Slice::S12,
                    format!("{lead} {ph}"),
                    format!("{SELECT_KW} count(*) FROM tasks WHERE status = 'open'"),
                );
                r.prev_stmt = Some(format!("{SELECT_KW} * FROM tasks WHERE status = 'open'"));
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
                let txt = if i % 20 < 10 {
                    ph.to_owned()
                } else {
                    format!("{lead} {ph}")
                };
                let mut r = RawSample::simple(Slice::S12, txt, "CANCEL()".to_owned());
                r.pending = Some(format!("task.add(title={})", sq(&task)));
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
                let txt = if i % 20 < 10 {
                    ph.to_owned()
                } else {
                    format!("{lead} {ph}")
                };
                let mut r = RawSample::simple(Slice::S12, txt, "CANCEL()".to_owned());
                r.pending = Some(format!(
                    "event.propose(starts=\"2026-06-18T11:00\", title={})",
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
                r.pending = Some(format!("task.add(title={})", sq(&task)));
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
                r.pending = Some(format!(
                    "event.propose(starts=\"2026-06-18T11:00\", title={})",
                    sq(event)
                ));
                r.focus = Some(("date".to_owned(), "2026-06-18".to_owned()));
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

fn build_round6_contrastives(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    const WEEKDAYS: &[&str] = &[
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    const HOLIDAYS: &[(&str, &str)] = &[
        ("new year's day", "new years day"),
        ("new year's eve", "new years eve"),
        ("christmas day", "christmas"),
        ("christmas", "christmas"),
    ];
    const PERIODS: &[(&str, &str)] = &[
        ("this month", "this month"),
        ("last month", "last month"),
        ("this week", "this week"),
        ("this year", "this year"),
    ];
    const METRICS: &[(&str, &str)] = &[
        ("walk more", "steps"),
        ("sleep longer", "sleep_min"),
        ("have a lower resting heart rate", "resting_hr_bpm"),
        ("exercise more", "exercise_min"),
    ];

    for i in 0..count {
        let event = pick(pool.events, i);
        let cat1 = pick(pool.categories, i);
        let cat2 = pick(pool.categories, i + 3);
        let person = pick(pool.people_a, i);
        let wd1 = WEEKDAYS[i % WEEKDAYS.len()];
        let wd2 = WEEKDAYS[(i + 1) % WEEKDAYS.len()];
        let (hol_phrase, hol_norm) = HOLIDAYS[i % HOLIDAYS.len()];
        let (per_phrase, per_norm) = PERIODS[i % PERIODS.len()];
        let (m_phrase, m_col) = METRICS[i % METRICS.len()];

        let ex = match i % 8 {
            0 => {
                // Question-vs-write contrast: asking what time an event starts must SELECT, not propose

                RawSample::simple(
                    Slice::S1,
                    format!("what time does my {event} start on {wd1}"),
                    format!(
                        "{SELECT_KW} * FROM events WHERE about({}) AND during({})",
                        sq(event),
                        sq(wd1)
                    ),
                )
            }
            1 => {
                // Parenthesized OR comparison with flow + period distributed across both items
                let sep = if i % 16 < 8 { "versus" } else { "or" };
                let lead = if sep == "versus" {
                    "how much did i spend on"
                } else {
                    "compare my spending on"
                };
                let c2 = if cat2.eq_ignore_ascii_case(cat1) {
                    pick(pool.categories, i + 5)
                } else {
                    cat2
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {cat1} {sep} {c2} {per_phrase}"),
                    format!(
                        "{SELECT_KW} sum(amount) FROM transactions WHERE flow = 'spending' AND (about({}) OR about({})) AND during({})",
                        sq(cat1),
                        sq(c2),
                        sq(per_norm)
                    ),
                )
            }
            2 => {
                // Exact holiday weekday resolution (distinguishing day vs eve)
                let ask = split_phrase(
                    pool,
                    &["what weekday does", "which weekday is"],
                    &["what day of the week is", "which day of the week is"],
                    &["tell me the weekday for", "on what weekday is"],
                    i,
                );
                let tail = if ask.contains("does") { " fall on" } else { "" };
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {hol_phrase}{tail}"),
                    eval_expr(&format!("weekday(date({}))", sq(hol_norm))),
                )
            }
            3 => {
                // "when is my next <event>" uses ORDER BY start ASC LIMIT 1, never ref('next')

                RawSample::simple(
                    Slice::S1,
                    format!("when is my next {event}"),
                    format!(
                        "{SELECT_KW} * FROM events WHERE about({}) AND start >= at('now') ORDER BY start ASC LIMIT 1",
                        sq(event)
                    ),
                )
            }
            4 => {
                // Past-tense daily_figures comparison uses explicit last <weekday>
                let ask = split_phrase(
                    pool,
                    &["did i", "check if i"],
                    &["compare whether i", "was it higher when i"],
                    &["on which day did i", "tell me if i"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {m_phrase} on {wd1} or {wd2}"),
                    format!(
                        "{SELECT_KW} day, value FROM daily_figures WHERE metric = '{m_col}' AND (during({}) OR during({}))",
                        sq(&format!("last {wd1}")),
                        sq(&format!("last {wd2}"))
                    ),
                )
            }
            5 => eval_with_sample(
                format!("what share of my spending {per_phrase} went to {cat1}"),
                &[
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!("flow = 'spending' AND during({})", sq(per_norm)),
                    ),
                    select_where(
                        "sum(amount)",
                        "transactions",
                        &format!(
                            "flow = 'spending' AND during({}) AND about({})",
                            sq(per_norm),
                            sq(cat1)
                        ),
                    ),
                ],
                "($2 / $1) in %",
            ),
            6 => {
                let ask = split_phrase(
                    pool,
                    &["how many days left until", "how many days remain until"],
                    &["how many days away is", "count the days until"],
                    &["how long until", "how many days till"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {hol_phrase}"),
                    eval_expr(&format!("date({}) - today()", sq(hol_norm))),
                )
            }
            _ => {
                // Distractor-resistant task.add title: keep spoken action instead of existing note title

                RawSample::simple(
                    Slice::S1,
                    format!("remind me on {wd1} at 6pm to call {person}"),
                    format!(
                        "do(task.add(title={}, due=at({})))",
                        sq(&format!("Call {person}")),
                        sq(&format!("{wd1} 18:00"))
                    ),
                )
            }
        };
        out.push(ex);
    }
}

fn build_v17_contrastives(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    const PERIODS: &[(&str, &str)] = &[
        ("this month", "this month"),
        ("last month", "last month"),
        ("this week", "this week"),
        ("last week", "last week"),
    ];
    const ROLES: &[&str] = &[
        "landlord",
        "accountant",
        "dentist",
        "trainer",
        "doctor",
        "advisor",
    ];
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let person = pick(pool.people_a, i);
        let cat = pick(pool.categories, i);
        let merch = pick(pool.merchants, i);
        let event = pick(pool.events, i);
        let workout = pick(pool.workouts, i);
        let (per_phrase, per_norm) = PERIODS[i % PERIODS.len()];
        let role = ROLES[i % ROLES.len()];
        let ex = match i % 14 {
            0 => {
                let ask = split_phrase(
                    pool,
                    &["what is my average daily spend", "daily average spending"],
                    &["how much do i spend per day", "avg daily expenses"],
                    &["average spend a day", "daily spend rate"],
                    i,
                );
                eval_with_sample(
                    format!("{lead} {ask} {per_phrase}?"),
                    &[select_where(
                        "sum(amount)",
                        "transactions",
                        &format!("flow = 'spending' AND during({})", sq(per_norm)),
                    )],
                    &format!("$1 / days({})", sq(per_norm)),
                )
            }
            1 => {
                let target = if i % 20 < 10 { cat } else { merch };
                let ask = split_phrase(
                    pool,
                    &["what percent of my spending", "what share of my spending"],
                    &["what percentage of spending", "portion of my spending"],
                    &["percent of spending", "share of expenses"],
                    i,
                );
                eval_with_sample(
                    format!("{ask} {per_phrase} was {target}?"),
                    &[
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!("flow = 'spending' AND during({})", sq(per_norm)),
                        ),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND during({}) AND about({})",
                                sq(per_norm),
                                sq(target)
                            ),
                        ),
                    ],
                    "($2 / $1) in %",
                )
            }
            2 => {
                let ask = split_phrase(
                    pool,
                    &[
                        "which people should i reach out to?",
                        "who should i reconnect with?",
                    ],
                    &[
                        "which friends should i get back in touch with?",
                        "who haven't i spoken to in a while?",
                    ],
                    &[
                        "any contacts overdue for a catchup?",
                        "which contacts need a follow up?",
                    ],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask}"),
                    format!("{SELECT_KW} * FROM people WHERE reconnect = true"),
                )
            }
            3 => {
                let (ask, order_col) = match i % 3 {
                    0 => ("what was my longest", "moving DESC"),
                    1 => ("what was my shortest", "moving ASC"),
                    _ => ("what was my furthest", "distance DESC"),
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {workout} {per_phrase}?"),
                    format!(
                        "{SELECT_KW} * FROM workouts WHERE during({}) ORDER BY {order_col} LIMIT 1",
                        sq(per_norm)
                    ),
                )
            }
            4 => {
                let (ask, fn_name, col) = match i % 4 {
                    0 => ("shortest sleep", "min", "sleep_min"),
                    1 => ("longest sleep", "max", "sleep_min"),
                    2 => ("lowest resting heart rate", "min", "resting_hr_bpm"),
                    _ => ("highest step count", "max", "steps"),
                };
                let stem = split_phrase(
                    pool,
                    &["what was my", "what is my"],
                    &["show my", "check my"],
                    &["find my", "tell me my"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{stem} {ask} {per_phrase}?"),
                    format!(
                        "{SELECT_KW} {fn_name}(value) FROM daily_figures WHERE metric = '{col}' AND during({})",
                        sq(per_norm)
                    ),
                )
            }
            5 => {
                if i % 20 < 10 {
                    RawSample::simple(
                        Slice::S1,
                        format!("remind me to call {person} tomorrow"),
                        format!(
                            "do(task.add(title={}, due=at('tomorrow')))",
                            sq(&format!("Call {person}"))
                        ),
                    )
                } else {
                    RawSample::simple(
                        Slice::S1,
                        format!("i just called {person}"),
                        format!("do(touch.log(people=ref({}), kind=call))", sq(person)),
                    )
                }
            }
            6 => {
                let stem = split_phrase(
                    pool,
                    &["who is my", "which person is my"],
                    &["whos my", "tell me who is my"],
                    &["look up my", "find out who is my"],
                    i,
                );

                RawSample::simple(
                    Slice::S1,
                    format!("{stem} {role}?"),
                    format!("{SELECT_KW} * FROM people WHERE about({})", sq(role)),
                )
            }
            7 => {
                let ask = split_phrase(
                    pool,
                    &["when was my last workout?", "when did i last work out?"],
                    &[
                        "when was my most recent workout?",
                        "when did i last go for a run?",
                    ],
                    &["last time i exercised?", "most recent exercise session?"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    ask.to_owned(),
                    format!("{SELECT_KW} * FROM workouts ORDER BY start DESC LIMIT 1"),
                )
            }
            8 => RawSample::simple(
                Slice::S1,
                format!("when was my last {event}?"),
                format!(
                    "{SELECT_KW} * FROM events WHERE about({}) AND start <= at('now') ORDER BY start DESC LIMIT 1",
                    sq(event)
                ),
            ),
            9 => {
                let n = 3 + (i % 15);
                let stem = split_phrase(
                    pool,
                    &["what date is", "calculate the date"],
                    &["which date is", "tell me the date"],
                    &["what day falls", "find the date"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{stem} {n} days after today?"),
                    eval_expr(&format!("today() + {n} days")),
                )
            }
            10 => {
                let (p1_nat, p1_sql) = PERIODS[i % PERIODS.len()];
                let (p2_nat, p2_sql) = PERIODS[(i + 1) % PERIODS.len()];
                let ask = split_phrase(
                    pool,
                    &[
                        "how much more did i spend",
                        "difference in spending between",
                    ],
                    &["compare spending difference for", "spending gap between"],
                    &["spend difference between", "how much less did i spend"],
                    i,
                );
                let u = if ask.contains("between") {
                    format!("{ask} {p1_nat} and {p2_nat}?")
                } else {
                    format!("{ask} {p1_nat} vs {p2_nat}?")
                };
                eval_with_sample(
                    u,
                    &[
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!("flow = 'spending' AND during({})", sq(p1_sql)),
                        ),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!("flow = 'spending' AND during({})", sq(p2_sql)),
                        ),
                    ],
                    "$1 - $2",
                )
            }
            11 => {
                let doc = pick(pool.docs, i);
                let task = pick(pool.tasks, i);
                if i % 2 == 0 {
                    eval_with_sample(
                        format!("how many days until my {doc} expires?"),
                        &[select_where(
                            "expires",
                            "documents",
                            &format!("ref({})", sq(doc)),
                        )],
                        "$1 - today()",
                    )
                } else {
                    eval_with_sample(
                        format!("how many days left until {task} is due?"),
                        &[select_where("due", "tasks", &format!("ref({})", sq(task)))],
                        "$1 - today()",
                    )
                }
            }
            12 => {
                if i % 2 == 0 {
                    eval_with_sample(
                        format!("how many miles was my last {workout}?"),
                        &[format!(
                            "{SELECT_KW} distance FROM workouts WHERE about({}) ORDER BY start DESC LIMIT 1",
                            sq(workout)
                        )],
                        "$1 in mi",
                    )
                } else {
                    eval_with_sample(
                        format!("how many minutes was my last {workout}?"),
                        &[format!(
                            "{SELECT_KW} moving FROM workouts WHERE about({}) ORDER BY start DESC LIMIT 1",
                            sq(workout)
                        )],
                        "$1 in min",
                    )
                }
            }
            _ => {
                let ask = split_phrase(
                    pool,
                    &["what was my average daily steps", "average steps per day"],
                    &["how many steps per day did i average", "daily step average"],
                    &[
                        "what are my average daily steps",
                        "steps per day on average",
                    ],
                    i,
                );
                eval_with_sample(
                    format!("{lead} {ask} {per_phrase}?"),
                    &[select_where(
                        "sum(value)",
                        "daily_figures",
                        &format!("metric = 'steps' AND during({})", sq(per_norm)),
                    )],
                    &format!("$1 / days({})", sq(per_norm)),
                )
            }
        };
        out.push(ex);
    }
}

fn build_round10_contrastives(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
    const PERIODS: &[(&str, &str)] = &[
        ("this month", "this month"),
        ("last month", "last month"),
        ("this week", "this week"),
        ("last week", "last week"),
    ];
    for i in 0..count {
        let lead = pick(pool.leadins, i);
        let cat = pick(pool.categories, i);
        let merch = pick(pool.merchants, i);
        let note = pick(pool.notes, i);
        let task = pick(pool.tasks, i);
        let person = pick(pool.people_a, i);
        let (per_phrase, per_norm) = PERIODS[i % PERIODS.len()];
        let ex = match i % 10 {
            0 => {
                let (ord, dir) = if i % 20 < 10 {
                    ("first", "ASC")
                } else {
                    ("last", "DESC")
                };
                let stem = split_phrase(
                    pool,
                    &["what time does my", "when does my"],
                    &["what hour does my", "when is my"],
                    &["at what time is my", "find when my"],
                    i,
                );
                let noun = split_phrase(
                    pool,
                    &["event start", "meeting start"],
                    &["appointment start", "session begin"],
                    &["calendar item start", "booking begin"],
                    i,
                );
                let day = ["today", "tomorrow", "friday", "monday", "this weekend"][i % 5];
                RawSample::simple(
                    Slice::S1,
                    format!("{stem} {ord} {noun} {day}?"),
                    format!(
                        "{SELECT_KW} * FROM events WHERE during({}) ORDER BY start {dir} LIMIT 1",
                        sq(day)
                    ),
                )
            }
            1 => {
                let (ask, metric, dir) = match i % 4 {
                    0 => (
                        split_phrase(
                            pool,
                            &[
                                "which day did i walk the most?",
                                "what was my highest step count day?",
                            ],
                            &["what day had my top steps?", "peak daily steps day?"],
                            &["best walking day by steps?", "maximum step day?"],
                            i,
                        ),
                        "steps",
                        "DESC",
                    ),
                    1 => (
                        split_phrase(
                            pool,
                            &[
                                "which night did i sleep the most?",
                                "what was my longest sleep ever?",
                            ],
                            &["which day had my longest sleep?", "max sleep duration day?"],
                            &["best night of sleep by hours?", "highest sleep night?"],
                            i,
                        ),
                        "sleep_min",
                        "DESC",
                    ),
                    2 => (
                        split_phrase(
                            pool,
                            &[
                                "which night did i sleep the least?",
                                "what was my shortest sleep?",
                            ],
                            &[
                                "which day had my shortest sleep?",
                                "min sleep duration day?",
                            ],
                            &["least sleep on any night?", "lowest sleep night?"],
                            i,
                        ),
                        "sleep_min",
                        "ASC",
                    ),
                    _ => (
                        split_phrase(
                            pool,
                            &[
                                "what was my lowest resting heart rate ever?",
                                "minimum resting heart rate day?",
                            ],
                            &[
                                "which day had my lowest resting heart rate?",
                                "lowest rhr recorded?",
                            ],
                            &[
                                "smallest resting heart rate reading?",
                                "min heart rate day?",
                            ],
                            i,
                        ),
                        "resting_hr_bpm",
                        "ASC",
                    ),
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask}"),
                    format!(
                        "{SELECT_KW} day, value FROM daily_figures WHERE metric = '{metric}' ORDER BY value {dir} LIMIT 1"
                    ),
                )
            }
            2 => {
                let (ask, dir) = if i % 20 < 10 {
                    (
                        split_phrase(
                            pool,
                            &[
                                "in which month did i spend the least?",
                                "which month had my lowest spending?",
                            ],
                            &[
                                "what month did i spend least?",
                                "month with smallest total spending?",
                            ],
                            &[
                                "which calendar month cost the least?",
                                "lowest spend month?",
                            ],
                            i,
                        ),
                        "ASC",
                    )
                } else {
                    (
                        split_phrase(
                            pool,
                            &[
                                "in which month did i spend the most?",
                                "which month had my highest spending?",
                            ],
                            &[
                                "what month did i spend most?",
                                "month with largest total spending?",
                            ],
                            &[
                                "which calendar month cost the most?",
                                "highest spend month?",
                            ],
                            i,
                        ),
                        "DESC",
                    )
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask}"),
                    format!(
                        "{SELECT_KW} month, sum(amount) FROM transactions WHERE flow = 'spending' GROUP BY month ORDER BY amount {dir} LIMIT 1"
                    ),
                )
            }
            3 => {
                let target = if i % 20 < 10 { cat } else { merch };
                let ask = split_phrase(
                    pool,
                    &[
                        "what percent of my income went to",
                        "what share of my earnings went to",
                    ],
                    &[
                        "what percentage of my income did i spend on",
                        "portion of my pay spent on",
                    ],
                    &["share of income for", "percent of earnings on"],
                    i,
                );
                eval_with_sample(
                    format!("{ask} {target} {per_phrase}?"),
                    &[
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!("flow = 'income' AND during({})", sq(per_norm)),
                        ),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND during({}) AND about({})",
                                sq(per_norm),
                                sq(target)
                            ),
                        ),
                    ],
                    "($2 / $1) in %",
                )
            }
            4 => match i % 3 {
                0 => {
                    let amt = [1260, 840, 2400, 1800, 960][i % 5];
                    let ways = [3, 4, 5, 6][i % 4];
                    let ask = split_phrase(
                        pool,
                        &["split", "divide"],
                        &["share", "break up"],
                        &["evenly split", "split up"],
                        i,
                    );
                    let prep = split_phrase(
                        pool,
                        &["between", "among"],
                        &["across", "for"],
                        &["over", "by"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {amt} {prep} {ways} people"),
                        eval_expr(&format!("{amt} / {ways}")),
                    )
                }
                1 => {
                    let pct = [10, 12, 15, 18, 20][i % 5];
                    let bill = [840, 1200, 650, 900, 1450][i % 5];
                    let ask = split_phrase(
                        pool,
                        &["what is a", "how much is a"],
                        &["calculate a", "work out a"],
                        &["find a", "whats a"],
                        i,
                    );
                    let noun = split_phrase(
                        pool,
                        &["tip on", "gratuity on"],
                        &["service tip on", "tip for"],
                        &["extra tip on", "tip amount on"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {pct}% {noun} {bill}?"),
                        eval_expr(&format!("{pct}% * {bill}")),
                    )
                }
                _ => {
                    let pct = [10, 15, 18, 20][i % 4];
                    let bill = [840, 1200, 650, 900][i % 4];
                    let ways = [2, 3, 4][i % 3];
                    let ask = split_phrase(
                        pool,
                        &["what is a", "calculate a"],
                        &["how much is a", "work out a"],
                        &["find a", "give me a"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {pct}% tip on {bill} split {ways} ways?"),
                        eval_expr(&format!("({pct}% * {bill}) / {ways}")),
                    )
                }
            },
            5 => {
                let (phrase, at_val) = if i % 20 < 10 {
                    (
                        split_phrase(
                            pool,
                            &["every morning at 7", "each morning at 7am"],
                            &["daily at 7am", "every day at 07:00"],
                            &["every morning at 7:00", "each day at 7am"],
                            i,
                        ),
                        "today 07:00",
                    )
                } else {
                    (
                        split_phrase(
                            pool,
                            &["every evening at 8", "each night at 8pm"],
                            &["daily at 8pm", "every night at 20:00"],
                            &["every evening at 8:00", "each evening at 8pm"],
                            i,
                        ),
                        "today 20:00",
                    )
                };
                RawSample::simple(
                    Slice::S1,
                    format!("remind me to {task} {phrase}"),
                    format!(
                        "do(task.add(title={}, due=at({}), rule='FREQ=DAILY'))",
                        sq(task),
                        sq(at_val)
                    ),
                )
            }
            6 => {
                let ask = split_phrase(
                    pool,
                    &["how many days since i last", "days passed since i last"],
                    &["how long since i last", "number of days since i last"],
                    &["days ago i last", "how many days back did i"],
                    i,
                );
                if i % 20 < 10 {
                    eval_with_sample(
                        format!("{ask} added a note?"),
                        &[format!(
                            "{SELECT_KW} created FROM notes ORDER BY created DESC LIMIT 1"
                        )],
                        "today() - $1",
                    )
                } else {
                    eval_with_sample(
                        format!("{ask} added a doc?"),
                        &[format!(
                            "{SELECT_KW} created FROM documents ORDER BY created DESC LIMIT 1"
                        )],
                        "today() - $1",
                    )
                }
            }
            7 => {
                let (ask, span) = match i % 4 {
                    0 => (
                        split_phrase(
                            pool,
                            &["summarize my week", "weekly summary"],
                            &["recap this week", "week overview"],
                            &["sum up this week", "weekly digest"],
                            i,
                        ),
                        "this week",
                    ),
                    1 => (
                        split_phrase(
                            pool,
                            &["what happened last week?", "summarize last week"],
                            &["recap last week", "last week summary"],
                            &["last week overview", "digest for last week"],
                            i,
                        ),
                        "last week",
                    ),
                    2 => (
                        split_phrase(
                            pool,
                            &["summarize today", "today's summary"],
                            &["daily recap", "recap today"],
                            &["today overview", "digest for today"],
                            i,
                        ),
                        "today",
                    ),
                    _ => (
                        split_phrase(
                            pool,
                            &["summary of this month", "summarize this month"],
                            &["monthly recap", "this month overview"],
                            &["month summary", "monthly digest"],
                            i,
                        ),
                        "this month",
                    ),
                };
                RawSample::simple(
                    Slice::S1,
                    format!("{lead} {ask}"),
                    format!("{SELECT_KW} * FROM vault WHERE during({})", sq(span)),
                )
            }
            8 => {
                let holiday = if i % 20 < 10 { "christmas" } else { "new year" };
                let ask = split_phrase(
                    pool,
                    &["how many weeks until", "weeks until"],
                    &["how many weeks till", "weeks left before"],
                    &["weeks remaining until", "count weeks to"],
                    i,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {holiday}?"),
                    eval_expr(&format!("(date({}) - today()) in weeks", sq(holiday))),
                )
            }
            _ => match i % 4 {
                0 => {
                    let accented = split_phrase(
                        pool,
                        &["Ana Diaz", "Tomas Silva"],
                        &["Chloe Perez", "Jose Garcia"],
                        &["Ines Costa", "Nuria Gomez"],
                        i,
                    );
                    let ask = split_phrase(
                        pool,
                        &["tell me about", "show details for"],
                        &["look up", "find contact"],
                        &["who is", "contact info for"],
                        i,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {accented}"),
                        format!("{SELECT_KW} * FROM people WHERE ref({})", sq(accented)),
                    )
                }
                1 => {
                    let note_low = note.to_ascii_lowercase();
                    let new_title = format!("{note} archive");
                    RawSample::simple(
                        Slice::S1,
                        format!("rename the {note_low} note to {new_title}"),
                        format!(
                            "do(note.edit(id=ref({}), title={}))",
                            sq(&note_low),
                            sq(&new_title)
                        ),
                    )
                }
                2 => {
                    let note_low = note.to_ascii_lowercase();
                    RawSample::simple(
                        Slice::S1,
                        format!("star the {note_low} note"),
                        format!("do(flag.set/starred(id=ref({})))", sq(&note_low)),
                    )
                }
                _ => {
                    let first = person.split_whitespace().next().unwrap_or(person);
                    if i % 8 < 4 {
                        RawSample::simple(
                            Slice::S1,
                            format!("move the {task} task to tomorrow"),
                            format!("do(task.edit(id=ref({}), due=at('tomorrow')))", sq(task)),
                        )
                    } else {
                        RawSample::simple(
                            Slice::S1,
                            format!("what is {first}'s phone number?"),
                            format!("{SELECT_KW} * FROM people WHERE ref({})", sq(first)),
                        )
                    }
                }
            },
        };
        out.push(ex);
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

fn build_v20_contrastives(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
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
        ("Jan", "january"),
        ("Feb", "february"),
        ("Apr", "april"),
        ("Aug", "august"),
        ("Sep", "september"),
        ("Sept", "september"),
        ("Oct", "october"),
        ("Nov", "november"),
        ("Dec", "december"),
    ];
    for i in 0..count {
        let step = i / 10;
        let cat = pick(pool.categories, step + 1);
        let merch = pick(pool.merchants, step + 3);
        let person = pick(pool.people_a, step + 5);
        let task = pick(pool.tasks, step + 7);
        let event = pick(pool.events, step + 11);
        let (m_disp, m_canon) = MONTHS[(step * 3 + i) % MONTHS.len()];

        let ex = match i % 10 {
            0 | 1 => {
                let (utt, where_clause) = match step % 5 {
                    0 => (
                        split_phrase(
                            pool,
                            &[
                                "what is my busiest day this week?",
                                "which day this week has the most events?",
                            ],
                            &[
                                "what's the most crowded day this week?",
                                "which day has the most meetings this week?",
                            ],
                            &[
                                "what is my heaviest schedule day this week?",
                                "which day is busiest this week?",
                            ],
                            step,
                        )
                        .to_owned(),
                        Some("during('this week')".to_owned()),
                    ),
                    1 => (
                        split_phrase(
                            pool,
                            &[
                                "which day has the most events next week?",
                                "what is my busiest day next week?",
                            ],
                            &[
                                "show events per day next week",
                                "which day next week is busiest?",
                            ],
                            &[
                                "count events by day next week",
                                "what is my busiest calendar day next week?",
                            ],
                            step,
                        )
                        .to_owned(),
                        Some("during('next week')".to_owned()),
                    ),
                    2 => (
                        split_phrase(
                            pool,
                            &["which day has the most events?", "what is my busiest day?"],
                            &[
                                "what's my busiest day on my calendar?",
                                "which day has peak events?",
                            ],
                            &["show events grouped by day", "which day is most packed?"],
                            step,
                        )
                        .to_owned(),
                        None,
                    ),
                    3 => {
                        let ask = split_phrase(
                            pool,
                            &["what is my busiest day in", "which day is busiest in"],
                            &[
                                "which day has the most events in",
                                "what's my busiest calendar day in",
                            ],
                            &[
                                "which day has the most meetings in",
                                "busiest schedule day in",
                            ],
                            step,
                        );
                        (
                            format!("{ask} {m_disp}?"),
                            Some(format!("during({})", sq(m_canon))),
                        )
                    }
                    _ => {
                        let ask = split_phrase(
                            pool,
                            &["show events per day during", "count events by day in"],
                            &["group events by day for", "how many events each day in"],
                            &["daily event count for", "show daily schedule load in"],
                            step,
                        );
                        (
                            format!("{ask} {m_disp}?"),
                            Some(format!("during({})", sq(m_canon))),
                        )
                    }
                };
                let stmt = match where_clause {
                    Some(w) => select_where("day, count(*)", "events", &w),
                    None => format!("{SELECT_KW} day, count(*) FROM events GROUP BY day"),
                };
                let final_stmt = if stmt.contains("GROUP BY") {
                    stmt
                } else {
                    format!("{stmt} GROUP BY day")
                };
                RawSample::simple(Slice::S1, utt, final_stmt)
            }
            2 | 3 => match step % 6 {
                0 => {
                    let ask = split_phrase(
                        pool,
                        &["what was my total spending in", "how much did I spend in"],
                        &["what were my expenses for", "what did I spend during"],
                        &["how much money went out in", "show spending total for"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {m_disp}?"),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!("flow = 'spending' AND during({})", sq(m_canon)),
                        ),
                    )
                }
                1 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "break down spending by category in",
                            "show category breakdown for",
                        ],
                        &[
                            "what did I spend per category during",
                            "list spending by category in",
                        ],
                        &[
                            "how much went to each category in",
                            "group spending by category for",
                        ],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {m_disp}?"),
                        format!(
                            "{} GROUP BY category",
                            select_where(
                                "category, sum(amount)",
                                "transactions",
                                &format!("flow = 'spending' AND during({})", sq(m_canon)),
                            )
                        ),
                    )
                }
                2 => {
                    let ask = split_phrase(
                        pool,
                        &["what's on my calendar for", "show events in"],
                        &["what is my schedule during", "show my calendar for"],
                        &["what meetings are planned in", "what do I have in"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {m_disp}?"),
                        select_where("*", "events", &format!("during({})", sq(m_canon))),
                    )
                }
                3 => {
                    let ask = split_phrase(
                        pool,
                        &["what tasks are due in", "show reminders due during"],
                        &["show open tasks for", "what is due in"],
                        &["check open tasks in", "list reminders for"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {m_disp}?"),
                        select_where(
                            "*",
                            "tasks",
                            &format!("status = 'open' AND during({})", sq(m_canon)),
                        ),
                    )
                }
                4 => {
                    let ask = split_phrase(
                        pool,
                        &["how much did I spend on", "what was my spending on"],
                        &["how much money did I spend on", "show expenses for"],
                        &["what did I pay for", "total spend on"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {cat} in {m_disp}?"),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(cat),
                                sq(m_canon)
                            ),
                        ),
                    )
                }
                _ => {
                    let ask = split_phrase(
                        pool,
                        &["May I ask a general question?", "What may happen tomorrow?"],
                        &[
                            "May I request a short explanation?",
                            "What could march on like this?",
                        ],
                        &[
                            "May I ask for a writing tip?",
                            "Do people march in parades?",
                        ],
                        step,
                    );
                    RawSample::simple(Slice::S1, ask.to_owned(), "CHAT()".to_owned())
                }
            },
            4 => match step % 3 {
                0 => {
                    let win = split_phrase(
                        pool,
                        &["tomorrow", "today"],
                        &["next Monday", "Friday"],
                        &["this week", "next week"],
                        step,
                    );
                    let ask = split_phrase(
                        pool,
                        &[
                            "what time does my first event start",
                            "what is my first meeting",
                        ],
                        &["what is my earliest event on", "first thing scheduled for"],
                        &[
                            "when does the first event begin",
                            "show my opening event for",
                        ],
                        step / 3,
                    );
                    let win_low = win.to_ascii_lowercase();
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {win}?"),
                        format!(
                            "{} ORDER BY start ASC LIMIT 1",
                            select_where("*", "events", &format!("during({})", sq(&win_low)))
                        ),
                    )
                }
                1 => {
                    let win = split_phrase(
                        pool,
                        &["today", "tomorrow"],
                        &["this week", "Friday"],
                        &["next Monday", "Wednesday"],
                        step,
                    );
                    let ask = split_phrase(
                        pool,
                        &["what is my last event", "when does my final meeting end"],
                        &["what is my latest event on", "last thing on my calendar"],
                        &["show my closing event for", "what is my final appointment"],
                        step / 3,
                    );
                    let win_low = win.to_ascii_lowercase();
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {win}?"),
                        format!(
                            "{} ORDER BY start DESC LIMIT 1",
                            select_where("*", "events", &format!("during({})", sq(&win_low)))
                        ),
                    )
                }
                _ => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "what is my earliest open task this week?",
                            "which task is due first this week?",
                        ],
                        &[
                            "what is the next reminder due this week?",
                            "when is my earliest deadline this week?",
                        ],
                        &[
                            "what open task comes first this week?",
                            "show my first due task this week",
                        ],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        format!(
                            "{} ORDER BY due ASC LIMIT 1",
                            select_where("*", "tasks", "status = 'open' AND during('this week')")
                        ),
                    )
                }
            },
            5 => match step % 3 {
                0 => {
                    let role = split_phrase(
                        pool,
                        &["landlord", "accountant", "doctor"],
                        &["dentist", "yoga teacher", "architect"],
                        &["mechanic", "trainer", "lawyer"],
                        step / 3,
                    );
                    let ask = split_phrase(
                        pool,
                        &["who is my", "find my"],
                        &["look up my", "do I have a"],
                        &["show contact for my", "tell me who is my"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {role}?"),
                        select_where("*", "people", &format!("about({})", sq(role))),
                    )
                }
                1 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "which friends should I reconnect with?",
                            "who haven't I spoken to lately?",
                        ],
                        &[
                            "which contacts are due for a catch-up?",
                            "who am I overdue to message?",
                        ],
                        &[
                            "which people should I get back in touch with?",
                            "who needs a check-in call?",
                        ],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        select_where("*", "people", "reconnect = true"),
                    )
                }
                _ => {
                    let place = pick(pool.places, step);
                    let ask = split_phrase(
                        pool,
                        &["who did I meet in", "which contact lives in"],
                        &["do I know anyone in", "show contacts associated with"],
                        &["who is from", "find people in"],
                        step / 3,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {place}?"),
                        select_where("*", "people", &format!("about({})", sq(place))),
                    )
                }
            },
            6 => match step % 3 {
                0 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "what share of spending went to",
                            "what percentage of spending was",
                        ],
                        &[
                            "what percent of my expenses went to",
                            "what share of total spending went to",
                        ],
                        &[
                            "what percent of spending went to",
                            "what proportion of spend was",
                        ],
                        step,
                    );
                    eval_with_sample(
                        format!("{ask} {cat} in {m_disp}?"),
                        &[
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!(
                                    "flow = 'spending' AND about({}) AND during({})",
                                    sq(cat),
                                    sq(m_canon)
                                ),
                            ),
                            select_where(
                                "sum(amount)",
                                "transactions",
                                &format!("flow = 'spending' AND during({})", sq(m_canon)),
                            ),
                        ],
                        "($1 / $2) in %",
                    )
                }
                1 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "what is my average daily spend in",
                            "what was my average spend per day in",
                        ],
                        &[
                            "what is my daily average spending during",
                            "how much per day did I spend in",
                        ],
                        &[
                            "what was my mean daily spending for",
                            "what were my average daily expenses in",
                        ],
                        step,
                    );
                    eval_with_sample(
                        format!("{ask} {m_disp}?"),
                        &[select_where(
                            "sum(amount)",
                            "transactions",
                            &format!("flow = 'spending' AND during({})", sq(m_canon)),
                        )],
                        &format!("$1 / days({})", sq(m_canon)),
                    )
                }
                _ => {
                    let ask = split_phrase(
                        pool,
                        &["how much did I spend at", "how much did I pay to"],
                        &["what were my purchases from", "what were my expenses at"],
                        &["what did I spend with", "how much was my spending at"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ask} {merch} during {m_disp}?"),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(merch),
                                sq(m_canon)
                            ),
                        ),
                    )
                }
            },
            7 => match step % 3 {
                0 => {
                    const PAIRS: &[(&str, &str, &str, &str)] = &[
                        ("Dec 25", "Jan 10", "december 25", "january 10"),
                        ("December 25", "January 10", "december 25", "january 10"),
                        ("Dec 20", "Jan 5", "december 20", "january 5"),
                        ("Nov 25", "Jan 10", "november 25", "january 10"),
                    ];
                    let (a_disp, b_disp, a_canon, b_canon) = PAIRS[(step / 3) % PAIRS.len()];
                    let tmpl = split_phrase(
                        pool,
                        &[
                            "how many days between {a} and {b}?",
                            "how many days from {a} to {b}?",
                        ],
                        &[
                            "how many days from {a} until {b}?",
                            "what is the span between {a} and {b} in days?",
                        ],
                        &[
                            "count the days between {a} and {b}",
                            "how many days separate {a} and {b}?",
                        ],
                        step,
                    );
                    let ask = tmpl.replace("{a}", a_disp).replace("{b}", b_disp);
                    RawSample::simple(
                        Slice::S1,
                        ask,
                        eval_expr(&format!("date({}) - date({})", sq(b_canon), sq(a_canon))),
                    )
                }
                1 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "how many weeks until Valentine's Day?",
                            "how many weeks till Valentine's Day?",
                        ],
                        &[
                            "how many weeks left until Valentine's Day?",
                            "how many weeks to Valentine's Day?",
                        ],
                        &[
                            "count the weeks until Valentine's Day",
                            "how many weeks away is Valentine's Day?",
                        ],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        eval_expr("(date('valentines day') - today()) in weeks"),
                    )
                }
                _ => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "how many days from Christmas to New Year?",
                            "how many days between Christmas and New Year?",
                        ],
                        &[
                            "how many days from Christmas until New Year?",
                            "what is the span from Christmas to New Year in days?",
                        ],
                        &[
                            "count the days from Christmas to New Year",
                            "how many days till New Year from Christmas?",
                        ],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        eval_expr("date('new year') - date('christmas')"),
                    )
                }
            },
            8 => {
                let d_num = ((step * 7 + i) % 20 + 5) as u8;
                let ask = split_phrase(
                    pool,
                    &["remind me to", "set a reminder to"],
                    &["add a task to", "create a reminder to"],
                    &["make a reminder to", "schedule a reminder to"],
                    step,
                );
                RawSample::simple(
                    Slice::S1,
                    format!("{ask} {task} on {m_disp} {d_num}"),
                    format!(
                        "do(task.add(title={}, due=at({})))",
                        sq(&cap_first(task)),
                        sq(&format!("{m_canon} {d_num}"))
                    ),
                )
            }
            _ => {
                let hrs = [1, 2, 3, 4, 5][step % 5];
                let time_24 = format!("{:02}:00", hrs + 12);
                match step % 2 {
                    0 => RawSample::simple(
                        Slice::S1,
                        format!("Move {event} to {hrs}pm"),
                        format!(
                            "do(event.edit(id=ref({}), starts=at({})))",
                            sq(event),
                            sq(&format!("today {time_24}"))
                        ),
                    ),
                    _ => {
                        let first = person.split_whitespace().next().unwrap_or(person);
                        RawSample::simple(
                            Slice::S1,
                            format!("What is {first}'s email address?"),
                            select_where("*", "people", &format!("ref({})", sq(first))),
                        )
                    }
                }
            }
        };
        out.push(ex);
    }
}

fn build_v21_clarify_and_contrastives(pool: &SplitPool, count: usize, out: &mut Vec<RawSample>) {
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
    const AMOUNTS: &[&str] = &["120", "150", "240", "350", "480", "640", "850", "1200"];
    const STEPS: &[u32] = &[6200, 7450, 8500, 9100, 10400, 11250];

    for i in 0..count {
        let step = i / 12;
        let person = pick(pool.people_a, step + 1);
        let person2 = pick(pool.people_a, step + 2);
        let task = pick(pool.tasks, step + 3);
        let note = pick(pool.notes, step + 5);
        let cat = pick(pool.categories, step + 7);
        let merch = pick(pool.merchants, step + 11);
        let merch2 = pick(pool.merchants, step + 12);
        let city = pick(pool.places, step + 13);
        let (m_disp, m_canon) = MONTHS[(step * 5 + i) % MONTHS.len()];
        let amount = AMOUNTS[step % AMOUNTS.len()];
        let steps = STEPS[step % STEPS.len()];

        let ex = match i % 12 {
            0 => {
                let ask = match step % 7 {
                    0 => split_phrase(
                        pool,
                        &["delete it", "trash it right now"],
                        &["remove that item", "send it to trash"],
                        &["erase that one", "get rid of it"],
                        step,
                    )
                    .to_owned(),
                    1 => split_phrase(
                        pool,
                        &["move that to tomorrow", "push it to tomorrow"],
                        &["reschedule that for tomorrow", "shift it to tomorrow"],
                        &["bump that to tomorrow", "slide it to tomorrow"],
                        step,
                    )
                    .to_owned(),
                    2 => split_phrase(
                        pool,
                        &["mark it done", "check that off"],
                        &["finish it", "tick that off"],
                        &["complete it now", "mark that finished"],
                        step,
                    )
                    .to_owned(),
                    3 => {
                        let ph = split_phrase(
                            pool,
                            &["rename it to", "change its title to"],
                            &["retitle that to", "call that one"],
                            &["rename that entry to", "set its name to"],
                            step,
                        );
                        format!("{ph} {note}")
                    }
                    4 => {
                        let ph = split_phrase(
                            pool,
                            &["add", "append"],
                            &["put", "attach"],
                            &["tack", "insert"],
                            step,
                        );
                        let tail = split_phrase(pool, &["to it"], &["onto that"], &["on it"], step);
                        format!("{ph} {amount} {tail}")
                    }
                    5 => split_phrase(
                        pool,
                        &["archive that", "archive it"],
                        &["stow that away", "file it in archive"],
                        &["put that in archive", "move it to archive"],
                        step,
                    )
                    .to_owned(),
                    _ => split_phrase(
                        pool,
                        &["show the rest of it", "open the rest of that"],
                        &["display the remaining part", "give me the rest of it"],
                        &["continue showing that", "let me see the rest of that"],
                        step,
                    )
                    .to_owned(),
                };
                RawSample::simple(Slice::S2, ask, "CLARIFY()".to_owned())
            }
            1 => match step % 3 {
                0 => {
                    let (ask, target) = if step % 6 == 0 {
                        (
                            split_phrase(
                                pool,
                                &["delete it", "trash this one"],
                                &["remove it now", "drop that one"],
                                &["send that to trash", "clear this item"],
                                step,
                            ),
                            "do(entity.trash(id=ref(it)))",
                        )
                    } else {
                        (
                            split_phrase(
                                pool,
                                &["mark it done", "complete this one"],
                                &["tick it off", "finish this item"],
                                &["check it complete", "done with this one"],
                                step,
                            ),
                            "do(task.complete(id=ref(it)))",
                        )
                    };
                    let mut sample =
                        RawSample::simple(Slice::S4, ask.to_owned(), target.to_owned());
                    sample.focus = Some(("task".to_owned(), cap_first(task)));
                    sample
                }
                1 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "which open reminders are important?",
                            "show urgent open tasks",
                        ],
                        &[
                            "list important unfinished reminders",
                            "which pending tasks are urgent?",
                        ],
                        &[
                            "find urgent tasks still open",
                            "which open tasks have high priority?",
                        ],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        select_where("*", "tasks", "status = 'open' AND priority = 1"),
                    )
                }
                _ => {
                    let ask = split_phrase(
                        pool,
                        &["what's my highest priority task?", "important reminders"],
                        &["show my top priority reminder", "critical reminders"],
                        &["which reminder is top priority?", "urgent reminders"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        select_where("*", "tasks", "status = 'open' AND priority = 1"),
                    )
                }
            },
            2 => {
                let ask = match step % 8 {
                    0 => split_phrase(
                        pool,
                        &["delete my reminder", "trash the reminder"],
                        &["remove a reminder", "drop my task"],
                        &["erase the reminder", "delete one reminder"],
                        step,
                    ),
                    1 => split_phrase(
                        pool,
                        &["cancel my meeting", "cancel the event"],
                        &["call off a meeting", "cancel an appointment"],
                        &["drop the calendar event", "remove my meeting"],
                        step,
                    ),
                    2 => split_phrase(
                        pool,
                        &["rename the note", "change the note title"],
                        &["retitle my note", "update a note name"],
                        &["rename one of my notes", "edit the note heading"],
                        step,
                    ),
                    3 => split_phrase(
                        pool,
                        &["log a transaction", "add an expense"],
                        &["record a purchase", "enter a spend"],
                        &["create a money entry", "log a payment"],
                        step,
                    ),
                    4 => split_phrase(
                        pool,
                        &["set a reminder", "add a task"],
                        &["create a reminder", "make a to-do"],
                        &["schedule a task", "remind me later"],
                        step,
                    ),
                    5 => split_phrase(
                        pool,
                        &["schedule a meeting", "book an event"],
                        &["add a calendar event", "set up a meeting"],
                        &["create an appointment", "put something on my calendar"],
                        step,
                    ),
                    6 => split_phrase(
                        pool,
                        &["update the phone number", "change the email address"],
                        &["edit the contact number", "replace the phone number"],
                        &["modify someone's number", "update contact info"],
                        step,
                    ),
                    _ => split_phrase(
                        pool,
                        &["log a workout", "record exercise"],
                        &["save my workout", "enter a fitness session"],
                        &["add a training session", "track a workout"],
                        step,
                    ),
                };
                RawSample::simple(Slice::S2, ask.to_owned(), "CLARIFY()".to_owned())
            }
            3 => match step % 3 {
                0 => {
                    if step % 2 == 0 {
                        let ph = split_phrase(
                            pool,
                            &["log", "record"],
                            &["enter", "save"],
                            &["track", "note down"],
                            step,
                        );
                        let tail = split_phrase(
                            pool,
                            &["for a ride via", "for a cab to"],
                            &["for transit from", "for a fare with"],
                            &["for a trip with", "for a pickup from"],
                            step,
                        );
                        RawSample::simple(
                            Slice::S1,
                            format!("{ph} {amount} {tail} {merch}"),
                            format!(
                                "do(transaction.add(title={}, amount={amount}))",
                                sq(&format!("{merch} ride"))
                            ),
                        )
                    } else {
                        let ph = split_phrase(
                            pool,
                            &["log", "add"],
                            &["put down", "record"],
                            &["jot down", "enter"],
                            step,
                        );
                        RawSample::simple(
                            Slice::S1,
                            format!("{ph} {amount} for {cat}"),
                            format!(
                                "do(transaction.add(title={}, amount={amount}))",
                                sq(&cap_first(cat))
                            ),
                        )
                    }
                }
                1 => {
                    if step % 2 == 0 {
                        let ph = split_phrase(
                            pool,
                            &["paid", "spent"],
                            &["put", "shelled out"],
                            &["charged", "dropped"],
                            step,
                        );
                        RawSample::simple(
                            Slice::S1,
                            format!("{ph} {amount} for {merch}"),
                            format!("do(transaction.add(title={}, amount={amount}))", sq(merch)),
                        )
                    } else {
                        let ph = split_phrase(
                            pool,
                            &["spent", "paid"],
                            &["used", "blew"],
                            &["put down", "dropped"],
                            step,
                        );
                        RawSample::simple(
                            Slice::S1,
                            format!("{ph} {amount} on {cat}"),
                            format!(
                                "do(transaction.add(title={}, amount={amount}))",
                                sq(&cap_first(cat))
                            ),
                        )
                    }
                }
                _ => {
                    let ph = split_phrase(
                        pool,
                        &["log", "record"],
                        &["save", "enter"],
                        &["track", "add"],
                        step,
                    );
                    let tail = split_phrase(
                        pool,
                        &["steps today", "steps for today"],
                        &["daily steps today", "walking steps today"],
                        &["total steps today", "steps walked today"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {steps} {tail}"),
                        format!(
                            "do(measurement.log(value={steps}, metric='steps', day=at('today')))"
                        ),
                    )
                }
            },
            4 => match step % 4 {
                0 => {
                    let ph = split_phrase(
                        pool,
                        &["biggest purchase in", "largest expense in"],
                        &["highest spend in", "top purchase during"],
                        &["costliest buy in", "priciest item in"],
                        step,
                    );
                    let ex_word = split_phrase(
                        pool,
                        &["apart from", "excluding"],
                        &["other than", "skipping"],
                        &["without counting", "except for"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S2,
                        format!("{ph} {m_disp} {ex_word} {cat}"),
                        "CLARIFY()".to_owned(),
                    )
                }
                1 => {
                    let ph = split_phrase(
                        pool,
                        &["all spending except", "everything I spent other than"],
                        &["my expenses excluding", "all charges apart from"],
                        &["total spend leaving out", "purchases minus"],
                        step,
                    );
                    let tail = split_phrase(
                        pool,
                        &["in", "during"],
                        &["for", "across"],
                        &["throughout", "inside"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S2,
                        format!("{ph} {merch} {tail} {m_disp}"),
                        "CLARIFY()".to_owned(),
                    )
                }
                2 => {
                    let ask = match step % 3 {
                        0 => {
                            let ph = split_phrase(
                                pool,
                                &["events that aren't with", "meetings not involving"],
                                &["calendar items excluding", "appointments without"],
                                &["events leaving out", "meetings other than"],
                                step,
                            );
                            format!("{ph} {person}")
                        }
                        1 => split_phrase(
                            pool,
                            &["notes without a tag", "untagged notes"],
                            &["notes missing tags", "notes that have no tag"],
                            &["notes with zero tags", "notes lacking any tag"],
                            step,
                        )
                        .to_owned(),
                        _ => split_phrase(
                            pool,
                            &["reminders without a due date", "tasks with no due date"],
                            &["reminders missing deadlines", "undated open reminders"],
                            &["tasks lacking a due date", "reminders without deadlines"],
                            step,
                        )
                        .to_owned(),
                    };
                    RawSample::simple(Slice::S2, ask, "CLARIFY()".to_owned())
                }
                _ => {
                    let ph = split_phrase(
                        pool,
                        &["spending before", "transactions after"],
                        &["expenses prior to", "purchases following"],
                        &["what I spent ahead of", "charges past"],
                        step,
                    );
                    RawSample::simple(Slice::S2, format!("{ph} {m_disp}"), "CLARIFY()".to_owned())
                }
            },
            5 => match step % 3 {
                0 => {
                    let use_cat = step % 2 == 0;
                    let term = if use_cat { cat } else { merch };
                    let noun = split_phrase(
                        pool,
                        &["costs in", "expenses in"],
                        &["charges in", "spending during"],
                        &["bills for", "outgoings in"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{} {noun} {m_disp}", cap_first(term)),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(term),
                                sq(m_canon)
                            ),
                        ),
                    )
                }
                1 => {
                    let ph = split_phrase(
                        pool,
                        &["biggest purchase in", "largest expense in"],
                        &["highest transaction in", "most expensive buy in"],
                        &["top spend during", "costliest purchase in"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {m_disp}"),
                        format!(
                            "{} ORDER BY amount DESC LIMIT 1",
                            select_where(
                                "*",
                                "transactions",
                                &format!("flow = 'spending' AND during({})", sq(m_canon))
                            )
                        ),
                    )
                }
                _ => {
                    let ph = split_phrase(
                        pool,
                        &["how much did I spend on", "total spent on"],
                        &["what was my spend for", "sum of spending at"],
                        &["how much went toward", "spending total for"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {merch} in {m_disp}?"),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(merch),
                                sq(m_canon)
                            ),
                        ),
                    )
                }
            },
            6 => {
                let ask = match step % 8 {
                    0 => format!(
                        "{} {person}",
                        split_phrase(
                            pool,
                            &["check", "look into"],
                            &["pull up stuff for", "review"],
                            &["see about", "inspect"],
                            step
                        )
                    ),
                    1 => split_phrase(
                        pool,
                        &["anything important?", "anything I should know?"],
                        &["anything urgent going on?", "what matters right now?"],
                        &["anything critical today?", "any big updates?"],
                        step,
                    )
                    .to_owned(),
                    2 => split_phrase(
                        pool,
                        &["how am I doing?", "give me a quick check-in"],
                        &["how are things looking?", "what is my status overall?"],
                        &["how's everything going?", "status check please"],
                        step,
                    )
                    .to_owned(),
                    3 => split_phrase(
                        pool,
                        &["show me the usual", "same as always"],
                        &["bring up my normal view", "give me the regular stuff"],
                        &["pull the standard one", "show the usual items"],
                        step,
                    )
                    .to_owned(),
                    4 => split_phrase(
                        pool,
                        &["fix my schedule", "sort out my day"],
                        &["reorganize my calendar", "clean up my schedule"],
                        &["untangle my timetable", "tidy up my calendar"],
                        step,
                    )
                    .to_owned(),
                    5 => split_phrase(
                        pool,
                        &["clean up my vault", "organize everything"],
                        &["tidy up my records", "declutter my app"],
                        &["straighten out my data", "sort my vault items"],
                        step,
                    )
                    .to_owned(),
                    6 => format!(
                        "{} {merch}",
                        split_phrase(
                            pool,
                            &["check on", "look at"],
                            &["review", "handle"],
                            &["sort out", "deal with"],
                            step
                        )
                    ),
                    _ => split_phrase(
                        pool,
                        &["what's the status?", "any progress?"],
                        &["how's that coming along?", "where do we stand?"],
                        &["update me on it", "what's happening with that?"],
                        step,
                    )
                    .to_owned(),
                };
                RawSample::simple(Slice::S2, ask, "CLARIFY()".to_owned())
            }
            7 => match step % 2 {
                0 => {
                    let ph = split_phrase(
                        pool,
                        &["how many times did I eat at", "how many times did I visit"],
                        &["how often did I go to", "count my visits to"],
                        &["number of times I visited", "how many trips to"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {merch} this year?"),
                        select_where(
                            "count(*)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during('this year')",
                                sq(merch)
                            ),
                        ),
                    )
                }
                _ => {
                    let ph = split_phrase(
                        pool,
                        &["how many purchases at", "count transactions at"],
                        &["how often did I buy from", "number of charges at"],
                        &["how many orders from", "count my buys at"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {merch} in {m_disp}?"),
                        select_where(
                            "count(*)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND about({}) AND during({})",
                                sq(merch),
                                sq(m_canon)
                            ),
                        ),
                    )
                }
            },
            8 => {
                let ask = match step % 7 {
                    0 => split_phrase(
                        pool,
                        &["export my transactions to CSV", "download spending as CSV"],
                        &["save my ledger as spreadsheet", "export money to Excel"],
                        &[
                            "dump transactions into CSV",
                            "export expenses as spreadsheet",
                        ],
                        step,
                    )
                    .to_owned(),
                    1 => split_phrase(
                        pool,
                        &["sync with Google Calendar", "connect my Outlook calendar"],
                        &["link Apple Calendar", "integrate external calendar"],
                        &["mirror events to Google", "import from Outlook"],
                        step,
                    )
                    .to_owned(),
                    2 => {
                        let ph = split_phrase(
                            pool,
                            &["share", "send a copy of"],
                            &["collaborate on", "grant access to"],
                            &["publish", "forward"],
                            step,
                        );
                        format!("{ph} {note} with {person}")
                    }
                    3 => {
                        let ph = split_phrase(
                            pool,
                            &["set up auto-pay for", "enable autopay on"],
                            &["automate billing for", "turn on recurring payment for"],
                            &["schedule bank autopay for", "auto-debit"],
                            step,
                        );
                        format!("{ph} {merch}")
                    }
                    4 => {
                        let ph = split_phrase(
                            pool,
                            &["merge", "combine contacts"],
                            &["deduplicate", "join records for"],
                            &["fuse", "collapse entries for"],
                            step,
                        );
                        format!("{ph} {person} and {person2}")
                    }
                    5 => {
                        let ph = split_phrase(
                            pool,
                            &["book a flight to", "reserve airfare to"],
                            &["buy plane tickets to", "book hotel in"],
                            &["purchase a trip to", "arrange travel tickets to"],
                            step,
                        );
                        format!("{ph} {city}")
                    }
                    _ => {
                        let ph = split_phrase(
                            pool,
                            &["pay my", "transfer money to"],
                            &["settle my", "wire payment to"],
                            &["submit payment for my", "send cash to"],
                            step,
                        );
                        let tail = split_phrase(pool, &["bill"], &["invoice"], &["account"], step);
                        format!("{ph} {merch} {tail}")
                    }
                };
                RawSample::simple(Slice::S2, ask, "CLARIFY()".to_owned())
            }
            9 => match step % 2 {
                0 => {
                    let ask = if step % 4 == 0 {
                        let ph = split_phrase(
                            pool,
                            &["what's my", "how much is my"],
                            &["what does my", "show my monthly"],
                            &["tell me my", "price of my"],
                            step,
                        );
                        let tail = split_phrase(
                            pool,
                            &[
                                "subscription costing each month?",
                                "subscription per month?",
                            ],
                            &["monthly plan charge?", "plan cost monthly?"],
                            &["recurring fee every month?", "subscription rate?"],
                            step,
                        );
                        format!("{ph} {merch} {tail}")
                    } else {
                        let ph = split_phrase(
                            pool,
                            &["how much is my monthly", "latest monthly charge for"],
                            &["what's the monthly bill for", "recent bill amount for"],
                            &["cost per month for", "recurring cost of"],
                            step,
                        );
                        format!("{ph} {merch}?")
                    };
                    RawSample::simple(
                        Slice::S1,
                        ask,
                        format!(
                            "{} ORDER BY posted DESC LIMIT 1",
                            select_where(
                                "*",
                                "transactions",
                                &format!("flow = 'spending' AND about({})", sq(merch))
                            )
                        ),
                    )
                }
                _ => {
                    let ph = split_phrase(
                        pool,
                        &["what did I spend on", "total spent at"],
                        &["combined spending at", "sum of purchases at"],
                        &["how much went to", "spending across"],
                        step,
                    );
                    let conj = split_phrase(pool, &["and"], &["or"], &["plus"], step);
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {merch} {conj} {merch2} in {m_disp}?"),
                        select_where(
                            "sum(amount)",
                            "transactions",
                            &format!(
                                "flow = 'spending' AND (about({}) OR about({})) AND during({})",
                                sq(merch),
                                sq(merch2),
                                sq(m_canon)
                            ),
                        ),
                    )
                }
            },
            10 => {
                let ask = match step % 6 {
                    0 => split_phrase(
                        pool,
                        &["calculate the percentage", "compute the percent"],
                        &["find the percentage share", "work out the percent"],
                        &["give me the ratio in percent", "calculate percent change"],
                        step,
                    ),
                    1 => split_phrase(
                        pool,
                        &["convert to miles", "change it to kilometers"],
                        &["convert that into pounds", "switch units to meters"],
                        &["express it in celsius", "turn that into hours"],
                        step,
                    ),
                    2 => split_phrase(
                        pool,
                        &["how many days until then?", "how far away is that date?"],
                        &["days left until that day?", "time remaining until then?"],
                        &["how many weeks till then?", "count days to that deadline"],
                        step,
                    ),
                    3 => split_phrase(
                        pool,
                        &["what's my blood pressure?", "show blood pressure readings"],
                        &["my latest BP reading?", "check blood pressure trend"],
                        &["average blood pressure this month", "systolic reading"],
                        step,
                    ),
                    4 => split_phrase(
                        pool,
                        &["what's my calorie intake?", "how many calories did I eat?"],
                        &["daily calories consumed?", "show food calories logged"],
                        &["track my meal calories", "total dietary calories today"],
                        step,
                    ),
                    _ => split_phrase(
                        pool,
                        &["what's my BMI?", "calculate my body mass index"],
                        &["show my current BMI", "check body mass index"],
                        &["my BMI reading?", "what is my body fat percentage?"],
                        step,
                    ),
                };
                RawSample::simple(Slice::S2, ask.to_owned(), "CLARIFY()".to_owned())
            }
            _ => match step % 3 {
                0 => {
                    let ph = split_phrase(
                        pool,
                        &["when is my next meeting with", "next event involving"],
                        &["upcoming appointment with", "earliest meeting with"],
                        &["when do I next see", "soonest event with"],
                        step,
                    );
                    let conj = split_phrase(pool, &["or"], &["either"], &["/"], step);
                    RawSample::simple(
                        Slice::S1,
                        format!("{ph} {person} {conj} {person2}?"),
                        format!(
                            "{} ORDER BY start ASC LIMIT 1",
                            select_where(
                                "*",
                                "events",
                                &format!(
                                    "(about({}) OR about({})) AND start >= at('now')",
                                    sq(person),
                                    sq(person2)
                                )
                            )
                        ),
                    )
                }
                1 => {
                    let ask = split_phrase(
                        pool,
                        &[
                            "what's my average resting heart rate this week?",
                            "mean resting heart rate this week",
                        ],
                        &[
                            "average resting HR for this week",
                            "how is my resting pulse averaging this week?",
                        ],
                        &[
                            "resting heart rate average this week?",
                            "this week's average resting BPM",
                        ],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        select_where(
                            "avg(value)",
                            "daily_figures",
                            "metric = 'resting_hr_bpm' AND during('this week')",
                        ),
                    )
                }
                _ => {
                    let ask = split_phrase(
                        pool,
                        &["what's my latest weight?", "most recent weight reading"],
                        &["last recorded weight?", "newest weight entry"],
                        &["show my latest body weight", "latest logged weight?"],
                        step,
                    );
                    RawSample::simple(
                        Slice::S1,
                        ask.to_owned(),
                        format!(
                            "{} ORDER BY day DESC LIMIT 1",
                            select_where("*", "daily_figures", "metric = 'weight_kg'")
                        ),
                    )
                }
            },
        };
        out.push(ex);
    }
}
