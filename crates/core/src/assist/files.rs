//! Digest-addressed bundle storage, pure digest-diff planning, and whole-bundle atomic activation.
//!
//! Files are stored as `<sha256>.gguf` in `models_dir`. `AssistPlan` quotes only
//! `digests(current) \ digests_on_disk`. `active_bundle.json` is flipped atomically only after
//! SHA-256 verification and a bounded self-test between sessions; the prior working bundle is
//! retained across one successful cold reopen before its superseded digests appear in
//! `AssistPlan.delete`.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::bundle::{
    AssetPin, BundlePlan, BundleSpec, is_sha256_hex, plan_bundle_transition,
};
use centraid_assist::host::ModelHost;
use serde::{Deserialize, Serialize};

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
#[must_use]
pub fn scan_digests(models_dir: &Path) -> BTreeSet<String> {
    let Ok(entries) = fs::read_dir(models_dir) else {
        return BTreeSet::new();
    };
    let mut digests = BTreeSet::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if let Some(stem) = name.strip_suffix(".gguf")
            && is_sha256_hex(stem)
        {
            digests.insert(stem.to_owned());
        }
    }
    digests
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
    let tmp = target.with_extension("json.tmp");
    let encoded = serde_json::to_vec_pretty(pointer)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp, encoded)?;
    fs::rename(&tmp, &target)?;
    Ok(())
}

/// Returns the prior bundle digests that must be retained until one cold reopen succeeds.
#[must_use]
pub fn retained_digests(pointer: Option<&ActiveBundlePointer>) -> BTreeSet<String> {
    let Some(pointer) = pointer else {
        return BTreeSet::new();
    };
    let mut retained = BTreeSet::new();
    if !pointer.cold_reopened
        && let Some(prior) = &pointer.prior
    {
        retained.extend(prior.digests());
    }
    retained
}

/// Marks the active bundle as having survived a cold reopen, releasing the prior rollback bundle
/// so superseded digests become eligible for deletion.
pub fn mark_cold_reopen(models_dir: &Path) -> Option<ActiveBundlePointer> {
    let mut pointer = read_active_pointer(models_dir)?;
    if !pointer.cold_reopened || pointer.prior.is_some() {
        pointer.cold_reopened = true;
        pointer.prior = None;
        let _ = write_active_pointer_atomic(models_dir, &pointer);
    }
    Some(pointer)
}

/// Verifies SHA-256 digests and runs a bounded self-test before atomically flipping
/// `active_bundle.json`.
///
/// On adapter verification or self-test failure, falls back in order:
/// 1. Prior working bundle (if all files exist on disk and pass verification + self-test).
/// 2. Compatible bundle from `compatible` (if all files exist on disk and pass).
/// 3. Detached `(base, mmproj)` with `adapter_sha256: None` (`lora_scale = 0.0`).
///
/// # Errors
/// Returns a diagnostic error if neither the target bundle nor any fallback can be verified.
pub fn activate_bundle(
    models_dir: &Path,
    spec: &BundleSpec,
    compatible: &[BundleSpec],
    host: &ModelHost,
) -> Result<ActiveBundlePointer, String> {
    let existing = read_active_pointer(models_dir);

    let base_ok = verify_asset(models_dir, &spec.base);
    let mmproj_ok = verify_asset(models_dir, &spec.mmproj);

    if base_ok && mmproj_ok {
        if let Some(adapter) = &spec.adapter {
            let adapter_verified = verify_asset(models_dir, &adapter.asset);
            if adapter_verified
                && self_test_passes(
                    models_dir,
                    &spec.base.sha256,
                    &spec.mmproj.sha256,
                    Some(&adapter.asset.sha256),
                    host,
                )
            {
                return commit_pointer(
                    models_dir,
                    existing,
                    ActiveBundlePointer {
                        protocol_hash: spec.protocol_hash.clone(),
                        base_sha256: spec.base.sha256.clone(),
                        mmproj_sha256: spec.mmproj.sha256.clone(),
                        adapter_sha256: Some(adapter.asset.sha256.clone()),
                        prior: None,
                        cold_reopened: false,
                    },
                );
            }
            // Adapter failed SHA-256 or self-test: try prior working bundle or compatible bundle first.
            if let Some(fallback) =
                try_prior_or_compatible(models_dir, existing.as_ref(), compatible, host)
            {
                return commit_pointer(models_dir, existing, fallback);
            }
            // Otherwise fall back to detached (base, mmproj) at lora_scale = 0.0.
            if self_test_passes(
                models_dir,
                &spec.base.sha256,
                &spec.mmproj.sha256,
                None,
                host,
            ) {
                return commit_pointer(
                    models_dir,
                    existing,
                    ActiveBundlePointer {
                        protocol_hash: spec.protocol_hash.clone(),
                        base_sha256: spec.base.sha256.clone(),
                        mmproj_sha256: spec.mmproj.sha256.clone(),
                        adapter_sha256: None,
                        prior: None,
                        cold_reopened: false,
                    },
                );
            }
            return Err(
                "bundle adapter and detached base fallback both failed self-test".to_owned(),
            );
        }

        if self_test_passes(
            models_dir,
            &spec.base.sha256,
            &spec.mmproj.sha256,
            None,
            host,
        ) {
            return commit_pointer(
                models_dir,
                existing,
                ActiveBundlePointer {
                    protocol_hash: spec.protocol_hash.clone(),
                    base_sha256: spec.base.sha256.clone(),
                    mmproj_sha256: spec.mmproj.sha256.clone(),
                    adapter_sha256: None,
                    prior: None,
                    cold_reopened: false,
                },
            );
        }
    }

    if let Some(fallback) = try_prior_or_compatible(models_dir, existing.as_ref(), compatible, host)
    {
        return commit_pointer(models_dir, existing, fallback);
    }

    Err("bundle verification or self-test failed with no working fallback".to_owned())
}

