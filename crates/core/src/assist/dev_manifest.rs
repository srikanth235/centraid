//! THE DEBUG-ONLY MODEL MANIFEST (`.claude/skills/assistant/debug-states.md`). A debug build can plan
//! Chat's model against a manifest other than the committed `model.json`: a newer bundle than
//! the one on the phone, so the update banner and the update-needed page can be drawn on a real
//! build. The file is named by `CENTRAID_DEV_MODEL_MANIFEST` (a simulator's launch environment), or
//! on Android is the one pushed to `/data/local/tmp`. A release build reads neither: `wanted`
//! there is `None`, and `crates/xtask/src/dev_paths.rs` fails the gate if either name is found in
//! a release output or read outside a `debug_assertions` function.

use centraid_assist::bundle::ModelManifest;

#[cfg(debug_assertions)]
#[must_use]
pub fn wanted() -> Option<ModelManifest> {
    let path = std::env::var_os("CENTRAID_DEV_MODEL_MANIFEST").or_else(android_manifest)?;
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

#[cfg(debug_assertions)]
fn android_manifest() -> Option<std::ffi::OsString> {
    let path = "/data/local/tmp/centraid-dev-model-manifest.json";
    (cfg!(target_os = "android") && std::path::Path::new(path).is_file()).then(|| path.into())
}

#[cfg(not(debug_assertions))]
#[must_use]
pub fn wanted() -> Option<ModelManifest> {
    None
}
