use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::{self, BackupKeys, Class, Name, PlaintextHash};
use centraid_vault::Vault;
use centraid_vault::backup::PlaneError;
use centraid_vault::backup::content;
use centraid_vault::backup::restore::{Restore, RestoreError};
use centraid_vault::backup::state::{DeviceState, Gateway as Destination};
use centraid_vault::backup::store::{NAMES_PER_CALL, Refusal, Store, StoreError};
use centraid_vault::backup::tree::{self, BlobSetItem};

use super::drive::Conditions;
use super::link::GatewayStore;
use super::{Keyring, Plane, plane_error};
use crate::error::{CoreError, Result};
use crate::handle::{Cancellation, HandleState as Handle};

/// How many files a check opens per device.
pub const SAMPLE_FILES: usize = 40;

/// The largest file a check opens, and the most bytes it opens per device: a sample is the point.
pub const SAMPLE_FILE_MAX_BYTES: u64 = 8 << 20;
pub const SAMPLE_TOTAL_MAX_BYTES: u64 = 128 << 20;

/// What the scratch copy may take beyond the vault's own size.
pub const SCRATCH_HEADROOM_BYTES: u64 = 64 << 20;

/// Free space a check needs for a vault file of `vault_len` bytes: the copy, a tenth for the
/// journal the ladder may write, and the headroom.
#[must_use]
pub const fn scratch_budget(vault_len: u64) -> u64 {
    vault_len
        .saturating_add(vault_len / 10)
        .saturating_add(SCRATCH_HEADROOM_BYTES)
}

/// How far the check in hand has got, readable while it runs.
#[derive(Debug, Default)]
pub struct Progress {
    running: std::sync::atomic::AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
    device: Mutex<(String, String)>,
    /// The member asked for the check to stop (`CheckBackupRequest.stop`).
    stop: std::sync::atomic::AtomicBool,
}

