//! Centraid Assist v0 deterministic offline dataset compiler.

pub mod rng;
pub mod synth;
pub mod tokenizer;
pub mod vision;
pub mod weights;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::process::Command;

use centraid_assist::ir::{AstGuard, parse_ir};
use centraid_assist::manifest::{CATALOG_HASH, CatalogManifest, PROTOCOL_HASH};
use serde::{Deserialize, Serialize};

pub use synth::{DatasetRecord, Split, generate_split};
pub use weights::{
    DECISION_WEIGHT, PROMPT_WEIGHT, RenderedTokens, STRING_SPAN_WEIGHT, render_weighted_tokens,
};

/// Version tag of the v0 dataset generator protocol.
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

/// Deterministically builds `train.jsonl`, `val.jsonl`, `test.jsonl`, S10 PNGs, and `manifest.json`.
///
/// # Errors
/// Returns an error on I/O failure or if any generated record fails IR validation.
pub fn build_dataset(out_dir: &Path, config: &BuildConfig) -> Result<BuildManifest, String> {
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("create output dir {}: {e}", out_dir.display()))?;

    let catalog = CatalogManifest::compiled();
    let mut split_counts = BTreeMap::new();
    let mut slice_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut file_blake3 = BTreeMap::new();

    for split in Split::ALL {
        let records = generate_split(split, &catalog, out_dir, config.master_seed)?;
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
        let mut bytes = Vec::new();
        for rec in &records {
            let input = centraid_assist_eval::PredictionInput {
                id: rec.id.clone(),
                prompt: rec.prompt.clone(),
                grammar: rec.grammar.clone(),
                image_png: rec.image_png.clone(),
            };
            serde_json::to_writer(&mut bytes, &input).map_err(|e| e.to_string())?;
            bytes.push(b'\n');
        }
        fs::write(out_dir.join(&name), &bytes).map_err(|e| e.to_string())?;
        file_blake3.insert(name, blake3::hash(&bytes).to_hex().to_string());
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
/// zero Locker secrets, and 100% `parse_ir` + `AstGuard::check` validity.
///
/// # Errors
/// Returns an error if `manifest.json` or split files cannot be read.
pub fn verify_dataset(dir: &Path) -> Result<VerifyReport, String> {
    let manifest_path = dir.join("manifest.json");
    let manifest_raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
    let manifest: BuildManifest = serde_json::from_str(&manifest_raw)
        .map_err(|e| format!("parse {}: {e}", manifest_path.display()))?;

    let mut errors = Vec::new();
    let mut blake3_ok = true;
    let mut split_counts = BTreeMap::new();
    let mut total_records = 0usize;
    let mut invalid_ir_count = 0usize;
    let mut locker_leak_count = 0usize;

    let mut seen_ids: BTreeMap<String, Split> = BTreeMap::new();
    let mut split_user_texts: BTreeMap<Split, BTreeSet<String>> = BTreeMap::new();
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
        let texts = split_user_texts.entry(split).or_default();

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
            texts.insert(rec.user_text.clone());

            match parse_ir(&rec.target_ir) {
                Ok(parsed) => {
                    if let Err(err) = AstGuard::check(&parsed.ir) {
                        invalid_ir_count += 1;
                        errors.push(format!("{}: AstGuard error: {err}", rec.id));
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

    // Check pairwise user_text overlap across splits.
    let pairs = [
        (Split::Train, Split::Val),
        (Split::Train, Split::Test),
        (Split::Val, Split::Test),
    ];
    for (a, b) in pairs {
        if let (Some(ta), Some(tb)) = (split_user_texts.get(&a), split_user_texts.get(&b)) {
            for shared in ta.intersection(tb) {
                overlap_count += 1;
                errors.push(format!(
                    "user_text overlap between {} and {}: {:?}",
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
        && errors.is_empty();

    Ok(VerifyReport {
        version: manifest.version,
        total_records,
        split_counts,
        overlap_count,
        locker_leak_count,
        invalid_ir_count,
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
    use centraid_assist_eval::Slice;
    use tempfile::tempdir;

    #[test]
    fn deterministic_byte_identical_rebuilds() {
        let dir_a = tempdir().expect("tempdir a");
        let dir_b = tempdir().expect("tempdir b");
        let cfg = BuildConfig {
            version: "v0.1-test".to_owned(),
            master_seed: 42,
            git_commit: Some("0000000000000000000000000000000000000000".to_owned()),
        };

        let m_a = build_dataset(dir_a.path(), &cfg).expect("build a");
        let m_b = build_dataset(dir_b.path(), &cfg).expect("build b");
        assert_eq!(m_a, m_b);

        for name in ["manifest.json", "train.jsonl", "val.jsonl", "test.jsonl"] {
            let bytes_a = fs::read(dir_a.path().join(name)).expect("read a");
            let bytes_b = fs::read(dir_b.path().join(name)).expect("read b");
            assert_eq!(
                bytes_a, bytes_b,
                "{name} must be byte-identical across rebuilds"
            );
        }
    }

    #[test]
    fn verify_enforces_zero_overlap_zero_locker_leaks_and_all_slices_parse_cleanly() {
        let dir = tempdir().expect("tempdir");
        let cfg = BuildConfig {
            version: "v0.1-verify".to_owned(),
            master_seed: 7,
            git_commit: Some("deadbeef".to_owned()),
        };
        let manifest = build_dataset(dir.path(), &cfg).expect("build");

        // All 12 slices S1..S12 must be present.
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
        assert!(report.blake3_ok);

        // Check train augmentations: entity permutation & meta-schema randomization occur on train.
        let train_text = fs::read_to_string(dir.path().join("train.jsonl")).expect("train");
        let train_recs: Vec<DatasetRecord> = train_text
            .lines()
            .map(|l| serde_json::from_str(l).expect("parse rec"))
            .collect();
        assert!(train_recs.iter().any(|r| r.entity_permuted));
        assert!(train_recs.iter().any(|r| r.schema_randomized));
        assert!(train_recs.iter().any(|r| r.image_path.is_some()));

        // Every rendered record has matching input_ids/weights lengths and 3.0 decision weights.
        for rec in &train_recs {
            assert_eq!(rec.render.input_ids.len(), rec.render.weights.len());
            assert!(rec.render.weights.contains(&0.0));
            assert!(rec.render.weights.contains(&3.0));
        }
    }
}