fn try_prior_or_compatible(
    models_dir: &Path,
    existing: Option<&ActiveBundlePointer>,
    compatible: &[BundleSpec],
    host: &ModelHost,
) -> Option<ActiveBundlePointer> {
    if let Some(prev) = existing
        && verify_digest_file(models_dir, &prev.base_sha256)
        && verify_digest_file(models_dir, &prev.mmproj_sha256)
        && prev
            .adapter_sha256
            .as_deref()
            .is_none_or(|sha| verify_digest_file(models_dir, sha))
        && self_test_passes(
            models_dir,
            &prev.base_sha256,
            &prev.mmproj_sha256,
            prev.adapter_sha256.as_deref(),
            host,
        )
    {
        return Some(ActiveBundlePointer {
            prior: None,
            cold_reopened: prev.cold_reopened,
            ..prev.clone()
        });
    }

    for compat in compatible {
        if verify_asset(models_dir, &compat.base)
            && verify_asset(models_dir, &compat.mmproj)
            && compat
                .adapter
                .as_ref()
                .is_none_or(|a| verify_asset(models_dir, &a.asset))
        {
            let adapter_sha = compat.adapter.as_ref().map(|a| a.asset.sha256.as_str());
            if self_test_passes(
                models_dir,
                &compat.base.sha256,
                &compat.mmproj.sha256,
                adapter_sha,
                host,
            ) {
                return Some(ActiveBundlePointer {
                    protocol_hash: compat.protocol_hash.clone(),
                    base_sha256: compat.base.sha256.clone(),
                    mmproj_sha256: compat.mmproj.sha256.clone(),
                    adapter_sha256: adapter_sha.map(str::to_owned),
                    prior: None,
                    cold_reopened: false,
                });
            }
        }
    }
    None
}

fn commit_pointer(
    models_dir: &Path,
    existing: Option<ActiveBundlePointer>,
    mut next: ActiveBundlePointer,
) -> Result<ActiveBundlePointer, String> {
    if let Some(prev) = existing
        && !prev.same_assets(&next)
    {
        next.prior = Some(Box::new(ActiveBundlePointer {
            prior: None,
            cold_reopened: true,
            ..prev
        }));
        next.cold_reopened = false;
    }
    write_active_pointer_atomic(models_dir, &next)
        .map_err(|e| format!("writing active_bundle.json: {e}"))?;
    Ok(next)
}

fn verify_asset(models_dir: &Path, pin: &AssetPin) -> bool {
    verify_digest_file(models_dir, &pin.sha256)
}

fn verify_digest_file(models_dir: &Path, expected_sha256: &str) -> bool {
    let path = asset::digest_path(models_dir, expected_sha256);
    sha256_file(&path).is_ok_and(|actual| actual == expected_sha256)
}