impl Progress {
    /// Ask the running check to stop at its next step.
    pub fn ask_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Whether a stop was asked of the check in hand.
    #[must_use]
    pub fn stop_asked(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// A new check starts unstopped.
    pub fn reset(&self) {
        self.stop.store(false, Ordering::SeqCst);
    }

    /// Whether to go on: the core's own cancellation and the member's stop both end it.
    fn halt(&self, cancellation: &Cancellation) -> Result<()> {
        cancellation.check()?;
        if self.stop.load(Ordering::SeqCst) {
            return Err(CoreError::Cancelled { request_id: 0 });
        }
        Ok(())
    }

    fn begin(&self, destination: &Destination) {
        self.done.store(0, Ordering::SeqCst);
        self.total.store(1, Ordering::SeqCst);
        *self
            .device
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            (destination.gateway_id.clone(), destination.label.clone());
        self.running.store(true, Ordering::SeqCst);
    }

    fn step(&self) {
        self.done.fetch_add(1, Ordering::SeqCst);
    }

    fn plan(&self, parts: u64) {
        self.total.store(parts.saturating_add(1), Ordering::SeqCst);
    }

    fn end(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// The reading, as the wire carries it.
    #[must_use]
    pub fn read(&self) -> wire::CheckProgress {
        let (gateway_id, label) = self
            .device
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        wire::CheckProgress {
            running: self.running.load(Ordering::SeqCst),
            gateway_id,
            label,
            done: self.done.load(Ordering::SeqCst),
            total: self.total.load(Ordering::SeqCst),
        }
    }
}

type Verdict = wire::device_check::Verdict;
type NotRun = wire::device_check::NotRun;

fn not_run(destination: &Destination, why: NotRun) -> wire::DeviceCheck {
    wire::DeviceCheck {
        gateway_id: destination.gateway_id.clone(),
        label: destination.label.clone(),
        verdict: Verdict::NotRun as i32,
        not_run: why as i32,
        ..Default::default()
    }
}

pub(crate) fn skipped(
    request: &wire::CheckBackupRequest,
    paired: Option<&Destination>,
    reason: NotRun,
) -> wire::CheckBackupResponse {
    let device = match paired {
        Some(destination)
            if request.gateway_id.is_empty() || destination.gateway_id == request.gateway_id =>
        {
            not_run(destination, reason)
        }
        _ if !request.gateway_id.is_empty() => wire::DeviceCheck {
            gateway_id: request.gateway_id.clone(),
            verdict: Verdict::NotRun as i32,
            not_run: NotRun::NotPaired as i32,
            ..Default::default()
        },
        _ => return wire::CheckBackupResponse::default(),
    };
    wire::CheckBackupResponse {
        devices: vec![device],
        progress: None,
    }
}

/// Check the paired gateway if it matches the request.
///
/// # Errors
/// A core without keys or without a paired device; the ledger's refusal. A device that cannot be
/// checked is a [`wire::DeviceCheck`] that says so, not an error.
pub(crate) fn run(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::CheckBackupRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: &Cancellation,
    progress: &Progress,
) -> Result<wire::CheckBackupResponse> {
    let checked_at_ms = handle.with_vault(|vault| Ok(vault.clock().now_ms()))?;
    let plane = handle.plane();
    let ledger = plane.state()?;
    let Some(destination) = ledger
        .paired_gateway()
        .map_err(plane_error)?
        .filter(|d| request.gateway_id.is_empty() || d.gateway_id == request.gateway_id)
    else {
        return Ok(skipped(request, None, NotRun::NotPaired));
    };
    ledger
        .clear_check(&destination.gateway_id)
        .map_err(plane_error)?;
    let rule = match wire::TransferRule::try_from(request.rule) {
        Ok(wire::TransferRule::Unspecified) | Err(_) => wire::TransferRule::WifiOnly,
        Ok(rule) => rule,
    };
    let conditions = Conditions {
        rule,
        metered: request.metered,
        charging: false,
        asked: false,
        exclude_videos: request.exclude_videos,
    };
    let device = if progress.halt(cancellation).is_err() {
        not_run(&destination, NotRun::Stopped)
    } else if request.metered && !conditions.policy().allows(Class::Originals, false) {
        not_run(&destination, NotRun::WaitingForWifi)
    } else {
        progress.begin(&destination);
        let checked = Checking {
            plane,
            keyring,
            request,
            runtime,
            cancellation,
            progress,
            ledger: &ledger,
            checked_at_ms,
        }
        .one(&destination);
        progress.end();
        // Page writes are provisional until the whole check succeeds.
        if !matches!(&checked, Ok(device) if device.verdict == Verdict::Opens as i32) {
            ledger
                .clear_check(&destination.gateway_id)
                .map_err(plane_error)?;
        }
        match checked {
            Ok(device) => {
                keep_verdict(&ledger, &device, checked_at_ms)?;
                device
            }
            Err(CoreError::Cancelled { .. }) => not_run(&destination, NotRun::Stopped),
            Err(error) => return Err(error),
        }
    };
    Ok(wire::CheckBackupResponse {
        devices: vec![device],
        progress: None,
    })
}

/// What the check found, unless it could not say: a gateway that did not answer proves nothing about
/// the backup it holds, so the verdict before it stands.
fn keep_verdict(ledger: &DeviceState, device: &wire::DeviceCheck, at_ms: i64) -> Result<()> {
    if matches!(
        Verdict::try_from(device.verdict),
        Ok(Verdict::NotRun | Verdict::Unspecified) | Err(_)
    ) {
        return Ok(());
    }
    ledger
        .update_gateway_notes(&device.gateway_id, |notes| {
            notes.verdict_ms = u64::try_from(at_ms).unwrap_or(0);
            notes.verdict_damaged = device.verdict != Verdict::Opens as i32;
        })
        .map_err(plane_error)
}

/// The scratch copy's directory, removed when it goes out of scope.
struct Scratch(PathBuf);

impl Scratch {
    fn make(plane: &Plane, gateway_id: &str) -> Result<Self> {
        let dir = plane.scratch_dir().join(format!("check-{gateway_id}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|error| CoreError::Invariant {
            context: format!("making {}: {error}", dir.display()),
        })?;
        Ok(Self(dir))
    }

    fn file(&self) -> PathBuf {
        self.0.join("check.db")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Why the backup could not be read, when the error is about the gateway and not about the copy.
fn unread(error: &StoreError) -> Option<NotRun> {
    match error {
        StoreError::Unreachable(_) | StoreError::Untrusted(_) => Some(NotRun::DidNotAnswer),
        StoreError::Refused(Refusal::Unauthorized) => Some(NotRun::PairAgain),
        StoreError::Refused(_) => Some(NotRun::DidNotAnswer),
        StoreError::GatewayOld { .. } => Some(NotRun::TooOld),
        StoreError::Moved { .. } => Some(NotRun::Moved),
        StoreError::Damaged(_)
        | StoreError::HeadConflict { .. }
        | StoreError::Missing(_)
        | StoreError::Io(_) => None,
    }
}

/// [`unread`], or the core's own error.
fn unread_or(destination: &Destination, error: StoreError) -> Result<wire::DeviceCheck> {
    unread(&error).map_or_else(
        || Err(super::store_error(error)),
        |why| Ok(not_run(destination, why)),
    )
}

struct Checking<'a> {
    plane: &'a Plane,
    keyring: &'a Keyring,
    request: &'a wire::CheckBackupRequest,
    runtime: &'a tokio::runtime::Handle,
    cancellation: &'a Cancellation,
    progress: &'a Progress,
    ledger: &'a DeviceState,
    checked_at_ms: i64,
}

impl Checking<'_> {
    fn one(&self, destination: &Destination) -> Result<wire::DeviceCheck> {
        let Self {
            plane,
            keyring,
            runtime,
            cancellation,
            progress,
            ..
        } = self;
        // A GATEWAY THE SHELL HOLDS NO TOKEN FOR is one to pair again: it cannot be read.
        let Some(token) = plane.tokens().get(&destination.gateway_id).copied() else {
            return Ok(not_run(destination, NotRun::PairAgain));
        };
        let mut store = GatewayStore::for_gateway(
            destination,
            token,
            keyring.vault.identity.signing(),
            runtime,
        )?;
        store.set_cancellation(Some((*cancellation).clone()));
        let head = match store.head() {
            Ok(Some(head)) => head,
            Ok(None) => return Ok(not_run(destination, NotRun::NoBackupYet)),
            Err(error) => return unread_or(destination, error),
        };
        // THE STATED BUDGET: the copy needs about the vault's own size.
        let vault_len = std::fs::metadata(&plane.vault_file).map_or(0, |m| m.len());
        if plane.free_bytes() < scratch_budget(vault_len) {
            return Ok(not_run(destination, NotRun::NeedsSpace));
        }
        let scratch = Scratch::make(plane, &destination.gateway_id)?;
        progress.halt(cancellation)?;

        // THE NEWEST BACKUP FIRST; when it will not open, the older ones, newest first, so the
        // member is told what is still good.
        let mut order = vec![(head.name, head.taken_at_ms)];
        let mut older = match store.snapshots() {
            Ok(snapshots) => snapshots,
            Err(error) => return unread_or(destination, error),
        };
        older.sort_by_key(|entry| std::cmp::Reverse(entry.taken_at_ms));
        order.extend(
            older
                .into_iter()
                .filter(|entry| entry.name != head.name)
                .map(|entry| (entry.name, entry.taken_at_ms)),
        );
        let newest_ms = i64::try_from(head.taken_at_ms).unwrap_or(0);
        for (at, (name, taken_ms)) in order.into_iter().enumerate() {
            progress.halt(cancellation)?;
            let _ = std::fs::remove_file(scratch.file());
            let copy = open_copy(
                &store,
                &keyring.backup,
                &name,
                &scratch.file(),
                self.request.exclude_videos,
                self.request.metered,
            );
            // A STOP IS NOT A FAILURE: whatever the copy said, the member's stop is the answer.
            progress.halt(cancellation)?;
            match copy {
                Ok(files) if at == 0 => {
                    progress.step();
                    return self.files_of(destination, &store, &name, newest_ms, files);
                }
                // THE NEWEST WOULD NOT OPEN and an older one does: the member is told both.
                Ok(_) => {
                    return Ok(wire::DeviceCheck {
                        gateway_id: destination.gateway_id.clone(),
                        label: destination.label.clone(),
                        verdict: Verdict::WontOpen as i32,
                        snapshot_ms: newest_ms,
                        older_snapshot_ms: i64::try_from(taken_ms).unwrap_or(0),
                        ..Default::default()
                    });
                }
                Err(CheckFailed::Unread(why)) => return Ok(not_run(destination, why)),
                Err(CheckFailed::Wont(why)) => {
                    if at == 0 {
                        self.free_damaged_records(destination, &store, &name)?;
                    }
                    let why = why.replace(&scratch.0.display().to_string(), "<scratch>");
                    tracing::warn!(error = %why, newest = at == 0, "a backup would not open in the check");
                }
            }
        }
        // NOTHING THE DEVICE HOLDS OPENS.
        Ok(wire::DeviceCheck {
            gateway_id: destination.gateway_id.clone(),
            label: destination.label.clone(),
            verdict: Verdict::WontOpen as i32,
            snapshot_ms: newest_ms,
            ..Default::default()
        })
    }
}

impl Checking<'_> {
    /// THE NEWEST BACKUP DOES NOT OPEN: every stored piece of its records that does not is freed at
    /// the gateway and what the gateway acknowledged is withdrawn, so the pieces are sent again.
    fn free_damaged_records(
        &self,
        destination: &Destination,
        store: &GatewayStore,
        newest: &Name,
    ) -> Result<()> {
        let keys = &self.keyring.backup;
        if let Some(root) = super::status::node_ref(self.ledger, keys, newest) {
            let walked = tree::visit_records(
                self.ledger,
                &root,
                tree::WalkMode::Records,
                &mut |reference| {
                    let _memory = content::MemoryBudget::acquire(content::SEAL_RESERVATION_BYTES)?;
                    let opens = match store.get_owned(&reference.name) {
                        Ok(object) => sealed::open_records(keys, reference, &object).is_ok(),
                        Err(error) if unread(&error).is_some() => return Err(error.into()),
                        Err(_) => false,
                    };
                    if !opens {
                        mark_damaged(store, Some(reference.name));
                    }
                    Ok(true)
                },
            );
            if let Err(error) = walked {
                tracing::warn!(%error, "not every damaged record could be freed");
            }
        }
        self.ledger
            .withdraw(&destination.gateway_id)
            .map_err(plane_error)
    }
}

enum CheckFailed {
    /// The device could not be read.
    Unread(NotRun),
    /// The snapshot would not open.
    Wont(String),
}

fn wont(error: impl std::fmt::Display) -> CheckFailed {
    CheckFailed::Wont(error.to_string())
}

fn failed(error: &PlaneError) -> CheckFailed {
    match error {
        PlaneError::Store(store) => unread(store).map_or_else(|| wont(error), CheckFailed::Unread),
        error => wont(error),
    }
}

fn in_scope(row: &centraid_vault::backup::state::BlobRow, metered: bool) -> bool {
    row.must_backup && !(metered && row.forbid_metered)
}

fn open_copy(
    store: &GatewayStore,
    keys: &BackupKeys,
    name: &Name,
    file: &Path,
    exclude_videos: bool,
    metered: bool,
) -> std::result::Result<SnapshotFiles, CheckFailed> {
    let stores: [&dyn Store; 1] = [store];
    let restore = match Restore::open(keys, &stores, name) {
        Ok(restore) => restore,
        Err(error) => return Err(failed(&error)),
    };
    match restore.records(file) {
        Ok(_) => {}
        Err(RestoreError::Plane(error)) => return Err(failed(&error)),
        Err(error) => return Err(wont(error)),
    }
    let vault = Vault::open(file).map_err(wont)?;
    let state = DeviceState::check_inventory(&vault, exclude_videos).map_err(wont)?;
    vault.close().map_err(wont)?;
    let mut page = state.blob_page(None, 500).map_err(wont)?;
    let mut offset = 0;
    let mut stats = InventoryStats::default();
    let visited = restore.visit_entries(&mut |entry| {
        if offset == page.len() {
            let after = page.last().map(|row| row.hash);
            page = state.blob_page(after.as_ref(), 500)?;
            offset = 0;
        }
        let row = page.get(offset).ok_or_else(|| PlaneError::Invariant {
            context: "the signed BlobSet contains an extra blob".to_owned(),
        })?;
        if entry.h != row.hash || entry.size != row.size {
            return Err(PlaneError::Invariant {
                context: "the signed BlobSet differs from restored records".to_owned(),
            });
        }
        if in_scope(row, metered) {
            stats.small += u64::from(entry.size > 0 && entry.size <= SAMPLE_FILE_MAX_BYTES);
            stats.whole_large += u64::from(
                entry.size > SAMPLE_FILE_MAX_BYTES && entry.size <= LARGE_WHOLE_MAX_BYTES,
            );
            stats.manifests += u64::from(entry.size > sealed::CHUNK_BYTES as u64);
        }
        offset += 1;
        Ok(())
    });
    if let Err(error) = visited {
        return Err(failed(&error));
    }
    let after = page.last().map(|row| row.hash);
    if offset != page.len() || !state.blob_page(after.as_ref(), 1).map_err(wont)?.is_empty() {
        return Err(wont(
            "the signed BlobSet is shorter than the restored records",
        ));
    }
    Ok(SnapshotFiles {
        state,
        stats,
        metered,
    })
}

#[derive(Default)]
struct InventoryStats {
    small: u64,
    whole_large: u64,
    manifests: u64,
}

struct SnapshotFiles {
    metered: bool,
    state: DeviceState,
    stats: InventoryStats,
}

struct Listed {
    entry: BlobSetItem,
    chunks: Vec<PlaintextHash>,
    missing: bool,
    damaged: bool,
    // Field order releases the chunk list before its reservation.
    _manifest_memory: Option<content::MemoryBudget>,
}

impl Listed {
    fn chunk_size(&self, index: usize) -> u64 {
        self.entry
            .size
            .saturating_sub((index as u64).saturating_mul(sealed::CHUNK_BYTES as u64))
            .min(sealed::CHUNK_BYTES as u64)
    }
}

/// Maximum size of one whole large original verified end-to-end during a check.
pub const LARGE_WHOLE_MAX_BYTES: u64 = 128 << 20;

/// How many chunks to sample per large file (> SAMPLE_FILE_MAX_BYTES) within the byte budget.
pub const LARGE_CHUNKS_PER_FILE: usize = 2;

struct Samples {
    whole: BTreeSet<PlaintextHash>,
    remaining: u64,
    random: usize,
    rotation: usize,
    planned: u64,
}

impl Samples {
    fn of(metadata: &SnapshotFiles, rotation: usize) -> Result<Self> {
        let random = usize::try_from(rand::random::<u64>()).unwrap_or(0);
        let want = metadata.stats.small.min(SAMPLE_FILES as u64);
        let stride = if want == 0 {
            1
        } else {
            metadata.stats.small / want
        };
        let offset = (random as u64) % stride;
        let target_large = if metadata.stats.whole_large == 0 {
            0
        } else {
            (rotation as u64) % metadata.stats.whole_large
        };
        let (mut small_at, mut large_at) = (0_u64, 0_u64);
        let (mut small_bytes, mut small_full) = (0_u64, false);
        let mut small = Vec::with_capacity(SAMPLE_FILES);
        let mut large = None;
        let mut after = None;
        loop {
            let page = metadata
                .state
                .blob_page(after.as_ref(), 500)
                .map_err(plane_error)?;
            if page.is_empty() {
                break;
            }
            after = page.last().map(|row| row.hash);
            for row in page
                .into_iter()
                .filter(|row| in_scope(row, metadata.metered))
            {
                let entry = BlobSetItem {
                    h: row.hash,
                    size: row.size,
                };
                if entry.size > 0 && entry.size <= SAMPLE_FILE_MAX_BYTES {
                    if !small_full
                        && small_at >= offset
                        && (small_at - offset).is_multiple_of(stride)
                        && (small_at - offset) / stride < want
                    {
                        if entry.size > SAMPLE_TOTAL_MAX_BYTES - small_bytes {
                            small_full = true;
                        } else {
                            small_bytes += entry.size;
                            small.push(entry);
                        }
                    }
                    small_at += 1;
                }
                if entry.size > SAMPLE_FILE_MAX_BYTES && entry.size <= LARGE_WHOLE_MAX_BYTES {
                    if large_at == target_large {
                        large = Some(entry);
                    }
                    large_at += 1;
                }
            }
        }
        let mut samples = Self {
            whole: BTreeSet::new(),
            remaining: SAMPLE_TOTAL_MAX_BYTES,
            random,
            rotation,
            planned: metadata.stats.manifests,
        };
        if let Some(large) = large {
            samples.keep_whole(&large);
        }
        for entry in small {
            if entry.size <= samples.remaining {
                samples.keep_whole(&entry);
            }
        }
        Ok(samples)
    }

