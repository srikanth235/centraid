//! Cadence-agnostic unified `(base, mmproj, adapter)` bundle manifest and digest-diff planner.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::manifest::PROTOCOL_HASH;

/// Committed bundle manifest (`crates/assist/model.json`).
pub const MODEL_JSON: &str = include_str!("../model.json");

/// One pinned GGUF artifact inside a bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetPin {
    pub url: String,
    pub file_name: String,
    pub sha256: String,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub special_tokens: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_tokens_source: Option<String>,
}

/// Evaluation summary recorded in an adapter's lineage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterEval {
    pub id_em: f64,
    pub unseen_em: f64,
    pub schema_mutation_em: f64,
}

/// Full training lineage stamped into both `model.json` and the adapter's `.gguf` header.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterLineage {
    pub asset: AssetPin,
    pub dataset_tag: String,
    pub dataset_sha256: String,
    pub heldout_tag: String,
    pub trained_catalog_hash: String,
    pub protocol_hash: String,
    pub base_sha256: String,
    pub git_commit: String,
    pub seed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval: Option<AdapterEval>,
}

/// One complete unified bundle `(base, mmproj, optional adapter)` pinned to a `protocol_hash`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleSpec {
    pub protocol_hash: String,
    pub base: AssetPin,
    pub mmproj: AssetPin,
    #[serde(default)]
    pub adapter: Option<AdapterLineage>,
}

impl BundleSpec {
    /// Every [`AssetPin`] required by this bundle, in download order (`base`, `mmproj`, `adapter`).
    #[must_use]
    pub fn assets(&self) -> Vec<&AssetPin> {
        let mut out = vec![&self.base, &self.mmproj];
        if let Some(adapter) = &self.adapter {
            out.push(&adapter.asset);
        }
        out
    }

    /// SHA-256 digests of every asset in this bundle.
    #[must_use]
    pub fn digests(&self) -> BTreeSet<String> {
        self.assets()
            .into_iter()
            .map(|a| a.sha256.clone())
            .collect()
    }
}

/// Top-level `crates/assist/model.json` schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelManifest {
    pub current: BundleSpec,
    #[serde(default)]
    pub compatible: Vec<BundleSpec>,
}

/// Pure digest-diff transition plan from what is on disk to a target [`BundleSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundlePlan {
    /// Assets whose digests are missing from disk and must be fetched.
    pub fetch: Vec<AssetPin>,
    /// Total bytes required to fetch missing assets.
    pub fetch_bytes: u64,
    /// Digests already present on disk that are reused by the target bundle.
    pub reuse_digests: Vec<String>,
    /// Digests on disk that are neither in `target` nor in the retained prior bundle.
    pub prune_digests: Vec<String>,
    /// True when every asset of `target` is already on disk.
    pub ready: bool,
}

/// Returns the parsed committed [`ModelManifest`].
///
/// # Panics
/// Panics if the committed `crates/assist/model.json` is not valid JSON matching [`ModelManifest`].
#[must_use]
pub fn manifest() -> &'static ModelManifest {
    static MANIFEST: OnceLock<ModelManifest> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        serde_json::from_str(MODEL_JSON).expect("crates/assist/model.json is valid ModelManifest")
    })
}

/// Computes the pure digest-diff transition plan `digests(target) \ digests_on_disk`.
///
/// `retained_digests` holds the prior working bundle's digests kept across one cold reopen for
/// rollback safety; they are never scheduled for pruning.
#[must_use]
pub fn plan_bundle_transition(
    target: &BundleSpec,
    digests_on_disk: &BTreeSet<String>,
    retained_digests: &BTreeSet<String>,
) -> BundlePlan {
    let mut fetch = Vec::new();
    let mut reuse_digests = Vec::new();
    for asset in target.assets() {
        if digests_on_disk.contains(&asset.sha256) {
            reuse_digests.push(asset.sha256.clone());
        } else {
            fetch.push(asset.clone());
        }
    }
    let fetch_bytes = fetch.iter().map(|a| a.bytes).sum();
    let target_digests = target.digests();
    let prune_digests = digests_on_disk
        .iter()
        .filter(|d| !target_digests.contains(*d) && !retained_digests.contains(*d))
        .cloned()
        .collect();
    let ready = fetch.is_empty();
    BundlePlan {
        fetch,
        fetch_bytes,
        reuse_digests,
        prune_digests,
        ready,
    }
}

/// Whether `url` is a Hugging Face file pinned to a 40-hex-character commit SHA.
#[must_use]
pub fn is_pinned_hf_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://huggingface.co/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() < 5 || parts[2] != "resolve" {
        return false;
    }
    let rev = parts[3];
    rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether `digest` is a lowercase 64-hex-character SHA-256 string.
