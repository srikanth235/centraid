use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use anyhow::{Result, ensure};
use centraid_assist_eval::PredictionInput;
use serde::Serialize;
use zstd::stream::write::Encoder;

use crate::{
    BuildConfig, DatasetRecord, HELDOUT_REPO_DIR, Split, TRAIN_REPO_DIR, VerifyReport,
    catalog_summary, check_dataset_layout, verify_rows,
};

#[derive(Serialize)]
struct Manifest<'a> {
    repo: &'a str,
    version: &'a str,
    git_commit: &'a str,
    protocol_hash: &'a str,
    catalog_hash: &'a str,
    master_seed: u64,
    split_counts: BTreeMap<&'a str, usize>,
    slice_counts: BTreeMap<&'a str, usize>,
    file_blake3: BTreeMap<String, String>,
}

fn write_input(out: &mut impl Write, row: &DatasetRecord) -> Result<()> {
    let input = PredictionInput {
        id: row.id.clone(),
        prompt: row.prompt.clone(),
        grammar: row.grammar.clone(),
        image_png: row.image_png.clone(),
    };
    let mut bytes = serde_json::to_vec(&input)?;
    bytes.push(b'\n');
    out.write_all(&bytes)?;
    Ok(())
}

fn digest(path: &Path) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    hash.update_reader(File::open(path)?)?;
    Ok(hash.finalize().to_hex().to_string())
}