    fn keep_whole(&mut self, entry: &BlobSetItem) {
        self.whole.insert(entry.h);
        self.remaining -= entry.size;
        self.planned += content::chunk_count(entry.size).max(1);
    }

    fn chunks(&mut self, file: &Listed, at: usize) -> Vec<usize> {
        if file.entry.size <= SAMPLE_FILE_MAX_BYTES || self.whole.contains(&file.entry.h) {
            return Vec::new();
        }
        let count = usize::try_from(content::chunk_count(file.entry.size)).unwrap_or(usize::MAX);
        let want = LARGE_CHUNKS_PER_FILE.min(count);
        let mut indices = Vec::with_capacity(want);
        for k in 0..want {
            let index = self
                .rotation
                .wrapping_add(at)
                .wrapping_add(k * (count / want.max(1)).max(1))
                .wrapping_add(self.random)
                % count;
            let size = file.chunk_size(index);
            if !indices.contains(&index) && size <= self.remaining {
                self.remaining -= size;
                indices.push(index);
            }
        }
        self.planned += indices.len() as u64;
        indices
    }
}

impl Checking<'_> {
    fn files_of(
        &self,
        destination: &Destination,
        store: &GatewayStore,
        head_name: &Name,
        snapshot_ms: i64,
        metadata: SnapshotFiles,
    ) -> Result<wire::DeviceCheck> {
        let Self {
            keyring,
            cancellation,
            progress,
            ledger,
            ..
        } = self;
        let keys = &keyring.backup;
        let mut samples = Samples::of(
            &metadata,
            usize::try_from(destination.sample_counter).unwrap_or(0),
        )?;
        progress.plan(samples.planned);
        let (mut opened, mut sampled, mut checked_bytes) = (0_u64, 0_u64, 0_u64);
        let (mut missing_files, mut files_held, mut damaged) = (0_u64, 0_u64, 0_u64);
        let mut after = None;
        let mut at = 0;
        loop {
            progress.halt(cancellation)?;
            let page = metadata
                .state
                .blob_page(after.as_ref(), 500)
                .map_err(plane_error)?;
            if page.is_empty() {
                break;
            }
            after = page.last().map(|row| row.hash);
            let files: Vec<_> = page
                .into_iter()
                .filter(|row| in_scope(row, metadata.metered))
                .map(|row| Listed {
                    entry: BlobSetItem {
                        h: row.hash,
                        size: row.size,
                    },
                    chunks: Vec::new(),
                    missing: false,
                    damaged: false,
                    _manifest_memory: None,
                })
                .collect();
            if files.is_empty() {
                continue;
            }
            let names: Vec<_> = files
                .iter()
                .map(|file| blob_name(keys, &file.entry))
                .collect();
            let absent: BTreeSet<_> = match store.exists(&names) {
                Ok(missing) => missing.into_iter().collect(),
                Err(error) => return unread_or(destination, error),
            };
            let mut present = Vec::with_capacity(files.len());
            for mut file in files {
                file.missing = absent.contains(&blob_name(keys, &file.entry));
                let indices = samples.chunks(&file, at);
                at += 1;
                progress.plan(samples.planned);
                progress.halt(cancellation)?;
                if !file.missing {
                    if file.entry.size <= sealed::CHUNK_BYTES as u64 {
                        file.chunks.push(file.entry.h);
                    } else {
                        let mut memory =
                            content::MemoryBudget::acquire(content::SEAL_RESERVATION_BYTES)
                                .map_err(plane_error)?;
                        let name = blob_name(keys, &file.entry);
                        match store.get_owned(&name) {
                            Ok(object) => match sealed::open_blob_manifest_owned(
                                keys,
                                &file.entry.h,
                                file.entry.size,
                                object,
                            ) {
                                Ok(manifest) => file.chunks = manifest.chunk_hashes,
                                Err(_) => file.damaged = true,
                            },
                            Err(StoreError::Missing(_)) => file.missing = true,
                            Err(error) => match unread(&error) {
                                Some(why) => return Ok(not_run(destination, why)),
                                None => file.damaged = true,
                            },
                        }
                        progress.step();
                        memory
                            .resize(file.chunks.capacity() * std::mem::size_of::<PlaintextHash>())
                            .map_err(plane_error)?;
                        file._manifest_memory = Some(memory);
                        if file.damaged {
                            mark_damaged(store, Some(name));
                        }
                        for batch in file.chunks.chunks(NAMES_PER_CALL) {
                            progress.halt(cancellation)?;
                            let names: Vec<_> = batch
                                .iter()
                                .map(|hash| sealed::chunk_name(keys, hash))
                                .collect();
                            match store.exists(&names) {
                                Ok(missing) => file.missing |= !missing.is_empty(),
                                Err(error) => return unread_or(destination, error),
                            }
                        }
                    }
                }
                // A FILE THAT NEVER ARRIVED IS WAITING, not lost. After a check that found damage every
                // absent file counts as lost, until a fresh copy opens.
                if file.missing
                    && !destination.notes.verdict_damaged
                    && ledger
                        .blob_row(&file.entry.h)
                        .map_err(plane_error)?
                        .is_some_and(|row| !row.gateway_confirmed)
                {
                    continue;
                }
                ledger
                    .mark_blob_confirmed(&file.entry.h, !file.missing && !file.damaged)
                    .map_err(plane_error)?;
                if file.missing {
                    missing_files += 1;
                }
                if file.missing || file.damaged {
                    damaged += u64::from(file.damaged);
                    continue;
                }
                if samples.whole.contains(&file.entry.h) {
                    match open_file(store, keys, &file, progress) {
                        Ok(bytes) => {
                            opened += 1;
                            checked_bytes += bytes;
                        }
                        Err(OpenFailed::Resource(error)) => return Err(plane_error(error)),
                        Err(OpenFailed::Unread(why)) => {
                            return Ok(not_run(destination, why));
                        }
                        Err(OpenFailed::Bad(name)) => {
                            file.damaged = true;
                            mark_damaged(store, name);
                            ledger
                                .mark_blob_confirmed(&file.entry.h, false)
                                .map_err(plane_error)?;
                        }
                    }
                } else if !indices.is_empty() {
                    let mut checked = 0;
                    for index in indices {
                        progress.halt(cancellation)?;
                        match read_chunk(
                            store,
                            keys,
                            &file.chunks[index],
                            file.chunk_size(index),
                            progress,
                            |_| {},
                        ) {
                            Ok(size) => {
                                checked_bytes += size;
                                checked += 1;
                            }
                            Err(OpenFailed::Resource(error)) => return Err(plane_error(error)),
                            Err(OpenFailed::Unread(why)) => {
                                return Ok(not_run(destination, why));
                            }
                            Err(OpenFailed::Bad(name)) => {
                                file.damaged = true;
                                mark_damaged(store, name);
                                ledger
                                    .mark_blob_confirmed(&file.entry.h, false)
                                    .map_err(plane_error)?;
                                break;
                            }
                        }
                    }
                    if checked > 0 && !file.damaged {
                        sampled += 1;
                    }
                }
                if file.damaged {
                    damaged += 1;
                } else {
                    files_held += 1;
                    present.push(file.entry.h);
                }
            }
            ledger.record_checked_blobs(&present).map_err(plane_error)?;
        }
        progress.halt(cancellation)?;
        let verdict = if damaged > 0 {
            Verdict::DamagedFile
        } else if missing_files > 0 {
            Verdict::MissingFiles
        } else {
            Verdict::Opens
        };
        ledger
            .transaction(|state| {
                state.set_sample_counter(
                    &destination.gateway_id,
                    destination.sample_counter.wrapping_add(1),
                )?;
                if verdict == Verdict::Opens {
                    state.set_checked(
                        &destination.gateway_id,
                        head_name,
                        checked_bytes,
                        self.checked_at_ms,
                    )?;
                }
                Ok(())
            })
            .map_err(plane_error)?;
        Ok(wire::DeviceCheck {
            gateway_id: destination.gateway_id.clone(),
            label: destination.label.clone(),
            verdict: verdict as i32,
            snapshot_ms,
            files_held,
            files_opened: opened,
            files_sampled: sampled,
            checked_bytes,
            files_missing: missing_files,
            files_damaged: damaged,
            ..Default::default()
        })
    }
}