fn self_test_passes(
    models_dir: &Path,
    base_sha: &str,
    mmproj_sha: &str,
    adapter_sha: Option<&str>,
    host: &ModelHost,
) -> bool {
    if !host.has_engine() {
        return true;
    }
    let paths = asset::bundle_paths(models_dir, base_sha, mmproj_sha, adapter_sha, None);
    host.self_test(&paths)
        .is_ok_and(|report| report.text_ok && report.vision_ok)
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

/// Core state remembered between `AssistPlanRequest`, `AssistFinishedRequest`, and `AssistOpenedRequest`.
#[derive(Default)]
pub struct State {
    cellular_ok: AtomicBool,
    reload_pending: AtomicBool,
    models_dir: Mutex<String>,
}

impl State {
    pub fn set_dir(&self, dir: &str) {
        if !dir.is_empty() {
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

    pub fn mark_reload_pending(&self, turn_running: bool) -> bool {
        if turn_running {
            self.reload_pending.store(true, Ordering::SeqCst);
            false
        } else {
            true
        }
    }

    pub fn take_reload(&self, turn_running: bool) -> bool {
        !turn_running && self.reload_pending.swap(false, Ordering::SeqCst)
    }

    /// Computes a pure digest-diff [`wire::AssistPlan`] for `target` against `models_dir`.
    #[must_use]
    pub fn plan_for_spec(
        &self,
        target: &BundleSpec,
        compatible: &[BundleSpec],
        models_dir: &str,
        facts: &Facts,
        intent: wire::AssistIntent,
        data: Data,
    ) -> wire::AssistPlan {
        self.set_dir(models_dir);
        let dir = Path::new(models_dir);
        let on_disk = scan_digests(dir);
        let pointer = read_active_pointer(dir);
        let retained = retained_digests(pointer.as_ref());
        let transition: BundlePlan = plan_bundle_transition(target, &on_disk, &retained);

        let active_usable = pointer.as_ref().is_some_and(|p| {
            on_disk.contains(&p.base_sha256) && on_disk.contains(&p.mmproj_sha256)
        });
        let compat_on_disk = compatible
            .iter()
            .find(|c| on_disk.contains(&c.base.sha256) && on_disk.contains(&c.mmproj.sha256));

        let (stand, load_path, update_needed) = if transition.ready {
            (
                wire::AssistStand::UseCurrent,
                asset::digest_path(dir, &target.base.sha256)
                    .to_string_lossy()
                    .into_owned(),
                false,
            )
        } else if active_usable {
            let base = &pointer.as_ref().expect("checked").base_sha256;
            (
                wire::AssistStand::UsePrevious,
                asset::digest_path(dir, base).to_string_lossy().into_owned(),
                false,
            )
        } else if let Some(compat) = compat_on_disk {
            (
                wire::AssistStand::UsePrevious,
                asset::digest_path(dir, &compat.base.sha256)
                    .to_string_lossy()
                    .into_owned(),
                false,
            )
        } else {
            (
                wire::AssistStand::NeedsModel,
                String::new(),
                !on_disk.is_empty(),
            )
        };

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
            load_path,
            offer: offer as i32,
            offer_bytes,
            delete,
            fetch: Vec::new(),
            refusal: wire::AssistPlanRefusal::Unspecified as i32,
            need_bytes: 0,
            free_bytes: 0,
            reload: false,
            update_needed,
            mock: false,
        };

        if transition.fetch.is_empty() {
            return plan;
        }
        if facts.too_little_memory() {
            plan.refusal = wire::AssistPlanRefusal::NoMemory as i32;
            return plan;
        }
        if facts.too_little_space(transition.fetch_bytes) {
            plan.refusal = wire::AssistPlanRefusal::NoSpace as i32;
            plan.need_bytes = transition.fetch_bytes;
            plan.free_bytes = facts.free_bytes;
            return plan;
        }
        if !matches!(
            intent,
            wire::AssistIntent::Download | wire::AssistIntent::Update
        ) {
            return plan;
        }
        let allow = match data {
            Data::Allow => true,
            Data::WaitForWifi => false,
            Data::Keep => self.cellular_ok(),
        };
        let first = stand == wire::AssistStand::NeedsModel;
        if first && facts.network == Network::Cellular && !allow && data == Data::Keep {
            plan.refusal = wire::AssistPlanRefusal::AskMobileData as i32;
            return plan;
        }
        self.note_cellular(allow);
        let waits = !allow && matches!(facts.network, Network::Cellular | Network::Offline);
        plan.fetch = transition
            .fetch
            .iter()
            .map(|pin| file_of(pin, allow, waits))
            .collect();
        plan
    }

    /// Computes a digest-diff plan against the committed `model.json`.
    #[must_use]
    pub fn plan(
        &self,
        models_dir: &str,
        facts: &Facts,
        intent: wire::AssistIntent,
        data: Data,
    ) -> wire::AssistPlan {
        self.plan_for_spec(
            asset::current_bundle(),
            asset::compatible_bundles(),
            models_dir,
            facts,
            intent,
            data,
        )
    }

    /// Handles `AssistFinishedRequest`: activates bundle if all digests are present and verified,
    /// deferring reload if a turn is currently running.
    #[must_use]
    pub fn finished(
        &self,
        ok: bool,
        models_dir: &str,
        facts: &Facts,
        turn_running: bool,
        host: &ModelHost,
    ) -> wire::AssistPlan {
        self.set_dir(models_dir);
        let target = asset::current_bundle();
        let compat = asset::compatible_bundles();
        let mut plan = self.plan_for_spec(
            target,
            compat,
            models_dir,
            facts,
            wire::AssistIntent::Status,
            Data::Keep,
        );
        if ok && plan.offer == wire::AssistOffer::Unspecified as i32 {
            let dir = Path::new(models_dir);
            if let Ok(active) = activate_bundle(dir, target, compat, host) {
                let reload_now = self.mark_reload_pending(turn_running);
                plan.reload = reload_now;
                plan.load_path = if reload_now {
                    asset::digest_path(dir, &active.base_sha256)
                        .to_string_lossy()
                        .into_owned()
                } else {
                    String::new()
                };
            }
        }
        plan
    }

    /// Handles `AssistOpenedRequest`: marks cold reopen (releasing prior rollback bundle) and
    /// drains any deferred reload.
    #[must_use]
    pub fn opened(&self, models_dir: &str, turn_running: bool) -> wire::AssistPlan {
        self.set_dir(models_dir);
        let dir = Path::new(models_dir);
        let _ = mark_cold_reopen(dir);
        let mut plan = self.plan(
            models_dir,
            &Facts::default(),
            wire::AssistIntent::Status,
            Data::Keep,
        );
        plan.reload = self.take_reload(turn_running);
        if !plan.reload {
            plan.load_path = String::new();
        }
        plan
    }
}

// ---------------------------------------------------------------------------
// Self-contained FIPS 180-4 SHA-256 (avoids adding `sha2` crate dependency).
// ---------------------------------------------------------------------------

const K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Sha256 {
    const fn new() -> Self {
        Self {
            state: [
                0x6a09_e667,
                0xbb67_ae85,
                0x3c6e_f372,
                0xa54f_f53a,
                0x510e_527f,
                0x9b05_688c,
                0x1f83_d9ab,
                0x5be0_cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let mut pad = [0u8; 64];
        pad[0] = 0x80;
        let pad_len = if self.buf_len < 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        let total = self.total_bits;
        self.update(&pad[..pad_len.min(64)]);
        if pad_len > 64 {
            self.update(&[0u8; 64][..pad_len - 64]);
        }
        let len_bytes = total.to_be_bytes();
        // Append bit length without altering total_bits.
        self.buf[56..64].copy_from_slice(&len_bytes);
        let block = self.buf;
        self.compress(&block);
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        hex::encode(out)
    }
}

/// Computes lowercase hex SHA-256 of an in-memory byte slice.
#[must_use]
pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize_hex()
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
    Ok(h.finalize_hex())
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
        fail_with_adapter: bool,
    }

    impl Model for StubModel {
        fn generate(
            &self,
            _request: &GenerateRequest,
            _on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            if self.has_adapter && self.fail_with_adapter {
                return Err(ModelError::Engine("bad adapter weights".to_owned()));
            }
            Ok(GenerateOutput {
                text: "ok".to_owned(),
                decision_prob: Some(0.99),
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
                fail_with_adapter: self.fail_with_adapter,
            }))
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
        let plan = state.plan_for_spec(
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
        );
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

        let before_reopen = state.plan_for_spec(
            &b2,
            &[],
            dir.path().to_str().unwrap(),
            &Facts::default(),
            wire::AssistIntent::Status,
            Data::Keep,
        );
        assert!(
            before_reopen.delete.is_empty(),
            "prior bundle digest is retained across cold reopen"
        );

        // After cold reopen, superseded old_adapter appears in AssistPlan.delete.
        mark_cold_reopen(dir.path()).expect("marks cold reopen");
        let after_reopen = state.plan_for_spec(
            &b2,
            &[],
            dir.path().to_str().unwrap(),
            &Facts::default(),
            wire::AssistIntent::Status,
            Data::Keep,
        );
        assert_eq!(
            after_reopen.delete,
            vec![asset::digest_file_name(&old_adapter.sha256)]
        );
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
