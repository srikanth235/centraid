//! Centraid Assist deterministic offline dataset compiler.

pub mod corpus;
pub mod coverage;
pub mod gbnf;
mod package;
mod planner;
pub mod rng;
pub mod synth;
pub mod tokenizer;
pub mod typos;
pub mod vision;
pub mod weights;
pub mod world_data;
mod world_pools;
pub mod worlds;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;

use base64::Engine as _;
use centraid_assist::ast::{DoValue, SelectStmt, Statement};
use centraid_assist::manifest::CatalogManifest;
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::schema::AssistSchema;
use serde::{Deserialize, Serialize};

use crate::coverage::TrainingCoverage;
use crate::gbnf::gbnf_accepts;

pub use package::package_dataset;
pub use synth::{
    DatasetRecord, EvalCaseInput, EvalReadyRow, Split, build_dataset, build_dataset_scaled,
    build_single_split, eval_prep, generate_split, generate_split_scaled,
};
pub use weights::{
    BOILERPLATE_WEIGHT, DECISION_WEIGHT, PROMPT_WEIGHT, RenderedTokens, SLOT_WEIGHT,
    STRING_SPAN_WEIGHT, render_weighted_tokens, render_weighted_tokens_for, static_prefix_ids,
    tokenizer,
};

pub const DATAGEN_PROTOCOL_VERSION: u32 = 1;
pub const TRAIN_REPO_DIR: &str = "train-repo";
pub const HELDOUT_REPO_DIR: &str = "heldout-repo";
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone)]
pub struct BuildConfig {
    pub version: String,
    pub master_seed: u64,
    pub git_commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSummary {
    pub protocol_hash: String,
    pub catalog_hash: String,
    pub actions: usize,
    pub reads: usize,
    pub guides: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub total_records: usize,
    pub split_counts: BTreeMap<String, usize>,
    pub split_blake3: BTreeMap<String, String>,
    pub training: TrainingCoverage,
    pub overlap_count: usize,
    pub exclusion_keys: usize,
    pub forbidden_overlap_count: usize,
    pub locker_leak_count: usize,
    pub invalid_stmt_count: usize,
    pub gbnf_invalid_count: usize,
    pub conflict_count: usize,
    pub max_prompt_repeats: usize,
    pub field_gaps: Vec<String>,
    pub passed: bool,
    pub errors: Vec<String>,
}

#[must_use]
pub fn catalog_summary() -> CatalogSummary {
    let catalog = CatalogManifest::compiled();
    CatalogSummary {
        protocol_hash: catalog.protocol_hash,
        catalog_hash: catalog.catalog_hash,
        actions: catalog.actions.len(),
        reads: catalog.reads.len(),
        guides: catalog.guides.len(),
    }
}

fn check_split_files(repo_dir: &Path, payloads: &[&str]) -> Result<(), String> {
    let inspect = |error: std::io::Error| format!("inspect {}: {error}", repo_dir.display());
    if !repo_dir.symlink_metadata().map_err(inspect)?.is_dir() {
        return Err(format!("{} must be a split directory", repo_dir.display()));
    }
    for entry in fs::read_dir(repo_dir).map_err(inspect)? {
        let entry = entry.map_err(inspect)?;
        let name = entry.file_name();
        if !entry.file_type().map_err(inspect)?.is_file()
            || !payloads.iter().any(|&allowed| name == allowed)
        {
            return Err(format!(
                "isolation violation: unexpected entry {}",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

fn check_dataset_layout(input_dir: &Path) -> Result<(), String> {
    check_split_files(
        &input_dir.join(TRAIN_REPO_DIR),
        &["train.jsonl.zst", "val.jsonl.zst"],
    )?;
    check_split_files(&input_dir.join(HELDOUT_REPO_DIR), &["test.jsonl.zst"])
}

pub fn verify_dataset(
    input_dir: &Path,
    forbidden: &BTreeSet<String>,
) -> Result<VerifyReport, String> {
    verify_rows(input_dir, forbidden, |_, _| Ok(()))
}

fn verify_rows(
    input_dir: &Path,
    forbidden: &BTreeSet<String>,
    mut observe: impl FnMut(Split, &DatasetRecord) -> Result<(), String>,
) -> Result<VerifyReport, String> {
    check_dataset_layout(input_dir)?;
    let schema = AssistSchema::compiled();
    let exclusions = planner::Exclusions::new(forbidden);
    let mut training = TrainingCoverage::new(schema);
    let mut split_blake3 = BTreeMap::new();
    let mut forbidden_overlap_count = 0usize;
    let mut errors = BTreeSet::new();
    let mut split_counts = BTreeMap::new();
    let mut total_records = 0usize;
    let mut overlap_count = 0usize;
    let mut locker_leak_count = 0usize;
    let mut invalid_stmt_count = 0usize;
    let mut gbnf_invalid_count = 0usize;
    let mut seen_ids: BTreeMap<String, Split> = BTreeMap::new();
    let mut train_pairs: BTreeMap<String, usize> = BTreeMap::new();
    let mut split_texts: BTreeMap<Split, BTreeSet<String>> = BTreeMap::new();
    let mut no_ctx_targets: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut standalone_repeats: BTreeMap<String, usize> = BTreeMap::new();

    for split in [Split::Train, Split::Val, Split::Test] {
        let path = input_dir
            .join(split.repo_dir())
            .join(format!("{}.jsonl.zst", split.as_str()));
        let file = File::open(&path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let decoder = zstd::stream::read::Decoder::new(file)
            .map_err(|e| format!("zstd {}: {e}", path.display()))?;
        let mut count = 0usize;
        let texts = split_texts.entry(split).or_default();

        let mut digest = blake3::Hasher::new();
        let mut reader = BufReader::new(decoder);
        let mut line = Vec::new();
        loop {
            line.clear();
            let bytes = reader
                .read_until(b'\n', &mut line)
                .map_err(|e| format!("read {}: {e}", path.display()))?;
            if bytes == 0 {
                break;
            }
            digest.update(&line);
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let rec: DatasetRecord = serde_json::from_slice(&line)
                .map_err(|_| format!("malformed dataset row in {split:?}"))?;
            count += 1;
            total_records += 1;

            if rec.split != split {
                errors.insert(format!("record in incorrect split {split:?}"));
            }
            observe(split, &rec)?;
            if seen_ids.insert(rec.id, split).is_some() {
                overlap_count += 1;
                errors.insert(format!("duplicate id in or across splits at {split:?}"));
            }
            let norm = synth::normalize(&rec.user_text);
            if exclusions.contains(&norm) {
                forbidden_overlap_count += 1;
                errors.insert(format!("forbidden prompt overlap in {split:?}"));
            }
            if split == Split::Train
                && let Some(pair_id) = rec.pair.as_deref().filter(|p| !p.is_empty())
            {
                *train_pairs.entry(pair_id.to_owned()).or_default() += 1;
            }
            if split == Split::Train && is_context_free_prompt(&rec.prompt, rec.image_png.is_some())
            {
                let skel = structural_target_key(&rec.target_ir);
                *no_ctx_targets
                    .entry(norm.clone())
                    .or_default()
                    .entry(skel)
                    .or_default() += 1;
                if !matches!(rec.target_ir.as_str(), "MORE()" | "UNDO()" | "CANCEL()")
                    && rec.user_text.split_whitespace().count() >= 3
                {
                    *standalone_repeats.entry(norm.clone()).or_default() += 1;
                }
            }
            texts.insert(norm);

            match parse_statement(&rec.target_ir) {
                Ok(stmt) => {
                    if rec.slice != centraid_assist_eval::Slice::S11 {
                        if validate_statement(&stmt, schema).is_err() {
                            invalid_stmt_count += 1;
                            errors.insert(format!("schema validation error in {split:?}"));
                        } else if split == Split::Train {
                            training.record(&stmt);
                        }
                    }
                    if !gbnf_accepts(&rec.grammar, &rec.target_ir) {
                        gbnf_invalid_count += 1;
                        errors.insert(format!("GBNF rejected target in {split:?}"));
                    }
                    if targets_locker(&stmt) {
                        locker_leak_count += 1;
                        errors.insert(format!("Locker target leaked in {split:?}"));
                    }
                    if rec.image_png.is_none() && find_ungrounded_ref(&stmt, &rec.prompt).is_some()
                    {
                        invalid_stmt_count += 1;
                        errors.insert(format!("ungrounded reference in {split:?}"));
                    }
                }
                Err(_) => {
                    invalid_stmt_count += 1;
                    errors.insert(format!("parse error in {split:?}"));
                }
            }

            if let Some(png_b64) = &rec.image_png {
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(png_b64)
                    .ok();
                if decoded.as_deref().is_none_or(|b| !b.starts_with(PNG_MAGIC)) {
                    errors.insert(format!("invalid inline PNG in {split:?}"));
                }
            }
        }
        if count == 0 {
            errors.insert(format!("empty split {split:?}"));
        }
        split_counts.insert(split.as_str().to_owned(), count);
        split_blake3.insert(
            split.as_str().to_owned(),
            digest.finalize().to_hex().to_string(),
        );
    }

    if let (Some(tr), Some(va)) = (split_texts.get(&Split::Train), split_texts.get(&Split::Val)) {
        let n = tr.intersection(va).count();
        overlap_count += n;
        if n > 0 {
            errors.insert(format!("train-val prompt overlap: {n}"));
        }
    }
    if let (Some(tr), Some(te)) = (
        split_texts.get(&Split::Train),
        split_texts.get(&Split::Test),
    ) {
        let n = tr.intersection(te).count();
        overlap_count += n;
        if n > 0 {
            errors.insert(format!("train-test prompt overlap: {n}"));
        }
    }
    if let (Some(va), Some(te)) = (split_texts.get(&Split::Val), split_texts.get(&Split::Test)) {
        let n = va.intersection(te).count();
        overlap_count += n;
        if n > 0 {
            errors.insert(format!("val-test prompt overlap: {n}"));
        }
    }

    let mut conflict_count = 0usize;
    for targets in no_ctx_targets.values() {
        let total: usize = targets.values().sum();
        if total >= 3 && targets.len() > 1 {
            let top = targets.values().copied().max().unwrap_or(0);
            if top * 100 < total * 95 {
                conflict_count += 1;
            }
        }
    }
    if conflict_count > 0 {
        errors.insert(format!(
            "canonical target conflicts in train: {conflict_count}"
        ));
    }
    let max_prompt_repeats = standalone_repeats.values().copied().max().unwrap_or(0);
    if max_prompt_repeats > 12 {
        errors.insert(format!(
            "standalone train prompt repeated {max_prompt_repeats} times (> 12)"
        ));
    }
    let field_gaps = training.field_gaps();

    for (pair_id, count) in &train_pairs {
        if *count != 2 {
            errors.insert(format!("incomplete pair {pair_id} in train: count={count}"));
        }
    }
    for name in training.gaps() {
        errors.insert(format!("missing training targets for {name}"));
    }
    let passed = errors.is_empty()
        && forbidden_overlap_count == 0
        && overlap_count == 0
        && locker_leak_count == 0
        && invalid_stmt_count == 0
        && gbnf_invalid_count == 0
        && conflict_count == 0
        && max_prompt_repeats <= 12;

    Ok(VerifyReport {
        total_records,
        split_counts,
        split_blake3,
        training,
        overlap_count,
        exclusion_keys: forbidden.len(),
        forbidden_overlap_count,
        locker_leak_count,
        invalid_stmt_count,
        gbnf_invalid_count,
        conflict_count,
        max_prompt_repeats,
        field_gaps,
        passed,
        errors: errors.into_iter().collect(),
    })
}

fn is_context_free_prompt(prompt: &str, has_image: bool) -> bool {
    if has_image {
        return false;
    }
    let user_block = prompt.split("<|im_start|>user\n").nth(1).unwrap_or("");
    !user_block.contains("\nFOCUS: ")
        && !user_block.contains("\nPREV_ASK: ")
        && !user_block.contains("\nPREV: ")
        && !user_block.contains("\nRESULTS:\n")
        && !user_block.contains("\nRESULT_VAL: ")
        && !user_block.contains("\nPENDING: ")
        && !user_block.contains("\nUNDO: ")
        && !user_block.contains("\nMATCHES:\n")
        && !user_block.contains("\nOCR:\n")
        && !user_block.contains("\nEXTRA_ACTIONS:\n")
        && !user_block.starts_with("EXTRA_ACTIONS:\n")
}

fn structural_target_key(target: &str) -> String {
    let mut out = String::with_capacity(target.len());
    let mut chars = target.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' || ch == '"' {
            let quote = ch;
            out.push(quote);
            out.push('X');
            out.push(quote);
            while let Some(c) = chars.next() {
                if c == '\\' {
                    let _ = chars.next();
                } else if c == quote {
                    if quote == '\'' && chars.peek() == Some(&'\'') {
                        let _ = chars.next();
                    } else {
                        break;
                    }
                }
            }
        } else if ch == '@' && matches!(chars.peek(), Some('m' | 'r')) {
            let kind = chars.next().unwrap();
            out.push('@');
            out.push(kind);
            out.push('N');
            while matches!(chars.peek(), Some(c) if c.is_ascii_digit()) {
                let _ = chars.next();
            }
        } else if ch.is_ascii_digit() {
            out.push('N');
            while matches!(chars.peek(), Some(c) if c.is_ascii_digit() || *c == '.') {
                let _ = chars.next();
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn count_prompt_matches(prompt: &str) -> usize {
    let mut in_matches = false;
    let mut count = 0usize;
    for line in prompt.lines() {
        if line == "MATCHES:" {
            in_matches = true;
            continue;
        }
        if in_matches {
            if line.starts_with("@m") {
                count += 1;
            } else {
                break;
            }
        }
    }
    count
}

pub(crate) fn find_ungrounded_ref(stmt: &Statement, prompt: &str) -> Option<String> {
    use centraid_assist::ast::{BoolExpr, PredValue, RefTarget, TableSelect};

    let match_count = count_prompt_matches(prompt);
    let user_block = prompt
        .split("<|im_start|>user\n")
        .skip(1)
        .collect::<Vec<_>>()
        .join(" ");
    let folded_prompt = centraid_domain::fold_like_index(&user_block);
    let check_name = |name: &str| -> Option<String> {
        let folded_name = centraid_domain::fold_like_index(name);
        for tok in folded_name.split(|c: char| !c.is_alphanumeric()) {
            if tok.chars().count() >= 2 && !folded_prompt.contains(tok) {
                return Some(name.to_owned());
            }
        }
        None
    };
    let check_match = |n: u8| -> Option<String> {
        (n == 0 || usize::from(n) > match_count).then(|| format!("@m{n}"))
    };
    fn check_bool(
        expr: &BoolExpr,
        check: &dyn Fn(&str) -> Option<String>,
        check_m: &dyn Fn(u8) -> Option<String>,
    ) -> Option<String> {
        match expr {
            BoolExpr::Ref(RefTarget::Name(n)) | BoolExpr::About(n) => check(n),
            BoolExpr::AboutMatch(n) | BoolExpr::Ref(RefTarget::Match(n)) => check_m(*n),
            BoolExpr::AboutResult(n) | BoolExpr::Ref(RefTarget::Result(n)) => {
                (!((1..=5).contains(n))).then(|| format!("@r{n}"))
            }
            BoolExpr::Cmp {
                value: PredValue::Ref(RefTarget::Name(n)),
                ..
            } => check(n),
            BoolExpr::Cmp {
                value: PredValue::Ref(RefTarget::Match(n)),
                ..
            } => check_m(*n),
            BoolExpr::Cmp {
                value: PredValue::Ref(RefTarget::Result(n)),
                ..
            } => (!((1..=5).contains(n))).then(|| format!("@r{n}")),
            BoolExpr::Not(inner) => check_bool(inner, check, check_m),
            BoolExpr::And(l, r) | BoolExpr::Or(l, r) => {
                check_bool(l, check, check_m).or_else(|| check_bool(r, check, check_m))
            }
            _ => None,
        }
    }
    fn check_table(
        t: &TableSelect,
        check: &dyn Fn(&str) -> Option<String>,
        check_m: &dyn Fn(u8) -> Option<String>,
    ) -> Option<String> {
        t.filter
            .as_ref()
            .and_then(|f| check_bool(f, check, check_m))
    }
    match stmt {
        Statement::Select(SelectStmt::Table(t)) => check_table(t, &check_name, &check_match),
        Statement::Eval(prog) => prog
            .bindings
            .iter()
            .find_map(|t| check_table(t, &check_name, &check_match)),
        Statement::Do(steps) => steps.iter().find_map(|step| {
            step.args.iter().find_map(|(_, v)| match v {
                DoValue::Ref(RefTarget::Name(n)) => check_name(n),
                DoValue::Ref(RefTarget::Match(n)) => check_match(*n),
                DoValue::Ref(RefTarget::Result(n)) => {
                    (!((1..=5).contains(n))).then(|| format!("@r{n}"))
                }
                DoValue::SelectIds(subq) => check_table(subq, &check_name, &check_match),
                _ => None,
            })
        }),
        _ => None,
    }
}

fn targets_locker(stmt: &Statement) -> bool {
    match stmt {
        Statement::Select(SelectStmt::Table(t)) => t.table.contains("locker"),
        Statement::Eval(program) => program.bindings.iter().any(|t| t.table.contains("locker")),
        Statement::Do(steps) => steps.iter().any(|s| {
            s.op.contains("locker")
                || s.args.iter().any(
                    |(_, v)| matches!(v, DoValue::SelectIds(subq) if subq.table.contains("locker")),
                )
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn dataset_grammar_must_advance_and_match_whole_characters() {
        assert!(gbnf_accepts("root ::= \"München\" [α-ω]+", "Münchenβ"));
        for grammar in [
            "root ::= !",
            "root ::= root",
            "root ::= (\"x\"",
            "root ::= \"x",
        ] {
            assert!(!gbnf_accepts(grammar, "x"), "{grammar}");
        }
    }

    #[test]
    fn deterministic_byte_identical_rebuilds() {
        let schema = AssistSchema::compiled();
        let forbidden = BTreeSet::new();
        let a = generate_split_scaled(Split::Val, schema, 46, &forbidden, true).expect("val a");
        let b = generate_split_scaled(Split::Val, schema, 46, &forbidden, true).expect("val b");
        assert_eq!(a.len(), b.len());
        assert!(serde_json::to_vec(&a).expect("ser a") == serde_json::to_vec(&b).expect("ser b"));
    }

    #[test]
    fn exclusion_matches_exact_stems_and_jaccard_neighbors() {
        let prompts = BTreeSet::from(["find the pink postcards in my desk".to_owned()]);
        let exclusions = planner::Exclusions::new(&prompts);
        for text in [
            "find the pink postcards in my desk",
            "could you find the pink postcards in my desk?",
            "find pink postcards in my desk",
        ] {
            assert!(exclusions.contains(text));
        }
        assert!(!exclusions.contains("find green folders in the attic"));
    }

    #[test]
    fn clean_slate_dataset_builds_and_verifies_zero_overlap_and_valid_grammar() {
        let dir = tempdir().unwrap();
        let counts =
            build_dataset_scaled(dir.path(), 46, &BTreeSet::new(), true).expect("build dataset");
        assert!(counts["train"] > 50);
        assert!(counts["val"] > 50);
        assert!(counts["test"] > 50);

        let report = verify_dataset(dir.path(), &BTreeSet::new()).expect("verify dataset");
        assert!(report.passed, "verify errors: {:?}", report.errors);
        assert_eq!(report.overlap_count, 0);
        assert_eq!(report.locker_leak_count, 0);
        assert_eq!(report.invalid_stmt_count, 0);
        assert_eq!(report.gbnf_invalid_count, 0);
        assert_eq!(report.split_blake3.len(), 3);
        assert_eq!(report.training.actions.len(), catalog_summary().actions);
        assert_eq!(
            report.training.reads.len(),
            AssistSchema::compiled().tables.len()
        );
        assert!(report.training.reads["vault"].count > 0);
        assert_eq!(report.training.gaps().count(), 0);
        package::check_smoke_package(dir.path(), &report).expect("stage verified smoke data");
        for split in Split::ALL {
            let rows =
                generate_split_scaled(split, AssistSchema::compiled(), 68, &BTreeSet::new(), true)
                    .expect("generate split with a fresh training seed");
            let mut digest = blake3::Hasher::new();
            for row in rows {
                serde_json::to_writer(&mut digest, &row).expect("serialize split");
                digest.update(b"\n");
            }
            assert_eq!(
                report.split_blake3[split.as_str()] == digest.finalize().to_hex().as_str(),
                split != Split::Train,
                "only training may vary, checked {split:?}"
            );
        }
        let extra = dir.path().join(TRAIN_REPO_DIR).join("notes.txt");
        std::fs::write(&extra, "unlisted").expect("write unexpected file");
        assert!(
            verify_dataset(dir.path(), &BTreeSet::new())
                .expect_err("reject extra files")
                .contains("isolation violation")
        );
    }

    #[test]
    fn covers_all_curated_actions_and_views() {
        let schema = AssistSchema::compiled();
        let recs = generate_split_scaled(Split::Train, schema, 46, &BTreeSet::new(), true)
            .expect("smoke train");
        let mut actions = BTreeSet::new();
        let mut folded = BTreeSet::new();
        let mut flows = BTreeSet::new();
        let mut views = BTreeSet::new();
        for rec in &recs {
            let stmt = parse_statement(&rec.target_ir).expect("parse stmt");
            match stmt {
                Statement::Do(steps) => {
                    for s in steps {
                        for (name, value) in &s.args {
                            assert!(!name.ends_with("_minor"), "{}.{name}", s.op);
                            if let Some(field) = centraid_domain::chat::write_field(&s.op, name)
                                && field.unit == Some("major")
                            {
                                assert!(matches!(value, DoValue::Number(_)), "{}.{name}", s.op);
                            }
                        }
                        let has = |key| s.args.iter().any(|(name, _)| name == key);
                        match s.op.as_str() {
                            "txn.add" => {
                                let field = |key: &str| {
                                    s.args.iter().find(|(name, _)| name == key).map(|(_, v)| v)
                                };
                                assert!(
                                    matches!(field("amount"), Some(DoValue::Number(value)) if !value.starts_with('-'))
                                );
                                let Some(DoValue::Ident(flow)) = field("flow") else {
                                    panic!("txn.add must name a flow");
                                };
                                flows.insert(flow.clone());
                            }
                            "note.append" | "note.remove_item" | "note.toggle_item" => {
                                let items = s.args.iter().find(|(name, _)| name == "items");
                                assert!(
                                    matches!(items, Some((_, DoValue::StrList(entries))) if !entries.is_empty() && entries.iter().all(|i| !i.trim().is_empty())),
                                    "{}",
                                    s.op
                                );
                            }
                            "account.edit" if has("opening") => {
                                folded.insert("opening");
                            }
                            "account.edit" => {
                                folded.insert("account details");
                            }
                            "photo.edit" if has("place_id") => {
                                folded.insert("photo place");
                            }
                            "photo.edit" if has("taken_at") => {
                                folded.insert("photo date");
                            }
                            "budget.set" if has("amount") => {
                                folded.insert("budget amount");
                            }
                            "budget.set" if has("carry") => {
                                folded.insert("carry alone");
                            }
                            "measurement.add" if s.args.iter().any(|(name, value)| {
                                name == "metric" && matches!(value, DoValue::Ident(metric) if metric == "weight_kg")
                            }) => {
                                assert!(!has("day"));
                                folded.insert(if has("at") { "weight timed" } else { "weight undated" });
                            }
                            "measurement.add" => assert!(!has("at")),
                            _ => {}
                        }
                        actions.insert(s.op);
                    }
                }
                Statement::Select(SelectStmt::Table(t)) => {
                    views.insert(t.table);
                }
                Statement::Eval(prog) => {
                    for b in prog.bindings {
                        views.insert(b.table);
                    }
                }
                _ => {}
            }
        }
        let missing_actions: Vec<&str> = schema
            .actions
            .iter()
            .map(|a| a.op.as_str())
            .filter(|op| !actions.contains(*op))
            .collect();
        let missing_views: Vec<&str> = schema
            .tables
            .iter()
            .map(|t| t.name.as_str())
            .filter(|name| !views.contains(*name))
            .collect();
        assert!(
            missing_actions.is_empty(),
            "missing curated actions in smoke train: {missing_actions:?}"
        );
        assert_eq!(flows, BTreeSet::from(["in".to_owned(), "out".to_owned()]));
        assert_eq!(
            folded,
            BTreeSet::from([
                "opening",
                "account details",
                "photo place",
                "photo date",
                "budget amount",
                "carry alone",
                "weight timed",
                "weight undated"
            ]),
            "smoke train must retain each operation folded into an edit"
        );
        assert!(
            missing_views.is_empty(),
            "missing schema views in smoke train: {missing_views:?}"
        );
    }
}