fn blob_name(keys: &BackupKeys, blob: &BlobSetItem) -> Name {
    if blob.size <= sealed::CHUNK_BYTES as u64 {
        sealed::chunk_name(keys, &blob.h)
    } else {
        sealed::manifest_name(keys, &blob.h)
    }
}

fn mark_damaged(store: &GatewayStore, name: Option<Name>) {
    if let Some(name) = name {
        let head = store.head().ok().flatten().map(|head| head.name);
        let _ = store.check_name(&name);
        let _ = store.delete(&[name], head.as_ref());
    }
}

enum OpenFailed {
    Unread(NotRun),
    Bad(Option<Name>),
    Resource(PlaneError),
}

fn read_chunk(
    store: &GatewayStore,
    keys: &BackupKeys,
    hash: &PlaintextHash,
    expected_size: u64,
    progress: &Progress,
    consume: impl FnOnce(&[u8]),
) -> std::result::Result<u64, OpenFailed> {
    let _memory = content::MemoryBudget::acquire(content::SEAL_RESERVATION_BYTES)
        .map_err(OpenFailed::Resource)?;
    let name = sealed::chunk_name(keys, hash);
    let object = match store.get_owned(&name) {
        Ok(object) => object,
        Err(error) => {
            return Err(unread(&error).map_or(OpenFailed::Bad(Some(name)), OpenFailed::Unread));
        }
    };
    let plain = sealed::open_blob_chunk_owned(keys, hash, object)
        .map_err(|_| OpenFailed::Bad(Some(name)))?;
    if plain.len() as u64 != expected_size {
        return Err(OpenFailed::Bad(Some(name)));
    }
    consume(&plain);
    progress.step();
    Ok(plain.len() as u64)
}

