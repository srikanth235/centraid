//! Digest-addressed bundle assets sourced exclusively from `centraid_assist::bundle::ModelManifest`.

use std::path::{Path, PathBuf};

use centraid_assist::bundle::{BundleSpec, ModelManifest, manifest};
use centraid_assist::model::BundlePaths;

/// Name of the atomic bundle pointer file inside `models_dir`.
pub const ACTIVE_POINTER_FILE: &str = "active_bundle.json";

/// Returns the committed [`ModelManifest`] (`crates/assist/model.json`).
#[must_use]
pub fn model_manifest() -> &'static ModelManifest {
    manifest()
}

/// Returns the current target unified `(base, mmproj, adapter)` bundle.
#[must_use]
pub fn current_bundle() -> &'static BundleSpec {
    &manifest().current
}

/// Returns previously compatible bundles retained in `model.json`.
#[must_use]
pub fn compatible_bundles() -> &'static [BundleSpec] {
    &manifest().compatible
}

/// Canonical on-disk filename for a digest-addressed GGUF asset (`<sha256>.gguf`).
#[must_use]
pub fn digest_file_name(sha256: &str) -> String {
    format!("{sha256}.gguf")
}

/// Full path of a digest-addressed GGUF asset inside `models_dir`.
#[must_use]
pub fn digest_path(models_dir: &Path, sha256: &str) -> PathBuf {
    models_dir.join(digest_file_name(sha256))
}

/// Full path of `active_bundle.json` inside `models_dir`.
#[must_use]
pub fn active_pointer_path(models_dir: &Path) -> PathBuf {
    models_dir.join(ACTIVE_POINTER_FILE)
}

/// Builds [`BundlePaths`] for a set of digests inside `models_dir`.
#[must_use]
pub fn bundle_paths(
    models_dir: &Path,
    base_sha256: &str,
    mmproj_sha256: &str,
    adapter_sha256: Option<&str>,
    kv_cache_dir: Option<PathBuf>,
) -> BundlePaths {
    BundlePaths {
        base_path: digest_path(models_dir, base_sha256),
        mmproj_path: Some(digest_path(models_dir, mmproj_sha256)),
        adapter_path: adapter_sha256.map(|sha| digest_path(models_dir, sha)),
        kv_cache_dir,
    }
}
