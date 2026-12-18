//! Centraid Assist v0 deterministic offline dataset compiler.

pub mod gbnf;
mod pools;
pub mod rng;
pub mod synth;
pub mod templates;
pub mod tokenizer;
pub mod vault_check;
pub mod vision;
pub mod weights;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use centraid_assist::ir::{AstGuard, parse_ir};
use centraid_assist::manifest::{CATALOG_HASH, CatalogManifest, PROTOCOL_HASH};
use centraid_assist_eval::Slice;
use serde::{Deserialize, Serialize};

use crate::gbnf::gbnf_accepts;
use crate::vault_check::VaultSavepointValidator;

pub use synth::{DatasetRecord, Split, generate_split};
pub use weights::{
    DECISION_WEIGHT, PROMPT_WEIGHT, RenderedTokens, STRING_SPAN_WEIGHT, render_weighted_tokens,
};

pub const DATAGEN_PROTOCOL_VERSION: u32 = 0;
pub const TRAIN_REPO_DIR: &str = "train-repo";
pub const HELDOUT_REPO_DIR: &str = "heldout-repo";
const ZSTD_LEVEL: i32 = 3;
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone)]
pub struct BuildConfig {
    pub version: String,
    pub master_seed: u64,
    pub git_commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildManifest {
    pub repo: String,
    pub version: String,
    pub git_commit: String,
    pub protocol_hash: String,
    pub catalog_hash: String,
    pub master_seed: u64,
    pub split_counts: BTreeMap<String, usize>,
    pub slice_counts: BTreeMap<String, usize>,
    pub file_blake3: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildOutput {
    pub train: BuildManifest,
    pub heldout: BuildManifest,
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
    pub version: String,
    pub total_records: usize,
    pub split_counts: BTreeMap<String, usize>,
    pub overlap_count: usize,
    pub locker_leak_count: usize,
    pub invalid_ir_count: usize,
    pub gbnf_invalid_count: usize,
    pub savepoint_invalid_count: usize,
    pub blake3_ok: bool,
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

fn detect_git_commit() -> String {
    Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map_or_else(|| "unknown".to_owned(), |s| s.trim().to_owned())
}

fn normalize_utterance(text: &str) -> String {
    text.split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn write_zst_bytes(path: &Path, raw: &[u8]) -> Result<String, String> {
    let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut encoder = zstd::stream::write::Encoder::new(file, ZSTD_LEVEL)
        .map_err(|e| format!("init zstd encoder for {}: {e}", path.display()))?;
    encoder
        .write_all(raw)
        .map_err(|e| format!("compress {}: {e}", path.display()))?;
    encoder
        .finish()
        .map_err(|e| format!("finish zstd {}: {e}", path.display()))?;
    let compressed = fs::read(path).map_err(|e| format!("read back {}: {e}", path.display()))?;
    Ok(blake3::hash(&compressed).to_hex().to_string())
}

fn serialize_records(records: &[DatasetRecord]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for rec in records {
        serde_json::to_writer(&mut out, rec)
            .map_err(|e| format!("serialize record {}: {e}", rec.id))?;
        out.push(b'\n');
    }
    Ok(out)
}

fn serialize_inputs(records: &[DatasetRecord]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for rec in records {
        let input = centraid_assist_eval::PredictionInput {
            id: rec.id.clone(),
            prompt: rec.prompt.clone(),
            grammar: rec.grammar.clone(),
            image_png: rec.image_png.clone(),
        };
        serde_json::to_writer(&mut out, &input)
            .map_err(|e| format!("serialize input {}: {e}", rec.id))?;
        out.push(b'\n');
    }
    Ok(out)
}

fn write_repo(
    repo_dir: &Path,
    repo_name: &str,
    splits: &[Split],
    records_by_split: &BTreeMap<Split, Vec<DatasetRecord>>,
    config: &BuildConfig,
    git_commit: &str,
) -> Result<BuildManifest, String> {
    fs::create_dir_all(repo_dir)
        .map_err(|e| format!("create repo dir {}: {e}", repo_dir.display()))?;

    let mut split_counts = BTreeMap::new();
    let mut slice_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut file_blake3 = BTreeMap::new();

    for &split in splits {
        let records = records_by_split
            .get(&split)
            .ok_or_else(|| format!("missing generated split {}", split.as_str()))?;
        split_counts.insert(split.as_str().to_owned(), records.len());
        for rec in records {
            *slice_counts
                .entry(rec.slice.as_str().to_owned())
                .or_insert(0) += 1;
        }

        let data_name = format!("{}.jsonl.zst", split.as_str());
        let data_raw = serialize_records(records)?;
        let data_hash = write_zst_bytes(&repo_dir.join(&data_name), &data_raw)?;
        file_blake3.insert(data_name, data_hash);

        if matches!(split, Split::Val | Split::Test) {
            let inputs_name = format!("{}.inputs.jsonl.zst", split.as_str());
            let inputs_raw = serialize_inputs(records)?;
            let inputs_hash = write_zst_bytes(&repo_dir.join(&inputs_name), &inputs_raw)?;
            file_blake3.insert(inputs_name, inputs_hash);
        }
    }

    let manifest = BuildManifest {
        repo: repo_name.to_owned(),
        version: config.version.clone(),
        git_commit: git_commit.to_owned(),
        protocol_hash: PROTOCOL_HASH.to_owned(),
        catalog_hash: CATALOG_HASH.to_owned(),
        master_seed: config.master_seed,
        split_counts,
        slice_counts,
        file_blake3,
    };

    let manifest_path = repo_dir.join("manifest.json");
    let manifest_json =
        serde_json::to_string_pretty(&manifest).map_err(|e| format!("serialize manifest: {e}"))?;
    fs::write(&manifest_path, manifest_json)
        .map_err(|e| format!("write {}: {e}", manifest_path.display()))?;

    Ok(manifest)
}

/// Deterministically builds two isolated, ready-to-upload repo directories under `out_dir`:
/// - `train-repo/` (`manifest.json`, `train.jsonl.zst`, `val.jsonl.zst`, `val.inputs.jsonl.zst`)
/// - `heldout-repo/` (`manifest.json`, `test.jsonl.zst`, `test.inputs.jsonl.zst`)
///
/// # Errors
/// Returns an error on I/O failure or if any generated record fails IR validation.
pub fn build_dataset(out_dir: &Path, config: &BuildConfig) -> Result<BuildOutput, String> {
    build_dataset_scaled(out_dir, config, false)
}

/// Deterministically builds both repo directories; `smoke = true` keeps full action/read/slice
/// coverage at 1 example per op for fast debug unit tests.
///
/// # Errors
/// Returns an error on I/O failure or if any generated record fails IR validation.
pub fn build_dataset_scaled(
    out_dir: &Path,
    config: &BuildConfig,
    smoke: bool,
) -> Result<BuildOutput, String> {
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("create output dir {}: {e}", out_dir.display()))?;

    let catalog = CatalogManifest::compiled();
    let git_commit = config.git_commit.clone().unwrap_or_else(detect_git_commit);

    let mut records_by_split = BTreeMap::new();
    for split in Split::ALL {
        let records = synth::generate_split_scaled(split, &catalog, config.master_seed, smoke)?;
        records_by_split.insert(split, records);
    }

    let train = write_repo(
        &out_dir.join(TRAIN_REPO_DIR),
        "train",
        &[Split::Train, Split::Val],
        &records_by_split,
        config,
        &git_commit,
    )?;
    let heldout = write_repo(
        &out_dir.join(HELDOUT_REPO_DIR),
        "heldout",
        &[Split::Test],
        &records_by_split,
        config,
        &git_commit,
    )?;

    Ok(BuildOutput { train, heldout })
}

fn read_manifest(repo_dir: &Path, payloads: &[&str]) -> Result<BuildManifest, String> {
    let inspect = |error: std::io::Error| format!("inspect {}: {error}", repo_dir.display());
    if !repo_dir.symlink_metadata().map_err(inspect)?.is_dir() {
        return Err(format!("{} must be a split directory", repo_dir.display()));
    }
    for entry in fs::read_dir(repo_dir).map_err(inspect)? {
        let entry = entry.map_err(inspect)?;
        let name = entry.file_name();
        if !entry.file_type().map_err(inspect)?.is_file()
            || !(name == "manifest.json" || payloads.iter().any(|&allowed| name == allowed))
        {
            return Err(format!(
                "isolation violation: unexpected entry {}",
                entry.path().display()
            ));
        }
    }
    let path = repo_dir.join("manifest.json");
    let bytes = fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let manifest: BuildManifest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse {}: {error}", path.display()))?;
    if manifest.file_blake3.len() != payloads.len()
        || !payloads
            .iter()
            .all(|&file| manifest.file_blake3.contains_key(file))
    {
        return Err(format!(
            "{}: expected checksums for exactly {payloads:?}",
            path.display()
        ));
    }
    Ok(manifest)
}

/// Verifies a built dataset directory (`train-repo/` and `heldout-repo/`): both `manifest.json`
/// files, BLAKE3 checksums, repo isolation, split disjointness, zero Locker secrets, inline PNGs,
/// and 100% `parse_ir` + `AstGuard::check` + GBNF + SQLite `SAVEPOINT` validity.
///
/// # Errors
/// Returns an error if either `manifest.json` or split files cannot be read.
pub fn verify_dataset(dir: &Path) -> Result<VerifyReport, String> {
    let train_dir = dir.join(TRAIN_REPO_DIR);
    let heldout_dir = dir.join(HELDOUT_REPO_DIR);
    let train_manifest = read_manifest(
        &train_dir,
        &["train.jsonl.zst", "val.jsonl.zst", "val.inputs.jsonl.zst"],
    )?;
    let heldout_manifest =
        read_manifest(&heldout_dir, &["test.jsonl.zst", "test.inputs.jsonl.zst"])?;

    let catalog = CatalogManifest::compiled();
    let validator = VaultSavepointValidator::open(&catalog)?;

    let mut errors = Vec::new();
    let mut blake3_ok = true;
    let mut split_counts = BTreeMap::new();
    let mut total_records = 0usize;
    let mut invalid_ir_count = 0usize;
    let mut gbnf_invalid_count = 0usize;
    let mut savepoint_invalid_count = 0usize;
    let mut locker_leak_count = 0usize;

    if train_manifest.repo != "train" {
        errors.push(format!(
            "train-repo manifest.repo expected 'train', got {:?}",
            train_manifest.repo
        ));
    }
    if heldout_manifest.repo != "heldout" {
        errors.push(format!(
            "heldout-repo manifest.repo expected 'heldout', got {:?}",
            heldout_manifest.repo
        ));
    }
    if train_manifest.version != heldout_manifest.version
        || train_manifest.git_commit != heldout_manifest.git_commit
        || train_manifest.protocol_hash != heldout_manifest.protocol_hash
        || train_manifest.catalog_hash != heldout_manifest.catalog_hash
        || train_manifest.master_seed != heldout_manifest.master_seed
    {
        errors
            .push("train-repo and heldout-repo manifests disagree on lineage metadata".to_owned());
    }

    let mut seen_ids: BTreeMap<String, Split> = BTreeMap::new();
    let mut split_norm_keys: BTreeMap<Split, BTreeSet<String>> = BTreeMap::new();
    let mut overlap_count = 0usize;

    let split_specs: [(Split, &Path, &BuildManifest, bool); 3] = [
        (Split::Train, &train_dir, &train_manifest, false),
        (Split::Val, &train_dir, &train_manifest, true),
        (Split::Test, &heldout_dir, &heldout_manifest, true),
    ];

    for (split, repo_dir, manifest, has_inputs) in split_specs {
        if has_inputs {
            let inputs_name = format!("{}.inputs.jsonl.zst", split.as_str());
            let inputs_bytes = fs::read(repo_dir.join(&inputs_name))
                .map_err(|e| format!("read {inputs_name}: {e}"))?;
            let actual_inputs = blake3::hash(&inputs_bytes).to_hex().to_string();
            if manifest.file_blake3.get(&inputs_name) != Some(&actual_inputs) {
                blake3_ok = false;
                errors.push(format!("{inputs_name} checksum mismatch"));
            }
        }

        let file_name = format!("{}.jsonl.zst", split.as_str());
        let file_path = repo_dir.join(&file_name);
        let bytes =
            fs::read(&file_path).map_err(|e| format!("read {}: {e}", file_path.display()))?;
        let actual_hash = blake3::hash(&bytes).to_hex().to_string();
        match manifest.file_blake3.get(&file_name) {
            Some(expected) if expected == &actual_hash => {}
            Some(expected) => {
                blake3_ok = false;
                errors.push(format!(
                    "{file_name}: blake3 mismatch (expected {expected}, got {actual_hash})"
                ));
            }
            None => {
                blake3_ok = false;
                errors.push(format!("{file_name}: missing from manifest.file_blake3"));
            }
        }

        let file =
            File::open(&file_path).map_err(|e| format!("open {}: {e}", file_path.display()))?;
        let decoder = zstd::stream::read::Decoder::new(file)
            .map_err(|e| format!("init zstd decoder for {}: {e}", file_path.display()))?;
        let reader = BufReader::new(decoder);
        let mut count = 0usize;
        let norm_keys = split_norm_keys.entry(split).or_default();

        for (line_no, line) in reader.lines().enumerate() {
            let line = line.map_err(|e| format!("read {file_name} line {}: {e}", line_no + 1))?;
            if line.trim().is_empty() {
                continue;
            }
            let rec: DatasetRecord = serde_json::from_str(&line)
                .map_err(|e| format!("parse {file_name} line {}: {e}", line_no + 1))?;
            count += 1;
            total_records += 1;

            if let Some(prev_split) = seen_ids.insert(rec.id.clone(), split) {
                overlap_count += 1;
                errors.push(format!(
                    "duplicate id {} across {:?} and {:?}",
                    rec.id, prev_split, split
                ));
            }

            let norm_u = normalize_utterance(&rec.user_text);
            let intent_hash = blake3::hash(rec.target_ir.as_bytes()).to_hex().to_string();
            norm_keys.insert(norm_u.clone());
            norm_keys.insert(format!("{norm_u}::{intent_hash}"));

            match parse_ir(&rec.target_ir) {
                Ok(parsed) => {
                    if let Err(err) = AstGuard::check(&parsed.ir) {
                        invalid_ir_count += 1;
                        errors.push(format!("{}: AstGuard error: {err}", rec.id));
                    }
                    if !gbnf_accepts(&rec.grammar, &rec.target_ir) {
                        gbnf_invalid_count += 1;
                        errors.push(format!("{}: GBNF rejected target_ir", rec.id));
                    }
                    if !rec.schema_randomized
                        && rec.slice != Slice::S9
                        && rec.slice != Slice::S11
                        && let Err(err) = validator.validate_savepoint(&parsed.ir, &catalog)
                    {
                        savepoint_invalid_count += 1;
                        errors.push(format!("{}: SQLite savepoint error: {err}", rec.id));
                    }
                }
                Err(err) => {
                    invalid_ir_count += 1;
                    errors.push(format!("{}: parse_ir error: {err}", rec.id));
                }
            }

            if contains_locker_secret(&rec) {
                locker_leak_count += 1;
                errors.push(format!("{}: potential Locker secret leak detected", rec.id));
            }

            if let Some(png_b64) = &rec.image_png {
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(png_b64)
                    .ok();
                if decoded.as_deref().is_none_or(|b| !b.starts_with(PNG_MAGIC)) {
                    errors.push(format!("{}: invalid inline PNG", rec.id));
                }
            }
        }
        split_counts.insert(split.as_str().to_owned(), count);
    }

    let pairs = [
        (Split::Train, Split::Val),
        (Split::Train, Split::Test),
        (Split::Val, Split::Test),
    ];
    for (a, b) in pairs {
        if let (Some(ta), Some(tb)) = (split_norm_keys.get(&a), split_norm_keys.get(&b)) {
            for shared in ta.intersection(tb) {
                overlap_count += 1;
                errors.push(format!(
                    "utterance/intent overlap between {} and {}: {:?}",
                    a.as_str(),
                    b.as_str(),
                    shared
                ));
            }
        }
    }

    let passed = blake3_ok
        && overlap_count == 0
        && locker_leak_count == 0
        && invalid_ir_count == 0
        && gbnf_invalid_count == 0
        && savepoint_invalid_count == 0
        && errors.is_empty();

    Ok(VerifyReport {
        version: train_manifest.version,
        total_records,
        split_counts,
        overlap_count,
        locker_leak_count,
        invalid_ir_count,
        gbnf_invalid_count,
        savepoint_invalid_count,
        blake3_ok,
        passed,
        errors,
    })
}

fn contains_locker_secret(rec: &DatasetRecord) -> bool {
    let combined = format!("{}\n{}", rec.prompt, rec.target_ir).to_ascii_lowercase();
    for marker in [
        "lk1:",
        "otpauth://",
        "totp://",
        "locker_item",
        "do(locker",
        "find(locker",
        "act [locker",
        "query [locker",
    ] {
        if combined.contains(marker) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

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
        let catalog = CatalogManifest::compiled();

        let recs_a = synth::generate_split_scaled(Split::Val, &catalog, 42, true).expect("val a");
        let recs_b = synth::generate_split_scaled(Split::Val, &catalog, 42, true).expect("val b");
        assert_eq!(recs_a.len(), recs_b.len());
        assert_eq!(
            serde_json::to_vec(&recs_a).expect("ser a"),
            serde_json::to_vec(&recs_b).expect("ser b"),
            "Split::Val records must be byte-identical across rebuilds"
        );
    }

    #[test]
    fn verify_enforces_zero_overlap_zero_locker_leaks_and_all_slices_parse_cleanly() {
        let dir = tempdir().expect("tempdir");
        let cfg = BuildConfig {
            version: "v0.1-verify".to_owned(),
            master_seed: 7,
            git_commit: Some("deadbeef".to_owned()),
        };
        let output = build_dataset_scaled(dir.path(), &cfg, true).expect("build");

        for slice in Slice::ALL {
            let count = output
                .train
                .slice_counts
                .get(slice.as_str())
                .copied()
                .unwrap_or(0)
                + output
                    .heldout
                    .slice_counts
                    .get(slice.as_str())
                    .copied()
                    .unwrap_or(0);
            assert!(count > 0, "missing slice {}", slice.as_str());
        }

        assert!(!dir.path().join(TRAIN_REPO_DIR).join("images").exists());
        assert!(
            !dir.path()
                .join(TRAIN_REPO_DIR)
                .join("test.jsonl.zst")
                .exists()
        );
        assert!(
            !dir.path()
                .join(HELDOUT_REPO_DIR)
                .join("train.jsonl.zst")
                .exists()
        );

        let report = verify_dataset(dir.path()).expect("verify");
        assert!(report.passed, "verify errors: {:?}", report.errors);
        assert_eq!(report.overlap_count, 0);
        assert_eq!(report.locker_leak_count, 0);
        assert_eq!(report.invalid_ir_count, 0);
        assert_eq!(report.gbnf_invalid_count, 0);
        assert_eq!(report.savepoint_invalid_count, 0);
        assert!(report.blake3_ok);
        let extra = dir.path().join(TRAIN_REPO_DIR).join("notes.txt");
        std::fs::write(&extra, "unlisted").expect("write unexpected file");
        assert!(
            verify_dataset(dir.path())
                .expect_err("reject extra files")
                .contains("isolation violation")
        );
        std::fs::remove_file(extra).expect("restore dataset");

        let train_file =
            File::open(dir.path().join(TRAIN_REPO_DIR).join("train.jsonl.zst")).expect("train");
        let decoder = zstd::stream::read::Decoder::new(train_file).expect("zstd");
        let train_recs: Vec<DatasetRecord> = BufReader::new(decoder)
            .lines()
            .map(|l| serde_json::from_str(&l.expect("line")).expect("parse rec"))
            .collect();
        assert!(train_recs.iter().any(|r| r.entity_permuted));
        assert!(train_recs.iter().any(|r| r.schema_randomized));
        assert!(train_recs.iter().any(|r| r.image_png.is_some()));
        assert!(
            train_recs.iter().any(|r| r.slice == Slice::S2
                && r.target_ir == "chat()"
                && r.prompt.contains("ENTITIES:")
                && r.prompt.contains("@e1")),
            "expected S2 chat() records with distractor entities"
        );
        assert!(
            train_recs
                .iter()
                .any(|r| (r.target_ir.starts_with("do(task.add(")
                    || r.target_ir.starts_with("do(transaction.add("))
                    && !r.target_ir.contains("@e")
                    && r.prompt.contains("@e1")),
            "expected creation records with distractor entities ignored"
        );
        assert!(
            train_recs
                .iter()
                .any(|r| r.target_ir == "do(task.add(due=@d1))"),
            "expected subjectless reminder training example"
        );
        assert!(
            train_recs.iter().any(|r| r.target_ir == "calc(@s1, count)"),
            "expected active working-set count example"
        );
        assert!(
            train_recs.iter().any(|r| r
                .target_ir
                .starts_with("do(flag.set/archived(id=find(note,")),
            "expected bulk archive example"
        );

        for rec in &train_recs {
            assert_eq!(rec.render.input_ids.len(), rec.render.weights.len());
            assert!(rec.render.weights.contains(&0.0));
            assert!(rec.render.weights.contains(&3.0));
            let lower = rec.user_text.to_ascii_lowercase();
            for forbidden in [
                "[",
                "):",
                "#0",
                "#1",
                "opening minor",
                "amount minor",
                "external ref",
                "posted on",
                "arrived label",
            ] {
                assert!(
                    !lower.contains(forbidden),
                    "synthetic shortcut {forbidden:?} found in {}: {:?}",
                    rec.id,
                    rec.user_text
                );
            }
        }

        let val_file =
            File::open(dir.path().join(TRAIN_REPO_DIR).join("val.jsonl.zst")).expect("val");
        let val_decoder = zstd::stream::read::Decoder::new(val_file).expect("val zstd");
        let val_recs: Vec<DatasetRecord> = BufReader::new(val_decoder)
            .lines()
            .map(|l| serde_json::from_str(&l.expect("val line")).expect("parse val rec"))
            .collect();
        let catalog = CatalogManifest::compiled();
        let mut seen_actions = BTreeSet::new();
        let mut seen_reads = BTreeSet::new();
        let mut seen_guides = BTreeSet::new();
        for rec in &val_recs {
            let parsed = parse_ir(&rec.target_ir).expect("valid ir");
            match parsed.ir {
                centraid_assist::ir::IntentIr::Do(calls) => {
                    for call in calls {
                        seen_actions.insert(call.op);
                    }
                }
                centraid_assist::ir::IntentIr::Find(q) => {
                    seen_reads.insert(q.kind);
                }
                centraid_assist::ir::IntentIr::Open(o) => {
                    seen_guides.insert(o.id);
                }
                _ => {}
            }
        }
        for action in &catalog.actions {
            assert!(
                seen_actions.contains(&action.op),
                "missing catalog action {} in val smoke split",
                action.op
            );
        }
        for read in &catalog.reads {
            assert!(
                seen_reads.contains(&read.kind),
                "missing catalog read {} in val smoke split",
                read.kind
            );
        }
        for guide in &catalog.guides {
            assert!(
                seen_guides.contains(&guide.id),
                "missing catalog guide {} in val smoke split",
                guide.id
            );
        }
    }
}
