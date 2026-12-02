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

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActivationError {
    #[error("insufficient free space: need {required_bytes} bytes, have {available_bytes} bytes")]
    InsufficientSpace {
        required_bytes: u64,
        available_bytes: u64,
    },
    #[error("digest mismatch for {file_name}: expected {expected}, got {actual}")]
    DigestMismatch {
        file_name: String,
        expected: String,
        actual: String,
    },
    #[error("bundle self-test failed (text_ok={text_ok}, vision_ok={vision_ok})")]
    SelfTestFailed { text_ok: bool, vision_ok: bool },
    #[error("adapter lineage mismatch: {0}")]
    LineageMismatch(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationPhase {
    Idle,
    SpaceChecked,
    StagedVerified,
    SelfTested,
    ActivePendingReopen,
    ActiveConfirmed,
    RolledBack,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BundleActivator {
    pub active: Option<BundleSpec>,
    pub retained_prior: Option<BundleSpec>,
    pub phase: ActivationPhase,
    pub staged_verified: BTreeSet<String>,
}

impl Default for BundleActivator {
    fn default() -> Self {
        Self {
            active: None,
            retained_prior: None,
            phase: ActivationPhase::Idle,
            staged_verified: BTreeSet::new(),
        }
    }
}

impl BundleActivator {
    #[must_use]
    pub fn with_active(active: BundleSpec) -> Self {
        Self {
            active: Some(active),
            retained_prior: None,
            phase: ActivationPhase::ActiveConfirmed,
            staged_verified: BTreeSet::new(),
        }
    }

    #[must_use]
    pub fn retained_digests(&self) -> BTreeSet<String> {
        self.retained_prior
            .as_ref()
            .map(BundleSpec::digests)
            .unwrap_or_default()
    }

    /// Verifies free disk space before starting staged `.part` downloads.
    ///
    /// # Errors
    /// Returns [`ActivationError::InsufficientSpace`] when available bytes are below required + safety margin.
    pub fn check_free_space(
        &mut self,
        plan: &BundlePlan,
        available_bytes: u64,
        safety_margin_bytes: u64,
    ) -> Result<(), ActivationError> {
        let required_bytes = plan.fetch_bytes.saturating_add(safety_margin_bytes);
        if available_bytes < required_bytes {
            return Err(ActivationError::InsufficientSpace {
                required_bytes,
                available_bytes,
            });
        }
        self.phase = ActivationPhase::SpaceChecked;
        Ok(())
    }

    /// Marks a staged `.part` file verified against its pinned SHA-256 digest.
    ///
    /// # Errors
    /// Returns [`ActivationError::DigestMismatch`] on checksum mismatch.
    pub fn verify_staged_part(
        &mut self,
        asset: &AssetPin,
        actual_sha256: &str,
    ) -> Result<(), ActivationError> {
        if actual_sha256 != asset.sha256 {
            return Err(ActivationError::DigestMismatch {
                file_name: asset.file_name.clone(),
                expected: asset.sha256.clone(),
                actual: actual_sha256.to_owned(),
            });
        }
        self.staged_verified.insert(asset.sha256.clone());
        self.phase = ActivationPhase::StagedVerified;
        Ok(())
    }

    /// Validates text+vision self-test and optional GGUF adapter lineage before atomic pointer flip.
    ///
    /// # Errors
    /// Returns [`ActivationError`] if self-test or lineage validation fails.
    pub fn verify_candidate(
        &mut self,
        candidate: &BundleSpec,
        report: &crate::host::SelfTestReport,
        gguf_lineage: Option<&GgufLineageHeader>,
    ) -> Result<(), ActivationError> {
        if !report.text_ok || !report.vision_ok {
            return Err(ActivationError::SelfTestFailed {
                text_ok: report.text_ok,
                vision_ok: report.vision_ok,
            });
        }
        if let Some(adapter) = &candidate.adapter
            && let Some(header) = gguf_lineage
        {
            let errs = validate_gguf_lineage(header, adapter);
            if !errs.is_empty() {
                return Err(ActivationError::LineageMismatch(errs.join("; ")));
            }
        }
        self.phase = ActivationPhase::SelfTested;
        Ok(())
    }

    /// Atomically flips the active bundle pointer, retaining the prior working bundle across one cold reopen.
    pub fn flip_atomic(&mut self, next: BundleSpec) {
        self.retained_prior = self.active.take();
        self.active = Some(next);
        self.staged_verified.clear();
        self.phase = ActivationPhase::ActivePendingReopen;
    }

    /// Marks the new bundle healthy after one cold reopen, releasing the retained prior bundle for GC.
    pub fn confirm_cold_reopen(&mut self) {
        self.retained_prior = None;
        self.phase = ActivationPhase::ActiveConfirmed;
    }

    /// Computes unreferenced digests eligible for GC, protecting both active and retained bundles.
    #[must_use]
    pub fn gc_digests(&self, digests_on_disk: &BTreeSet<String>) -> Vec<String> {
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let retained = self.retained_digests();
        plan_bundle_transition(active, digests_on_disk, &retained).prune_digests
    }

    /// Rolls back to the retained prior working bundle, or falls back to `(base, mmproj)` with `adapter: None` (`LoraMode::Off`).
    #[must_use]
    pub fn rollback_or_fallback(&mut self) -> Option<&BundleSpec> {
        if let Some(prior) = self.retained_prior.take() {
            self.active = Some(prior);
            self.phase = ActivationPhase::RolledBack;
            return self.active.as_ref();
        }
        if let Some(active) = &mut self.active {
            active.adapter = None;
            self.phase = ActivationPhase::RolledBack;
            return self.active.as_ref();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::SelfTestReport;

    #[test]
    fn digest_diff_quotes_only_missing_assets_and_respects_retained_rollback_digests() {
        let spec = &manifest().current;
        let on_disk = BTreeSet::from([spec.base.sha256.clone(), "old_digest".to_owned()]);
        let retained = BTreeSet::from(["old_digest".to_owned()]);

        let plan = plan_bundle_transition(spec, &on_disk, &retained);
        assert!(!plan.ready);
        assert_eq!(plan.reuse_digests, vec![spec.base.sha256.clone()]);
        assert_eq!(plan.fetch.len(), 1);
        assert_eq!(plan.fetch[0].sha256, spec.mmproj.sha256);
        assert_eq!(plan.fetch_bytes, spec.mmproj.bytes);
        assert!(plan.prune_digests.is_empty());

        let pruned = plan_bundle_transition(spec, &on_disk, &BTreeSet::new());
        assert_eq!(pruned.prune_digests, vec!["old_digest".to_owned()]);
    }

    #[test]
    fn atomic_activator_enforces_space_sha_selftest_reopen_gc_and_fallback() {
        let v1 = manifest().current.clone();
        let mut v2 = v1.clone();
        let adapter = AdapterLineage {
            asset: AssetPin {
                url: format!(
                    "https://huggingface.co/acme/a/resolve/{}/meta.gguf",
                    "a".repeat(40)
                ),
                file_name: "meta.gguf".to_owned(),
                sha256: "f".repeat(64),
                bytes: 12_000_000,
                special_tokens: Vec::new(),
                special_tokens_source: None,
            },
            dataset_tag: "assist-data@v0".to_owned(),
            dataset_sha256: "1".repeat(64),
            heldout_tag: "assist-heldout@v0".to_owned(),
            trained_catalog_hash: crate::manifest::CATALOG_HASH.to_owned(),
            protocol_hash: PROTOCOL_HASH.to_owned(),
            base_sha256: v1.base.sha256.clone(),
            git_commit: "2".repeat(40),
            seed: 42,
            eval: Some(AdapterEval {
                id_em: 0.9,
                unseen_em: 0.8,
                schema_mutation_em: 0.7,
            }),
        };
        v2.adapter = Some(adapter.clone());

        let mut activator = BundleActivator::with_active(v1.clone());
        let on_disk = v1.digests();
        let plan = plan_bundle_transition(&v2, &on_disk, &activator.retained_digests());
        assert_eq!(plan.fetch.len(), 1);
        assert!(activator.check_free_space(&plan, 1_000, 1_000).is_err());
        activator
            .check_free_space(&plan, 50_000_000, 5_000_000)
            .expect("space ok");

        assert!(
            activator
                .verify_staged_part(&adapter.asset, &"0".repeat(64))
                .is_err()
        );
        activator
            .verify_staged_part(&adapter.asset, &adapter.asset.sha256)
            .expect("sha ok");

        let header = GgufLineageHeader {
            dataset_tag: adapter.dataset_tag.clone(),
            dataset_sha256: adapter.dataset_sha256.clone(),
            heldout_tag: adapter.heldout_tag.clone(),
            trained_catalog_hash: adapter.trained_catalog_hash.clone(),
            protocol_hash: adapter.protocol_hash.clone(),
            base_sha256: adapter.base_sha256.clone(),
            git_commit: adapter.git_commit.clone(),
            seed: adapter.seed,
            eval: adapter.eval.clone().unwrap(),
        };
        activator
            .verify_candidate(
                &v2,
                &SelfTestReport {
                    text_ok: true,
                    vision_ok: true,
                },
                Some(&header),
            )
            .expect("selftest + lineage ok");

        activator.flip_atomic(v2.clone());
        assert_eq!(activator.phase, ActivationPhase::ActivePendingReopen);
        assert!(activator.retained_prior.is_some());

        let mut disk_with_orphan = v2.digests();
        disk_with_orphan.insert("orphan_digest".to_owned());
        assert_eq!(
            activator.gc_digests(&disk_with_orphan),
            vec!["orphan_digest".to_owned()]
        );

        let rolled = activator.rollback_or_fallback().expect("rolled back to v1");
        assert!(rolled.adapter.is_none());
        assert_eq!(activator.phase, ActivationPhase::RolledBack);

        // Fallback when no retained prior exists drops adapter to LoraMode::Off.
        activator.flip_atomic(v2);
        activator.confirm_cold_reopen();
        assert_eq!(activator.phase, ActivationPhase::ActiveConfirmed);
        let fallback = activator.rollback_or_fallback().expect("fallback");
        assert!(fallback.adapter.is_none());
    }
}
