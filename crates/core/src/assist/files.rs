//! Digest-addressed bundle storage, pure digest-diff planning, and whole-bundle atomic activation.
//!
//! Files are stored as `<sha256>.gguf` in `models_dir`. `AssistPlan` quotes only
//! `digests(current) \ digests_on_disk`. `active_bundle.json` is flipped atomically only after
//! SHA-256 verification and a bounded self-test between sessions; the prior working bundle is
//! retained across one successful cold reopen before its superseded digests appear in
//! `AssistPlan.delete`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::bundle::{
    AssetPin, BundlePlan, BundleSpec, ModelManifest, is_sha256_hex, plan_bundle_transition,
};
use centraid_assist::host::ModelHost;
use centraid_assist::model::ModelError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::asset;

/// Minimum device RAM required to run the on-device assistant (3.5 GB; 4 GB devices report slightly less).
pub const MIN_MEMORY_BYTES: u64 = 3_500_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Network {
    #[default]
    Unknown,
    Wifi,
    Cellular,
    Offline,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub network: Network,
    pub free_bytes: u64,
    pub memory_bytes: u64,
}

impl Facts {
    #[must_use]
    pub fn of(facts: Option<&wire::AssistFacts>) -> Self {
        let Some(facts) = facts else {
            return Self::default();
        };
        Self {
            network: match wire::AssistNetwork::try_from(facts.network) {
                Ok(wire::AssistNetwork::Wifi) => Network::Wifi,
                Ok(wire::AssistNetwork::Cellular) => Network::Cellular,
                Ok(wire::AssistNetwork::Offline) => Network::Offline,
                _ => Network::Unknown,
            },
            free_bytes: facts.free_bytes,
            memory_bytes: facts.memory_bytes,
        }
    }

    #[must_use]
    pub fn too_little_space(&self, needed: u64) -> bool {
        self.free_bytes > 0 && self.free_bytes < needed
    }

    #[must_use]
    pub fn too_little_memory(&self) -> bool {
        self.memory_bytes > 0 && self.memory_bytes < MIN_MEMORY_BYTES
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Data {
    Keep,
    Allow,
    WaitForWifi,
}

impl Data {
    #[must_use]
    pub fn of(choice: i32) -> Self {
        match wire::AssistMobileData::try_from(choice) {
            Ok(wire::AssistMobileData::Allow) => Self::Allow,
            Ok(wire::AssistMobileData::WaitForWifi) => Self::WaitForWifi,
            _ => Self::Keep,
        }
    }
}

/// Atomic pointer persisted at `<models_dir>/active_bundle.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveBundlePointer {
    pub protocol_hash: String,
    pub base_sha256: String,
    pub mmproj_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_sha256: Option<String>,
    /// Prior working bundle retained across one successful cold reopen for rollback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior: Option<Box<ActiveBundlePointer>>,
    /// Set to `true` after a successful cold reopen so superseded digests may be pruned.
    #[serde(default)]
    pub cold_reopened: bool,
}

impl ActiveBundlePointer {
    #[must_use]
    pub fn digests(&self) -> BTreeSet<String> {
        let mut set = BTreeSet::from([self.base_sha256.clone(), self.mmproj_sha256.clone()]);
        if let Some(adapter) = &self.adapter_sha256 {
            set.insert(adapter.clone());
        }
        set
    }

    #[must_use]
    pub fn same_assets(&self, other: &Self) -> bool {
        self.base_sha256 == other.base_sha256
            && self.mmproj_sha256 == other.mmproj_sha256
            && self.adapter_sha256 == other.adapter_sha256
    }

    #[must_use]
    pub fn to_bundle_paths(
        &self,
        models_dir: &Path,
        kv_cache_dir: Option<std::path::PathBuf>,
    ) -> centraid_assist::model::BundlePaths {
        asset::bundle_paths(
            models_dir,
            &self.base_sha256,
            &self.mmproj_sha256,
            self.adapter_sha256.as_deref(),
            kv_cache_dir,
        )
    }
}

/// Scans `models_dir` for non-empty `<64-hex>.gguf` files and returns their SHA-256 digests.
///
/// # Errors
/// A failed enumeration cannot safely drive downloads or pruning.
pub fn scan_digests(models_dir: &Path) -> std::io::Result<BTreeSet<String>> {
    let entries = match fs::read_dir(models_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err(error),
    };
    let mut digests = BTreeSet::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".gguf"))
            && is_sha256_hex(stem)
        {
            let metadata = entry.metadata()?;
            if metadata.is_file() && metadata.len() != 0 {
                digests.insert(stem.to_owned());
            }
        }
    }
    Ok(digests)
}

