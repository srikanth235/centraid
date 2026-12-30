use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use centraid_assist::gbnf::compile_gbnf;
use centraid_assist::lex::LexedTurn;
use centraid_assist::manifest::ActionCard;
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::prompt::{PromptContext, render_dynamic_prompt, render_static_prefix};
use centraid_assist::schema::AssistSchema;
use centraid_assist_eval::Slice;
use serde::{Deserialize, Serialize};

use crate::gbnf::gbnf_accepts;
use crate::planner;
use crate::weights::RenderedTokens;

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

pub fn build_dataset(
    out_dir: &Path,
    seed: u64,
    forbidden_prompts: &BTreeSet<String>,
) -> Result<BTreeMap<String, usize>, String> {
    build_dataset_scaled(out_dir, seed, forbidden_prompts, false)
}

pub fn build_single_split(
    out_dir: &Path,
    split: Split,
    seed: u64,
    forbidden_prompts: &BTreeSet<String>,
) -> Result<usize, String> {
    let schema = AssistSchema::compiled();
    write_split_file(out_dir, split, schema, seed, forbidden_prompts, false)
}

fn check_forbidden(
    recs: &[DatasetRecord],
    forbidden_prompts: &BTreeSet<String>,
) -> Result<(), String> {
    for rec in recs {
        let norm = normalize(&rec.user_text);
        let stem = canonical_prompt_stem(&norm);
        if forbidden_prompts.contains(&norm)
            || (!stem.is_empty() && forbidden_prompts.contains(&stem))
        {
            return Err(format!(
                "overlap with forbidden benchmark prompt in {}: {:?}",
                rec.id, rec.user_text
            ));
        }
    }
    Ok(())
}

fn write_records_zst(out_path: &Path, recs: &[DatasetRecord]) -> Result<(), String> {
    let file = File::create(out_path).map_err(|e| e.to_string())?;
    let mut enc = zstd::stream::write::Encoder::new(file, 3).map_err(|e| e.to_string())?;
    for rec in recs {
        let line = serde_json::to_string(rec).map_err(|e| e.to_string())?;
        writeln!(enc, "{line}").map_err(|e| e.to_string())?;
    }
    enc.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn write_split_file(
    out_dir: &Path,
    split: Split,
    schema: &AssistSchema,
    seed: u64,
    forbidden_prompts: &BTreeSet<String>,
    smoke: bool,
) -> Result<usize, String> {
    let recs = generate_split_scaled(split, schema, seed, forbidden_prompts, smoke)?;
    check_forbidden(&recs, forbidden_prompts)?;
    let repo_dir = match split {
        Split::Train | Split::Val => out_dir.join("train-repo"),
        Split::Test => out_dir.join("heldout-repo"),
    };
    fs::create_dir_all(&repo_dir).map_err(|e| e.to_string())?;
    let out_path = repo_dir.join(format!("{}.jsonl.zst", split.as_str()));
    write_records_zst(&out_path, &recs)?;
    Ok(recs.len())
}

pub fn build_dataset_scaled(
    out_dir: &Path,
    seed: u64,
    forbidden_prompts: &BTreeSet<String>,
    smoke: bool,
) -> Result<BTreeMap<String, usize>, String> {
    let schema = AssistSchema::compiled();
    let mut split_counts = BTreeMap::new();

    for split in Split::ALL {
        let count = write_split_file(out_dir, split, schema, seed, forbidden_prompts, smoke)?;
        split_counts.insert(split.as_str().to_owned(), count);
    }

    let train_texts = read_norm_texts(&out_dir.join("train-repo/train.jsonl.zst"))?;
    let val_texts = read_norm_texts(&out_dir.join("train-repo/val.jsonl.zst"))?;
    let test_texts = read_norm_texts(&out_dir.join("heldout-repo/test.jsonl.zst"))?;
    let overlap_tv = val_texts.intersection(&train_texts).count();
    let overlap_tt = test_texts.intersection(&train_texts).count();
    let overlap_vt = val_texts.intersection(&test_texts).count();
    if overlap_tv > 0 || overlap_tt > 0 || overlap_vt > 0 {
        return Err(format!(
            "split overlap detected: train-val={overlap_tv}, train-test={overlap_tt}, val-test={overlap_vt}"
        ));
    }

    Ok(split_counts)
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
        let router_user_text = centraid_assist::prompt::canonicalize_router_input(&case.user_text);
        let dyn_prompt = render_dynamic_prompt(&PromptContext {
            today_line: &case.today_line,
            prev_stmt: case.prev_stmt.as_deref(),
            focus: case.focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
            pending: case.pending.as_deref(),
            undo: case.undo.as_deref(),
            extra_actions: &case.extra_actions,
            matches: &case.matches,
            ocr_lines: &case.ocr_lines,
            user_text: &router_user_text,
            image: case.image_png.is_some(),
            ..PromptContext::default()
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
    planner::generate_split(split, schema, master_seed, forbidden_prompts, smoke)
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

pub fn canonical_prompt_stem(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if matches!(
                c,
                '?' | '.'
                    | '!'
                    | ','
                    | ':'
                    | ';'
                    | '"'
                    | '\''
                    | '\u{2018}'
                    | '\u{2019}'
                    | '\u{201C}'
                    | '\u{201D}'
            ) {
                ' '
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    let mut cur = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    const OPENERS: &[&str] = &[
        "please ",
        "can you ",
        "could you ",
        "would you mind ",
        "would you ",
        "hey ",
        "hi ",
        "quick check ",
        "quick question ",
        "by the way ",
        "just checking ",
        "also ",
        "one thing ",
        "for me ",
        "go ahead and ",
        "help me ",
        "i want to ",
        "i d like to ",
        "id like to ",
        "let us ",
        "make sure to ",
        "need to ",
        "i need to ",
        "kindly ",
        "mind checking ",
        "mind if we ",
        "go on and ",
        "i gotta ",
        "time to ",
        "let me ",
        "can we ",
        "quickly help ",
    ];
    loop {
        let mut stripped = false;
        for op in OPENERS {
            if let Some(rest) = cur.strip_prefix(op) {
                cur = rest.trim_start().to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    cur
}