#[must_use]
pub fn is_sha256_hex(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Validates a [`BundleSpec`] against the compiled runtime (`PROTOCOL_HASH`, pinned URLs, digests).
#[must_use]
pub fn problems(bundle: &BundleSpec) -> Vec<String> {
    let mut found = Vec::new();
    if bundle.protocol_hash != PROTOCOL_HASH {
        found.push(format!(
            "protocol_hash {} does not match runtime {PROTOCOL_HASH}",
            bundle.protocol_hash
        ));
    }
    for (label, asset) in [("base", &bundle.base), ("mmproj", &bundle.mmproj)] {
        if !is_pinned_hf_url(&asset.url) {
            found.push(format!(
                "{label} url is not pinned to a commit: {}",
                asset.url
            ));
        }
        if !is_sha256_hex(&asset.sha256) {
            found.push(format!("{label} sha256 is not 64 lowercase hex chars"));
        }
        if asset.bytes == 0 {
            found.push(format!("{label} bytes must be non-zero"));
        }
    }
    if bundle.base.special_tokens.is_empty() {
        found.push("base special_tokens must not be empty".to_owned());
    }
    if let Some(adapter) = &bundle.adapter {
        found.extend(adapter_problems(bundle, adapter));
    }
    found
}

/// Validates an [`AdapterLineage`] against its parent [`BundleSpec`] and the compiled runtime.
#[must_use]
pub fn adapter_problems(bundle: &BundleSpec, adapter: &AdapterLineage) -> Vec<String> {
    let mut found = Vec::new();
    if !is_pinned_hf_url(&adapter.asset.url) {
        found.push(format!(
            "adapter url is not pinned to a commit: {}",
            adapter.asset.url
        ));
    }
    if !is_sha256_hex(&adapter.asset.sha256) {
        found.push("adapter sha256 is not 64 lowercase hex chars".to_owned());
    }
    if adapter.asset.bytes == 0 {
        found.push("adapter bytes must be non-zero".to_owned());
    }
    if adapter.base_sha256 != bundle.base.sha256 {
        found.push(format!(
            "adapter trained on base {}, bundle base is {}",
            adapter.base_sha256, bundle.base.sha256
        ));
    }
    if adapter.protocol_hash != PROTOCOL_HASH {
        found.push(format!(
            "adapter protocol_hash {} does not match runtime {PROTOCOL_HASH}",
            adapter.protocol_hash
        ));
    }
    if adapter.dataset_tag.trim().is_empty()
        || adapter.heldout_tag.trim().is_empty()
        || adapter.dataset_tag == adapter.heldout_tag
    {
        found.push("adapter requires distinct training and held-out dataset revisions".into());
    }
    if !is_sha256_hex(&adapter.dataset_sha256) || !is_sha256_hex(&adapter.trained_catalog_hash) {
        found.push(
            "adapter dataset and trained catalog digests must be 64 lowercase hex chars".into(),
        );
    }
    if adapter.git_commit.len() != 40
        || !adapter
            .git_commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        found.push("adapter git_commit must be a full source commit".into());
    }
    if !adapter.eval.as_ref().is_some_and(|e| {
        [e.id_em, e.unseen_em, e.schema_mutation_em]
            .into_iter()
            .all(|v| (0.0..=1.0).contains(&v))
    }) {
        found.push("adapter requires measured ID, unseen and schema-mutation exact-match rates between zero and one".into());
    }
    found
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GgufLineageHeader {
    pub dataset_tag: String,
    pub dataset_sha256: String,
    pub heldout_tag: String,
    pub trained_catalog_hash: String,
    pub protocol_hash: String,
    pub base_sha256: String,
    pub git_commit: String,
    pub seed: u64,
    pub eval: AdapterEval,
}

#[must_use]
pub fn validate_gguf_lineage(header: &GgufLineageHeader, expected: &AdapterLineage) -> Vec<String> {
    let mut problems = Vec::new();
    if header.dataset_tag != expected.dataset_tag {
        problems.push(format!(
            "gguf dataset_tag {} != model.json {}",
            header.dataset_tag, expected.dataset_tag
        ));
    }
    if header.dataset_sha256 != expected.dataset_sha256 {
        problems.push("gguf dataset_sha256 does not match model.json".to_owned());
    }
    if header.heldout_tag != expected.heldout_tag {
        problems.push(format!(
            "gguf heldout_tag {} != model.json {}",
            header.heldout_tag, expected.heldout_tag
        ));
    }
    if header.trained_catalog_hash != expected.trained_catalog_hash {
        problems.push("gguf trained_catalog_hash does not match model.json".to_owned());
    }
    if header.protocol_hash != expected.protocol_hash {
        problems.push("gguf protocol_hash does not match model.json".to_owned());
    }
    if header.base_sha256 != expected.base_sha256 {
        problems.push("gguf base_sha256 does not match model.json".to_owned());
    }
    if header.git_commit != expected.git_commit {
        problems.push("gguf git_commit does not match model.json".to_owned());
    }
    if Some(&header.eval) != expected.eval.as_ref() {
        problems.push("gguf eval does not match model.json".into());
    }
    if header.seed != expected.seed {
        problems.push(format!(
            "gguf seed {} != model.json {}",
            header.seed, expected.seed
        ));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_diff_quotes_only_missing_assets_and_respects_retained_rollback_digests() {
        let spec = &manifest().current;
        let on_disk = BTreeSet::from([spec.base.sha256.clone(), "old_digest".to_owned()]);
        let retained = BTreeSet::from(["old_digest".to_owned()]);

        let plan = plan_bundle_transition(spec, &on_disk, &retained);
        assert!(!plan.ready);
        assert_eq!(plan.reuse_digests, vec![spec.base.sha256.clone()]);
        let expected_missing: Vec<&AssetPin> = std::iter::once(&spec.mmproj)
            .chain(spec.adapter.as_ref().map(|a| &a.asset))
            .collect();
        assert_eq!(
            plan.fetch
                .iter()
                .map(|a| a.sha256.as_str())
                .collect::<Vec<_>>(),
            expected_missing
                .iter()
                .map(|a| a.sha256.as_str())
                .collect::<Vec<_>>()
        );
        let expected_bytes: u64 = expected_missing.iter().map(|a| a.bytes).sum();
        assert_eq!(plan.fetch_bytes, expected_bytes);
        assert!(plan.prune_digests.is_empty());

        let pruned = plan_bundle_transition(spec, &on_disk, &BTreeSet::new());
        assert_eq!(pruned.prune_digests, vec!["old_digest".to_owned()]);
    }
}
