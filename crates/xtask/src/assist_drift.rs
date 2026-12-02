//! `cargo xtask assist-drift`: compare the live assistant runtime hashes
//! (`centraid_assist::manifest::{PROTOCOL_HASH, CATALOG_HASH}`) against the committed
//! unified bundle manifest (`crates/assist/model.json`).
//!
//! - Protocol mismatch is a hard error: the adapter/bundle cannot run against a changed
//!   meta-protocol (`PROTOCOL_HASH`).
//! - Catalog drift with a pinned adapter is informational by default (the v0 meta-LoRA is
//!   cadence-agnostic and handles schema mutations zero-retrain) and fails only under `--strict`.
//! - When no adapter is pinned (`current.adapter == null`), reports zero-shot status cleanly.

use std::path::Path;

use anyhow::{Context, Result, bail};
use centraid_assist::bundle::ModelManifest;
use centraid_assist::manifest::{CATALOG_HASH, PROTOCOL_HASH};

const RECORD: &str = "crates/assist/model.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriftStatus {
    ZeroShot,
    TrainedMatch {
        dataset_tag: String,
    },
    TrainedDrifted {
        dataset_tag: String,
        trained_catalog_hash: String,
    },
}

pub fn evaluate(
    manifest: &ModelManifest,
    live_protocol: &str,
    live_catalog: &str,
) -> Result<DriftStatus> {
    if manifest.current.protocol_hash != live_protocol {
        bail!(
            "protocol_hash mismatch: model.json has {}, runtime has {live_protocol}",
            manifest.current.protocol_hash
        );
    }
    let Some(adapter) = &manifest.current.adapter else {
        return Ok(DriftStatus::ZeroShot);
    };
    if adapter.protocol_hash != live_protocol {
        bail!(
            "adapter protocol_hash mismatch: adapter has {}, runtime has {live_protocol}",
            adapter.protocol_hash
        );
    }
    if adapter.base_sha256 != manifest.current.base.sha256 {
        bail!(
            "adapter base_sha256 mismatch: adapter trained on {}, current base is {}",
            adapter.base_sha256,
            manifest.current.base.sha256
        );
    }
    if adapter.trained_catalog_hash == live_catalog {
        Ok(DriftStatus::TrainedMatch {
            dataset_tag: adapter.dataset_tag.clone(),
        })
    } else {
        Ok(DriftStatus::TrainedDrifted {
            dataset_tag: adapter.dataset_tag.clone(),
            trained_catalog_hash: adapter.trained_catalog_hash.clone(),
        })
    }
}

pub fn run(root: &Path, strict: bool) -> Result<()> {
    let path = root.join(RECORD);
    let raw = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let manifest: ModelManifest =
        serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?;

    println!("assist-drift: live protocol_hash = {PROTOCOL_HASH}");
    println!("assist-drift: live catalog_hash  = {CATALOG_HASH}");
    println!(
        "assist-drift: base = {} ({} bytes)",
        manifest.current.base.file_name, manifest.current.base.bytes
    );
    println!(
        "assist-drift: mmproj = {} ({} bytes)",
        manifest.current.mmproj.file_name, manifest.current.mmproj.bytes
    );

    match evaluate(&manifest, PROTOCOL_HASH, CATALOG_HASH)? {
        DriftStatus::ZeroShot => {
            println!("assist-drift: status = zero-shot (no adapter pinned; base + mmproj active)");
            Ok(())
        }
        DriftStatus::TrainedMatch { dataset_tag } => {
            println!(
                "assist-drift: status = trained (catalog_hash matches, dataset={dataset_tag})"
            );
            Ok(())
        }
        DriftStatus::TrainedDrifted {
            dataset_tag,
            trained_catalog_hash,
        } => {
            println!(
                "assist-drift: status = drifted (adapter trained on {trained_catalog_hash}, dataset={dataset_tag}; zero-retrain meta-LoRA active)"
            );
            if strict {
                bail!("catalog_hash drifted from adapter lineage (--strict)");
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use centraid_assist::bundle::{AdapterLineage, AssetPin, BundleSpec};

    use super::*;

    fn sample_manifest(adapter: Option<AdapterLineage>) -> ModelManifest {
        ModelManifest {
            current: BundleSpec {
                protocol_hash: "p".repeat(64),
                base: AssetPin {
                    url: format!(
                        "https://huggingface.co/a/b/resolve/{}/b.gguf",
                        "1".repeat(40)
                    ),
                    file_name: "b.gguf".to_owned(),
                    sha256: "b".repeat(64),
                    bytes: 100,
                    special_tokens: vec!["<|im_start|>".to_owned()],
                    special_tokens_source: Some("file".to_owned()),
                },
                mmproj: AssetPin {
                    url: format!(
                        "https://huggingface.co/a/b/resolve/{}/m.gguf",
                        "1".repeat(40)
                    ),
                    file_name: "m.gguf".to_owned(),
                    sha256: "m".repeat(64),
                    bytes: 50,
                    special_tokens: Vec::new(),
                    special_tokens_source: None,
                },
                adapter,
            },
            compatible: Vec::new(),
        }
    }

    fn sample_adapter(catalog_hash: &str) -> AdapterLineage {
        AdapterLineage {
            asset: AssetPin {
                url: format!(
                    "https://huggingface.co/a/b/resolve/{}/a.gguf",
                    "2".repeat(40)
                ),
                file_name: "a.gguf".to_owned(),
                sha256: "a".repeat(64),
                bytes: 20,
                special_tokens: Vec::new(),
                special_tokens_source: None,
            },
            dataset_tag: "assist-data@v0".to_owned(),
            dataset_sha256: "d".repeat(64),
            heldout_tag: "assist-heldout@v0".to_owned(),
            trained_catalog_hash: catalog_hash.to_owned(),
            protocol_hash: "p".repeat(64),
            base_sha256: "b".repeat(64),
            git_commit: "c".repeat(40),
            seed: 42,
            eval: None,
        }
    }

    #[test]
    fn reports_zero_shot_trained_and_drifted_cleanly() {
        let p = "p".repeat(64);
        let c = "c".repeat(64);
        let old = "0".repeat(64);

        assert_eq!(
            evaluate(&sample_manifest(None), &p, &c).unwrap(),
            DriftStatus::ZeroShot
        );
        assert_eq!(
            evaluate(&sample_manifest(Some(sample_adapter(&c))), &p, &c).unwrap(),
            DriftStatus::TrainedMatch {
                dataset_tag: "assist-data@v0".to_owned()
            }
        );
        assert_eq!(
            evaluate(&sample_manifest(Some(sample_adapter(&old))), &p, &c).unwrap(),
            DriftStatus::TrainedDrifted {
                dataset_tag: "assist-data@v0".to_owned(),
                trained_catalog_hash: old,
            }
        );
    }

    #[test]
    fn refuses_protocol_mismatch() {
        let m = sample_manifest(None);
        assert!(evaluate(&m, &"9".repeat(64), &"c".repeat(64)).is_err());
    }
}