fn open_file(
    store: &GatewayStore,
    keys: &BackupKeys,
    file: &Listed,
    progress: &Progress,
) -> std::result::Result<u64, OpenFailed> {
    let mut hash = blake3::Hasher::new();
    let mut size = 0_u64;
    for (index, chunk_hash) in file.chunks.iter().enumerate() {
        size += read_chunk(
            store,
            keys,
            chunk_hash,
            file.chunk_size(index),
            progress,
            |plain| {
                hash.update(plain);
            },
        )?;
    }
    if size != file.entry.size
        || PlaintextHash::from_bytes(*hash.finalize().as_bytes()) != file.entry.h
    {
        return Err(OpenFailed::Bad(None));
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_that_could_not_run_says_the_gateways_own_reason() {
        for (error, why) in [
            (StoreError::Unreachable(String::new()), NotRun::DidNotAnswer),
            (
                StoreError::GatewayOld {
                    found: 1,
                    required: 2,
                },
                NotRun::TooOld,
            ),
            (StoreError::Moved { epoch: 2 }, NotRun::Moved),
            (
                StoreError::Refused(Refusal::Unauthorized),
                NotRun::PairAgain,
            ),
        ] {
            assert_eq!(unread(&error), Some(why), "{error}");
        }
        assert_eq!(unread(&StoreError::Damaged(String::new())), None);
    }
}
