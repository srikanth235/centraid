//! Centraid Assist v0 deterministic offline dataset compiler.

pub mod gbnf;
mod pools;
pub mod rng;
pub mod synth;
pub mod tokenizer;
pub mod vault_check;
pub mod vision;
pub mod weights;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::process::Command;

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

#[derive(Debug, Clone)]
pub struct BuildConfig {
    pub version: String,
    pub master_seed: u64,
    pub git_commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildManifest {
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

/// Deterministically builds `train.jsonl`, `val.jsonl`, `test.jsonl`, S10 PNGs, and `manifest.json`.
///
/// # Errors
/// Returns an error on I/O failure or if any generated record fails IR validation.
pub fn build_dataset(out_dir: &Path, config: &BuildConfig) -> Result<BuildManifest, String> {
    build_dataset_scaled(out_dir, config, false)
}

/// Deterministically builds all splits; `smoke = true` keeps full action/read/slice coverage at
/// 1 example per op for fast debug unit tests.
///
/// # Errors
/// Returns an error on I/O failure or if any generated record fails IR validation.
pub fn build_dataset_scaled(
    out_dir: &Path,
    config: &BuildConfig,
    smoke: bool,
) -> Result<BuildManifest, String> {
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("create output dir {}: {e}", out_dir.display()))?;

    let catalog = CatalogManifest::compiled();
    let mut split_counts = BTreeMap::new();
    let mut slice_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut file_blake3 = BTreeMap::new();

    for split in Split::ALL {
        let records =
            synth::generate_split_scaled(split, &catalog, out_dir, config.master_seed, smoke)?;
        split_counts.insert(split.as_str().to_owned(), records.len());
        for rec in &records {
            *slice_counts
                .entry(rec.slice.as_str().to_owned())
                .or_insert(0) += 1;
        }

        let file_name = format!("{}.jsonl", split.as_str());
        let file_path = out_dir.join(&file_name);
        let file =
            File::create(&file_path).map_err(|e| format!("create {}: {e}", file_path.display()))?;
        let mut writer = BufWriter::new(file);
        for rec in &records {
            let line = serde_json::to_string(rec)
                .map_err(|e| format!("serialize record {}: {e}", rec.id))?;
            writeln!(writer, "{line}")
                .map_err(|e| format!("write {}: {e}", file_path.display()))?;
        }
        writer
            .flush()
            .map_err(|e| format!("flush {}: {e}", file_path.display()))?;

        let bytes =
            fs::read(&file_path).map_err(|e| format!("read back {}: {e}", file_path.display()))?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        file_blake3.insert(file_name, hash);

        let name = format!("{}.inputs.jsonl", split.as_str());
        let mut input_bytes = Vec::new();
        for rec in &records {
            let input = centraid_assist_eval::PredictionInput {
                id: rec.id.clone(),
                prompt: rec.prompt.clone(),
                grammar: rec.grammar.clone(),
                image_png: rec.image_png.clone(),
            };
            serde_json::to_writer(&mut input_bytes, &input).map_err(|e| e.to_string())?;
            input_bytes.push(b'\n');
        }
        fs::write(out_dir.join(&name), &input_bytes).map_err(|e| e.to_string())?;
        file_blake3.insert(name, blake3::hash(&input_bytes).to_hex().to_string());
    }

    let manifest = BuildManifest {
        version: config.version.clone(),
        git_commit: config.git_commit.clone().unwrap_or_else(detect_git_commit),
        protocol_hash: PROTOCOL_HASH.to_owned(),
        catalog_hash: CATALOG_HASH.to_owned(),
        master_seed: config.master_seed,
        split_counts,
        slice_counts,
        file_blake3,
    };

    let manifest_path = out_dir.join("manifest.json");
    let manifest_json =
        serde_json::to_string_pretty(&manifest).map_err(|e| format!("serialize manifest: {e}"))?;
    fs::write(&manifest_path, manifest_json)
        .map_err(|e| format!("write {}: {e}", manifest_path.display()))?;

    Ok(manifest)
}

/// Verifies a built dataset directory: `manifest.json`, BLAKE3 checksums, split disjointness,
/// zero Locker secrets, 100% `parse_ir` + `AstGuard::check` + GBNF + SQLite `SAVEPOINT` validity.
///
/// # Errors
/// Returns an error if `manifest.json` or split files cannot be read.
pub fn verify_dataset(dir: &Path) -> Result<VerifyReport, String> {
    let manifest_path = dir.join("manifest.json");
    let manifest_raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
    let manifest: BuildManifest = serde_json::from_str(&manifest_raw)
        .map_err(|e| format!("parse {}: {e}", manifest_path.display()))?;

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

    let mut seen_ids: BTreeMap<String, Split> = BTreeMap::new();
    let mut split_norm_keys: BTreeMap<Split, BTreeSet<String>> = BTreeMap::new();
    let mut overlap_count = 0usize;

    for split in Split::ALL {
        let name = format!("{}.inputs.jsonl", split.as_str());
        let features = fs::read(dir.join(&name)).map_err(|e| format!("read {name}: {e}"))?;
        if manifest.file_blake3.get(&name) != Some(&blake3::hash(&features).to_hex().to_string()) {
            blake3_ok = false;
            errors.push(format!("{name} checksum mismatch"));
        }
        let file_name = format!("{}.jsonl", split.as_str());
        let file_path = dir.join(&file_name);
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
        let reader = BufReader::new(file);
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

            if let Some(rel_img) = &rec.image_path {
                let img_path = dir.join(rel_img);
                use base64::Engine as _;
                let bytes = fs::read(&img_path).ok();
                let inline = rec
                    .image_png
                    .as_ref()
                    .and_then(|png| base64::engine::general_purpose::STANDARD.decode(png).ok());
                if bytes.is_none() || inline != bytes {
                    errors.push(format!(
                        "{}: missing or mismatched image {}",
                        rec.id,
                        img_path.display()
                    ));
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
        version: manifest.version,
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
    fn deterministic_byte_identical_rebuilds() {
        let dir_a = tempdir().expect("tempdir a");
        let dir_b = tempdir().expect("tempdir b");
        let catalog = CatalogManifest::compiled();

        let recs_a = synth::generate_split_scaled(Split::Val, &catalog, dir_a.path(), 42, true)
            .expect("val a");
        let recs_b = synth::generate_split_scaled(Split::Val, &catalog, dir_b.path(), 42, true)
            .expect("val b");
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
        let manifest = build_dataset_scaled(dir.path(), &cfg, true).expect("build");

        for slice in Slice::ALL {
            assert!(
                manifest
                    .slice_counts
                    .get(slice.as_str())
                    .copied()
                    .unwrap_or(0)
                    > 0,
                "missing slice {}",
                slice.as_str()
            );
        }

        let report = verify_dataset(dir.path()).expect("verify");
        assert!(report.passed, "verify errors: {:?}", report.errors);
        assert_eq!(report.overlap_count, 0);
        assert_eq!(report.locker_leak_count, 0);
        assert_eq!(report.invalid_ir_count, 0);
        assert_eq!(report.gbnf_invalid_count, 0);
        assert_eq!(report.savepoint_invalid_count, 0);
        assert!(report.blake3_ok);

        let train_text = fs::read_to_string(dir.path().join("train.jsonl")).expect("train");
        let train_recs: Vec<DatasetRecord> = train_text
            .lines()
            .map(|l| serde_json::from_str(l).expect("parse rec"))
            .collect();
        assert!(train_recs.iter().any(|r| r.entity_permuted));
        assert!(train_recs.iter().any(|r| r.schema_randomized));
        assert!(train_recs.iter().any(|r| r.image_path.is_some()));

        for rec in &train_recs {
            assert_eq!(rec.render.input_ids.len(), rec.render.weights.len());
            assert!(rec.render.weights.contains(&0.0));
            assert!(rec.render.weights.contains(&3.0));
        }
    }
}
