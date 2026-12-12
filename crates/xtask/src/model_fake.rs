//! `cargo xtask model-fake <update|needed>`: stage what a debug build needs to draw Chat's model
//! boards on a real phone. Nothing is served: the
//! phone's model states come from the files in its models directory read against the manifest
//! the build carries, not from a fetch, so a staged directory (and, for a newer bundle than the
//! one on the phone, a manifest the debug core reads) is the honest way to produce them.
//!
//! * `update` (`ChatModelUpdate`): the phone holds a working bundle and the manifest names a
//!   newer one, so Chat answers and offers "A newer model is ready".
//! * `needed` (`ChatUpdateNeeded`): the phone holds a model this release can no longer use, so
//!   Chat offers the download that replaces it.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use centraid_assist::bundle::{AssetPin, BundleSpec, ModelManifest, manifest as committed};
use centraid_assist::manifest::PROTOCOL_HASH;
use serde_json::json;
use sha2::{Digest, Sha256};

pub const UPDATE: &str = "update";
pub const NEEDED: &str = "needed";

/// What a condition wrote.
pub struct Staged {
    pub out: PathBuf,
    pub models: PathBuf,
    pub manifest: Option<PathBuf>,
    pub script: Option<PathBuf>,
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn pin(content: &[u8], declared_bytes: Option<u64>) -> AssetPin {
    let sha = sha256(content);
    AssetPin {
        url: format!(
            "https://huggingface.co/centraid/debug-states/resolve/{}/{sha}.gguf",
            "a".repeat(40)
        ),
        file_name: format!("{sha}.gguf"),
        sha256: sha,
        bytes: declared_bytes.unwrap_or(content.len() as u64),
        special_tokens: committed().current.base.special_tokens.clone(),
        special_tokens_source: committed().current.base.special_tokens_source.clone(),
    }
}

fn bundle(base: AssetPin, mmproj: AssetPin) -> BundleSpec {
    BundleSpec {
        protocol_hash: PROTOCOL_HASH.to_owned(),
        base,
        mmproj,
        adapter: None,
    }
}

fn write(dir: &Path, name: &str, content: &[u8]) -> Result<PathBuf> {
    let path = dir.join(name);
    fs::write(&path, content).with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

/// Writes `condition`'s files under `out` (cleared first); `bytes` is the size the newer bundle
/// declares, which is what the banner and the offer say.
pub fn stage(condition: &str, out: &Path, bytes: u64) -> Result<Staged> {
    if out.exists() {
        fs::remove_dir_all(out).with_context(|| format!("clear {}", out.display()))?;
    }
    let models = out.join("models");
    fs::create_dir_all(&models)?;
    match condition {
        UPDATE => {
            let old_base = pin(b"centraid-debug-states-base-v1", None);
            let old_mmproj = pin(b"centraid-debug-states-mmproj-v1", None);
            let new_base = pin(b"centraid-debug-states-base-v2", Some(bytes));
            write(
                &models,
                &old_base.file_name,
                b"centraid-debug-states-base-v1",
            )?;
            write(
                &models,
                &old_mmproj.file_name,
                b"centraid-debug-states-mmproj-v1",
            )?;
            write(
                &models,
                "active_bundle.json",
                serde_json::to_string_pretty(&json!({
                    "protocol_hash": PROTOCOL_HASH,
                    "base_sha256": old_base.sha256,
                    "mmproj_sha256": old_mmproj.sha256,
                    "cold_reopened": true,
                }))?
                .as_bytes(),
            )?;
            let manifest = ModelManifest {
                current: bundle(new_base, old_mmproj.clone()),
                compatible: vec![bundle(old_base, old_mmproj)],
            };
            Ok(Staged {
                out: out.to_owned(),
                models,
                manifest: Some(write(
                    out,
                    "manifest.json",
                    serde_json::to_string_pretty(&manifest)?.as_bytes(),
                )?),
                script: Some(write(out, "chat-script.json", b"{}")?),
            })
        }
        NEEDED => {
            let retired = pin(b"centraid-debug-states-retired-model", None);
            write(
                &models,
                &retired.file_name,
                b"centraid-debug-states-retired-model",
            )?;
            Ok(Staged {
                out: out.to_owned(),
                models,
                manifest: None,
                script: None,
            })
        }
        other => bail!("unknown condition `{other}`: use `{UPDATE}` or `{NEEDED}`"),
    }
}

pub fn run(root: &Path, condition: &str, out: Option<PathBuf>, bytes: u64) -> Result<()> {
    let out = out.unwrap_or_else(|| root.join("target/model-fake").join(condition));
    let staged = stage(condition, &out, bytes)?;
    println!("staged {} under {}", condition, staged.out.display());
    println!("models directory: {}", staged.models.display());
    if let Some(manifest) = &staged.manifest {
        println!("CENTRAID_DEV_MODEL_MANIFEST={}", manifest.display());
    }
    if let Some(script) = &staged.script {
        println!("CENTRAID_DEV_CHAT_SCRIPT={}", script.display());
    }
    println!(
        "next: mobile/scripts/ios-model-state.sh --help; set CENTRAID_DEBUG_MODEL_MANIFEST only in a debug build"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn names(dir: &Path) -> BTreeSet<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn update_stages_a_working_bundle_and_a_manifest_that_names_a_newer_one() {
        let out = crate::testing::fixture_dir("model-fake-update");
        let staged = stage(UPDATE, &out, 604_000_000).unwrap();
        let manifest: ModelManifest =
            serde_json::from_str(&fs::read_to_string(staged.manifest.unwrap()).unwrap()).unwrap();
        assert_eq!(manifest.compatible.len(), 1);
        let held = &manifest.compatible[0];
        assert_ne!(manifest.current.base.sha256, held.base.sha256);
        assert_eq!(manifest.current.mmproj, held.mmproj, "only the base is new");
        assert_eq!(manifest.current.base.bytes, 604_000_000);

        let on_disk = names(&staged.models);
        for held_asset in [&held.base, &held.mmproj] {
            assert!(on_disk.contains(&held_asset.file_name));
            let bytes = fs::read(staged.models.join(&held_asset.file_name)).unwrap();
            assert_eq!(
                sha256(&bytes),
                held_asset.sha256,
                "a digest names its bytes"
            );
        }
        assert!(!on_disk.contains(&manifest.current.base.file_name));
        assert!(on_disk.contains("active_bundle.json"));
        assert_eq!(on_disk.len(), 3);
    }

    #[test]
    fn needed_stages_one_retired_model_and_no_manifest() {
        let out = crate::testing::fixture_dir("model-fake-needed");
        let staged = stage(NEEDED, &out, 0).unwrap();
        assert!(staged.manifest.is_none() && staged.script.is_none());
        let files = names(&staged.models);
        assert_eq!(files.len(), 1);
        let held = committed().current.digests();
        let name = files.iter().next().unwrap();
        assert!(
            !held.contains(name.trim_end_matches(".gguf")),
            "the retired model is none of the release's"
        );
    }

    #[test]
    fn an_unknown_condition_is_refused() {
        let out = crate::testing::fixture_dir("model-fake-unknown");
        assert!(stage("hang", &out, 0).is_err());
    }
}