/// Reads `<models_dir>/active_bundle.json`, returning `None` if absent or malformed.
#[must_use]
pub fn read_active_pointer(models_dir: &Path) -> Option<ActiveBundlePointer> {
    let raw = fs::read_to_string(asset::active_pointer_path(models_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Atomically writes `<models_dir>/active_bundle.json` via a sibling temp file + rename.
///
/// # Errors
/// Returns an I/O error if creating the directory, writing the temp file, or renaming fails.
pub fn write_active_pointer_atomic(
    models_dir: &Path,
    pointer: &ActiveBundlePointer,
) -> std::io::Result<()> {
    fs::create_dir_all(models_dir)?;
    let target = asset::active_pointer_path(models_dir);
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = target.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let encoded = serde_json::to_vec_pretty(pointer)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let result = (|| {
        let mut file = File::create_new(&tmp)?;
        file.write_all(&encoded)?;
        file.sync_all()?;
        fs::rename(&tmp, &target)?;
        File::open(models_dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Returns the prior bundle digests that must be retained until one cold reopen succeeds.
#[must_use]
pub fn retained_digests(pointer: Option<&ActiveBundlePointer>) -> BTreeSet<String> {
    let Some(pointer) = pointer else {
        return BTreeSet::new();
    };
    let mut retained = pointer.digests();
    if !pointer.cold_reopened
        && let Some(prior) = &pointer.prior
    {
        retained.extend(prior.digests());
    }
    retained
}

fn from_spec(spec: &BundleSpec) -> ActiveBundlePointer {
    ActiveBundlePointer {
        protocol_hash: spec.protocol_hash.clone(),
        base_sha256: spec.base.sha256.clone(),
        mmproj_sha256: spec.mmproj.sha256.clone(),
        adapter_sha256: spec.adapter.as_ref().map(|a| a.asset.sha256.clone()),
        prior: None,
        cold_reopened: false,
    }
}

fn candidates(
    target: &BundleSpec,
    existing: Option<&ActiveBundlePointer>,
    compatible: &[BundleSpec],
    prefer_existing: bool,
) -> Vec<ActiveBundlePointer> {
    let target = from_spec(target);
    let mut ordered = Vec::new();
    if !prefer_existing {
        ordered.push(target.clone());
    }
    if let Some(active) = existing {
        ordered.push(active.clone());
        if let Some(prior) = active.prior.as_deref() {
            ordered.push(prior.clone());
        }
    }
    ordered.push(target.clone());
    ordered.extend(compatible.iter().map(from_spec));
    if target.adapter_sha256.is_some() {
        ordered.push(ActiveBundlePointer {
            adapter_sha256: None,
            ..target
        });
    }
    let mut seen = BTreeSet::new();
    ordered.retain(|p| {
        seen.insert((
            p.base_sha256.clone(),
            p.mmproj_sha256.clone(),
            p.adapter_sha256.clone(),
        ))
    });
    ordered
}

fn choose_bundle<T>(
    models_dir: &Path,
    spec: &BundleSpec,
    existing: Option<&ActiveBundlePointer>,
    compatible: &[BundleSpec],
    prefer_existing: bool,
    state: Option<&State>,
    mut healthy: impl FnMut(&ActiveBundlePointer) -> Result<T, String>,
) -> Result<(ActiveBundlePointer, T), String> {
    let mut verified = std::collections::BTreeMap::new();
    let mut last_error = "Couldn’t check the downloaded model. Download it again.".to_owned();
    for candidate in candidates(spec, existing, compatible, prefer_existing) {
        if candidate.digests().iter().all(|digest| {
            *verified.entry(digest.clone()).or_insert_with(|| {
                let path = asset::digest_path(models_dir, digest);
                #[cfg(test)]
                if let Some(state) = state {
                    state.digest_checks.fetch_add(1, Ordering::Relaxed);
                }
                let ok = is_sha256_hex(digest)
                    && sha256_file(&path).is_ok_and(|actual| &actual == digest);
                if !ok
                    && let Some(state) = state
                    && let Some(stamp) = file_stamp(&path)
                {
                    super::locked(&state.corrupt).insert(path, stamp);
                }
                ok
            })
        }) {
            match healthy(&candidate) {
                Ok(verified) => return Ok((candidate, verified)),
                Err(detail) => {
                    if let Some(state) = state {
                        super::locked(&state.unhealthy)
                            .insert(bundle_stamp(models_dir, &candidate));
                    }
                    last_error = detail;
                }
            }
        }
    }
    Err(format!("No healthy Chat bundle is available. {last_error}"))
}

/// Stores a verified selection and preserves a known rollback until the new bundle survives restart.
fn commit_pointer(
    dir: &Path,
    existing: Option<&ActiveBundlePointer>,
    mut selected: ActiveBundlePointer,
    confirmed_cold: bool,
) -> Result<ActiveBundlePointer, String> {
    if let Some(active) = existing {
        if selected.same_assets(active) {
            selected = active.clone();
        } else if active
            .prior
            .as_deref()
            .is_some_and(|prior| selected.same_assets(prior))
        {
            selected.prior = None;
        } else {
            selected.prior = Some(Box::new(ActiveBundlePointer {
                prior: None,
                ..active.clone()
            }));
            selected.cold_reopened = false;
        }
    }
    if confirmed_cold {
        selected.prior = None;
        selected.cold_reopened = true;
    }
    if existing != Some(&selected) {
        write_active_pointer_atomic(dir, &selected)
            .map_err(|e| format!("Writing active_bundle.json: {e}"))?;
    }
    Ok(selected)
}

/// Verifies bytes and tool/vision health before installing a new pointer. Failures retain the last
/// working pointer; the selected bundle may be a healthy prior version or detached stock base.
pub fn activate_bundle(
    models_dir: &Path,
    spec: &BundleSpec,
    compatible: &[BundleSpec],
    host: &ModelHost,
) -> Result<ActiveBundlePointer, String> {
    activate_with_state(models_dir, spec, compatible, host, None)
}

fn activate_with_state(
    models_dir: &Path,
    spec: &BundleSpec,
    compatible: &[BundleSpec],
    host: &ModelHost,
    state: Option<&State>,
) -> Result<ActiveBundlePointer, String> {
    let prior = read_active_pointer(models_dir);
    let (selected, verified) = choose_bundle(
        models_dir,
        spec,
        prior.as_ref(),
        compatible,
        false,
        state,
        |candidate| {
            let paths = candidate.to_bundle_paths(models_dir, Some(models_dir.join("kv-cache")));
            host.stage_verified(paths).map_err(|e| match e {
                ModelError::Engine(_) => "Couldn’t check the new model. Try again.".to_owned(),
                other => other.to_string(),
            })
        },
    )?;
    let active = commit_pointer(models_dir, prior.as_ref(), selected, false)?;
    verified.activate();
    Ok(active)
}

fn set_paths(plan: &mut wire::AssistPlan, selection: Option<&ActiveBundlePointer>, dir: &Path) {
    let paths = selection.map(|bundle| bundle.to_bundle_paths(dir, None));
    plan.load_path = paths
        .as_ref()
        .map(|paths| paths.base_path.to_string_lossy().into_owned())
        .unwrap_or_default();
    plan.projector_path = paths
        .as_ref()
        .and_then(|p| p.mmproj_path.as_ref())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    plan.adapter_path = paths
        .as_ref()
        .and_then(|p| p.adapter_path.as_ref())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    plan.installed_bytes = [&plan.load_path, &plan.projector_path, &plan.adapter_path]
        .into_iter()
        .filter(|path| !path.is_empty())
        .filter_map(|path| fs::metadata(path).ok())
        .map(|file| file.len())
        .sum();
}

fn file_of(asset: &AssetPin, allow: bool, waits: bool) -> wire::AssistFile {
    wire::AssistFile {
        url: asset.url.clone(),
        file_name: asset::digest_file_name(&asset.sha256),
        sha256: asset.sha256.clone(),
        bytes: asset.bytes,
        allow_mobile_data: allow,
        waits_for_wifi: waits,
        digest: asset.sha256.clone(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FileStamp {
    size: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}
type BundleStamp = Vec<(std::path::PathBuf, Option<FileStamp>)>;
fn file_stamp(path: &Path) -> Option<FileStamp> {
    let file = fs::metadata(path).ok()?;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Some(FileStamp {
        size: file.len(),
        modified: file.modified().ok()?,
        #[cfg(unix)]
        identity: (file.dev(), file.ino(), file.ctime(), file.ctime_nsec()),
    })
}
fn bundle_stamp(dir: &Path, bundle: &ActiveBundlePointer) -> BundleStamp {
    bundle
        .digests()
        .iter()
        .map(|d| {
            let p = asset::digest_path(dir, d);
            let stamp = if is_sha256_hex(d) {
                file_stamp(&p)
            } else {
                None
            };
            (p, stamp)
        })
        .collect()
}

struct VerifiedLoad {
    pointer: ActiveBundlePointer,
    paths: centraid_assist::model::BundlePaths,
    stamp: BundleStamp,
    engine: std::sync::Weak<dyn centraid_assist::model::Model>,
}

/// Core state remembered between `AssistPlanRequest` and `AssistFinishedRequest`.
#[derive(Default)]
pub struct State {
    lifecycle: Mutex<Option<VerifiedLoad>>,
    #[cfg(test)]
    digest_checks: std::sync::atomic::AtomicUsize,
    corrupt: Mutex<BTreeMap<std::path::PathBuf, FileStamp>>,
    unhealthy: Mutex<BTreeSet<BundleStamp>>,
    at_process_start: OnceLock<Option<ActiveBundlePointer>>,
    cellular_ok: AtomicBool,
    models_dir: Mutex<String>,
    manifest: Mutex<Option<ModelManifest>>,
}

impl State {
    /// A state that plans against `manifest` instead of the committed one; always `None` in a
    /// release build (`dev_manifest`).
    #[must_use]
    pub fn with_manifest(manifest: Option<ModelManifest>) -> Self {
        Self {
            manifest: Mutex::new(manifest),
            ..Self::default()
        }
    }

    #[cfg(debug_assertions)]
    pub fn use_manifest(&self, manifest: ModelManifest) {
        *super::locked(&self.manifest) = Some(manifest);
    }

    fn bundles(&self) -> (BundleSpec, Vec<BundleSpec>) {
        match &*super::locked(&self.manifest) {
            Some(manifest) => (manifest.current.clone(), manifest.compatible.clone()),
            None => (
                asset::current_bundle().clone(),
                asset::compatible_bundles().to_vec(),
            ),
        }
    }

    pub fn set_dir(&self, dir: &str) {
        if !dir.is_empty() {
            self.at_process_start
                .get_or_init(|| read_active_pointer(Path::new(dir)));
            *self
                .models_dir
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = dir.to_owned();
        }
    }

    pub fn note_cellular(&self, allow: bool) {
        self.cellular_ok.store(allow, Ordering::SeqCst);
    }

    #[must_use]
    pub fn cellular_ok(&self) -> bool {
        self.cellular_ok.load(Ordering::SeqCst)
    }

    /// Computes a pure digest-diff [`wire::AssistPlan`] for `target` against `models_dir`.
    ///
    /// # Errors
    /// The model directory could not be inspected.
    pub fn plan_for_spec(
        &self,
        target: &BundleSpec,
        compatible: &[BundleSpec],
        models_dir: &str,
        facts: &Facts,
        intent: wire::AssistIntent,
        data: Data,
    ) -> std::io::Result<wire::AssistPlan> {
        self.set_dir(models_dir);
        let dir = Path::new(models_dir);
        let mut on_disk = scan_digests(dir)?;
        super::locked(&self.corrupt).retain(|path, stamp| {
            if file_stamp(path) != Some(*stamp) {
                return false;
            }
            if path.parent() == Some(dir)
                && let Some(digest) = path.file_stem().and_then(|s| s.to_str())
            {
                on_disk.remove(digest);
            }
            true
        });
        let pointer = read_active_pointer(dir);
        let retained = retained_digests(pointer.as_ref());
        let transition: BundlePlan = plan_bundle_transition(target, &on_disk, &retained);

        let current = from_spec(target);
        let selected = candidates(target, pointer.as_ref(), compatible, true)
            .into_iter()
            .find(|p| {
                p.digests().is_subset(&on_disk)
                    && !super::locked(&self.unhealthy).contains(&bundle_stamp(dir, p))
            });
        let stand = match &selected {
            Some(p) if p.same_assets(&current) => wire::AssistStand::UseCurrent,
            Some(_) => wire::AssistStand::UsePrevious,
            None => wire::AssistStand::NeedsModel,
        };
        // A first download can leave individual current files behind after a pause or restart.
        // Only files from outside this release's bundle indicate an older installation.
        let update_needed = selected.is_none() && !on_disk.is_subset(&current.digests());

        let delete: Vec<String> = if transition.ready {
            transition
                .prune_digests
                .iter()
                .map(|d| asset::digest_file_name(d))
                .collect()
        } else {
            Vec::new()
        };

        let (offer, offer_bytes) = if transition.ready {
            (wire::AssistOffer::Unspecified, 0)
        } else {
            (wire::AssistOffer::Bundle, transition.fetch_bytes)
        };

        let mut plan = wire::AssistPlan {
            stand: stand as i32,
            offer: offer as i32,
            offer_bytes,
            delete,
            update_needed,
            ..Default::default()
        };
        set_paths(&mut plan, selected.as_ref(), dir);

        if transition.fetch.is_empty() {
            return Ok(plan);
        }
        if facts.too_little_memory() {
            plan.refusal = wire::AssistPlanRefusal::NoMemory as i32;
            return Ok(plan);
        }
        if facts.too_little_space(transition.fetch_bytes) {
            plan.refusal = wire::AssistPlanRefusal::NoSpace as i32;
            plan.need_bytes = transition.fetch_bytes;
            plan.free_bytes = facts.free_bytes;
            return Ok(plan);
        }
        if !matches!(
            intent,
            wire::AssistIntent::Download | wire::AssistIntent::Update
        ) {
            return Ok(plan);
        }
        let allow = match data {
            Data::Allow => true,
            Data::WaitForWifi => false,
            Data::Keep => self.cellular_ok(),
        };
        let first = stand == wire::AssistStand::NeedsModel;
        if first && facts.network == Network::Cellular && !allow && data == Data::Keep {
            plan.refusal = wire::AssistPlanRefusal::AskMobileData as i32;
            return Ok(plan);
        }
        self.note_cellular(allow);
        let waits = !allow && matches!(facts.network, Network::Cellular | Network::Offline);
        plan.fetch = transition
            .fetch
            .iter()
            .map(|pin| file_of(pin, allow, waits))
            .collect();
        Ok(plan)
    }

    /// Computes a digest-diff plan against the committed `model.json`.
    ///
    /// # Errors
    /// The model directory could not be inspected.
    pub fn plan(
        &self,
        models_dir: &str,
        facts: &Facts,
        intent: wire::AssistIntent,
        data: Data,
    ) -> std::io::Result<wire::AssistPlan> {
        let (target, compatible) = self.bundles();
        self.plan_for_spec(&target, &compatible, models_dir, facts, intent, data)
    }

    /// Rechecks a completed download. A running generation retains both its engine and the rollback.
    pub fn finished(
        &self,
        ok: bool,
        models_dir: &str,
        facts: &Facts,
        turn_running: bool,
        host: &ModelHost,
    ) -> Result<wire::AssistPlan, String> {
        self.set_dir(models_dir);
        let (target, compatible) = self.bundles();
        let (target, compatible) = (&target, compatible.as_slice());
        let mut plan = self
            .plan_for_spec(
                target,
                compatible,
                models_dir,
                facts,
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .map_err(|error| error.to_string())?;
        if !ok || plan.offer != wire::AssistOffer::Unspecified as i32 {
            return Ok(plan);
        }
        if turn_running {
            set_paths(&mut plan, None, Path::new(models_dir));
            plan.delete.clear();
            return Ok(plan);
        }
        let mut verified = self
            .lifecycle
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let dir = Path::new(models_dir);
        *verified = None;
        let selected = activate_with_state(dir, target, compatible, host, Some(self))?;
        plan = self
            .plan_for_spec(
                target,
                compatible,
                models_dir,
                facts,
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .map_err(|error| error.to_string())?;
        set_paths(&mut plan, Some(&selected), dir);
        plan.reload = true;
        Ok(plan)
    }

    pub(super) fn load(
        &self,
        host: &ModelHost,
        asked: centraid_assist::model::BundlePaths,
    ) -> Result<centraid_assist::model::BundlePaths, String> {
        let directory = self
            .models_dir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let dir = Path::new(&directory);
        if directory.is_empty() || asked.base_path.parent() != Some(dir) {
            return host
                .load(asked.clone())
                .map(|_| asked)
                .map_err(|e| e.to_string());
        }
        let (target, compatible) = self.bundles();
        self.load_managed(dir, &target, &compatible, host, asked)
    }

    fn load_managed(
        &self,
        dir: &Path,
        target: &BundleSpec,
        compatible: &[BundleSpec],
        host: &ModelHost,
        asked: centraid_assist::model::BundlePaths,
    ) -> Result<centraid_assist::model::BundlePaths, String> {
        let mut verified = self
            .lifecycle
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let prior = read_active_pointer(dir);
        let paths = |p: &ActiveBundlePointer| p.to_bundle_paths(dir, asked.kv_cache_dir.clone());
        let prefer_existing = prior.as_ref().is_some_and(|p| paths(p) == asked);
        let expected = prior
            .clone()
            .filter(|_| prefer_existing)
            .unwrap_or_else(|| from_spec(target));
        let before = bundle_stamp(dir, &expected);
        if cfg!(unix)
            && prefer_existing
            && let Some(saved) = verified.as_mut()
            && saved.pointer == expected
            && saved.paths == asked
            && saved.stamp == before
        {
            match host.engine() {
                Some(engine) if saved.engine.ptr_eq(&std::sync::Arc::downgrade(&engine)) => {
                    return Ok(asked);
                }
                Some(_) => {}
                // Only the weights left memory: files already verified in this process load
                // again without the digests or the health check.
                None => {
                    if let Ok(engine) = host.load(asked.clone()) {
                        if bundle_stamp(dir, &expected) == before {
                            saved.engine = std::sync::Arc::downgrade(&engine);
                            return Ok(asked);
                        }
                        host.unload();
                    }
                }
            }
        }
        *verified = None;
        let (selected, engine) = choose_bundle(
            dir,
            target,
            prior.as_ref(),
            compatible,
            prefer_existing,
            Some(self),
            |candidate| {
                host.load_verified(paths(candidate))
                    .map_err(|e| e.to_string())
            },
        )?;
        let confirmed_cold = prior.as_ref().is_some_and(|current| {
            self.at_process_start
                .get()
                .and_then(Option::as_ref)
                .is_some_and(|saved| saved.same_assets(current))
        });
        let actual = paths(&selected);
        let pointer = commit_pointer(dir, prior.as_ref(), selected, confirmed_cold)?;
        if cfg!(unix)
            && pointer.same_assets(&expected)
            && before.iter().all(|(_, stamp)| stamp.is_some())
            && bundle_stamp(dir, &pointer) == before
        {
            *verified = Some(VerifiedLoad {
                pointer,
                paths: actual.clone(),
                stamp: before,
                engine: std::sync::Arc::downgrade(&engine),
            });
        }
        Ok(actual)
    }
}

/// Computes lowercase hex SHA-256 of an in-memory byte slice.
#[must_use]
pub fn sha256_bytes(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// Computes lowercase hex SHA-256 of a file on disk using buffered streaming reads.
///
/// # Errors
/// Returns an I/O error if the file cannot be opened or read.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use centraid_assist::bundle::AdapterLineage;
    use centraid_assist::model::{
        BundlePaths, EngineHandle, GenerateOutput, GenerateRequest, Model, ModelError, ModelLoader,
    };

    use super::*;

    struct StubModel {
        has_adapter: bool,
        blind: bool,
        fail_with_adapter: bool,
    }

    impl Model for StubModel {
        fn generate(
            &self,
            request: &GenerateRequest,
            _on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            assert!(
                request
                    .dynamic_prompt
                    .ends_with(centraid_assist::state::ASSISTANT_START),
                "bundle probes must use the chat assistant turn format"
            );
            if self.has_adapter && self.fail_with_adapter {
                return Err(ModelError::Engine("bad adapter weights".to_owned()));
            }
            let probe = centraid_domain::chat_dialect::select_cols("*", "task");
            Ok(GenerateOutput {
                text: match &request.vision {
                    None => {
                        assert_eq!(request.gbnf_grammar, Some(format!("root ::= {probe:?}")));
                        probe.as_str()
                    }
                    Some(_) if self.blind => "red",
                    Some(v)
                        if v.bytes.as_slice()
                            == include_bytes!(
                                "../../../../assets/assist/bundle-health/red.png"
                            ) =>
                    {
                        "red"
                    }
                    Some(v)
                        if v.bytes.as_slice()
                            == include_bytes!(
                                "../../../../assets/assist/bundle-health/blue.png"
                            ) =>
                    {
                        "blue"
                    }
                    Some(_) => return Err(ModelError::Engine("Unexpected vision probe".into())),
                }
                .to_owned(),
                decision_prob: Some(0.99),
                clarify_prob: None,
                tokens_generated: 1,
            })
        }

        fn has_vision(&self) -> bool {
            true
        }

        fn has_adapter(&self) -> bool {
            self.has_adapter
        }
    }

    struct StubLoader {
        fail_with_adapter: bool,
    }

    impl ModelLoader for StubLoader {
        fn load(&self, paths: &BundlePaths) -> Result<EngineHandle, ModelError> {
            Ok(Arc::new(StubModel {
                has_adapter: paths.adapter_path.is_some(),
                blind: paths
                    .mmproj_path
                    .as_deref()
                    .and_then(|p| fs::read(p).ok())
                    .is_some_and(|data| data == b"blind-projector"),
                fail_with_adapter: self.fail_with_adapter,
            }))
        }
    }

    struct TextOnlyLoader;

    impl ModelLoader for TextOnlyLoader {
        fn load(&self, paths: &BundlePaths) -> Result<EngineHandle, ModelError> {
            assert!(
                paths.mmproj_path.is_none(),
                "no projector reaches the engine"
            );
            StubLoader {
                fail_with_adapter: false,
            }
            .load(paths)
        }

        fn runs_vision(&self) -> bool {
            false
        }
    }

    fn write_asset(dir: &Path, content: &[u8]) -> AssetPin {
        let sha = sha256_bytes(content);
        fs::write(asset::digest_path(dir, &sha), content).expect("writes asset");
        AssetPin {
            url: format!(
                "https://huggingface.co/x/y/resolve/{}/{sha}.gguf",
                "a".repeat(40)
            ),
            file_name: asset::digest_file_name(&sha),
            sha256: sha,
            bytes: content.len() as u64,
            special_tokens: vec!["<|im_end|>".to_owned()],
            special_tokens_source: None,
        }
    }

    fn make_bundle(base: AssetPin, mmproj: AssetPin, adapter: Option<AssetPin>) -> BundleSpec {
        BundleSpec {
            protocol_hash: "proto-v0".to_owned(),
            base: base.clone(),
            mmproj,
            adapter: adapter.map(|asset| AdapterLineage {
                asset,
                dataset_tag: "assist-data@v1".to_owned(),
                dataset_sha256: "d".repeat(64),
                heldout_tag: "assist-heldout@v1".to_owned(),
                trained_catalog_hash: "cat-v0".to_owned(),
                protocol_hash: "proto-v0".to_owned(),
                base_sha256: base.sha256,
                git_commit: "abc123".to_owned(),
                seed: 1,
                eval: None,
            }),
        }
    }

    #[test]
    fn finished_download_keeps_the_verified_engine_for_chat_and_its_cache() {
        let dir = tempfile::tempdir().unwrap();
        let spec = make_bundle(
            write_asset(dir.path(), b"base"),
            write_asset(dir.path(), b"projector"),
            Some(write_asset(dir.path(), b"adapter")),
        );
        let state = State::with_manifest(Some(ModelManifest {
            current: spec.clone(),
            compatible: Vec::new(),
        }));
        let host = ModelHost::new(Box::new(StubLoader {
            fail_with_adapter: false,
        }));
        let path = dir.path().to_str().unwrap();
        for (ok, busy) in [(false, false), (true, true)] {
            let plan = state
                .finished(ok, path, &Facts::default(), busy, &host)
                .unwrap();
            assert!(!plan.reload);
            assert!(host.engine().is_none());
        }
        let plan = state
            .finished(true, path, &Facts::default(), false, &host)
            .unwrap();
        assert!(plan.reload);
        let verified = host.engine().unwrap();
        let paths = from_spec(&spec).to_bundle_paths(dir.path(), Some(dir.path().join("kv-cache")));
        state.load(&host, paths).unwrap();
        assert!(Arc::ptr_eq(&verified, &host.engine().unwrap()));
    }

    #[cfg(unix)]
    #[test]
    fn new_chat_reuses_only_the_same_live_engine_and_unchanged_files() {
        let dir = tempfile::tempdir().unwrap();
        let spec = make_bundle(
            write_asset(dir.path(), b"base"),
            write_asset(dir.path(), b"projector"),
            None,
        );
        let state = State::default();
        let host = ModelHost::new(Box::new(StubLoader {
            fail_with_adapter: false,
        }));
        let paths = from_spec(&spec).to_bundle_paths(dir.path(), None);
        let load = || state.load_managed(dir.path(), &spec, &[], &host, paths.clone());
        let checks = || state.digest_checks.load(Ordering::Relaxed);
        load().unwrap();
        assert_eq!(checks(), 2);
        load().unwrap();
        assert_eq!(checks(), 2);
        let mut pointer = read_active_pointer(dir.path()).unwrap();
        pointer.cold_reopened = !pointer.cold_reopened;
        write_active_pointer_atomic(dir.path(), &pointer).unwrap();
        load().unwrap();
        assert_eq!(checks(), 4);
        host.unload();
        load().unwrap();
        assert_eq!(checks(), 4);
        let replacement = dir.path().join("changed");
        fs::write(&replacement, b"fake").unwrap();
        fs::rename(replacement, &paths.base_path).unwrap();
        assert!(load().is_err());
        assert!(checks() > 4);
    }

    struct CountingLoader {
        loads: Arc<std::sync::atomic::AtomicUsize>,
        fail_next: Arc<AtomicBool>,
    }

    impl ModelLoader for CountingLoader {
        fn load(&self, paths: &BundlePaths) -> Result<EngineHandle, ModelError> {
            self.loads.fetch_add(1, Ordering::Relaxed);
            if self.fail_next.swap(false, Ordering::SeqCst) {
                return Err(ModelError::Engine("out of memory".to_owned()));
            }
            StubLoader {
                fail_with_adapter: false,
            }
            .load(paths)
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unloaded_model_comes_back_without_being_verified_again() {
        let dir = tempfile::tempdir().unwrap();
        let spec = make_bundle(
            write_asset(dir.path(), b"base"),
            write_asset(dir.path(), b"projector"),
            None,
        );
        let state = State::default();
        let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fail_next = Arc::new(AtomicBool::new(false));
        let host = ModelHost::new(Box::new(CountingLoader {
            loads: Arc::clone(&loads),
            fail_next: Arc::clone(&fail_next),
        }));
        let paths = from_spec(&spec).to_bundle_paths(dir.path(), None);
        let load = || {
            state
                .load_managed(dir.path(), &spec, &[], &host, paths.clone())
                .unwrap();
        };
        let counts = || {
            (
                state.digest_checks.load(Ordering::Relaxed),
                loads.load(Ordering::Relaxed),
            )
        };
        load();
        assert_eq!(counts(), (2, 1));
        for expected in [2, 3] {
            host.unload();
            load();
            assert_eq!(counts(), (2, expected));
            assert!(host.engine().is_some());
        }
        load();
        assert_eq!(counts(), (2, 3));

        host.unload();
        fs::write(&paths.base_path, b"base").unwrap();
        fs::File::options()
            .write(true)
            .open(&paths.base_path)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        load();
        assert_eq!(counts(), (4, 4));

        host.unload();
        fail_next.store(true, Ordering::SeqCst);
        load();
        assert_eq!(counts(), (6, 6));
        assert!(host.engine().is_some());
    }

    #[test]
    fn a_failed_pointer_commit_keeps_the_previous_engine() {
        let dir = tempfile::tempdir().unwrap();
        let spec = make_bundle(
            write_asset(dir.path(), b"base"),
            write_asset(dir.path(), b"projector"),
            None,
        );
        let host = ModelHost::new(Box::new(TextOnlyLoader));
        let previous = host
            .load_verified(from_spec(&spec).to_bundle_paths(dir.path(), None))
            .unwrap();
        fs::create_dir(asset::active_pointer_path(dir.path())).unwrap();
        let error = activate_bundle(dir.path(), &spec, &[], &host).unwrap_err();
        assert!(error.contains("Writing active_bundle.json"));
        assert!(Arc::ptr_eq(&previous, &host.engine().unwrap()));
    }

    #[test]
    fn sha256_matches_fips_test_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn an_unreadable_model_inventory_cannot_trigger_a_download() {
        let file = tempfile::NamedTempFile::new().expect("file in place of a directory");
        let result = State::default().plan(
            file.path().to_str().expect("test path"),
            &wifi(),
            wire::AssistIntent::Download,
            Data::Keep,
        );
        assert!(result.is_err());
    }

    #[test]
    fn digest_diff_plan_quotes_only_missing_and_retains_prior_until_cold_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = write_asset(dir.path(), b"base-weights-v1");
        let mmproj = write_asset(dir.path(), b"mmproj-weights-v1");
        let old_adapter = write_asset(dir.path(), b"adapter-v1");
        let new_adapter_bytes = b"adapter-v2";
        let new_adapter_sha = sha256_bytes(new_adapter_bytes);
        let new_adapter_pin = AssetPin {
            url: format!(
                "https://huggingface.co/x/y/resolve/{}/{new_adapter_sha}.gguf",
                "a".repeat(40)
            ),
            file_name: asset::digest_file_name(&new_adapter_sha),
            sha256: new_adapter_sha.clone(),
            bytes: new_adapter_bytes.len() as u64,
            special_tokens: Vec::new(),
            special_tokens_source: None,
        };

        let host = ModelHost::new(Box::new(StubLoader {
            fail_with_adapter: false,
        }));
        let b1 = make_bundle(base.clone(), mmproj.clone(), Some(old_adapter.clone()));
        let active1 = activate_bundle(dir.path(), &b1, &[], &host).expect("activates v1");
        assert_eq!(
            active1.adapter_sha256.as_deref(),
            Some(old_adapter.sha256.as_str())
        );

        // Plan transition to b2: base and mmproj are already on disk -> only new_adapter is quoted!
        let b2 = make_bundle(base.clone(), mmproj.clone(), Some(new_adapter_pin.clone()));
        let state = State::default();
        let plan = state
            .plan_for_spec(
                &b2,
                &[],
                dir.path().to_str().unwrap(),
                &Facts {
                    network: Network::Wifi,
                    free_bytes: 10_000_000_000,
                    memory_bytes: 6_000_000_000,
                },
                wire::AssistIntent::Update,
                Data::Keep,
            )
            .expect("read model inventory");
        assert_eq!(plan.offer, wire::AssistOffer::Bundle as i32);
        assert_eq!(plan.offer_bytes, new_adapter_pin.bytes);
        assert_eq!(plan.fetch.len(), 1);
        assert_eq!(plan.fetch[0].digest, new_adapter_sha);

        // Land new adapter and activate b2: prior bundle (old_adapter) is retained until cold reopen.
        fs::write(
            asset::digest_path(dir.path(), &new_adapter_sha),
            new_adapter_bytes,
        )
        .unwrap();
        let active2 = activate_bundle(dir.path(), &b2, &[], &host).expect("activates v2");
        assert!(!active2.cold_reopened);
        assert!(active2.prior.is_some());

        let before_reopen = state
            .plan_for_spec(
                &b2,
                &[],
                dir.path().to_str().unwrap(),
                &Facts::default(),
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .expect("read model inventory");
        assert!(
            before_reopen.delete.is_empty(),
            "prior bundle digest is retained across cold reopen"
        );

        // After cold reopen, superseded old_adapter appears in AssistPlan.delete.
        let restarted = State::default();
        restarted.set_dir(dir.path().to_str().unwrap());
        restarted
            .load_managed(
                dir.path(),
                &b2,
                &[],
                &host,
                active2.to_bundle_paths(dir.path(), None),
            )
            .expect("health-checked cold load");
        let after_reopen = state
            .plan_for_spec(
                &b2,
                &[],
                dir.path().to_str().unwrap(),
                &Facts::default(),
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .expect("read model inventory");
        assert_eq!(
            after_reopen.delete,
            vec![asset::digest_file_name(&old_adapter.sha256)]
        );
    }

    fn wifi() -> Facts {
        Facts {
            network: Network::Wifi,
            free_bytes: 10_000_000_000,
            memory_bytes: 6_000_000_000,
        }
    }

    #[test]
    fn a_manifest_newer_than_the_working_bundle_offers_an_update_while_chat_keeps_answering() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = write_asset(dir.path(), b"base-weights-v1");
        let mmproj = write_asset(dir.path(), b"mmproj-weights-v1");
        let held = make_bundle(base, mmproj.clone(), None);
        let host = ModelHost::new(Box::new(StubLoader {
            fail_with_adapter: false,
        }));
        activate_bundle(dir.path(), &held, &[], &host).expect("the held bundle works");

        let newer_sha = sha256_bytes(b"base-weights-v2");
        let newer = make_bundle(
            AssetPin {
                url: format!(
                    "https://huggingface.co/x/y/resolve/{}/{newer_sha}.gguf",
                    "a".repeat(40)
                ),
                file_name: asset::digest_file_name(&newer_sha),
                sha256: newer_sha,
                bytes: 604_000_000,
                special_tokens: Vec::new(),
                special_tokens_source: None,
            },
            mmproj,
            None,
        );
        let state = State::with_manifest(Some(ModelManifest {
            current: newer,
            compatible: vec![held],
        }));
        let plan = state
            .plan(
                dir.path().to_str().unwrap(),
                &wifi(),
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .expect("read model inventory");
        assert_eq!(plan.stand, wire::AssistStand::UsePrevious as i32);
        assert_eq!(plan.offer, wire::AssistOffer::Bundle as i32);
        assert_eq!(plan.offer_bytes, 604_000_000, "only the base is new");
        assert!(!plan.update_needed);
        assert!(
            !plan.load_path.is_empty(),
            "the held bundle is the one loaded"
        );
        assert!(plan.fetch.is_empty(), "a status check starts no download");
    }

    #[test]
    fn restarting_an_incomplete_first_download_offers_only_the_remaining_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("tempdir");
        let base = write_asset(dir.path(), b"current-weights");
        let projection = write_asset(other.path(), b"pending-projection");
        let remaining = projection.bytes;
        let state = State::with_manifest(Some(ModelManifest {
            current: make_bundle(base, projection, None),
            compatible: vec![],
        }));
        let plan = state
            .plan(
                dir.path().to_str().unwrap(),
                &wifi(),
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .expect("read partial download");
        assert_eq!(plan.stand, wire::AssistStand::NeedsModel as i32);
        assert!(!plan.update_needed);
        assert_eq!(plan.offer, wire::AssistOffer::Bundle as i32);
        assert_eq!(plan.offer_bytes, remaining);
        assert!(plan.fetch.is_empty());
    }

    #[test]
    fn a_model_the_release_cannot_use_is_an_update_needed_with_the_whole_bundle_to_fetch() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_asset(dir.path(), b"a-retired-model");
        let plan = State::default()
            .plan(
                dir.path().to_str().unwrap(),
                &wifi(),
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .expect("read model inventory");
        assert_eq!(plan.stand, wire::AssistStand::NeedsModel as i32);
        assert!(plan.update_needed);
        let current = asset::current_bundle();
        let adapter_bytes = current
            .adapter
            .as_ref()
            .map_or(0, |adapter| adapter.asset.bytes);
        assert_eq!(
            plan.offer_bytes,
            current.base.bytes + current.mmproj.bytes + adapter_bytes
        );

        let empty = tempfile::tempdir().expect("tempdir");
        let first = State::default()
            .plan(
                empty.path().to_str().unwrap(),
                &wifi(),
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .expect("read model inventory");
        assert!(
            !first.update_needed,
            "an empty directory is a first download"
        );
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn a_release_build_plans_against_the_committed_manifest_only() {
        assert!(super::super::dev_manifest::wanted().is_none());
        let (target, compatible) = State::default().bundles();
        assert_eq!(&target, asset::current_bundle());
        assert_eq!(compatible.as_slice(), asset::compatible_bundles());
    }

    #[test]
    fn a_verified_prior_survives_a_failed_cold_open() {
        let dir = tempfile::tempdir().unwrap();
        let base = write_asset(dir.path(), b"base");
        let old = make_bundle(
            base.clone(),
            write_asset(dir.path(), b"old-projector"),
            None,
        );
        let next = make_bundle(base, write_asset(dir.path(), b"new-projector"), None);
        let host = ModelHost::new(Box::new(StubLoader {
            fail_with_adapter: false,
        }));
        let first = activate_bundle(dir.path(), &old, &[], &host).unwrap();
        let update = activate_bundle(dir.path(), &next, &[], &host).unwrap();
        assert!(update.prior.is_some());
        let state = State::default();
        let plan = state
            .plan(
                dir.path().to_str().unwrap(),
                &Facts::default(),
                wire::AssistIntent::Status,
                Data::Keep,
            )
            .expect("read model inventory");
        assert!(!plan.reload);
        assert!(read_active_pointer(dir.path()).unwrap().prior.is_some());
        fs::write(
            asset::digest_path(dir.path(), &next.mmproj.sha256),
            b"damaged after activation",
        )
        .unwrap();
        let actual = state
            .load_managed(
                dir.path(),
                &next,
                &[],
                &host,
                update.to_bundle_paths(dir.path(), None),
            )
            .unwrap();
        assert_eq!(actual, first.to_bundle_paths(dir.path(), None));
        let selected = read_active_pointer(dir.path()).unwrap();
        assert!(selected.same_assets(&first) && selected.cold_reopened && selected.prior.is_none());
    }

    #[test]
    fn an_engine_without_visual_discrimination_never_becomes_active() {
        let dir = tempfile::tempdir().unwrap();
        let bad = make_bundle(
            write_asset(dir.path(), b"base"),
            write_asset(dir.path(), b"blind-projector"),
            None,
        );
        let host = ModelHost::new(Box::new(StubLoader {
            fail_with_adapter: false,
        }));
        assert!(activate_bundle(dir.path(), &bad, &[], &host).is_err());
        assert!(read_active_pointer(dir.path()).is_none());
    }

    #[test]
    fn an_engine_that_cannot_run_vision_loads_the_bundle_text_only() {
        let dir = tempfile::tempdir().unwrap();
        let spec = make_bundle(
            write_asset(dir.path(), b"base"),
            write_asset(dir.path(), b"blind-projector"),
            None,
        );
        let host = ModelHost::new(Box::new(TextOnlyLoader));
        assert!(activate_bundle(dir.path(), &spec, &[], &host).is_ok());
        assert!(read_active_pointer(dir.path()).is_some());
    }

    #[test]
    fn bad_adapter_falls_back_to_detached_base_and_mmproj() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = write_asset(dir.path(), b"base-weights");
        let mmproj = write_asset(dir.path(), b"mmproj-weights");
        let bad_adapter = write_asset(dir.path(), b"bad-adapter-weights");
        let spec = make_bundle(base.clone(), mmproj.clone(), Some(bad_adapter));

        let host = ModelHost::new(Box::new(StubLoader {
            fail_with_adapter: true,
        }));
        let active = activate_bundle(dir.path(), &spec, &[], &host).expect("falls back");
        assert_eq!(active.base_sha256, base.sha256);
        assert_eq!(active.mmproj_sha256, mmproj.sha256);
        assert_eq!(
            active.adapter_sha256, None,
            "detached fallback drops bad adapter"
        );
    }
}
