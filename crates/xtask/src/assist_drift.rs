use std::path::Path;

use anyhow::{Context, Result, ensure};
use centraid_assist::bundle::{self, ModelManifest};
use centraid_assist::manifest::compiled_manifest;

fn report(manifest: &ModelManifest, catalog: &str, strict: bool) -> Result<String> {
    let problems = bundle::problems(&manifest.current);
    ensure!(problems.is_empty(), "{}", problems.join("\n"));
    let Some(adapter) = &manifest.current.adapter else {
        return Ok("No adapter pinned".into());
    };
    let dataset = &adapter.dataset_tag;
    let trained = &adapter.trained_catalog_hash;
    if trained == catalog {
        return Ok(format!("{dataset} matches the active catalogue"));
    }
    let difference = format!("{dataset} trained on {trained}, active catalogue is {catalog}");
    ensure!(!strict, "{difference}");
    Ok(difference)
}

pub fn run(root: &Path, strict: bool) -> Result<()> {
    let path = root.join("crates/assist/model.json");
    let manifest = serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("read {}", path.display()))?,
    )
    .with_context(|| format!("parse {}", path.display()))?;
    let catalog = compiled_manifest();
    println!(
        "{} reads, {} writes, {} guides",
        catalog.reads.len(),
        catalog.actions.len(),
        catalog.guides.len()
    );
    println!("{}", report(&manifest, &catalog.catalog_hash, strict)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_assist::bundle::{AdapterEval, AdapterLineage};

    fn sample_manifest(hash: Option<&str>) -> ModelManifest {
        let mut manifest = bundle::manifest().clone();
        let current = &mut manifest.current;
        current.adapter = hash.map(|hash| AdapterLineage {
            asset: current.base.clone(),
            dataset_tag: "assist-data@v0".to_owned(),
            dataset_sha256: "d".repeat(64),
            heldout_tag: "assist-heldout@v0".to_owned(),
            trained_catalog_hash: hash.to_owned(),
            protocol_hash: current.protocol_hash.clone(),
            base_sha256: current.base.sha256.clone(),
            git_commit: "c".repeat(40),
            seed: 42,
            eval: Some(AdapterEval {
                id_em: 0.9,
                unseen_em: 0.8,
                schema_mutation_em: 0.7,
            }),
        });
        manifest
    }

    #[test]
    fn reports_zero_shot_trained_and_drifted_cleanly() {
        let current = "c".repeat(64);
        let old = "0".repeat(64);
        assert_eq!(
            report(&sample_manifest(None), &current, false).unwrap(),
            "No adapter pinned"
        );
        assert_eq!(
            report(&sample_manifest(Some(&current)), &current, true).unwrap(),
            "assist-data@v0 matches the active catalogue"
        );
        let drifted = sample_manifest(Some(&old));
        assert_eq!(
            report(&drifted, &current, false).unwrap(),
            format!("assist-data@v0 trained on {old}, active catalogue is {current}")
        );
        assert!(report(&drifted, &current, true).is_err());
    }

    #[test]
    fn refuses_protocol_mismatch() {
        let current = "c".repeat(64);
        let mut manifest = sample_manifest(None);
        manifest.current.protocol_hash = "9".repeat(64);
        assert!(report(&manifest, &current, false).is_err());
        let mut manifest = sample_manifest(Some(&current));
        manifest.current.adapter.as_mut().unwrap().protocol_hash = "9".repeat(64);
        assert!(report(&manifest, &current, false).is_err());
    }

    #[test]
    fn a_matching_catalogue_cannot_hide_an_incompatible_base() {
        let current = "c".repeat(64);
        let mut manifest = sample_manifest(Some(&current));
        manifest.current.adapter.as_mut().unwrap().base_sha256 = "0".repeat(64);
        assert!(report(&manifest, &current, false).is_err());
    }
}