pub fn package_dataset(
    input: &Path,
    output: &Path,
    config: &BuildConfig,
    forbidden: &BTreeSet<String>,
) -> Result<VerifyReport> {
    ensure!(!forbidden.is_empty(), "missing exclusion keys");
    ensure!(!config.version.trim().is_empty(), "missing dataset version");
    ensure!(
        config.git_commit.len() == 40 && config.git_commit.bytes().all(|c| c.is_ascii_hexdigit()),
        "expected the full generation commit"
    );
    check_dataset_layout(input).map_err(anyhow::Error::msg)?;
    ensure!(
        matches!(output.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
        "package output already exists"
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(
        !parent.canonicalize()?.starts_with(input.canonicalize()?),
        "package output must be outside the raw dataset"
    );
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let stage = builder.prefix("datagen-").tempdir_in(parent)?;
    let root = stage.path();
    let mut inputs = BTreeMap::new();
    let mut slices = BTreeMap::<_, BTreeMap<_, usize>>::new();
    for split in Split::ALL {
        let dir = root.join(split.repo_dir());
        fs::create_dir_all(&dir)?;
        let name = format!("{}.jsonl.zst", split.as_str());
        fs::copy(input.join(split.repo_dir()).join(&name), dir.join(name))?;
        if split != Split::Train {
            let path = root.join(format!("{}.inputs.jsonl.zst", split.as_str()));
            inputs.insert(split, Encoder::new(File::create(path)?, 3)?);
        }
    }
    let report = verify_rows(root, forbidden, |split, row| {
        let counts = slices.entry(split.repo_dir()).or_default();
        *counts.entry(row.slice.as_str()).or_default() += 1;
        if let Some(out) = inputs.get_mut(&split) {
            write_input(out, row).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .map_err(anyhow::Error::msg)?;
    ensure!(
        report.passed,
        "dataset failed verification: {:?}",
        report.errors
    );
    for (split, out) in inputs {
        out.finish()?;
        let name = format!("{}.inputs.jsonl.zst", split.as_str());
        fs::rename(root.join(&name), root.join(split.repo_dir()).join(name))?;
    }
    let summary = catalog_summary();
    for (folder, repo) in [(TRAIN_REPO_DIR, "train"), (HELDOUT_REPO_DIR, "heldout")] {
        let dir = root.join(folder);
        let mut file_blake3 = BTreeMap::new();
        let mut split_counts = BTreeMap::new();
        for split in Split::ALL.into_iter().filter(|s| s.repo_dir() == folder) {
            split_counts.insert(split.as_str(), report.split_counts[split.as_str()]);
            let label = format!("{}.jsonl.zst", split.as_str());
            file_blake3.insert(label.clone(), digest(&dir.join(label))?);
            if split != Split::Train {
                let name = format!("{}.inputs.jsonl.zst", split.as_str());
                file_blake3.insert(name.clone(), digest(&dir.join(name))?);
            }
        }
        let manifest = Manifest {
            repo,
            version: &config.version,
            git_commit: &config.git_commit,
            protocol_hash: &summary.protocol_hash,
            catalog_hash: &summary.catalog_hash,
            master_seed: config.master_seed,
            split_counts,
            slice_counts: slices
                .remove(folder)
                .ok_or_else(|| anyhow::anyhow!("no counts for {repo}"))?,
            file_blake3,
        };
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest)?,
        )?;
    }
    fs::rename(root, output)?;
    Ok(report)
}

#[cfg(test)]
pub(super) fn check_smoke_package(raw: &Path, report: &VerifyReport) -> Result<()> {
    use std::io::{BufRead, BufReader};

    let config = BuildConfig {
        version: "smoke".to_owned(),
        git_commit: "a".repeat(40),
        master_seed: 46,
    };
    let temp = tempfile::tempdir()?;
    let payload = temp.path().join("payload");
    let exclusions = BTreeSet::from(["synthetic exclusion for packaging".to_owned()]);
    let checked = package_dataset(raw, &payload, &config, &exclusions)?;
    assert_eq!(checked.split_blake3, report.split_blake3);
    assert_eq!(checked.split_counts, report.split_counts);
    assert!(package_dataset(raw, &payload, &config, &exclusions).is_err());
    for (dir, repo, expected) in [
        (
            TRAIN_REPO_DIR,
            "train",
            vec!["train.jsonl.zst", "val.inputs.jsonl.zst", "val.jsonl.zst"],
        ),
        (
            HELDOUT_REPO_DIR,
            "heldout",
            vec!["test.inputs.jsonl.zst", "test.jsonl.zst"],
        ),
    ] {
        let root = payload.join(dir);
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("manifest.json"))?)?;
        assert_eq!(manifest["repo"], repo);
        assert_eq!(manifest["version"], config.version);
        assert_eq!(manifest["master_seed"], config.master_seed);
        assert_eq!(manifest["git_commit"], config.git_commit);
        let hashes = manifest["file_blake3"].as_object().unwrap();
        assert_eq!(hashes.keys().collect::<Vec<_>>(), expected);
        assert_eq!(fs::read_dir(&root)?.count(), expected.len() + 1);
        let mut count = 0;
        for name in expected {
            let path = root.join(name);
            assert_eq!(hashes[name], digest(&path)?);
            let split = name.split('.').next().unwrap();
            if name.contains(".inputs.") {
                let reader = BufReader::new(zstd::Decoder::new(File::open(&path)?)?);
                let mut rows = 0;
                for line in reader.lines() {
                    serde_json::from_str::<PredictionInput>(&line?)?;
                    rows += 1;
                }
                assert_eq!(rows, report.split_counts[split]);
            } else {
                assert_eq!(digest(&path)?, digest(&raw.join(dir).join(name))?);
                assert_eq!(manifest["split_counts"][split], report.split_counts[split]);
                count += report.split_counts[split] as u64;
            }
        }
        let total: u64 = manifest["slice_counts"]
            .as_object()
            .unwrap()
            .values()
            .map(|n| n.as_u64().unwrap())
            .sum();
        assert_eq!(total, count);
    }
    Ok(())
}

#[test]
fn features_exclude_the_answer_and_loss_even_for_vision() {
    let mut row = DatasetRecord {
        id: "synthetic".into(),
        split: Split::Val,
        slice: centraid_assist_eval::Slice::S10,
        pair: None,
        image_png: None,
        grammar: "root ::= \"CHAT()\"".into(),
        user_text: "request".into(),
        prompt: "prompt".into(),
        target_ir: "CHAT()".into(),
        render: crate::RenderedTokens {
            text: "answer".into(),
            input_ids: vec![17],
            weights: vec![1.],
        },
    };
    for image in [None, Some("pixel".to_owned())] {
        row.image_png = image;
        let mut bytes = Vec::new();
        write_input(&mut bytes, &row).unwrap();
        let input: PredictionInput = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(input.id, row.id);
        assert_eq!(input.prompt, row.prompt);
        assert_eq!(input.grammar, row.grammar);
        assert_eq!(input.image_png, row.image_png);
    }
}
