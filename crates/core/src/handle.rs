//! Core request handling for one vault.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::protocol::session::{RequestKind, Session};
use centraid_api_proto::core_v1 as wire;
use centraid_vault::Vault;
use centraid_vault::backup::state::DeviceState;
use centraid_vault::commands::Registry;

use crate::config::CoreConfig;
use crate::error::{CoreError, Result};

static NEXT_VAULT_EXPORT_ID: AtomicU64 = AtomicU64::new(0);
pub(crate) static NEXT_LOCKER_COMMAND_ID: AtomicU64 = AtomicU64::new(0);
static NEXT_LOCKER_EPOCH: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_locker_epoch() -> u64 {
    NEXT_LOCKER_EPOCH.fetch_add(1, Ordering::SeqCst)
}
use crate::events::{EventQueue, Next};
use crate::phone::{ReadOnly, UNSETTLED};

/// The capabilities this build requires of a peer.
///
/// Empty in wave 2, and that is a claim rather than a placeholder: every
/// capability this core needs is in the schema version, and v0's one
/// absent-tolerant pair (`automations` / `connectors`) is absent-tolerant
/// precisely because it must not be here.
const CAPABILITIES: &[&str] = &[];

/// The app an `act` names to trigger the `debug-fault` panic.
///
/// Public so a shell's own clause-9 test can name it without copying a string,
/// and **not** an app the catalogue carries: a build without the feature
/// answers an act on it as an unknown app like any other typo (#1020 wave 3,
/// lane E finding 4).
pub const DEBUG_FAULT_APP: &str = "debug";

/// The action, on [`DEBUG_FAULT_APP`], that triggers the `debug-fault` panic.
pub const DEBUG_FAULT_ACTION: &str = "panic";

/// THE ONLY CALLER THERE IS, AS A RECEIPT NAMES IT (#1029 §1).
///
/// The phone is the only host that opens a vault (#1029 §6), so every command
/// this core runs is the owner's own, made on the device the vault lives on.
/// The name is what a receipt and an audit row carry, and it is deliberately a
/// fact rather than an identifier: there is no enrolment to quote, no device
/// registry to look it up in, and a generated id would be a second thing to
/// keep true across a restore for no reader.
pub const OWNER_DEVICE: &str = "this-device";

/// The type a shell holds. Opaque across the C ABI.
///
/// A cheap clone of one [`HandleState`]: a job that must outlive a call (the
/// screen runtime's `off_thread`) takes its own `Handle` and the core stays
/// one, whoever holds it.
#[derive(Clone)]
pub struct Handle {
    state: Arc<HandleState>,
}

/// A cooperative stop checked between durable steps, never by abandoning a
/// thread or dropping a transaction while it is running.
#[derive(Clone)]
pub(crate) struct Cancellation {
    state: std::sync::Weak<HandleState>,
    request_id: u64,
    file_generation: Option<u64>,
    /// A pass stops for the member's check.
    pass: bool,
    /// A check stops when the member asks.
    check: bool,
}

impl Cancellation {
    fn of_a_pass(self) -> Self {
        Self { pass: true, ..self }
    }

    fn of_a_check(self) -> Self {
        Self {
            check: true,
            ..self
        }
    }

    pub(crate) fn check(&self) -> Result<()> {
        let state = self.state.upgrade().ok_or(CoreError::Closed)?;
        state.check_open()?;
        if self.pass && state.turns.check_asked()
            || self.check && state.check_progress.stop_asked()
            || self.file_generation.is_some_and(|generation| {
                generation != state.file_generation.load(Ordering::SeqCst)
            })
            || state.lock_cancelled().contains(&self.request_id)
        {
            return Err(CoreError::Cancelled {
                request_id: self.request_id,
            });
        }
        Ok(())
    }
}

impl std::ops::Deref for Handle {
    type Target = HandleState;

    fn deref(&self) -> &HandleState {
        &self.state
    }
}

impl Handle {
    fn new(make: impl FnOnce(std::sync::Weak<HandleState>) -> HandleState) -> Handle {
        Handle {
            state: Arc::new_cyclic(|me| make(me.clone())),
        }
    }

    /// The handle a [`HandleState`] belongs to; `None` once the last `Handle`
    /// is gone.
    #[must_use]
    pub fn of(state: &HandleState) -> Option<Handle> {
        state.me.upgrade().map(|state| Handle { state })
    }
}

/// One bounded OS-original temp file awaiting the job's async ZIP commit.
struct PendingExportOriginal {
    job_id: String,
    photo_id: String,
    path: std::path::PathBuf,
}

impl Drop for PendingExportOriginal {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The core owns the unsaved plaintext ZIP until Release or Cancel.
struct CompletedExportArchive {
    path: std::path::PathBuf,
}

impl Drop for CompletedExportArchive {
    fn drop(&mut self) {
        if let Some(job_dir) = self.path.parent() {
            let _ = std::fs::remove_dir_all(job_dir);
        }
    }
}

/// The current process' export directories, shared by cores that attach the same byte store.
#[derive(Default)]
struct ActiveExportDirectories(Mutex<BTreeSet<String>>);

impl ActiveExportDirectories {
    fn register(&self, job_id: &str) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(job_id.to_owned());
    }

    fn release(&self, job_id: &str) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(job_id);
    }

    /// Remove crash residue while preserving directories registered by any live core.
    /// Build registers before it creates a directory; this mutex serializes registration with
    /// the sweep, and is never held while a ZIP or original is read or written.
    fn clear_stale(&self, staging: &std::path::Path) {
        let active = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let warn = |error: std::io::Error| {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(kind = ?error.kind(), "could not clean up a vault export");
            }
        };
        let entries = match std::fs::read_dir(staging) {
            Ok(entries) => entries,
            Err(error) => return warn(error),
        };
        for entry in entries {
            let result = entry.and_then(|entry| {
                let name = entry.file_name();
                if let Some(name) = name.to_str()
                    && name.starts_with("vault-export-")
                    && !active.contains(name)
                {
                    std::fs::remove_dir_all(entry.path())?;
                }
                Ok(())
            });
            if let Err(error) = result {
                warn(error);
            }
        }
    }
}

static ACTIVE_EXPORT_DIRECTORIES: OnceLock<Arc<ActiveExportDirectories>> = OnceLock::new();

fn active_export_directories() -> Arc<ActiveExportDirectories> {
    Arc::clone(
        ACTIVE_EXPORT_DIRECTORIES.get_or_init(|| Arc::new(ActiveExportDirectories::default())),
    )
}

/// A per-job claim spans Build's filesystem work and remains held until cancel or release.
struct ExportBuildClaims {
    claimed: Mutex<BTreeSet<String>>,
    directories: Arc<ActiveExportDirectories>,
}

impl ExportBuildClaims {
    fn with_directories(directories: Arc<ActiveExportDirectories>) -> Self {
        Self {
            claimed: Mutex::new(BTreeSet::new()),
            directories,
        }
    }

    fn claim(&self, job_id: &str) -> bool {
        let mut claimed = self
            .claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !claimed.insert(job_id.to_owned()) {
            return false;
        }
        self.directories.register(job_id);
        true
    }

    fn release(&self, job_id: &str) {
        let removed = self
            .claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(job_id);
        if removed {
            self.directories.release(job_id);
        }
    }
}

impl Default for ExportBuildClaims {
    fn default() -> Self {
        Self::with_directories(active_export_directories())
    }
}

impl Drop for ExportBuildClaims {
    fn drop(&mut self) {
        let claimed = self
            .claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for job_id in claimed.iter() {
            self.directories.release(job_id);
        }
    }
}

/// Everything a [`Handle`] is. Public only so `Handle` can deref to it.
#[doc(hidden)]
pub struct HandleState {
    /// This state's own `Arc`, so `&self` can mint a [`Handle`].
    me: std::sync::Weak<HandleState>,
    /// THE VAULT, WHEN THERE IS ONE.
    ///
    /// `None` is a core opened at a path with no file and `create: false` —
    /// a shell asking to open a vault a restore has not written yet. It is a
    /// state the shell draws ("no vault here"), not a failure.
    ///
    /// An `Arc` because a chat's native session outlives any one call and
    /// reaches the vault through [`crate::assist::door::CoreDoor`], which holds
    /// a clone of this very lock: one lock, one open file, whoever asks.
    pub(crate) vault: Arc<Mutex<Option<Vault>>>,
    stamp: Option<Stamp>,
    file_generation: AtomicU64,
    registry: Arc<Registry>,
    ui_thread_name: Option<String>,
    events: Arc<EventQueue>,
    pub(crate) screen_jobs: Arc<tokio::sync::Semaphore>,
    closed: AtomicBool,
    /// Set by a caught panic. A poisoned handle answers every call with
    /// [`CoreError::Poisoned`] so the shell restarts the core **deliberately**
    /// rather than carrying on over state nobody can vouch for.
    poison: Mutex<Option<String>>,
    /// The request-id minter and the in-flight registry.
    session: Mutex<Session>,
    /// The actual destination of an explicit-id request forwarded by a shelf.
    /// A vault switch must not redirect its later cancellation.
    forwarded: Mutex<std::collections::BTreeMap<u64, Handle>>,
    /// Ids a `Cancel` has named. Read by the running request at its next
    /// checkpoint; an unbounded operation polls this, and a bounded one never
    /// does because a bounded read is not cancellable.
    cancelled: Mutex<Vec<u64>>,
    /// Monotonic counter for diagnostic ids, so two panics in one process are
    /// two filings.
    diagnostics: AtomicU64,
    /// THE ONE CONTENT STORE THIS DEVICE HOLDS FOR THIS VAULT (#1025 S3,
    /// D-1025-S3-1).
    ///
    /// Held rather than derived: the door has to be attached again to the
    /// vault that comes back after a restore replaces the file, and a store
    /// re-derived there would be a second index over one set of files — which
    /// is the failure this field exists to prevent.
    ///
    /// `None` is a core that holds text and refuses every photograph, which is
    /// an honest state and not a failure: a vault with no store refuses binary
    /// bytes rather than writing a row that names bytes nothing kept.
    bytes: Mutex<Option<centraid_blobs::ContentBytes>>,
    /// THE RUNTIME THE FLOWS THAT DIAL A GATEWAY RUN ON (#1029 W15), built
    /// the first time one is asked for. See [`Handle::runtime_handle`].
    runtime: Mutex<Option<Arc<tokio::runtime::Runtime>>>,
    /// ONE PASS AT A TIME (#1080), AND THE MEMBER'S CHECK BEFORE IT. A second `drain` while one runs
    /// is refused, not queued (`phone.proto`): a background window's call must not sit
    /// behind a foreground pass it cannot see and expire holding nothing.
    turns: crate::phone::turns::Turns,
    /// Walks of the vault this core has made, and the ranges they sealed: counts a test states
    /// what a pass cost by, never how long it took.
    walks: AtomicU64,
    ranges_sealed: AtomicU64,
    blob_source_read_bytes: AtomicU64,
    /// How far a running "Check my backup" has got (#1188, B6).
    check_progress: crate::phone::check::Progress,
    /// THE STORE THIS CORE OPENED ITSELF.
    ///
    /// `Some` only after [`Handle::open_own_bytes`]; a store handed in through
    /// [`Handle::attach_bytes`] belongs to whoever opened it. It is a directory
    /// with no lock and no index, so nothing has to be closed when the core
    /// goes — the next core on the same vault opens the same files.
    owned_bytes: Mutex<Option<centraid_blobs::ContentBytes>>,
    /// Open staging sessions: bytes a shell is streaming in so this core can
    /// name them (#1025 S4). See [`crate::stage`].
    staging: crate::stage::Staging,
    /// Whole-vault export jobs: one snapshot and one ZIP writer per in-flight export.
    vault_exports: Mutex<
        std::collections::BTreeMap<
            String,
            Arc<Mutex<centraid_vault::commands::vault_export::VaultExportArchive>>,
        >,
    >,
    vault_export_cancellations: Mutex<std::collections::BTreeMap<String, Arc<AtomicBool>>>,
    vault_export_builds: ExportBuildClaims,
    vault_export_stage_sessions: Mutex<std::collections::BTreeMap<String, (String, String)>>,
    vault_export_stages: Mutex<std::collections::BTreeMap<String, PendingExportOriginal>>,
    vault_export_completed: Mutex<std::collections::BTreeMap<String, CompletedExportArchive>>,
    /// THE LIBRARY ITEMS THE LAST PASS ASKED FOR, by the library's own
    /// identifier (R-1080-C39): the parts it planned to seal from each one's
    /// stream. A `begin` for one takes its plan; the next pass replaces them
    /// all.
    library_plan: Mutex<std::collections::BTreeMap<String, crate::stage::Planned>>,
    pub(crate) imports: Mutex<crate::phone::import::Group>,
    pub(crate) native_drr: Mutex<crate::phone::native::Drr>,
    /// THE FILE THIS CORE WAS OPENED ON, KEPT (#1029 W15).
    ///
    /// The backup plane's files sit **beside the vault file**
    /// (`crate::phone::Plane`), and a pass that had to be told where its own
    /// vault lives would be a second place the path is decided; the shells'
    /// OS-backup exclusion is about exactly that directory, so there is one
    /// expression per path and this is what it reads.
    path: std::path::PathBuf,
    /// THE VAULT'S KEYS, WHEN THE SHELL SUPPLIED A SEED.
    ///
    /// `None` is a core that reads and writes its vault and cannot back up,
    /// which is an honest state (see [`crate::phone`]'s header for why this
    /// library writes no key down).
    pub(crate) keys: Option<crate::phone::Keyring>,
    pub(crate) locker_session: Arc<Mutex<Option<LockerSession>>>,
    pub(crate) fill: crate::locker_fill::Slot,
    /// This process only fills in other apps: it holds no writer, reads through
    /// [`Vault::read_only`] and answers nothing else ([`answers_a_filler`]).
    fill_only: Option<FillOnly>,
    pub(crate) locker_epoch: AtomicU64,
    /// THE LAST REUSE COMPARISON, held in memory only: the sealed password cells it was made from
    /// (ciphertext, so a changed, added, trashed or purged password changes them) and the item ids
    /// that share a password. Dropped when Locker relocks.
    pub(crate) locker_shared_cache: Mutex<Option<crate::screens::SharedPasswordCache>>,
    /// How many password fields the reuse comparison has opened, for a test that counts them.
    pub(crate) locker_password_opens: AtomicU64,
    pub(crate) locker_command_nonce: u64,
    /// The backup ledger beside the vault (see [`crate::phone::Plane`]).
    plane: crate::phone::Plane,
    /// THE ON-DEVICE CHAT'S SESSIONS AND ITS VIEW OF THE MODEL SLOT. In memory
    /// only; see [`crate::assist`]. `pub(crate)` because that module is where
    /// `Request::Assist` is answered.
    pub(crate) assist: Arc<crate::assist::Hub>,
    /// THE SCREEN RUNTIME, once a shell-facing library has attached one
    /// (#1135, lane C2): see [`crate::screens`].
    screens: std::sync::OnceLock<Arc<dyn crate::screens::ScreenHost>>,
    /// THE ROOM RUNTIME (app-plane §1), once a shell-facing library has attached one.
    pub(crate) rooms: std::sync::OnceLock<Arc<dyn crate::rooms::RoomHost>>,
    pub(crate) search_runner: Arc<centraid_search::runner::Runner>,
    /// THE NOTIFICATION SERVICE (app-plane §9), once its words are attached.
    pub(crate) notify: std::sync::OnceLock<crate::notify::Service>,
    pub(crate) follower: crate::follow::Follower,
    pub(crate) camera_follow: Mutex<()>,
    /// THE DEVICE STORE BESIDE THE VAULT FILE (app-plane §10), opened on first use.
    device: std::sync::OnceLock<Arc<crate::device::Checked<crate::device::DirStore>>>,
    /// THE DIRECTORY OF VAULTS THIS CORE IS THE DOOR TO, when it is one
    /// (#1135, lane H2): see [`crate::vaults`]. Read once by whoever builds the
    /// shelf ([`Self::shelf_config`]).
    shelf_config: Option<crate::config::ShelfConfig>,
    /// THE SHELF, once the screen runtime built one: the vaults a shell's calls
    /// are routed to.
    vaults: std::sync::OnceLock<Arc<dyn crate::vaults::Vaults>>,
    /// WHEN THIS CORE OPENED. The launch sweep of files no row claims spares any
    /// file written since, because a staging in flight owns it until a command
    /// names it ([`HandleState::tidy_files`]).
    launched: std::time::SystemTime,
    /// WHEN A REQUEST LAST TOOK THE VAULT, in milliseconds since `launched`. The
    /// launch tidy runs a batch only after the vault has been idle for
    /// [`TIDY_IDLE`], so it never competes with a screen's reads.
    last_used: AtomicU64,
    /// The launch sweep of files has been started, so a store attached again
    /// (a restore re-attaches) does not start it twice.
    files_tidied: AtomicBool,
    /// Whether a thread is writing the search rows a commit left owed.
    index_draining: AtomicBool,
    #[cfg(test)]
    progress: tests::Progress,
}

impl Drop for HandleState {
    fn drop(&mut self) {
        self.events.close();
    }
}

/// The phone's storage stays open to a core that only fills for as long as the core does.
struct FillOnly {
    _storage: Option<centraid_vault::file::protection::Protection>,
}

pub(crate) struct LockerSession {
    pub(crate) key: centraid_identity::LockerKey,
    pub(crate) key_id: String,
    pub(crate) epoch: u64,
    pub(crate) touched_ms: i64,
    pub(crate) import: Option<Arc<crate::locker_import::StagedImport>>,
}

/// An unlocked Locker that sits idle this long locks itself. The clock is checked on every call,
/// never scheduled: a timer in a suspended app may fire late or never.
pub(crate) const LOCKER_IDLE_MS: i64 = 5 * 60 * 1_000;

/// THE CLOCK AND ID SOURCE A CORE WAS OPENED WITH, kept for the life of the
/// handle (#1025 S2).
///
/// `Arc` rather than `Box`, and both rather than either: a file founded on one
/// clock and written by another would carry rows from two timelines, so the
/// pair travels together or not at all. Kept because a RE-BOOTSTRAP reopens the
/// vault on a file that has just replaced the replica, and the core used to
/// give its clock away at `open` — which silently cost a fixed-clock seat its
/// determinism across the swap.
pub type Stamp = (
    std::sync::Arc<dyn centraid_vault::Clock>,
    std::sync::Arc<dyn centraid_vault::Ids>,
);

/// The opener.
pub struct Core;

impl Core {
    /// Open the file, run migrations, return.
    ///
    /// **Never blocks.** There is no endpoint to start: the phone has no
    /// inbound surface at all (#1029 §6), so a first screen has nothing to
    /// wait on.
    pub fn open(config: CoreConfig) -> Result<Handle> {
        let CoreConfig {
            path,
            ui_thread_name,
            create,
            clock,
            ids,
            expected_digest,
            seed,
            export_ceiling,
            shelf: mut shelf_config,
            without_vault,
            pkarr_relays,
            fast_test,
            fill_only,
        } = config;
        // BEFORE THE FILE IS TOUCHED. A stale core that opened the vault and
        // then refused would have already run whatever migration its own
        // `head_version` carries, which is the half that cannot be undone
        // (#1020 wave 3, lane E finding 3).
        if let Some(expected) = expected_digest.as_deref() {
            let identity = crate::identity::ArtifactIdentity::current();
            match crate::identity::require_digest(&identity, expected) {
                Ok(None) => {}
                Ok(Some(warning)) => tracing::warn!("{warning}"),
                Err(_) => {
                    return Err(CoreError::StaleCore {
                        expected: expected.to_owned(),
                        found: identity.digest,
                    });
                }
            }
        }
        // THE STAMP SURVIVES THE HANDLE (#1025 S2). An injected clock and id
        // source are kept here, not given away, because a restore REOPENS this
        // path on a file that has just replaced it — and a fixed-clock core
        // that silently took the build's default across that swap has lost the
        // determinism it was injected for.
        //
        // A clock with state must be ONE clock and not two, which is why this
        // is an `Arc` rather than a second construction; `crates/vault` already
        // implements `Clock for Arc<T>`, so the vault takes a boxed clone and
        // both sides read the same object.
        let stamp = match (clock, ids) {
            (Some(clock), Some(ids)) => Some((clock, ids)),
            // BOTH OR NEITHER. A file founded on an injected clock and written
            // by the default one would carry rows from two timelines, so a
            // half-injected stamp is treated as none at all — which is what the
            // old `(Some, Some)` match arm already did, stated rather than
            // implied.
            _ => None,
        };
        if let Some(shelf) = shelf_config.as_mut() {
            shelf.restoring = without_vault;
        }
        if !without_vault && let Some(shelf) = shelf_config.as_ref() {
            recover_shelf(&shelf.dir);
        }
        let fill_only = fill_only
            .map(|storage| Self::open_to_fill(&path, storage))
            .transpose()?;
        if fill_only.is_none() {
            Self::recover_replacement(&path)?;
        }
        if !without_vault
            && let Some(shelf) = shelf_config.as_ref()
            && !cfg!(any(target_os = "ios", target_os = "android"))
            && centraid_vault::file::protection::Protection::can_initialize(&shelf.dir)
        {
            refuse_a_damaged_shelf(&shelf.dir)?;
        }
        let founded = path.exists();
        // NO FILE AND NO PERMISSION TO MAKE ONE IS A STATE (#1029 §1). The
        // shell asked to open a vault that is not there — the ordinary shape
        // of a restore that has not landed — and it draws that rather than
        // being handed a failure. Founding an empty one instead would be a
        // silently empty product over the member's own data.
        let vault = if fill_only.is_some() || without_vault || (!founded && !create) {
            None
        } else {
            Some(Self::open_vault_with_mode(
                &path,
                founded,
                create,
                stamp.as_ref(),
                None,
                fast_test,
            )?)
        };
        // THE VAULT KEYS, IF THE SHELL HAD THEM (#1029 W15). Derived here and
        // never written down: see `crate::phone`'s header.
        let keys = match seed {
            None => None,
            Some((seed, index)) => Some(crate::phone::Keyring::derive(&seed, index)?),
        };
        let registry = Arc::new(Registry::with_system_commands()?);
        let launched = std::time::SystemTime::now();
        let plane = crate::phone::Plane::of(&path)
            .with_export_ceiling(export_ceiling)
            .with_pkarr_relays(pkarr_relays);
        if fill_only.is_none() {
            plane.sweep_scratch();
        }
        let handle = Handle::new(|me| HandleState {
            me,
            plane,
            path,
            keys,
            locker_session: Arc::new(Mutex::new(None)),
            fill: crate::locker_fill::Slot::default(),
            fill_only,
            locker_epoch: AtomicU64::new(next_locker_epoch()),
            locker_shared_cache: Mutex::new(None),
            locker_password_opens: AtomicU64::new(0),
            locker_command_nonce: rand::random(),
            vault: Arc::new(Mutex::new(vault)),
            stamp,
            file_generation: AtomicU64::new(0),
            registry,
            ui_thread_name,
            events: Arc::new(EventQueue::new()),
            screen_jobs: Arc::new(tokio::sync::Semaphore::new(crate::screens::MAX_SCREEN_JOBS)),
            staging: crate::stage::Staging::default(),
            vault_exports: Mutex::new(std::collections::BTreeMap::new()),
            vault_export_cancellations: Mutex::new(std::collections::BTreeMap::new()),
            vault_export_builds: ExportBuildClaims::default(),
            vault_export_stage_sessions: Mutex::new(std::collections::BTreeMap::new()),
            vault_export_stages: Mutex::new(std::collections::BTreeMap::new()),
            vault_export_completed: Mutex::new(std::collections::BTreeMap::new()),
            library_plan: Mutex::new(std::collections::BTreeMap::new()),
            imports: Mutex::new(crate::phone::import::Group::default()),
            native_drr: Mutex::new(crate::phone::native::Drr::default()),
            closed: AtomicBool::new(false),
            poison: Mutex::new(None),
            session: Mutex::new(Session::new()),
            forwarded: Mutex::new(std::collections::BTreeMap::new()),
            cancelled: Mutex::new(Vec::new()),
            diagnostics: AtomicU64::new(0),
            bytes: Mutex::new(None),
            runtime: Mutex::new(None),
            turns: crate::phone::turns::Turns::default(),
            walks: AtomicU64::new(0),
            ranges_sealed: AtomicU64::new(0),
            blob_source_read_bytes: AtomicU64::new(0),
            check_progress: crate::phone::check::Progress::default(),
            owned_bytes: Mutex::new(None),
            assist: Arc::new(crate::assist::Hub::new()),
            screens: std::sync::OnceLock::new(),
            rooms: std::sync::OnceLock::new(),
            search_runner: Arc::default(),
            notify: std::sync::OnceLock::new(),
            follower: crate::follow::Follower::default(),
            camera_follow: Mutex::new(()),
            device: std::sync::OnceLock::new(),
            shelf_config,
            vaults: std::sync::OnceLock::new(),
            launched,
            last_used: AtomicU64::new(0),
            files_tidied: AtomicBool::new(false),
            index_draining: AtomicBool::new(false),
            #[cfg(test)]
            progress: tests::Progress::default(),
        });
        if handle.fills_only() {
            return Ok(handle);
        }
        handle.write_what_filling_left();
        handle.tidy_in_background("centraid-money-repeats", Tidy::Repeats);
        handle.start_trash_tidy();
        handle.start_index_drain();
        handle.start_revision_tidy();
        Ok(handle)
    }

    /// Check that there is a vault of this build at `path` that this process can read. It writes
    /// nothing: the app put the storage key's marker there.
    fn open_to_fill(
        path: &std::path::Path,
        storage: crate::config::StorageKey,
    ) -> Result<FillOnly> {
        use centraid_vault::file::protection::Protection;
        let root = path.parent().and_then(std::path::Path::parent);
        let storage = match (root, storage.0) {
            (Some(root), Some(key)) if !Protection::can_initialize(root) => {
                Some(Protection::mount(root, *key)?)
            }
            _ => None,
        };
        if Vault::probe_shelf_entry(path)?.is_none() {
            return Err(CoreError::Unpaired);
        }
        Ok(FillOnly { _storage: storage })
    }

    /// Put right a replacement of the vault at `vault_file` that a crash cut short: the old copy
    /// comes back, or the deletion of the old copy is finished. Runs before the file is opened.
    ///
    /// # Errors
    /// A file that could not be moved or removed; calling again continues. A swap this process
    /// is running is left alone. The caller must neither open, found nor clear away the vault
    /// while this refuses.
    pub fn recover_replacement(vault_file: &std::path::Path) -> Result<()> {
        crate::phone::swap::recover_at_launch(vault_file)
    }

    /// Open (or create) the file and put the content store beside it.
    ///
    /// Split out of [`Self::open`] because a restore re-opens the same file
    /// after replacing it, and the two must agree about what "open" means down
    /// to the content store.
    pub(crate) fn open_vault(
        path: &std::path::Path,
        founded: bool,
        create: bool,
        stamp: Option<&Stamp>,
        bytes: Option<&centraid_blobs::ContentBytes>,
    ) -> Result<Vault> {
        Self::open_vault_with_mode(path, founded, create, stamp, bytes, false)
    }

    pub(crate) fn open_vault_with_mode(
        path: &std::path::Path,
        founded: bool,
        create: bool,
        stamp: Option<&Stamp>,
        bytes: Option<&centraid_blobs::ContentBytes>,
        fast_test: bool,
    ) -> Result<Vault> {
        let path = path.to_path_buf();
        let vault = match stamp {
            // An injected clock stamps BOTH the create and every later write: a
            // file founded on one clock and written on another would carry rows
            // from two timelines. The clone is of the `Arc`, so the reopened
            // file after a re-bootstrap reads the SAME clock a test is holding.
            Some((clock, ids)) => {
                let clock: Box<dyn centraid_vault::Clock> = Box::new(std::sync::Arc::clone(clock));
                let ids: Box<dyn centraid_vault::Ids> = Box::new(std::sync::Arc::clone(ids));
                if founded {
                    Vault::open_with(&path, clock, ids)?
                } else if create && fast_test {
                    centraid_vault::testdoor::open_template_copy(&path, clock, ids)?
                } else if create {
                    Vault::create_with(&path, clock, ids)?
                } else {
                    return Err(centraid_vault::VaultError::Missing { path }.into());
                }
            }
            None => {
                if founded {
                    Vault::open(&path)?
                } else if create && fast_test {
                    centraid_vault::testdoor::open_template_copy(
                        &path,
                        Box::new(centraid_vault::clock::SystemClock),
                        Box::new(centraid_vault::clock::ClockIds::system()),
                    )?
                } else if create {
                    Vault::create(&path)?
                } else {
                    return Err(centraid_vault::VaultError::Missing { path }.into());
                }
            }
        };
        // THE CONTENT STORE, HANDED IN (#1025 S3, D-1025-S3-1).
        //
        // A device holds ONE content store per vault. Opening a second one
        // here, beside the one the core attached, is how a device once held
        // two, and a photograph written into one could not be displayed from
        // the other.
        //
        // The store belongs to whoever opened it — this core, through
        // [`Handle::open_own_bytes`], or a host that handed one in — so this
        // function takes the store rather than making one, and
        // [`Handle::attach_bytes`] re-attaches it to the vault a restore
        // reopens.
        //
        // `None` is NOT a core that will not open: the vault's rows are still
        // readable and every text write still lands. The binary writes refuse
        // with the sentence `pre_inline_bytes_are_storable` gives them, which
        // names the cause.
        let _ = path;
        Ok(match bytes {
            Some(store) => vault.with_blobs(Box::new(store.clone())),
            None => vault,
        })
    }
}

/// How many trashed roots one batch of the launch pass purges. A batch holds the
/// vault, so it is small: the first screen's reads wait behind at most one.
const TRASH_BATCH: usize = 3;

/// What the trash pass's `after` says once it has purged everything and is collecting the bytes.
const COLLECTING: &str = "collecting";

/// How many files one batch of the launch sweep looks at (deleting or not).
const FILE_BATCH: usize = 100;

/// How long the launch tidy lets the vault go between two batches.
const TIDY_PAUSE: Duration = Duration::from_millis(5);

/// How long the vault must have gone unused before the launch tidy takes it for
/// a batch: a first screen's reads are back to back, and a tidy that ran between
/// them cost a search its latency (#1146).
const TIDY_IDLE: Duration = Duration::from_millis(300);

/// How many entities one batch of the launch revision compaction inspects.
const REVISION_BATCH: usize = centraid_vault::history::DEFAULT_ENTITY_BATCH;

/// Which launch pass a batch belongs to.
#[derive(Clone, Copy)]
enum Tidy {
    Repeats,
    Trash,
    Files,
    /// The search rows a commit left owed (a label of thousands, trashed or restored).
    Index,
    /// Bounded keyframe compaction of older entity revisions.
    Revisions,
}

fn tidy_all_by(
    which: Tidy,
    mut step: impl FnMut(&str) -> Result<Option<(usize, Option<String>)>>,
) -> Result<usize> {
    let mut total = 0;
    let mut after = String::new();
    loop {
        match step(&after)? {
            None => std::thread::sleep(Duration::from_millis(50)),
            Some((done, next)) => {
                total += done;
                let Some(next) = next else {
                    return Ok(total);
                };
                if matches!(which, Tidy::Trash) && after != COLLECTING && done == 0 && next == after
                {
                    return Ok(total);
                }
                after = next;
                std::thread::sleep(TIDY_PAUSE);
            }
        }
    }
}

impl HandleState {
    /// **PURGE WHAT HAS WAITED OUT ITS WINDOW, OFF THE REQUEST PATH** (#1146,
    /// decision T). Started by [`Core::open`] on a thread of its own; the open
    /// has returned by the time it runs, so no first screen waits for it, and
    /// each batch takes the vault for a moment and lets it go. Until a row's
    /// batch has run it is a trashed row like any other and `entity.restore`
    /// still brings it back.
    ///
    /// Returns how many entities the pass purged.
    ///
    /// # Errors
    /// A closed or poisoned core, or the pass's own failure; what earlier
    /// batches purged stays purged.
    pub fn tidy_trash(&self) -> Result<usize> {
        self.tidy_all(Tidy::Trash)
    }

    /// A room can read the system clock without waiting for the vault writer.
    /// An injected clock still belongs to the mounted vault.
    pub(crate) fn room_now_ms(&self) -> i64 {
        if let Some(front) = self.foreground_if_shelved() {
            return front.room_now_ms();
        }
        let system_now = || centraid_vault::Clock::now_ms(&centraid_vault::SystemClock);
        if self.stamp.is_some() {
            return crate::screens::ScreenCtx::now_ms(self).unwrap_or_else(system_now);
        }
        if self.check_open().is_ok() {
            self.mark_used();
        }
        system_now()
    }

    fn mark_used(&self) {
        let ms = u64::try_from(
            std::time::SystemTime::now()
                .duration_since(self.launched)
                .unwrap_or_default()
                .as_millis(),
        )
        .unwrap_or(u64::MAX);
        self.last_used.store(ms, Ordering::Relaxed);
    }

    /// Whether the vault has gone unused for [`TIDY_IDLE`].
    fn idle(&self) -> bool {
        let now = u64::try_from(
            std::time::SystemTime::now()
                .duration_since(self.launched)
                .unwrap_or_default()
                .as_millis(),
        )
        .unwrap_or(u64::MAX);
        now.saturating_sub(self.last_used.load(Ordering::Relaxed))
            >= u64::try_from(TIDY_IDLE.as_millis()).unwrap_or(0)
    }

    /// One batch of a tidy pass, if the vault is idle: how many it did and
    /// where the next batch resumes (`None` once the pass is done). `Ok(None)`
    /// means the vault was busy and nothing ran.
    fn tidy_step(&self, which: Tidy, after: &str) -> Result<Option<(usize, Option<String>)>> {
        self.check_open()?;
        if !matches!(which, Tidy::Repeats) && !self.idle() {
            return Ok(None);
        }
        // Taken without marking: the tidy's own hold is not a request.
        let held = self
            .vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(vault) = held.as_ref() else {
            return Err(CoreError::Unpaired);
        };
        Ok(Some(match which {
            Tidy::Repeats => {
                self.refuse_if_read_only()?;
                let batch = centraid_vault::commands::money_repeat::catch_up_batch(
                    vault,
                    &self.registry,
                    &self.owner(),
                    after,
                )?;
                if !batch.tables.is_empty() {
                    crate::events::ChangeFeed::new(self.events()).committed(&batch.tables);
                    self.fold_wal_if_oversized(vault);
                }
                (batch.added, batch.next)
            }
            Tidy::Trash => {
                let collecting = after == COLLECTING;
                let cursor = (!collecting && !after.is_empty()).then_some(after);
                let batch = vault.empty_overdue_trash_step_with_cursor(
                    &self.registry,
                    TRASH_BATCH,
                    collecting,
                    cursor,
                )?;
                let next = if batch.collecting {
                    batch.more.then(|| COLLECTING.to_owned())
                } else if batch.more {
                    Some(batch.next.unwrap_or_default())
                } else {
                    None
                };
                (batch.purged, next)
            }
            Tidy::Files => {
                let batch = vault.sweep_unclaimed_files(self.launched, after, FILE_BATCH)?;
                (batch.removed.len(), batch.next)
            }
            Tidy::Index => {
                let owed = vault.index_owed()?;
                let left = vault.reindex_owed()?;
                (usize::from(owed), (left > 0).then(String::new))
            }
            Tidy::Revisions => {
                let cursor = (!after.is_empty()).then_some(after);
                let batch = vault.compact_revisions_step(cursor, REVISION_BATCH)?;
                (batch.compacted, batch.next)
            }
        }))
    }

    /// Run a pass to its end on this thread, a batch at a time.
    fn tidy_all(&self, which: Tidy) -> Result<usize> {
        tidy_all_by(which, |after| self.tidy_step(which, after))
    }

    /// Compact redundant older revisions into bounded keyframes across all entities.
    ///
    /// # Errors
    /// A closed or poisoned core, or the pass's failure.
    pub fn tidy_revisions(&self) -> Result<usize> {
        self.tidy_all(Tidy::Revisions)
    }

    /// **DELETE THE FILES NO ROW CLAIMS** (#1146): the bytes of a command that
    /// failed after the stage door kept them, or of a purge whose file would not
    /// delete. Only files written before this core opened are taken: a staging
    /// in flight owns its file until a command names it, and one that ended
    /// after the open wrote its file after it.
    ///
    /// Returns how many files were deleted.
    ///
    /// # Errors
    /// A closed or poisoned core, or the store's refusal.
    pub fn tidy_files(&self) -> Result<usize> {
        self.tidy_all(Tidy::Files)
    }

    /// Run a pass on a thread of its own. **The thread holds the core only for
    /// the length of a batch**: a handle dropped between two batches really is
    /// dropped, its files released, and the thread ends with it.
    fn tidy_in_background(&self, name: &str, which: Tidy) {
        let weak = self.me.clone();
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let mut after = String::new();
                let mut total = 0usize;
                loop {
                    let Some(state) = weak.upgrade() else { return };
                    match state.tidy_step(which, &after) {
                        Ok(None) => {
                            drop(state);
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        Ok(Some((done, next))) => {
                            total += done;
                            drop(state);
                            let Some(next) = next else {
                                if total > 0 && !matches!(which, Tidy::Index) {
                                    tracing::info!(total, "the launch tidy finished");
                                }
                                break;
                            };
                            if matches!(which, Tidy::Trash)
                                && after != COLLECTING
                                && done == 0
                                && next == after
                            {
                                tracing::debug!(
                                    total,
                                    "the launch tidy deferred an oversized trash closure"
                                );
                                break;
                            }
                            after = next;
                            std::thread::sleep(TIDY_PAUSE);
                        }
                        Err(CoreError::Unpaired | CoreError::Closed) => break,
                        Err(error) => {
                            tracing::warn!("the launch tidy stopped: {error}");
                            break;
                        }
                    }
                }
                #[cfg(test)]
                if matches!(which, Tidy::Repeats)
                    && let Some(state) = weak.upgrade()
                {
                    state.progress.repeats_finished.signal();
                }
                #[cfg(test)]
                if matches!(which, Tidy::Trash)
                    && let Some(state) = weak.upgrade()
                {
                    state.progress.trash_finished.signal();
                }
                if matches!(which, Tidy::Index)
                    && let Some(state) = weak.upgrade()
                {
                    state.index_draining.store(false, Ordering::SeqCst);
                    if total > 0 {
                        crate::events::ChangeFeed::new(state.events())
                            .tables_changed(&[centraid_vault::index::SEARCH_ANY.to_owned()]);
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::warn!("the launch tidy could not start: {error}");
        }
    }

    /// Write the search rows a commit left owed, a batch at a time while the vault is idle, on a
    /// thread of its own that ends when none are owed. At most one runs.
    fn start_index_drain(&self) {
        if !self.index_draining.swap(true, Ordering::SeqCst) {
            self.tidy_in_background("centraid-tidy-index", Tidy::Index);
        }
    }

    fn start_trash_tidy(&self) {
        self.tidy_in_background("centraid-tidy-trash", Tidy::Trash);
    }

    fn start_revision_tidy(&self) {
        self.tidy_in_background("centraid-tidy-revisions", Tidy::Revisions);
    }

    /// The event queue, so a producer (sync, the applier) can push to it.
    #[must_use]
    pub fn events(&self) -> Arc<EventQueue> {
        Arc::clone(&self.events)
    }

    /// Attach THE content store this device holds for this vault (#1025 S3).
    ///
    /// One per vault: the grid reads it and the commands write it
    /// (D-1025-S3-1). Attaching it puts the vault's byte door over it, so
    /// a command spills into it and `content_location` answers with a
    /// file a platform can open.
    ///
    /// A core that is never handed one holds text and refuses photographs,
    /// honestly and by name.
    /// **OPEN THE CONTENT STORE THIS CORE OWNS** (#1029 W6, hand-off 2;
    /// [#1080](https://github.com/srikanth235/centraid/issues/1080)).
    ///
    /// `<vault>.bytes` beside the vault file: a directory of files named by
    /// their BLAKE3, opened synchronously, with nothing to own but the path.
    /// The door also reads the backup ledger beside the vault,
    /// `<vault>.backup.db`, for the originals the operating system's library
    /// holds and the phone never copied (#1080 ruling 6); a ledger that will
    /// not open leaves a door that knows its own files, which is every byte
    /// this core has written.
    ///
    /// Non-fatal by design. A store that will not open leaves the core exactly
    /// as it was — text, and photographs refused by name — because a vault that
    /// would not open its byte store is still a vault whose notes save.
    ///
    /// # Errors
    /// [`CoreError`] wrapping what the store refused. The core is unchanged.
    pub fn open_own_bytes(&self, root: impl AsRef<std::path::Path>) -> Result<()> {
        let root = root.as_ref().to_path_buf();
        let store =
            centraid_blobs::ByteStore::open(&root).map_err(|error| CoreError::Invariant {
                context: format!(
                    "the byte store at {} would not open: {error}",
                    root.display()
                ),
            })?;
        let ledger_path = centraid_vault::backup::state::DeviceState::path_for(&self.path);
        let door = match centraid_vault::backup::state::DeviceState::open_beside(&self.path) {
            Ok(ledger) => {
                centraid_blobs::ContentBytes::new(store).with_state(Arc::new(Mutex::new(ledger)))
            }
            Err(error) => {
                tracing::warn!(
                    "the backup ledger at {} did not open; the byte door knows only its \
                     own files: {error}",
                    ledger_path.display()
                );
                centraid_blobs::ContentBytes::new(store)
            }
        };
        if let Ok(mut owned) = self.owned_bytes.lock() {
            *owned = Some(door.clone());
        }
        self.attach_bytes(door);
        Ok(())
    }

    /// A tokio handle for the flows that dial a gateway (#1029 W15, #1080).
    ///
    /// Built the first time it is asked for and kept, so every flow shares one
    /// thread pool and the gateway client's kept connection. It is
    /// multi-threaded because a current-thread runtime under `block_on` is a
    /// deadlock the moment anything it drives waits on another task — a
    /// streamed request body and its connection are two.
    ///
    /// # Errors
    /// [`CoreError::Invariant`] when a runtime will not start.
    pub fn runtime_handle(&self) -> Result<tokio::runtime::Handle> {
        let mut held = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(runtime) = held.as_ref() {
            return Ok(runtime.handle().clone());
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("centraid-phone")
            .enable_all()
            .build()
            .map_err(|error| CoreError::Invariant {
                context: format!("the phone's runtime would not start: {error}"),
            })?;
        let handle = runtime.handle().clone();
        *held = Some(Arc::new(runtime));
        Ok(handle)
    }

    /// THE VAULT'S IDENTITY IN ITS ONE SPELLING (64 lowercase hex): the id a gateway knows the
    /// vault by and the spelling every gateway-token key carries (`gateway-token.<this>.<gateway>`,
    /// E12). It is NOT the vault's own `self_id`, which is the owner's person row. `None` for a
    /// core opened without its keys.
    #[must_use]
    pub fn vault_hex(&self) -> Option<String> {
        self.keys.as_ref().map(crate::phone::Keyring::vault_hex)
    }

    /// The file this core was opened on.
    #[must_use]
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// The device store: one file per key in a folder beside the vault file, written only through
    /// the key registry.
    ///
    /// # Errors
    /// The folder cannot be made.
    pub fn device(&self) -> Result<Arc<crate::device::Checked<crate::device::DirStore>>> {
        if let Some(store) = self.device.get() {
            return Ok(Arc::clone(store));
        }
        let mut name = self
            .path
            .file_name()
            .map(std::ffi::OsString::from)
            .unwrap_or_default();
        name.push(".device");
        let store =
            crate::device::DirStore::open(self.path.with_file_name(name)).map_err(|error| {
                CoreError::Unavailable {
                    reason: error.to_string(),
                }
            })?;
        let _ = self
            .device
            .set(Arc::new(crate::device::Checked::new(store)));
        Ok(Arc::clone(self.device.get().expect("just set")))
    }

    /// What a draft or a view preference is kept under for this vault.
    #[must_use]
    pub fn device_vault_id(&self) -> String {
        self.vault_hex().unwrap_or_else(|| {
            self.path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("vault")
                .to_owned()
        })
    }

    /// The backup plane's files beside the vault.
    #[must_use]
    pub const fn plane(&self) -> &crate::phone::Plane {
        &self.plane
    }

    /// Whether this core opened and owns its own byte store.
    #[must_use]
    pub fn owns_its_bytes(&self) -> bool {
        self.owned_bytes
            .lock()
            .ok()
            .is_some_and(|held| held.is_some())
    }

    pub fn attach_bytes(&self, bytes: centraid_blobs::ContentBytes) {
        let no_export_running = self
            .vault_export_cancellations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty();
        if let Some(staging) = centraid_vault::bytes::BlobStore::staging_dir(&bytes) {
            // A killed process cannot Drop a plaintext archive or its in-flight original.
            // Live paths are registered across all cores sharing this byte store before Build
            // creates them; the shared registry serializes this sweep with that registration.
            active_export_directories().clear_stale(&staging);
            if no_export_running {
                let _ = std::fs::remove_file(staging.join("export.zip"));
                crate::screens::clear_stale_room_exports(&staging);
                crate::painted::clear(&staging);
            }
        }
        if let Ok(mut held) = self.bytes.lock() {
            *held = Some(bytes.clone());
        }
        // AND ONTO THE VAULT THAT IS ALREADY OPEN. `with_blobs` consumes the
        // vault, so it is taken out of the mutex and put back — which is safe
        // exactly because the mutex is held across both halves.
        if let Ok(mut vault) = self.vault.lock()
            && let Some(open) = vault.take()
        {
            *vault = Some(open.with_blobs(Box::new(bytes)));
        }
        // THE FIRST STORE THIS CORE HOLDS IS SWEPT ONCE (#1146): the files no row
        // claims go, off this thread.
        if !self.files_tidied.swap(true, Ordering::SeqCst) {
            self.tidy_in_background("centraid-tidy-files", Tidy::Files);
        }
    }

    /// The content store, when one is attached. The byte plane's own half of a
    /// pass reads it — and so does an eviction sweep, which is why it is
    /// reachable rather than only wired.
    #[must_use]
    pub fn bytes(&self) -> Option<centraid_blobs::ContentBytes> {
        self.bytes.lock().ok().and_then(|held| held.clone())
    }

    pub(crate) fn painted_pdf(&self, hash: &str) -> Option<String> {
        let copy = crate::painted::copy_of(&self.bytes()?, hash)?;
        copy.into_os_string().into_string().ok()
    }

    /// Answer one request.
    ///
    /// Synchronous from the caller's view. **Must never be invoked from a UI
    /// thread**: a debug assertion fires when the calling thread is the one the
    /// shell named through [`CoreConfig::ui_thread_name`].
    pub fn call(&self, request: &wire::Request) -> Result<wire::Response> {
        self.assert_not_on_the_ui_thread();
        self.check_open()?;
        if let Some(front) = self.foreground_for(request) {
            return front.call(request);
        }
        let kind = request_kind(request);
        let request_id = {
            let mut session = self.lock_session();
            session.begin(kind)
        };
        let answer = self.answered(request, request_id, kind);
        {
            let mut session = self.lock_session();
            session.settle(request_id);
        }
        self.forget_cancel(request_id);
        self.notify_ledger_changed(request);
        answer
    }

    #[cfg(test)]
    pub(crate) fn registered_cancellation(&self, request_id: u64) -> Cancellation {
        self.lock_session()
            .accept(request_id, RequestKind::Unbounded)
            .expect("a fresh request id");
        Cancellation {
            state: self.me.clone(),
            request_id,
            file_generation: Some(self.file_generation.load(Ordering::SeqCst)),
            pass: false,
            check: false,
        }
    }

    /// [`Self::dispatch`], where a damaged backup record is never told as a damaged vault. A pass
    /// has no gateway until the member sets the backup up again.
    fn answered(
        &self,
        request: &wire::Request,
        request_id: u64,
        kind: RequestKind,
    ) -> Result<wire::Response> {
        if self.fills_only() && !answers_a_filler(request) {
            return Err(CoreError::Unavailable {
                reason: "this process only fills in other apps".to_owned(),
            });
        }
        match self.dispatch(request, request_id, kind) {
            Err(error @ CoreError::VaultMoved { .. }) => {
                self.follow_vault_moved();
                Err(error)
            }
            Err(error) if self.plane.blames_the_record(&error) => Err(match request.kind {
                Some(wire::request::Kind::Drain(_)) => CoreError::Unpaired,
                _ => CoreError::Refused {
                    sentence: "This phone can’t read its backup record.".to_owned(),
                },
            }),
            answer => answer,
        }
    }

    fn notify_ledger_changed(&self, request: &wire::Request) {
        // THE LEDGER MOVED, WHETHER OR NOT THE DOOR SUCCEEDED: a pass that
        // stopped on an unreachable gateway still recorded what it did. A
        // screen reading `backup-status` hears it as a change to
        // [`crate::phone::backup_reads::TABLE`].
        if crate::phone::backup_reads::moves_the_ledger(request) {
            self.backup_moved();
        }
    }

    pub(crate) const fn fills_only(&self) -> bool {
        self.fill_only.is_some()
    }

    /// Write the logins and passkeys the phone's fill extension left. What cannot be written waits.
    pub(crate) fn write_what_filling_left(&self) {
        if self
            .with_vault_if_any(|vault| Ok(vault.is_some()))
            .unwrap_or(false)
            && let Err(error) = crate::locker_fill::change::drain(self)
        {
            tracing::warn!(%error, "what filling left for Locker waits");
        }
    }

    pub(crate) fn backup_moved(&self) {
        self.events().invalidate(crate::phone::backup_reads::TABLE);
    }

    /// Answer one request under a request id the PEER minted.
    ///
    /// The accepting side of a connection: the peer owns its own id space, so
    /// this does not touch the minter. Split from [`Self::call`] rather than
    /// folded into it because a core that minted an id for an inbound request
    /// would answer under an id the peer never used.
    pub fn call_with_id(&self, request: &wire::Request, request_id: u64) -> Result<wire::Response> {
        self.assert_not_on_the_ui_thread();
        self.check_open()?;
        let kind = request_kind(request);
        if let Some(front) = self.foreground_for(request) {
            {
                let mut forwarded = self.lock_forwarded();
                front.check_open()?;
                self.lock_session().accept(request_id, kind)?;
                if let Err(error) = front.lock_session().accept(request_id, kind) {
                    self.lock_session().settle(request_id);
                    return Err(error.into());
                }
                forwarded.insert(request_id, front.clone());
                #[cfg(test)]
                self.progress.route_registered.signal();
            }
            let answer = front.call_registered(request, request_id, kind);
            self.finish_forwarded(request_id);
            return answer;
        }
        {
            let mut session = self.lock_session();
            session.accept(request_id, kind)?;
        }
        self.call_registered(request, request_id, kind)
    }

    fn finish_forwarded(&self, request_id: u64) {
        // Match registration and cancellation's lock order. A cancellation
        // must not see an active parent session after its route disappears,
        // nor may a reused id replace the route before this cleanup ends.
        let mut forwarded = self.lock_forwarded();
        #[cfg(test)]
        self.progress.route_locked.signal();
        self.lock_session().settle(request_id);
        forwarded.remove(&request_id);
    }

    fn call_registered(
        &self,
        request: &wire::Request,
        request_id: u64,
        kind: RequestKind,
    ) -> Result<wire::Response> {
        let answer = self.answered(request, request_id, kind);
        {
            let mut session = self.lock_session();
            session.settle(request_id);
        }
        self.forget_cancel(request_id);
        self.notify_ledger_changed(request);
        answer
    }

    /// THE ONE READ (#1135): [`crate::load::load`] over this core's vault.
    ///
    /// # Errors
    /// Whatever `load` refuses with; [`CoreError::Unpaired`] with no file.
    pub fn load(&self, request: &wire::LoadRequest) -> Result<wire::LoadResponse> {
        if let Some(front) = self.foreground_for_load(request) {
            return front.load(request);
        }
        // Some of the shell's reads are the phone's own ledger (the backup's
        // status, the held vaults), not a vault table: they need the handle.
        if request.app == crate::shell::ID
            && let Some(answer) = crate::phone::shell_reads::load(self, request)
        {
            return answer;
        }
        self.with_vault(|vault| crate::load::load(vault, request))
    }

    /// THE ONE WRITE (#1135): [`crate::act::act`] over this core's vault, with
    /// the change feed, the owner and the duplicate-tap record it needs.
    ///
    /// # Errors
    /// Whatever `act` refuses with; [`CoreError::Unpaired`] with no file.
    pub fn act(&self, request: &wire::ActRequest) -> Result<wire::ActResponse> {
        if let Some(front) = self.foreground_if_shelved() {
            return front.act(request);
        }
        let changes = crate::events::ChangeFeed::new(self.events());
        let owner = self.owner();
        self.with_vault(|vault| {
            let response = crate::act::act(
                &crate::act::Ctx {
                    vault,
                    registry: &self.registry,
                    owner: &owner,
                    changes: &changes,
                    plane: &self.plane,
                    actor: None,
                },
                request,
            )?;
            self.fold_wal_if_oversized(vault);
            Ok(response)
        })
    }

    fn fold_wal_if_oversized(&self, vault: &Vault) {
        if self.plane.snapshot_in_flight() {
            return;
        }
        if std::fs::metadata(centraid_vault::backup::wal::wal_path(vault.path()))
            .is_ok_and(|wal| wal.len() >= 16 * 1024 * 1024)
            && let Ok(state) = self.plane.state()
        {
            let _ = centraid_vault::backup::snapshot::fold_wal_if_needed(
                vault,
                &state,
                crate::phone::now_ms(),
                centraid_vault::backup::snapshot::WAL_FOLD_FRAMES,
            );
        }
    }

    /// Attach the screen runtime. Once per core: a second attach is ignored,
    /// because two runtimes would each own a route stack.
    pub fn attach_screens(&self, host: Arc<dyn crate::screens::ScreenHost>) {
        let _ = self.screens.set(host);
    }

    /// Attach the room runtime. Once per core.
    pub fn attach_rooms(&self, host: Arc<dyn crate::rooms::RoomHost>) {
        let _ = self.rooms.set(host);
    }

    /// Attach the notification service with the words it says. Once per core.
    pub fn attach_notify(&self, words: Arc<dyn crate::notify::Words>) {
        let _ = self.notify.set(crate::notify::Service::new(words));
    }

    /// [`Self::attach_notify`], hearing the phone's cap, zone and locale through `said`, which
    /// the shelf's door and the other vaults' cores share. Once per core.
    pub fn attach_notify_sharing(
        &self,
        words: Arc<dyn crate::notify::Words>,
        said: crate::notify::Said,
    ) {
        let _ = self
            .notify
            .set(crate::notify::Service::sharing(words, said));
    }

    /// The directory of vaults this core is the door to, when it was opened as
    /// one ([`crate::CoreConfig::fronting`]).
    #[must_use]
    pub fn shelf_config(&self) -> Option<&crate::config::ShelfConfig> {
        self.shelf_config.as_ref()
    }

    /// Attach the shelf. Once per core: a second attach is ignored.
    pub fn attach_vaults(&self, vaults: Arc<dyn crate::vaults::Vaults>) {
        let _ = self.vaults.set(vaults);
    }

    /// The shelf, when this core is the door to one.
    #[must_use]
    pub fn vaults(&self) -> Option<&Arc<dyn crate::vaults::Vaults>> {
        self.vaults.get()
    }

    /// THE VAULT IN FRONT, when this core is a shelf's door and the phone holds
    /// one. A core that is not a door answers its own requests, and so does a
    /// door with nothing in front: it holds no vault, so a read says
    /// [`CoreError::Unpaired`] as it always did.
    pub(crate) fn foreground_if_shelved(&self) -> Option<Handle> {
        self.vaults.get()?.foreground_core()
    }

    /// Where `request` goes: the vault in front, unless it is the front's own
    /// business — the screen and room runtimes (they live here and read through
    /// the vault in front), the words and a restore (they need no vault), the
    /// handshake, and the shelf's own read.
    fn foreground_for(&self, request: &wire::Request) -> Option<Handle> {
        use wire::request::Kind as K;
        self.vaults.get()?;
        match &request.kind {
            None
            | Some(
                K::Hello(_)
                | K::Screen(_)
                | K::Room(_)
                | K::LockerFill(_)
                | K::Phrase(_)
                | K::Restore(_),
            ) => None,
            Some(K::Stage(stage)) if !stage.owner_vault_id.is_empty() => {
                self.vaults.get()?.core_of(&stage.owner_vault_id)
            }
            // The front delivers Loaded. A child's forwarding pump draining its own
            // queue does not mean the rooms have received that status.
            Some(K::Assist(wire::AssistRequest {
                kind: Some(wire::assist_request::Kind::Load(load)),
            })) if load.detach => None,
            Some(K::Load(load)) => self.foreground_for_load(load),
            Some(_) => self.foreground_if_shelved(),
        }
    }

    fn foreground_for_load(&self, request: &wire::LoadRequest) -> Option<Handle> {
        if crate::phone::shell_reads::is_front_read(request) {
            return None;
        }
        self.foreground_if_shelved()
    }

    /// Cancel an in-flight **unbounded** operation.
    ///
    /// A bounded read is refused rather than cancelled, and the refusal is
    /// typed: bounded reads hold a SQLite read transaction, and a cancellation
    /// that leaves it to be rolled back by a dropped future is how the
    /// four-statements-in-one-read-transaction rule of the log door gets broken
    /// (census seam 4). A `Cancel` naming a bounded read is answered by the
    /// read finishing.
    pub fn cancel(&self, request_id: u64) -> Result<()> {
        self.check_open()?;
        let forwarded = self.lock_forwarded();
        if let Some(target) = forwarded.get(&request_id).cloned() {
            drop(forwarded);
            return target.cancel(request_id);
        }
        // `Session::cancel` already holds the three answers: `Ok(false)` for an
        // id nobody is waiting for, `Err(NotCancellable)` for a bounded read,
        // `Ok(true)` for an unbounded one. Re-deriving them here would be a
        // second place for the classification to live.
        match self.lock_session().cancel(request_id) {
            // A LATE CANCEL IS A NO-OP, not an error: ids are monotonic and
            // never reused, so an answered id is an id nothing will name again.
            Ok(false) => Ok(()),
            Ok(true) => {
                self.lock_cancelled().push(request_id);
                Ok(())
            }
            Err(crate::protocol::ProtocolError::NotCancellable(_)) => {
                Err(CoreError::NotCancellable { request_id })
            }
            Err(other) => Err(other.into()),
        }
    }

    /// Wait for the next event, up to `timeout`.
    ///
    /// Returns `Ok(None)` on a timeout — not an error, because a shell polls
    /// with a timeout so it can also check its own business — and
    /// [`CoreError::Closed`] once the handle is closed and the accepted events
    /// have been handed out.
    ///
    /// **A POISONED HANDLE REFUSES HERE TOO** (#1020 wave 3, lane E finding 4).
    /// It did not: the event door read the queue, found it empty and reported a
    /// timeout, which is a NORMAL answer — so a shell whose core had panicked
    /// would have polled a dead core once a second forever and never learned
    /// why. `call` has always checked; nothing made the event loop check, and
    /// nothing caught it because the clause-9 test could only poison the handle
    /// from Rust and only exercised the closed case. The real panic the
    /// `debug-fault` door injects found it on its first run.
    pub fn next_event(&self, timeout: Duration) -> Result<Option<wire::Event>> {
        self.check_open()?;
        // THE SCREEN RUNTIME IS DRIVEN FROM HERE (#1135, lane C2). A change
        // event is a reason to re-render and a wake is a timer that elapsed;
        // both are handled with `&self` as the screens' door to the core, on
        // the shell's own event thread (never the UI thread), so a runtime
        // needs no reference to this handle that outlives a call.
        let started = std::time::Instant::now();
        loop {
            let left = timeout.saturating_sub(started.elapsed());
            let (next, tables) = self.events.next_announcing(left);
            match next {
                Next::Event(event) => {
                    if let Some(wire::event::Kind::Effect(effect)) = &event.kind
                        && !self.follow_effect_current(effect)
                    {
                        continue;
                    }
                    let host = self.screens.get();
                    match (&event.kind, host) {
                        // A wake is the runtime's own marker: it is handled
                        // here and never reaches the shell.
                        (Some(wire::event::Kind::Wake(_)), host) => {
                            if let Some(host) = host {
                                host.wake(self);
                            }
                        }
                        (Some(wire::event::Kind::JobDone(done)), host) => {
                            if let Some(host) = host {
                                host.job_done(self, done.job, done.bytes.clone());
                            }
                        }
                        // THE ASSISTANT'S STREAM goes to the screens that listen (the chat)
                        // and on to the shell too, like a change: the stream is part of the ABI,
                        // and a shell with a runtime simply ignores it.
                        (Some(wire::event::Kind::Assist(assist)), host) => {
                            let _delivery = if let Some(wire::assist_event::Kind::Loaded(status)) =
                                &assist.kind
                            {
                                let Some(delivery) = self.begin_load_delivery(status) else {
                                    continue;
                                };
                                Some(delivery)
                            } else {
                                None
                            };
                            if let Some(rooms) = self.rooms.get() {
                                rooms.assist(self, assist);
                            }
                            if let Some(host) = host {
                                host.assist(self, assist);
                            }
                            return Ok(Some(event));
                        }
                        (Some(wire::event::Kind::Change(_)), host) => {
                            if !tables.is_empty() {
                                self.notify_changed(&tables);
                                if let Some(rooms) = self.rooms.get() {
                                    rooms.changed(self, &tables);
                                }
                                if let Some(host) = host {
                                    host.changed(self, &tables);
                                }
                            }
                            return Ok(Some(event));
                        }
                        _ => return Ok(Some(event)),
                    }
                }
                Next::OutputOverflow => {
                    let diagnostic_id = self.poison("event-overflow");
                    self.events.close();
                    return Err(CoreError::Poisoned { diagnostic_id });
                }
                Next::RefreshNotifications => match self.notification_update() {
                    Ok(Some(event)) => return Ok(Some(event)),
                    Ok(None) => {}
                    Err(error) => tracing::warn!(%error, "notification refresh failed"),
                },
                Next::Timeout => return Ok(None),
                Next::Closed => return Err(CoreError::Closed),
            }
        }
    }

    /// Close the handle.
    ///
    /// Unblocks every thread parked in [`Self::next_event`] with
    /// [`CoreError::Closed`], then closes the vault file (waiting for a batch in flight). Idempotent: closing twice is not
    /// an error, because a shell tearing down does not want to track whether
    /// somebody else already did.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.screen_jobs.close();
        self.assist.cancel_all();
        // A chat door may outlive this handle through a parked native session.
        // Clear the shared session before teardown so retaining that door cannot
        // retain the Locker key after close.
        self.locker_epoch
            .store(next_locker_epoch(), Ordering::SeqCst);
        *self
            .locker_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.fill.clear();
        self.events.close();
        // THE VAULTS THE SHELF HOLDS GO WITH THE DOOR TO THEM.
        if let Some(vaults) = self.vaults.get() {
            vaults.close_all();
        }
        // THE FILE IS RELEASED HERE, NOT WHEN THE LAST CLONE HAPPENS TO DROP. A background pass
        // (`tidy_in_background`) holds the state for one batch; if it were the last holder, the
        // vault's closing writes (statistics, a checkpoint) would land on its thread after `close`
        // returned, into a file the caller may already have replaced or be inspecting.
        drop(
            self.vault
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(),
        );
        drop(self.plane.ledgers().retire());
    }

    /// CLOSE THE FILE ITSELF, so what is on disk is the whole vault.
    ///
    /// [`Self::close`] releases the waiters and drops the connection, which is
    /// right for a shell: the file is reopened on the next launch and SQLite's
    /// `-wal` is part of the vault, not a leftover, and a drop swallows what a
    /// checkpoint refuses. It is WRONG for a process whose artifact is the file — a
    /// fixture writer, a seeder — because a `-wal` that is never checkpointed
    /// holds every row the run wrote, and a copy of the `.db` alone is an
    /// EMPTY vault that opens without an error and draws nothing.
    ///
    /// That is not hypothetical: `seed-demo-vault` left a 4 KB file beside a
    /// 19 MB `-wal`, `mobile/scripts/demo-vault.sh` copied the `.db` and
    /// dropped the sidecars by design, and the phone opened a vault with no
    /// rows in it. Nothing failed anywhere along that path.
    ///
    /// So this is the door that ENDS a vault: the connection is taken out and
    /// [`Vault::finish`]ed — the log is checkpointed into the file and the
    /// connection closed — and a refusal is returned rather than swallowed, a
    /// file that would not close being a fixture that lies. `Vault::finish`
    /// carries the rest of the argument, including why a plain close cannot do
    /// this.
    ///
    /// Idempotent, and everything after it is [`CoreError::Unpaired`]:
    /// [`Self::with_vault`] answers that for a core holding no file, which is
    /// the state this leaves behind.
    pub fn close_file(&self) -> Result<()> {
        let taken = self
            .vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        drop(self.plane.ledgers().retire());
        match taken {
            Some(vault) => Ok(vault.finish()?),
            None => Ok(()),
        }
    }

    /// Whether this handle is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Mark this handle poisoned, returning the diagnostic id filed.
    ///
    /// Called by `crates/core-ffi` from its `catch_unwind` wrapper. The id is
    /// the thing a crash report and a log line have in common, which is what
    /// makes a support bundle answerable.
    pub fn poison(&self, what: &str) -> String {
        let ordinal = self.diagnostics.fetch_add(1, Ordering::SeqCst);
        let diagnostic_id = format!("panic-{what}-{ordinal}");
        let mut poison = self
            .poison
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The FIRST panic is the one filed. A later one is a symptom of running
        // on poisoned state, and overwriting would lose the cause.
        if poison.is_none() {
            *poison = Some(diagnostic_id.clone());
        }
        poison.clone().unwrap_or(diagnostic_id)
    }

    /// The diagnostic id a poisoned handle was filed under.
    #[must_use]
    pub fn poisoned_as(&self) -> Option<String> {
        self.poison
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Whether this core holds the vault's keys (a seed it was opened with), which a laptop
    /// pairing needs. A vault that is not open refuses.
    ///
    /// # Errors
    /// [`CoreError::Unpaired`] with no file.
    pub fn keyed(&self) -> Result<bool> {
        if let Some(front) = self.foreground_if_shelved() {
            return front.keyed();
        }
        self.with_vault(|_| Ok(self.keys.is_some()))
    }

    /// Run a body with the vault. The **one** way anything reaches the file.
    ///
    /// Refuses [`CoreError::Unpaired`] when this seat holds no copy. That is a
    /// STATE the shell draws — "scan a pairing code" — and not a fault: the
    /// alternative was `Core::open` failing outright, which is what left a
    /// phone's replica to be placed by a shell script.
    pub fn with_vault<T>(&self, body: impl FnOnce(&Vault) -> Result<T>) -> Result<T> {
        self.check_open()?;
        self.mark_used();
        let held = self
            .vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(vault) = held.as_ref() else {
            return Err(CoreError::Unpaired);
        };
        let answer = body(vault);
        // A commit that trashed or restored a big label left search rows owed.
        let owed =
            !self.index_draining.load(Ordering::Relaxed) && vault.index_owed().unwrap_or(false);
        drop(held);
        if owed {
            self.start_index_drain();
        }
        answer
    }

    /// Run a body with the vault when there is one, and with `None` when this
    /// core holds no file: what a read that also answers without a vault —
    /// the backup status — goes through.
    pub fn with_vault_if_any<T>(
        &self,
        body: impl FnOnce(Option<&Vault>) -> Result<T>,
    ) -> Result<T> {
        self.check_open()?;
        self.mark_used();
        let held = self
            .vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        body(held.as_ref())
    }

    /// The open core over `path`, woken if it rests. Found by its file: the shelf knows a vault by
    /// its owner's person row, never by the identity a restore works under.
    pub(crate) fn core_over(&self, path: &std::path::Path) -> Option<Handle> {
        if self.path == path {
            return Handle::of(self);
        }
        let vaults = self.vaults.get().filter(|_| path.exists())?;
        let over = |core: &Handle| core.path() == path;
        vaults.awake().into_iter().find(over).or_else(|| {
            vaults
                .held()
                .iter()
                .filter_map(|held| vaults.core_of(&held.vault_id))
                .find(over)
        })
    }

    /// Refuse, before anything is claimed, a vault this phone has open in a directory other than
    /// `home`: the restore would lay a second copy beside it and never see its unsent changes.
    ///
    /// # Errors
    /// [`CoreError::Invariant`] when it is.
    pub(crate) fn refuse_a_vault_held_elsewhere(
        &self,
        keyring: &crate::phone::Keyring,
        home: &std::path::Path,
    ) -> Result<()> {
        let Some(vaults) = self.vaults.get() else {
            return Ok(());
        };
        let identity = keyring.vault_hex();
        let elsewhere = vaults.awake().into_iter().any(|core| {
            core.vault_hex().as_ref() == Some(&identity) && core.path().parent() != Some(home)
        });
        if elsewhere {
            return Err(CoreError::Invariant {
                context: "the vault this phone holds is not in its own directory".to_owned(),
            });
        }
        Ok(())
    }

    pub(crate) fn install_restored_file<T>(
        &self,
        path: &std::path::Path,
        paired: &crate::phone::pair::GrantedToken,
        cancellation: Option<&Cancellation>,
        install: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let target = self.core_over(path);
        let Some(target) = target else {
            if let Some(stop) = cancellation {
                stop.check()?;
            }
            let answer = install();
            if answer.is_ok() {
                if let Err(error) = crate::phone::swap::opened(path) {
                    if let Err(recovery) = crate::phone::swap::recover(path) {
                        tracing::error!(%recovery, "the replaced copy could not be put back; launch will");
                    }
                    return Err(error);
                }
                if let Err(error) = crate::phone::swap::settle(path) {
                    tracing::error!(%error, "the replaced copy was not deleted; launch will");
                }
            }
            return answer;
        };
        target.file_generation.fetch_add(1, Ordering::SeqCst);
        target.check_progress.ask_stop();
        target.staging.cancel_library_source(None);
        target.forget_imports();
        let bytes = target.bytes();
        let mut slot = target
            .vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(stop) = cancellation {
            stop.check()?;
        }
        if let Some(vault) = slot.take()
            && let Err(error) = vault.finish()
        {
            *slot = Some(Core::open_vault(
                path,
                true,
                false,
                target.stamp.as_ref(),
                bytes.as_ref(),
            )?);
            return Err(error.into());
        }
        let ledgers = target.plane.ledgers();
        let retired = ledgers.retire();
        let answer = install();
        let open = || Core::open_vault(path, true, false, target.stamp.as_ref(), bytes.as_ref());
        // The journal goes first: a file opened while it stands is undone by the next launch,
        // with whatever the member wrote to it.
        let reopen_old = || crate::phone::swap::recover(path).and_then(|()| open());
        let refused = if answer.is_ok() {
            open()
                .and_then(|vault| match crate::phone::swap::opened(path) {
                    Ok(()) => Ok(vault),
                    Err(error) => {
                        let _ = vault.close();
                        Err(error)
                    }
                })
                .map(|vault| *slot = Some(vault))
                .err()
        } else {
            None
        };
        if slot.is_none() {
            match reopen_old() {
                Ok(vault) => *slot = Some(vault),
                Err(recovery) => {
                    tracing::error!(%recovery, "the replaced copy could not be put back; launch will");
                    return match refused {
                        Some(error) => Err(error),
                        None => answer,
                    };
                }
            }
        }
        if let Some(error) = refused {
            return Err(error);
        }
        drop(retired);
        let gateway_id = paired.gateway_id.hex();
        let bookkeeping = || -> Result<()> {
            let state = target.plane.state()?;
            if let Some(mut gateway) = state
                .gateway(&gateway_id)
                .map_err(crate::phone::plane_error)?
                && gateway.epoch != paired.epoch
            {
                gateway.epoch = paired.epoch;
                state
                    .add_gateway(&gateway)
                    .map_err(crate::phone::plane_error)?;
            }
            let now = slot.as_ref().map_or(0, |vault| {
                u64::try_from(vault.clock().now_ms()).unwrap_or(0)
            });
            state
                .set_reach(
                    &gateway_id,
                    centraid_vault::backup::state::Reach::Ok,
                    None,
                    now,
                )
                .map_err(crate::phone::plane_error)?;
            Ok(())
        };
        if let Err(error) = bookkeeping() {
            tracing::error!(%error, "the restored vault's gateway record was not updated");
        }
        let mut tokens = crate::phone::link::Tokens::new();
        tokens.insert(gateway_id, paired.token);
        target.plane.restored(tokens);
        target
            .library_plan
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        *target
            .native_drr
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            crate::phone::native::Drr::default();
        *target
            .locker_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        target.fill.clear();
        target
            .locker_epoch
            .store(next_locker_epoch(), Ordering::SeqCst);
        drop(slot);
        if answer.is_ok()
            && let Err(error) = crate::phone::swap::settle(path)
        {
            tracing::error!(%error, "the replaced copy was not deleted; launch will");
        }
        answer
    }

    fn start_record_over(&self) -> Result<()> {
        self.with_vault_if_any(|_| self.plane.start_record_over())?;
        let root = self
            .owned_bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|door| door.store().root().to_path_buf());
        root.map_or(Ok(()), |root| self.open_own_bytes(root))
    }

    /// The backup's standing as the ledger and the vault say it: the one
    /// reading behind the `backup_status` door and the shell's `backup-status`
    /// query. It dials nobody.
    ///
    /// # Errors
    /// The ledger's refusal, or a vault that will not read.
    pub(crate) fn backup_standing(&self) -> Result<wire::BackupStatusResponse> {
        self.with_vault_if_any(|vault| {
            let damaged = || wire::BackupStatusResponse {
                record_damaged: true,
                first_item_ms: vault.and_then(crate::phone::first_item_ms),
                ..Default::default()
            };
            if self.plane.record_damaged() {
                return Ok(damaged());
            }
            match self.record_standing(vault) {
                Err(error) if self.plane.blames_the_record(&error) => Ok(damaged()),
                read => read,
            }
        })
    }

    fn record_standing(&self, vault: Option<&Vault>) -> Result<wire::BackupStatusResponse> {
        let unread = |state: &DeviceState| self.photo_library_unread(state);
        let mut status =
            crate::phone::backup_status(&self.plane, vault, self.keys.as_ref(), &unread)?;
        if vault.is_some()
            && let Some(bytes) = self.bytes()
        {
            status.restoring = crate::phone::restore_progress(&self.plane, bytes.store(), &unread)?;
        }
        status.checking = Some(self.check_progress.read()).filter(|check| check.running);
        Ok(status)
    }

    /// Whether this core holds a copy of the vault.
    ///
    /// The fact a shell draws its first screen from, alongside
    /// [`crate::phone::backup_status`]'s `destinations`: no file, versus a
    /// file with no gateway, versus both.
    #[must_use]
    pub fn holds_a_replica(&self) -> bool {
        self.vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// The folder that holds this phone's vaults, one folder each.
    fn vaults_root(&self) -> std::path::PathBuf {
        use std::path::Path;
        let beside = |path: &Path| {
            path.parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        };
        if !self.holds_a_replica() && self.path.is_file() {
            return beside(&beside(&self.path));
        }
        self.vaults()
            .and_then(|vaults| vaults.recovery_directory().map(Path::to_path_buf))
            .unwrap_or_else(|| beside(&self.path))
    }

    /// The command catalogue this core serves.
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// WHO THIS CORE'S COMMANDS RUN AS (#1029 §1).
    ///
    /// Taken from the handle and never from the request. See
    /// `crate::api::invoke` for why there is nothing else it could be, and
    /// [`OWNER_DEVICE`] for what a receipt ends up naming.
    #[must_use]
    pub fn owner(&self) -> centraid_vault::Principal {
        centraid_vault::Principal::owner(OWNER_DEVICE)
    }

    pub(crate) fn pdf_signature_key(&self) -> Result<centraid_vault::pdf::SignatureKey> {
        let keys = self.keys.as_ref().ok_or_else(|| CoreError::Unavailable {
            reason: "The signature needs this vault’s key.".to_owned(),
        })?;
        Ok(centraid_vault::pdf::SignatureKey::derive(
            keys.vault.root.as_bytes(),
        ))
    }

    /// RUN ONE REGISTERED COMMAND BY NAME, IN RUST (#1135).
    ///
    /// Not a door a shell reaches: the FFI carries no command request, and a
    /// screen's write is [`Self::act`]. This is for the Rust beside the core
    /// that names a command no app's manifest declares — the vault shelf's
    /// `vault.rename`, a seeding tool, a test laying the rows it reads — and it
    /// takes the one write path `act` and the chat's confirmed card take
    /// (`crate::api::command`): the change feed is told after the commit.
    /// `invoke_key` is required for correlation but is not retained or used to
    /// deduplicate this command path.
    ///
    /// # Errors
    /// [`CoreError::InvalidRequest`] for an empty key or a refused seal; the
    /// vault's own failures; [`CoreError::Unpaired`] with no file.
    pub fn command(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
    ) -> Result<centraid_vault::commands::CommandOutcome> {
        self.command_as(name, input, invoke_key, false)
    }

    /// [`Self::command`], said to be an editor's autosave when `quiet`: the vault folds it into
    /// the edit session's one version.
    ///
    /// # Errors
    /// As [`Self::command`].
    pub fn command_as(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
        quiet: bool,
    ) -> Result<centraid_vault::commands::CommandOutcome> {
        self.command_then(name, input, invoke_key, quiet, |_, outcome| Ok(outcome))
    }

    pub(crate) fn command_then<T>(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
        quiet: bool,
        finish: impl FnOnce(&Vault, centraid_vault::commands::CommandOutcome) -> Result<T>,
    ) -> Result<T> {
        self.command_keyed_then(name, input, invoke_key, quiet, None, finish)
    }

    pub(crate) fn command_keyed_then<T>(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
        quiet: bool,
        key: Option<&centraid_vault::action_key::KeyMark<'_>>,
        finish: impl FnOnce(&Vault, centraid_vault::commands::CommandOutcome) -> Result<T>,
    ) -> Result<T> {
        self.check_open()?;
        if let Some(front) = self.foreground_if_shelved() {
            if key.is_some() {
                return Err(CoreError::Unpaired);
            }
            return front.command_then(name, input, invoke_key, quiet, finish);
        }
        self.refuse_if_read_only()?;
        let call = crate::api::Invocation {
            name: name.to_owned(),
            input: serde_json::to_vec(input).map_err(|error| CoreError::Invariant {
                context: format!("a command's input is not JSON: {error}"),
            })?,
            invoke_key: invoke_key.to_owned(),
            quiet,
            actor: None,
        };
        let changes = crate::events::ChangeFeed::new(self.events());
        let owner = if name == "document.set_signature" {
            self.owner().with_signature_key(self.pdf_signature_key()?)
        } else {
            self.owner()
        };
        self.with_vault(|vault| {
            let outcome = if key.is_some() {
                crate::api::invoke_if(
                    vault,
                    &self.registry,
                    &owner,
                    &call,
                    &changes,
                    key,
                    crate::device::inbox::receipt,
                )?
            } else {
                crate::api::command(vault, &self.registry, &owner, &call, &changes, None)?
            };
            self.fold_wal_if_oversized(vault);
            if outcome.status == centraid_vault::CommandStatus::Executed
                && !outcome.replayed
                && (name == "txn.import_repeat"
                    || (name == "txn.add_repeat" && outcome.output["more"] == true))
            {
                self.tidy_in_background("centraid-money-repeats", Tidy::Repeats);
            }
            finish(vault, outcome)
        })
    }

    /// Whether another phone took this vault over, or may have (#1301): the one check every
    /// member or background write goes through.
    pub(crate) fn is_read_only(&self) -> bool {
        matches!(crate::act::read_only(&self.plane), Ok(Some(_)))
    }

    /// The refusal a write gets while this vault takes none.
    ///
    /// # Errors
    /// [`CoreError::VaultMoved`] once the ledger knows; [`CoreError::Refused`] while a claim
    /// of this phone's own is unsettled; the ledger's own refusal.
    pub(crate) fn refuse_if_read_only(&self) -> Result<()> {
        match crate::act::read_only(&self.plane)? {
            Some(ReadOnly::Moved(epoch)) => Err(CoreError::VaultMoved {
                current_epoch: epoch,
                moved_at_ms: 0,
            }),
            Some(ReadOnly::Unsettled) => Err(CoreError::Refused {
                sentence: UNSETTLED.to_owned(),
            }),
            None => Ok(()),
        }
    }

    /// THE DOOR A CHAT'S NATIVE SESSION READS AND WRITES THROUGH (#1088).
    ///
    /// It holds clones of this handle's own lock, registry and event queue, so
    /// it outlives the call that made it and still reaches the one open vault
    /// only through [`Self::with_vault`]'s mutex. See
    /// [`crate::assist::door::CoreDoor`].
    pub fn assist_door(&self) -> crate::assist::door::CoreDoor {
        crate::assist::door::CoreDoor::new(
            Arc::clone(&self.vault),
            Arc::clone(&self.registry),
            Arc::clone(&self.locker_session),
            self.events(),
            self.owner(),
            crate::phone::Plane::of(&self.path),
            self.hour_cycle_12(),
        )
    }

    // ------------------------------------------------------------ internals --

    fn check_open(&self) -> Result<()> {
        if let Some(diagnostic_id) = self.poisoned_as() {
            // POISON BEFORE CLOSED: a poisoned handle that was then closed is
            // still poisoned, and the shell needs the diagnostic id.
            return Err(CoreError::Poisoned { diagnostic_id });
        }
        if self.is_closed() {
            return Err(CoreError::Closed);
        }
        Ok(())
    }

    fn assert_not_on_the_ui_thread(&self) {
        #[cfg(debug_assertions)]
        if let Some(named) = &self.ui_thread_name
            && let Some(current) = std::thread::current().name()
        {
            debug_assert_ne!(
                current, named,
                "`call` blocks and must never run on the UI thread the shell named; \
                 dispatch it to a core thread"
            );
        }
        // In release the assertion is gone and the field is still read by the
        // debug build, so it is not dead. `_` keeps the release build honest.
        let _ = &self.ui_thread_name;
    }

    fn dispatch(
        &self,
        request: &wire::Request,
        request_id: u64,
        _kind: RequestKind,
    ) -> Result<wire::Response> {
        let Some(kind) = &request.kind else {
            return Err(CoreError::Unsupported {
                type_url: "centraid.core.v1.Request".to_owned(),
            });
        };
        use wire::request::Kind as K;
        let cancellation = Cancellation {
            state: self.me.clone(),
            request_id,
            file_generation: Some(self.file_generation.load(Ordering::SeqCst)),
            pass: false,
            check: false,
        };

        // THE FAULT-INJECTION DOOR, behind a feature that is never on in a
        // release (#1020 wave 3, lane E finding 4).
        //
        // Clause 9 of the C ABI is the half a SHELL depends on: `PANICKED`
        // arrives as a typed failure, the handle stays poisoned, and the first
        // diagnostic id is the one kept. `core-ffi`'s clause-9 test drove
        // `Handle::poison` directly and said so in its own comment, because a
        // real panic inside `call` needed an injection point that did not
        // exist — so nothing proved that the real library produces what a fake
        // ABI produces.
        //
        // It rides the EXISTING `Act` request rather than a new symbol:
        // clause 10 says five symbols and means it, and a shell that needed a
        // sixth to test the fifth would have a sixth in production.
        // `abi-five-symbols` still counts five, because nothing is exported.
        #[cfg(feature = "debug-fault")]
        if let K::Act(act) = kind
            && act.app == DEBUG_FAULT_APP
            && act.action == DEBUG_FAULT_ACTION
        {
            panic!("debug-fault: a deliberate panic for a shell's clause-9 test");
        }

        match kind {
            K::Hello(hello) => Ok(response(wire::response::Kind::Hello(self.hello(hello)))),
            K::Page(page_request) => Ok(response(wire::response::Kind::Page(
                self.with_vault(|vault| crate::api::page(vault, page_request))?,
            ))),
            K::ContentUrls(refs) => Ok(response(wire::response::Kind::ContentUrls(
                self.with_vault(|vault| crate::api::content_urls(vault, refs))?,
            ))),
            K::DocumentText(ask) => {
                let changes = crate::events::ChangeFeed::new(self.events());
                let answer = self.with_vault(|vault| {
                    let answer = crate::api::document_text(vault, ask, &changes)?;
                    if ask.result.is_some() {
                        self.fold_wal_if_oversized(vault);
                    }
                    Ok(answer)
                })?;
                Ok(response(wire::response::Kind::DocumentText(answer)))
            }
            K::Stage(frame) => Ok(response(wire::response::Kind::Stage(self.stage(frame)?))),
            // THE VAULT IS FOUNDED INSIDE THE FILE THIS HANDLE IS OPEN ON
            // (#1029 W5, hand-off 1). `with_vault` is what answers
            // `CoreError::Unpaired` when there is no file at all, which is the
            // correct refusal: founding needs a file, and a path that opened is
            // what `create` produced.
            K::Found(request) => Ok(response(wire::response::Kind::Found(self.with_vault(
                |vault| crate::api::found(vault, &self.registry, &self.owner(), request),
            )?))),
            // THE PASS (#1080). Not through `with_vault` for its whole length:
            // the vault is held for the reads a pass makes and for the instant
            // a snapshot's copy begins, never for the copy or across the network, so a screen's reads go on while
            // a backup runs.
            K::Drain(request) => Ok(response(wire::response::Kind::Drain(
                self.drain(request, cancellation)?,
            ))),
            K::CheckBackup(request) => Ok(response(wire::response::Kind::CheckBackup(
                self.check_backup(request, &cancellation)?,
            ))),
            // THE TOKENS THE SHELL KEEPS (#1191, E12): held in memory, written nowhere.
            K::GatewayTokens(request) => Ok(response(wire::response::Kind::GatewayTokens(
                crate::phone::gateway_tokens(&self.plane, self.keys.as_ref(), request)?,
            ))),
            // THE MEMBER'S UNDO of what a gateway is holding (#1191, E6).
            K::UndoHeld(request) => {
                let runtime = self.runtime_handle()?;
                Ok(response(wire::response::Kind::UndoHeld(
                    crate::phone::undo_held(&self.plane, self.keyring()?, &runtime, request)?,
                )))
            }
            // PAIRING NEEDS NO VAULT TO BE OPEN: it needs the vault's keys,
            // and keeps the gateway in the ledger beside the file.
            K::PairPhone(request) => {
                if request.stop {
                    self.plane.pairing().stop(request.attempt);
                    return Ok(response(wire::response::Kind::PairPhone(
                        wire::PairResponse::default(),
                    )));
                }
                let runtime = self.runtime_handle()?;
                // HOW FAR THIS COPY HAS RUN, read before the network is
                // touched and the vault let go (the sweep's F4): a takeover
                // compares it with the head it would claim.
                let own = self.with_vault_if_any(|vault| {
                    vault.map(crate::phone::pair::History::of).transpose()
                })?;
                let started_over = std::cell::Cell::new(false);
                let paired = crate::phone::pair::pair(
                    &self.plane,
                    self.keys.as_ref(),
                    own.as_ref(),
                    request,
                    &runtime,
                    &|| {
                        self.start_record_over()?;
                        started_over.set(true);
                        Ok(())
                    },
                )?;
                if started_over.get() {
                    self.follow_library_again();
                }
                Ok(response(wire::response::Kind::PairPhone(paired)))
            }
            // NOR DOES A RESTORE, and for the same reason with more force: the
            // vault it is about does not exist on this device yet. That is the
            // whole of what it is for (F2).
            K::Restore(request) => {
                let cancellation = Cancellation {
                    file_generation: None,
                    ..cancellation
                };
                let runtime = self.runtime_handle()?;
                // A CORE THAT HOLDS NO VAULT OVER A FILE THAT IS THERE is the handle a shell asked
                // for after the vault failed to open as damaged (decision 35): the restore may
                // replace that vault and nothing else. A front core's path is never a file.
                let over_damaged = !self.holds_a_replica() && self.path.is_file();
                Ok(response(wire::response::Kind::Restore(if over_damaged {
                    crate::phone::restore::run_over_damaged(
                        &self.path,
                        request,
                        &runtime,
                        Some(cancellation),
                        self.plane.pkarr_relays(),
                        &mut |_| {},
                    )?
                } else {
                    crate::phone::restore::run_cancellable(
                        &self.vaults_root().join(crate::config::FRONT_FILE),
                        request,
                        &runtime,
                        cancellation,
                        self.plane.pkarr_relays(),
                        self,
                    )?
                })))
            }
            // A STATUS READ ANSWERS WITH OR WITHOUT A VAULT: the ledger is
            // beside the file, and the content counts need the file.
            K::BackupStatus(_) => Ok(response(wire::response::Kind::BackupStatus(
                self.backup_standing()?,
            ))),
            // THE 24 WORDS NEED NO VAULT EITHER (#1047 E1): a first launch
            // mints them before there is a vault to found, and a restore
            // judges them before there is one to lay down. Pure functions of
            // the words and the OS's entropy — see `phone::phrase`.
            // THE ON-DEVICE CHAT (see `assist.proto`). A turn runs on this
            // thread and holds the vault only inside a read.
            K::Assist(request) => Ok(response(wire::response::Kind::Assist(
                crate::assist::answer(self, request)?,
            ))),
            K::Phrase(request) => Ok(response(wire::response::Kind::Phrase(
                crate::phone::phrase::answer(request, &self.vaults_root())?,
            ))),
            // THE KEEP LIST AND THE CENSUS (#1029, the photos port). Through
            // `with_vault` for every arm, because the vault lock is what
            // serialises two toggles of one list — see `originals::answer`.
            K::Originals(request) => Ok(response(wire::response::Kind::Originals(
                self.with_vault(|vault| crate::originals::answer(vault, &self.path, request))?,
            ))),
            // AN APP'S OWN QUERY, RUN WHERE IT IS WRITTEN (#1046). Through
            // `with_vault` like a page read, because it IS page reads — the
            // app crate's, through `app_query::VaultDoor`.
            K::AppQuery(request) => Ok(response(wire::response::Kind::AppQuery(Box::new(
                self.with_vault(|vault| crate::app_query::answer(vault, request))?,
            )))),
            // THE ONE READ (#1135): the app's manifest names the query, the core
            // reads its arguments by name and runs the app's own query.
            K::Load(request) => Ok(response(wire::response::Kind::Load(Box::new(
                self.load(request)?,
            )))),
            // THE SCREEN RUNTIME (#1135, lane C2): navigation and a screen's
            // events. A core with no runtime attached refuses by name.
            K::Screen(request) => {
                if let Some(wire::screen_request::Kind::Environment(environment)) = &request.kind {
                    self.hear_clock(environment);
                }
                let host = self.screens.get().ok_or_else(|| CoreError::Unsupported {
                    type_url: "centraid.core.v1.ScreenRequest".to_owned(),
                })?;
                Ok(response(wire::response::Kind::Screen(Box::new(
                    host.call(self, request)?,
                ))))
            }
            // THE APP PLANE: a room by key and a room's events, and the notification service.
            K::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::MemberWidgets(request)),
            }) => Ok(response(wire::response::Kind::Room(wire::RoomResponse {
                member_widgets: Some(self.member_widget_request(request)?),
                ..Default::default()
            }))),
            K::Room(request) => {
                let host = self.rooms.get().ok_or_else(|| CoreError::Unsupported {
                    type_url: "centraid.core.v1.RoomRequest".to_owned(),
                })?;
                let mut request = request.clone();
                if let Some(wire::room_request::Kind::Open(open)) = request.kind.as_mut() {
                    if !open.deep_link.is_empty() {
                        let parsed =
                            crate::device::open_url::parse(&open.deep_link).map_err(|error| {
                                CoreError::InvalidRequest {
                                    detail: error.to_string(),
                                }
                            })?;
                        if let Some(link_owner) = parsed.owner_vault_id.as_deref() {
                            if !open.owner_vault_id.is_empty() && open.owner_vault_id != link_owner
                            {
                                return Err(CoreError::InvalidRequest {
                                    detail: "this link belongs to a different vault".to_owned(),
                                });
                            }
                            open.owner_vault_id = link_owner.to_owned();
                        }
                        if !open.owner_vault_id.is_empty()
                            && open.owner_vault_id != crate::rooms::RoomCtx::vault_id(self)
                        {
                            return Err(CoreError::InvalidRequest {
                                detail: "this link belongs to a different vault".to_owned(),
                            });
                        }
                        open.key =
                            parsed
                                .route_key()
                                .map_err(|error| CoreError::InvalidRequest {
                                    detail: error.to_string(),
                                })?;
                        open.deep_link.clear();
                    } else if !open.owner_vault_id.is_empty()
                        && open.owner_vault_id != crate::rooms::RoomCtx::vault_id(self)
                    {
                        return Err(CoreError::InvalidRequest {
                            detail: "this link belongs to a different vault".to_owned(),
                        });
                    }
                }
                let answer = host.call(self, &request)?;
                if let Some(wire::room_request::Kind::Lifecycle(lifecycle)) = &request.kind {
                    if lifecycle.phase() == wire::room_lifecycle::Phase::Foreground {
                        let front = self.foreground_if_shelved();
                        if (front.is_some() || self.vaults().is_none()) && !self.fills_only() {
                            let front = front.as_deref().unwrap_or(self);
                            front.write_what_filling_left();
                            front.tidy_in_background("centraid-money-repeats", Tidy::Repeats);
                        }
                    }
                    self.follow_lifecycle(lifecycle);
                }
                Ok(response(wire::response::Kind::Room(answer)))
            }
            K::LockerFill(request) => {
                let host = self.rooms.get().ok_or_else(|| CoreError::Unsupported {
                    type_url: "centraid.core.v1.LockerFillRequest".to_owned(),
                })?;
                Ok(response(wire::response::Kind::LockerFill(
                    host.fill(self, request)?,
                )))
            }
            K::Device(request) => Ok(response(wire::response::Kind::Device(
                self.device_call(request)?,
            ))),
            K::Follow(request) => Ok(response(wire::response::Kind::Follow(
                self.follow_call(request)?,
            ))),
            K::ShareIn(request) => Ok(response(wire::response::Kind::ShareIn(
                self.share_in_call(request, cancellation)?,
            ))),
            K::Notify(request) => Ok(response(wire::response::Kind::Notify(Box::new(
                self.notify_call(request)?,
            )))),
            // THE ONE WRITE (#1135): the app's manifest names the action; the
            // core runs the duplicate-tap, frozen-vault and schema rules.
            K::Act(request) => Ok(response(wire::response::Kind::Act(Box::new(
                self.act(request)?,
            )))),
            // THE BACKUP PLANE'S DOORS BESIDE THE PASS (#1080). See
            // `phone.proto` and `crate::phone`.
            K::FetchOriginal(request) => {
                let runtime = self.runtime_handle()?;
                let mut fetched = crate::phone::fetch::fetch_original_cancellable(
                    self,
                    self.keyring()?,
                    request,
                    &runtime,
                    Some(cancellation),
                )?;
                if request.paint_marks
                    && !fetched.path.is_empty()
                    && let Some(copy) = self.painted_pdf(&hex::encode(&request.content_hash))
                {
                    fetched.path = copy;
                }
                Ok(response(wire::response::Kind::FetchOriginal(fetched)))
            }
            K::Pins(_) => Ok(response(wire::response::Kind::Pins(crate::phone::pins(
                &self.plane,
            )?))),
            K::HeldWhole(request) => Ok(response(wire::response::Kind::HeldWhole(
                crate::phone::held_whole(&self.plane, self.keyring()?, request)?,
            ))),
            K::RestoreState(request) => Ok(response(wire::response::Kind::RestoreState(
                crate::phone::restore_state(
                    &self.plane,
                    self.bytes()
                        .as_ref()
                        .map(centraid_blobs::ContentBytes::store),
                    &|state| self.photo_library_unread(state),
                    request,
                )?,
            ))),
            K::ForgetDestination(request) => {
                let runtime = self.runtime_handle()?;
                Ok(response(wire::response::Kind::ForgetDestination(
                    crate::phone::forget_destination(
                        &self.plane,
                        self.keys.as_ref(),
                        &runtime,
                        request,
                    )?,
                )))
            }
            K::RefreshDestination(request) => {
                let runtime = self.runtime_handle()?;
                Ok(response(wire::response::Kind::RefreshDestination(
                    crate::phone::refresh_destination(&self.plane, &runtime, request)?,
                )))
            }
            K::Releasable(request) => {
                let keyring = self.keyring()?;
                Ok(response(wire::response::Kind::Releasable(
                    self.with_vault(|vault| {
                        crate::phone::releasable(&self.plane, &self.path, vault, keyring, request)
                    })?,
                )))
            }
            K::LibraryRefs(request) => Ok(response(wire::response::Kind::LibraryRefs(
                self.with_vault(|vault| crate::phone::library_refs(&self.plane, vault, request))?,
            ))),
            K::RollRefs(request) => Ok(response(wire::response::Kind::RollRefs(
                crate::phone::roll_refs(&self.plane, request)?,
            ))),
            K::LibraryAssets(request) => Ok(response(wire::response::Kind::LibraryAssets(
                self.with_vault(|vault| crate::phone::library_assets(&self.plane, vault, request))?,
            ))),
            K::VaultExport(request) => Ok(response(wire::response::Kind::VaultExport(
                self.vault_export(request)?,
            ))),
            K::Released(request) => {
                let (answer, assets) =
                    self.with_vault(|vault| crate::phone::released(&self.plane, vault, request))?;
                crate::events::ChangeFeed::new(self.events()).blobs_arrived(&assets);
                Ok(response(wire::response::Kind::Released(answer)))
            }
        }
        .map_err(|error| {
            tracing::debug!(request_id, %error, "the core refused a request");
            error
        })
    }

    /// One bounded step of a Rust-owned whole-vault ZIP export. No vault lock is held while the
    /// shell resolves and streams an OS original between calls.
    fn vault_export(
        &self,
        request: &wire::VaultExportRequest,
    ) -> Result<wire::VaultExportResponse> {
        use wire::vault_export_request::{Action as A, SkipReason};
        match A::try_from(request.action).unwrap_or(A::Unspecified) {
            A::Begin => {
                if !request.job_id.is_empty() || !request.photo_id.is_empty() {
                    return Err(CoreError::InvalidRequest {
                        detail: "begin a whole-vault export without a job or photo id".to_owned(),
                    });
                }
                let name = self.with_vault(|vault| {
                    let now = vault.clock().now_text();
                    Ok(vault.read(|connection| {
                        centraid_vault::commands::vault_export::archive_filename(connection, &now)
                    })?)
                })?;
                let mut cancellations = self
                    .vault_export_cancellations
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !cancellations.is_empty() {
                    return Err(CoreError::InvalidRequest {
                        detail: "a whole-vault export is already in progress".to_owned(),
                    });
                }
                let ordinal = NEXT_VAULT_EXPORT_ID.fetch_add(1, Ordering::SeqCst) + 1;
                let job_id = format!("vault-export-{ordinal}");
                let cancelled = Arc::new(AtomicBool::new(false));
                cancellations.insert(job_id.clone(), cancelled);
                Ok(wire::VaultExportResponse {
                    job_id,
                    name,
                    ..wire::VaultExportResponse::default()
                })
            }
            A::Build => {
                let cancelled = self
                    .vault_export_cancellations
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&request.job_id)
                    .cloned()
                    .ok_or_else(|| CoreError::InvalidRequest {
                        detail: "this export job is no longer open".to_owned(),
                    })?;
                if cancelled.load(Ordering::SeqCst) {
                    return Err(CoreError::InvalidRequest {
                        detail: "this export job was cancelled".to_owned(),
                    });
                }
                if !self.vault_export_builds.claim(&request.job_id) {
                    return Err(CoreError::InvalidRequest {
                        detail: "this export job has already been built or is being built"
                            .to_owned(),
                    });
                }
                // Cancellation may race the claim. Recheck before the first filesystem operation.
                if cancelled.load(Ordering::SeqCst) {
                    self.vault_export_builds.release(&request.job_id);
                    return Err(CoreError::InvalidRequest {
                        detail: "this export job was cancelled".to_owned(),
                    });
                }
                let mut job_dir = None;
                let build = (|| {
                    let bytes = self.bytes().ok_or_else(|| CoreError::Unavailable {
                        reason: "this vault has no content store for an export archive".to_owned(),
                    })?;
                    let staging = centraid_vault::bytes::BlobStore::staging_dir(&bytes)
                        .ok_or_else(|| CoreError::Unavailable {
                            reason: "this vault has nowhere to stage an export archive".to_owned(),
                        })?;
                    std::fs::create_dir_all(&staging).map_err(|error| CoreError::Unavailable {
                        reason: format!("the export staging folder could not be opened: {error}"),
                    })?;
                    let dir = staging.join(&request.job_id);
                    if dir.exists() {
                        std::fs::remove_dir_all(&dir).map_err(|error| CoreError::Unavailable {
                            reason: format!("an earlier export could not be cleared: {error}"),
                        })?;
                    }
                    std::fs::create_dir_all(&dir).map_err(|error| CoreError::Unavailable {
                        reason: format!("the export staging folder could not be opened: {error}"),
                    })?;
                    job_dir = Some(dir.clone());
                    let target = dir.join("export.zip");
                    let snapshot = self.with_vault(|vault| {
                        let blobs = vault.blobs().ok_or_else(|| CoreError::Unavailable {
                            reason: "this vault has no content store for an export archive"
                                .to_owned(),
                        })?;
                        vault.read(|connection| {
                            centraid_vault::commands::vault_export::VaultExportSnapshot::capture(
                                connection, blobs,
                            )
                        })
                        .map_err(CoreError::from)
                    })?;
                    let archive =
                        centraid_vault::commands::vault_export::VaultExportArchive::begin(
                            snapshot,
                            &bytes,
                            &target,
                            Arc::clone(&cancelled),
                        )?;
                    if cancelled.load(Ordering::SeqCst) {
                        drop(archive);
                        return Err(CoreError::InvalidRequest {
                            detail: "this export job was cancelled".to_owned(),
                        });
                    }
                    Ok(archive)
                })();
                let archive = match build {
                    Ok(archive) => archive,
                    Err(error) => {
                        if let Some(dir) = job_dir {
                            let _ = std::fs::remove_dir_all(dir);
                        }
                        self.cancel_vault_export(&request.job_id);
                        return Err(error);
                    }
                };
                self.vault_exports
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(request.job_id.clone(), Arc::new(Mutex::new(archive)));
                if cancelled.load(Ordering::SeqCst) {
                    self.cancel_vault_export(&request.job_id);
                    return Err(CoreError::InvalidRequest {
                        detail: "this export job was cancelled".to_owned(),
                    });
                }
                Ok(wire::VaultExportResponse {
                    job_id: request.job_id.clone(),
                    ready: true,
                    ..wire::VaultExportResponse::default()
                })
            }
            A::Next => {
                let job = {
                    let jobs = self
                        .vault_exports
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    jobs.get(&request.job_id).cloned()
                }
                .ok_or_else(|| CoreError::InvalidRequest {
                    detail: "this export job is no longer open".to_owned(),
                })?;
                let mut job = job
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                use centraid_vault::commands::vault_export::ExportStep as S;
                Ok(match job.next_step()? {
                    S::Original(original) => wire::VaultExportResponse {
                        job_id: request.job_id.clone(),
                        original: Some(wire::VaultExportOriginal {
                            photo_id: original.photo_id,
                            os_ref: original.os_ref,
                            content_hash: original.hash,
                            byte_size: original.byte_size,
                            media_type: original.media_type,
                        }),
                        ..wire::VaultExportResponse::default()
                    },
                    S::Advanced => wire::VaultExportResponse {
                        job_id: request.job_id.clone(),
                        advanced: true,
                        ..wire::VaultExportResponse::default()
                    },
                    S::Complete => wire::VaultExportResponse {
                        job_id: request.job_id.clone(),
                        complete: true,
                        ..wire::VaultExportResponse::default()
                    },
                })
            }
            A::Skip => {
                let why = match SkipReason::try_from(request.skip_reason)
                    .unwrap_or(SkipReason::Unspecified)
                {
                    SkipReason::Unavailable => "the photo library could not provide it",
                    SkipReason::Unreadable => "could not be read",
                    SkipReason::Unspecified => {
                        return Err(CoreError::InvalidRequest {
                            detail: "skipping an export original names why it was unavailable"
                                .to_owned(),
                        });
                    }
                };
                let job = {
                    let jobs = self
                        .vault_exports
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    jobs.get(&request.job_id).cloned()
                }
                .ok_or_else(|| CoreError::InvalidRequest {
                    detail: "this export job is no longer open".to_owned(),
                })?;
                let mut job = job
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                job.skip_os_original(&request.photo_id, why)?;
                Ok(wire::VaultExportResponse {
                    job_id: request.job_id.clone(),
                    ..wire::VaultExportResponse::default()
                })
            }
            A::Finish => {
                let archive = self
                    .vault_exports
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&request.job_id)
                    .ok_or_else(|| CoreError::InvalidRequest {
                        detail: "this export job is no longer open".to_owned(),
                    })?;
                let job = match Arc::try_unwrap(archive) {
                    Ok(job) => job,
                    Err(archive) => {
                        self.vault_exports
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .insert(request.job_id.clone(), archive);
                        return Err(CoreError::InvalidRequest {
                            detail: "an export original is still being supplied".to_owned(),
                        });
                    }
                };
                let cancelled = self
                    .vault_export_cancellations
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&request.job_id)
                    .cloned()
                    .ok_or_else(|| CoreError::InvalidRequest {
                        detail: "this export job was cancelled".to_owned(),
                    })?;
                let job = job
                    .into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let finished = match job.finish() {
                    Ok(finished) => finished,
                    Err(error) => {
                        self.cancel_vault_export(&request.job_id);
                        return Err(error.into());
                    }
                };
                if cancelled.load(Ordering::SeqCst) {
                    let _ = std::fs::remove_dir_all(
                        finished
                            .path
                            .parent()
                            .unwrap_or_else(|| std::path::Path::new(".")),
                    );
                    return Err(CoreError::InvalidRequest {
                        detail: "this export job was cancelled".to_owned(),
                    });
                }
                self.vault_export_completed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(
                        request.job_id.clone(),
                        CompletedExportArchive {
                            path: finished.path.clone(),
                        },
                    );
                if cancelled.load(Ordering::SeqCst) {
                    self.cancel_vault_export(&request.job_id);
                    return Err(CoreError::InvalidRequest {
                        detail: "this export job was cancelled".to_owned(),
                    });
                }
                Ok(wire::VaultExportResponse {
                    job_id: request.job_id.clone(),
                    path: finished.path.to_string_lossy().into_owned(),
                    count: finished.count,
                    missing: finished.left_out.len() as u64,
                    left_out: finished
                        .left_out
                        .into_iter()
                        .map(|item| wire::LeftOutOriginal {
                            name: item.name,
                            why: item.why.to_owned(),
                        })
                        .collect(),
                    ..wire::VaultExportResponse::default()
                })
            }
            A::Commit => {
                if request.stage_id.is_empty() || request.photo_id.is_empty() {
                    return Err(CoreError::InvalidRequest {
                        detail: "commit names the staged export original and snapshot photo"
                            .to_owned(),
                    });
                }
                let pending = self
                    .vault_export_stages
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&request.stage_id)
                    .ok_or_else(|| CoreError::InvalidRequest {
                        detail: "this staged export original is no longer available".to_owned(),
                    })?;
                if pending.job_id != request.job_id || pending.photo_id != request.photo_id {
                    self.release_export_claim(&pending.job_id, &pending.photo_id);
                    return Err(CoreError::InvalidRequest {
                        detail: "this staged original does not match the requested export item"
                            .to_owned(),
                    });
                }
                let job = self
                    .vault_exports
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&request.job_id)
                    .cloned()
                    .ok_or_else(|| CoreError::InvalidRequest {
                        detail: "this export job is no longer open".to_owned(),
                    })?;
                let result = job
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .add_os_original(&pending.photo_id, &pending.path);
                let disposition = result?;
                use centraid_vault::commands::vault_export::OriginalDisposition as D;
                Ok(wire::VaultExportResponse {
                    job_id: request.job_id.clone(),
                    archive_disposition: match disposition {
                        D::Added => wire::vault_export_response::ArchiveDisposition::Added,
                        D::Changed => wire::vault_export_response::ArchiveDisposition::Changed,
                        D::Unreadable => {
                            wire::vault_export_response::ArchiveDisposition::Unreadable
                        }
                    } as i32,
                    ..wire::VaultExportResponse::default()
                })
            }
            A::Release => {
                let completed = self
                    .vault_export_completed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&request.job_id);
                if let Some(completed) = completed {
                    self.vault_export_cancellations
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .remove(&request.job_id);
                    self.vault_export_builds.release(&request.job_id);
                    drop(completed);
                } else if self
                    .vault_export_cancellations
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .contains_key(&request.job_id)
                {
                    return Err(CoreError::InvalidRequest {
                        detail: "this export has no completed archive to release".to_owned(),
                    });
                }
                Ok(wire::VaultExportResponse {
                    job_id: request.job_id.clone(),
                    ..wire::VaultExportResponse::default()
                })
            }
            A::Cancel => {
                self.cancel_vault_export(&request.job_id);
                Ok(wire::VaultExportResponse {
                    job_id: request.job_id.clone(),
                    ..wire::VaultExportResponse::default()
                })
            }
            A::Unspecified => Err(CoreError::InvalidRequest {
                detail: "a whole-vault export names a supported job action".to_owned(),
            }),
        }
    }

    pub(crate) fn cancel_vault_export(&self, job_id: &str) {
        let local = self
            .vault_export_cancellations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(job_id)
            || self
                .vault_export_completed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains_key(job_id)
            || self
                .vault_exports
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains_key(job_id)
            || self
                .vault_export_stage_sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .values()
                .any(|(owner, _)| owner == job_id)
            || self
                .vault_export_stages
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .values()
                .any(|staged| staged.job_id == job_id);
        if !local && let Some(vaults) = self.vaults().cloned() {
            for held in vaults.held() {
                if let Some(core) = vaults.core_of(&held.vault_id) {
                    core.cancel_vault_export(job_id);
                }
            }
            return;
        }
        if let Some(cancelled) = self
            .vault_export_cancellations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(job_id)
            .cloned()
        {
            cancelled.store(true, Ordering::SeqCst);
        }
        self.vault_exports
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(job_id);
        self.staging.cancel_export(job_id);
        let (staged_ids, pending) = {
            // StageEnd moves one item from the session map to the receipt map.
            // Holding both maps in the same order makes that transfer atomic
            // with Cancel's drain, so no late receipt can outlive cancellation.
            let mut sessions = self
                .vault_export_stage_sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut stages = self
                .vault_export_stages
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let staged_ids: Vec<String> = sessions
                .iter()
                .filter(|(_, (owner, _))| owner == job_id)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &staged_ids {
                sessions.remove(id);
            }
            let pending_ids: Vec<String> = stages
                .iter()
                .filter(|(_, staged)| staged.job_id == job_id)
                .map(|(id, _)| id.clone())
                .collect();
            let pending = pending_ids
                .into_iter()
                .filter_map(|id| stages.remove(&id))
                .collect::<Vec<_>>();
            (staged_ids, pending)
        };
        for id in staged_ids {
            self.staging.abort(&id);
        }
        drop(pending);
        self.vault_export_cancellations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(job_id);
        self.vault_export_builds.release(job_id);
        self.vault_export_completed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(job_id);
    }

    pub(crate) fn native_backup_stream_active(&self) -> bool {
        self.staging.backup_stream_open()
    }

    pub(crate) fn media_pass_running(&self) -> bool {
        self.turns.pass_running()
    }

    pub(crate) fn charge_native_work(&self) -> Result<()> {
        let charges = self.take_charges();
        if charges == [0, 0] {
            return Ok(());
        }
        let state = self.plane.state()?;
        Self::record_charges(&state, charges)
    }

    pub(crate) fn take_charges(&self) -> [u64; 2] {
        self.native_drr
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .charges()
    }

    pub(crate) fn record_charges(
        state: &centraid_vault::backup::state::DeviceState,
        charges: [u64; 2],
    ) -> Result<()> {
        for (lane, mut bytes) in charges.into_iter().enumerate() {
            while bytes > 0 {
                let piece = bytes.min(8 * 1024 * 1024);
                state
                    .charge_library(lane == 1, piece)
                    .map_err(crate::phone::plane_error)?;
                bytes -= piece;
            }
        }
        Ok(())
    }

    pub(crate) fn abort_library_session(&self, session: &str) {
        self.staging.abort(session);
    }

    pub(crate) fn cancel_library_source(&self, source_key: &str) {
        self.staging.cancel_library_source(Some(source_key));
        self.native_drr
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cancel_source(source_key);
    }

    pub(crate) fn backup_keyring(&self) -> Option<&crate::phone::Keyring> {
        self.keys.as_ref()
    }

    /// The keys a door that seals, signs or names needs, or the refusal a
    /// shell draws as "unlock to back up".
    pub(crate) fn keyring(&self) -> Result<&crate::phone::Keyring> {
        self.keys.as_ref().ok_or_else(|| CoreError::Unavailable {
            reason: "this core holds no vault keys, so it cannot back up; open it with a seed"
                .to_owned(),
        })
    }

    /// "Check my backup" (#1188, B6): each paired device's backup opened in a spare copy.
    /// One at a time; a second ask while one runs answers how far it has got.
    fn check_backup(
        &self,
        request: &wire::CheckBackupRequest,
        cancellation: &Cancellation,
    ) -> Result<wire::CheckBackupResponse> {
        if request.stop {
            self.check_progress.ask_stop();
            return Ok(wire::CheckBackupResponse::default());
        }
        if request.progress_only {
            return Ok(wire::CheckBackupResponse {
                devices: Vec::new(),
                progress: Some(self.check_progress.read()),
            });
        }
        let keyring = self.keyring()?;
        if !self.holds_a_replica() {
            return Err(CoreError::Unpaired);
        }
        self.check_progress.reset();
        let Some(_turn) = self.turns.check() else {
            return Err(CoreError::InvalidRequest {
                detail: "a check is already running".to_owned(),
            });
        };
        self.runtime_handle().and_then(|runtime| {
            crate::phone::check::run(
                self,
                keyring,
                request,
                &runtime,
                &cancellation.clone().of_a_check(),
                &self.check_progress,
            )
        })
    }

    /// Pretend the phone's volume has `bytes` free (`None`: read it again). For tests only: nothing
    /// in a shell calls it.
    #[doc(hidden)]
    pub fn pretend_free_bytes(&self, bytes: Option<u64>) {
        self.plane.pretend_free_bytes(bytes);
    }

    /// The check a pass runs over the fresh copy it just sent. A member's own check goes first.
    pub(crate) fn check_fresh_copy(
        &self,
        keyring: &crate::phone::Keyring,
        request: &wire::CheckBackupRequest,
        runtime: &tokio::runtime::Handle,
        cancellation: &Cancellation,
    ) -> Result<()> {
        if self.turns.check_asked() {
            return Ok(());
        }
        self.check_progress.reset();
        crate::phone::check::run(
            self,
            keyring,
            request,
            runtime,
            &cancellation.clone().of_a_check(),
            &self.check_progress,
        )
        .map(|_| ())
    }

    /// Record one walk of the vault that sealed `ranges` ranges.
    pub(crate) fn note_walk(&self, ranges: u64) {
        self.walks.fetch_add(1, Ordering::Relaxed);
        self.ranges_sealed.fetch_add(ranges, Ordering::Relaxed);
    }

    /// How many times this core has walked the vault for a snapshot, and how many ranges those
    /// walks sealed.
    #[doc(hidden)]
    #[must_use]
    pub fn walks_taken(&self) -> (u64, u64) {
        (
            self.walks.load(Ordering::Relaxed),
            self.ranges_sealed.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn note_blob_source_bytes(&self, bytes: u64) {
        self.blob_source_read_bytes
            .fetch_add(bytes, Ordering::Relaxed);
    }

    #[doc(hidden)]
    pub fn backup_source_bytes(&self) -> u64 {
        self.blob_source_read_bytes.load(Ordering::Relaxed)
    }

    /// How many times this process has tried to reach the paired gateway.
    #[doc(hidden)]
    #[must_use]
    pub fn gateway_tries(&self) -> usize {
        self.plane.gateway_tries()
    }

    /// One pass, one at a time.
    fn drain(
        &self,
        request: &wire::DrainRequest,
        cancellation: Cancellation,
    ) -> Result<wire::DrainResponse> {
        let keyring = self.keyring()?;
        if !self.holds_a_replica()
            && self
                .plane
                .state()?
                .discovery_candidates(1)
                .map_err(crate::phone::plane_error)?
                .is_empty()
        {
            return Err(CoreError::Unpaired);
        }
        if request.records_only {
            let runtime = self.runtime_handle()?;
            return crate::phone::drive::flush_now(
                self,
                keyring,
                request,
                &runtime,
                Some(cancellation),
            );
        }
        let _turn = match self.turns.pass() {
            Ok(turn) => turn,
            // RECORDS GO ON REACHING THE GATEWAY while photos or a check have the turn.
            Err(_) if request.wants_snapshot => {
                let runtime = self.runtime_handle()?;
                return crate::phone::drive::flush_now(
                    self,
                    keyring,
                    request,
                    &runtime,
                    Some(cancellation),
                );
            }
            Err(taken) => {
                return Err(CoreError::InvalidRequest {
                    detail: match taken {
                        crate::phone::turns::Taken::ByPass => "a drain is already running",
                        crate::phone::turns::Taken::ByCheck => "a check is running",
                    }
                    .to_owned(),
                });
            }
        };
        let cancellation = cancellation.of_a_pass();
        let runtime = self.runtime_handle();
        let asked = request.asked.then(|| self.plane.ask());
        let answer = runtime.and_then(|runtime| {
            if let Err(error) = self.settle_imports() {
                if error.code() == wire::ErrorCode::DiskFull {
                    return Err(error);
                }
                tracing::warn!(%error, "photos read by the last pass wait to be read again");
            }
            crate::phone::drive::run_cancellable(
                self,
                keyring,
                request,
                &runtime,
                Some(cancellation),
            )
        });
        drop(asked);
        answer
    }

    /// One staging frame from a shell: the write half's door (#1025 S4;
    /// #1080). See [`crate::stage`]. `end` records what the bytes are before it
    /// answers, so the handle it hands back names bytes this device holds — a
    /// handle for bytes nowhere is a row that will commit and never render.
    fn stage(&self, frame: &wire::StageRequest) -> Result<wire::StageResponse> {
        use wire::stage_request::Kind as S;
        if !frame.owner_vault_id.is_empty()
            && matches!(&frame.kind, Some(S::Begin(_)))
            && self.with_vault(|vault| Ok(vault.vault_id()?))?.as_deref()
                != Some(frame.owner_vault_id.as_str())
        {
            return Err(CoreError::InvalidRequest {
                detail: "the stage belongs to another vault".to_owned(),
            });
        }
        let kind = match frame.kind.as_ref() {
            Some(S::Failure(failure)) => {
                self.settle_imports()?;
                let _camera = (!failure.source_key.is_empty()).then(|| {
                    self.camera_follow
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                });
                let state = self.plane.state()?;
                if let Some(candidate) = state
                    .candidate_by_source_key(&failure.source_key)
                    .map_err(crate::phone::plane_error)?
                    && candidate.version_token == failure.version_token
                    && candidate.state == 0
                {
                    self.staging
                        .cancel_library_source(Some(&failure.source_key));
                    self.native_drr
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .failed(failure);
                    self.wait_candidate(
                        &state,
                        &candidate,
                        u8::try_from(failure.reason.max(1)).unwrap_or(1),
                    )?;
                }
                if failure.source_key.is_empty() && !failure.content_hash.is_empty() {
                    self.native_drr
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .failed(failure);
                    let hash = crate::phone::hash_of(&failure.content_hash)?;
                    if let Some(row) = state.blob_row(&hash).map_err(crate::phone::plane_error)? {
                        let now = self.with_vault(|vault| {
                            Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0))
                        })?;
                        let retry = now.saturating_add(
                            60_000_u64.saturating_mul(1_u64 << row.attempts.min(8)),
                        );
                        state
                            .set_blob_wait(
                                &hash,
                                u8::try_from(failure.reason.max(1)).unwrap_or(1),
                                retry,
                            )
                            .map_err(crate::phone::plane_error)?;
                    }
                }
                wire::stage_response::Kind::Aborted(wire::StageAborted {})
            }
            Some(S::Begin(begin)) => {
                if let Some(handle) = self.held_stage(begin)? {
                    return Ok(wire::StageResponse {
                        kind: Some(wire::stage_response::Kind::Handle(handle)),
                    });
                }
                if !begin.source_key.is_empty() {
                    self.require_camera_candidate(&begin.source_key, &begin.version_token)?;
                }
                let doors = self.stage_doors(begin)?;
                let export = doors.export.as_ref().map(|door| {
                    (
                        door.job_id.clone(),
                        door.photo_id.clone(),
                        Arc::clone(&door.cancelled),
                    )
                });
                match self.staging.begin(begin, doors) {
                    Ok(begun) => {
                        if !begin.source_key.is_empty() {
                            let _camera = self
                                .camera_follow
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if let Err(error) = self
                                .require_camera_candidate(&begin.source_key, &begin.version_token)
                            {
                                self.staging.abort(&begun.staging_id);
                                return Err(error);
                            }
                        }
                        self.native_drr
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .started(begin, &begun.staging_id);
                        if let Some((job_id, photo_id, cancelled)) = export {
                            self.register_export_stage_session(
                                begun.staging_id.clone(),
                                job_id,
                                photo_id,
                                &cancelled,
                            )?;
                        }
                        wire::stage_response::Kind::Begun(begun)
                    }
                    Err(error) => {
                        if let Some((job_id, photo_id, _)) = export {
                            self.release_export_claim(&job_id, &photo_id);
                        }
                        return Err(error);
                    }
                }
            }
            Some(S::Chunk(chunk)) => {
                match self
                    .staging
                    .chunk(&chunk.staging_id, chunk.seq, &chunk.payload)
                {
                    Ok(answer) => {
                        self.native_drr
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .progress(&chunk.staging_id, chunk.payload.len() as u64);
                        wire::stage_response::Kind::Chunked(answer)
                    }
                    Err(error) => {
                        self.release_export_stage_session(&chunk.staging_id);
                        self.native_drr
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .finish(&chunk.staging_id);
                        return Err(error);
                    }
                }
            }
            Some(S::Pause(pause)) => {
                self.charge_native_work()?;
                let answer = self.staging.pause(&pause.staging_id)?;
                self.native_drr
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .pause(&pause.staging_id);
                wire::stage_response::Kind::Chunked(answer)
            }
            Some(S::End(end)) => {
                let staged = self.staging.end(&end.staging_id);
                self.native_drr
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .finish(&end.staging_id);
                match staged {
                    Ok(staged) => wire::stage_response::Kind::Handle(self.record_staged(staged)?),
                    Err(error) => {
                        self.charge_native_work()?;
                        self.release_export_stage_session(&end.staging_id);
                        return Err(error);
                    }
                }
            }
            Some(S::Abort(abort)) => {
                self.charge_native_work()?;
                self.staging.abort(&abort.staging_id);
                self.native_drr
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .finish(&abort.staging_id);
                self.release_export_stage_session(&abort.staging_id);
                wire::stage_response::Kind::Aborted(wire::StageAborted {})
            }
            None => {
                return Err(CoreError::InvalidRequest {
                    detail: "a staging request carries one of begin, chunk, end or abort"
                        .to_owned(),
                });
            }
        };
        Ok(wire::StageResponse { kind: Some(kind) })
    }

    fn held_stage(&self, begin: &wire::StageBegin) -> Result<Option<wire::StageHandle>> {
        if begin.held_hash.is_empty() {
            return Ok(None);
        }
        let owned = matches!(
            wire::StageSource::try_from(begin.source),
            Ok(wire::StageSource::Unspecified | wire::StageSource::Owned)
        );
        let hash = <[u8; 32]>::try_from(begin.held_hash.as_slice())
            .ok()
            .filter(|_| {
                owned
                    && begin.byte_size > 0
                    && begin.os_ref.is_empty()
                    && begin.source_key.is_empty()
                    && begin.for_hash.is_empty()
                    && begin.tier.is_empty()
            })
            .ok_or_else(|| CoreError::InvalidRequest {
                detail: "only owned bytes of a known size are asked for by a 32-byte hash"
                    .to_owned(),
            })?;
        let Some(door) = self.bytes() else {
            return Ok(None);
        };
        let Ok(size) = i64::try_from(begin.byte_size) else {
            return Ok(None);
        };
        if !self.with_vault(|vault| Ok(vault.holds_avatar(&hash, size)?))? {
            return Ok(None);
        }
        let held = centraid_blobs::ContentHash::from_bytes(hash);
        if !door.store().is_whole(held).unwrap_or(false) {
            return Ok(None);
        }
        Ok(Some(wire::StageHandle {
            content_hash: hex::encode(hash),
            byte_size: begin.byte_size,
            already_held: true,
            derivatives_held: Vec::new(),
            export_disposition: 0,
            export_stage_id: String::new(),
        }))
    }

    fn release_export_claim(&self, job_id: &str, photo_id: &str) {
        let job = self
            .vault_exports
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(job_id)
            .cloned();
        if let Some(job) = job {
            let _ = job
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .release_os_claim(photo_id);
        }
    }

    fn release_export_stage_session(&self, staging_id: &str) {
        let session = self
            .vault_export_stage_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(staging_id);
        if let Some((job_id, photo_id)) = session {
            self.release_export_claim(&job_id, &photo_id);
        }
    }

    /// Register a begun export stage, then recheck its shared cancellation bit.
    /// Cancel may drain the tables between Staging::begin and this handoff;
    /// the recheck closes that late-registration window.
    fn register_export_stage_session(
        &self,
        staging_id: String,
        job_id: String,
        photo_id: String,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        self.vault_export_stage_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(staging_id.clone(), (job_id.clone(), photo_id.clone()));
        if cancelled.load(Ordering::SeqCst) {
            self.vault_export_stage_sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&staging_id);
            self.staging.abort(&staging_id);
            self.release_export_claim(&job_id, &photo_id);
            return Err(CoreError::InvalidRequest {
                detail: "this export job was cancelled".to_owned(),
            });
        }
        Ok(())
    }

    /// The content store and, for a library item admitted by the transfer rule, the bounded
    /// in-memory sealer and paired gateway.
    fn stage_doors(&self, begin: &wire::StageBegin) -> Result<crate::stage::Doors> {
        if wire::StageSource::try_from(begin.source) == Ok(wire::StageSource::HashOnly) {
            return Ok(crate::stage::Doors {
                store: None,
                seal: None,
                export: None,
            });
        }
        let store = self.bytes().map(|door| door.store().clone());
        let export = if wire::StageSource::try_from(begin.source)
            == Ok(wire::StageSource::ExportArchive)
        {
            let job = {
                let jobs = self
                    .vault_exports
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                jobs.get(&begin.export_job_id).cloned()
            }
            .ok_or_else(|| CoreError::InvalidRequest {
                detail: "this export job is no longer open".to_owned(),
            })?;
            let mut job = job
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let hash = <[u8; 32]>::try_from(begin.export_hash.as_slice()).map_err(|_| {
                CoreError::InvalidRequest {
                    detail: "an export original names its 32-byte snapshot hash".to_owned(),
                }
            })?;
            let staging_dir = self
                .bytes()
                .and_then(|bytes| centraid_vault::bytes::BlobStore::staging_dir(&bytes))
                .map(|dir| dir.join(&begin.export_job_id))
                .ok_or_else(|| CoreError::Unavailable {
                    reason: "this vault has nowhere to stage an export original".to_owned(),
                })?;
            let cancelled = self
                .vault_export_cancellations
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&begin.export_job_id)
                .cloned()
                .ok_or_else(|| CoreError::InvalidRequest {
                    detail: "this export job is no longer open".to_owned(),
                })?;
            let original = job.claim_os_original(&begin.export_photo_id)?;
            if original.photo_id != begin.export_photo_id
                || original.hash != hex::encode(hash)
                || original.byte_size != begin.byte_size
                || original.media_type != begin.media_type
            {
                let _ = job.release_os_claim(&original.photo_id);
                return Err(CoreError::InvalidRequest {
                    detail: "these bytes do not match the next original in this export".to_owned(),
                });
            }
            Some(crate::stage::ExportArchiveInto {
                job_id: begin.export_job_id.clone(),
                photo_id: original.photo_id,
                hash,
                byte_size: original.byte_size,
                media_type: original.media_type,
                staging_dir,
                cancelled,
            })
        } else {
            None
        };
        let from_library =
            wire::StageSource::try_from(begin.source) == Ok(wire::StageSource::OsLibrary);
        let seal = if let Some(keys) = self.keys.as_ref().filter(|_| from_library) {
            let planned = self.take_planned(&begin.os_ref);
            let state = self.plane.state()?;
            let video = if !begin.source_key.is_empty() {
                state
                    .candidate_by_source_key(&begin.source_key)
                    .map_err(crate::phone::plane_error)?
                    .map_or(
                        begin.media_type.starts_with("video/") && begin.paired_role != "motion",
                        |candidate| candidate.is_video,
                    )
            } else if let Some(plan) = planned.as_ref() {
                state
                    .blob_row(&plan.h)
                    .map_err(crate::phone::plane_error)?
                    .is_some_and(|row| row.forbid_metered)
            } else {
                begin.media_type.starts_with("video/") && begin.paired_role != "motion"
            };
            let asked = planned.as_ref().is_some_and(|plan| plan.asked);
            let conditions = crate::phone::drive::Conditions::remembered(&self.plane, asked);
            let admitted = if let Some(plan) = planned.as_ref().filter(|plan| !plan.unknown) {
                state
                    .blob_row(&plan.h)
                    .map_err(crate::phone::plane_error)?
                    .is_some_and(|row| row.must_backup)
                    && conditions
                        .policy()
                        .allows(centraid_media::sealed::Class::Originals, video)
            } else {
                conditions.admits(centraid_media::sealed::Class::Originals, video)
            };
            let gateway = state.paired_gateway().map_err(crate::phone::plane_error)?;
            let partial_key = if begin.source_key.is_empty() {
                format!("os:{}", begin.os_ref)
            } else {
                format!("{}#{}", begin.source_key, begin.paired_role)
            };
            let mut verify_prefix: Option<crate::stage::VerifyPrefix> = None;
            let mut final_check: Option<crate::stage::Boundary> = None;
            let gateway_session = Arc::new(Mutex::new(None::<crate::stage::GatewayProof>));
            let (upload, missing, boundary): (
                Option<crate::stage::Upload>,
                Option<crate::stage::NeedsUpload>,
                Option<crate::stage::Boundary>,
            ) = if let Some(gateway) = gateway.filter(|_| admitted) {
                let line = self
                    .plane
                    .with_contact(|contact| contact.line(&gateway.gateway_id));
                if let Some((token, line)) = self
                    .plane
                    .tokens()
                    .get(&gateway.gateway_id)
                    .copied()
                    .zip(line)
                {
                    let runtime = self.runtime_handle()?;
                    line.set_token(token);
                    let store = crate::phone::link::GatewayStore::over(
                        line,
                        keys.vault.identity.signing(),
                        gateway.gateway_id.clone(),
                        gateway.epoch,
                        gateway.generation,
                        &runtime,
                    )?;
                    let store = Arc::new(store);
                    let checked_contact = Arc::clone(self.plane.contact());
                    let checked_store = Arc::clone(&store);
                    let checked_ledger = self.plane.ledgers();
                    let checked_gateway = gateway.gateway_id.clone();
                    let checked_session = Arc::clone(&gateway_session);
                    let check_gateway: Arc<dyn Fn() -> Result<()> + Send + Sync> =
                        Arc::new(move || {
                            use centraid_vault::backup::store::Store;
                            let contact = || {
                                checked_contact
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                            };
                            if !contact().answers() {
                                return Err(CoreError::Unavailable {
                                    reason: "the backup device stopped answering".to_owned(),
                                });
                            }
                            let incarnation = checked_store.incarnation().map_err(|error| {
                                if matches!(
                                    crate::phone::link::reach_of(&error),
                                    Some(centraid_vault::backup::state::Reach::Unreachable)
                                ) {
                                    contact().missed();
                                }
                                crate::phone::store_error(error)
                            })?;
                            let state = checked_ledger.take().map_err(crate::phone::plane_error)?;
                            state
                                .observe_gateway_store(checked_store.as_ref(), &incarnation)
                                .map_err(crate::phone::plane_error)?;
                            let mut proof = checked_session
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if proof
                                .as_ref()
                                .is_some_and(|proof| proof.incarnation != incarnation)
                            {
                                return Err(CoreError::Unavailable {
                                    reason: "the backup device restarted during this file"
                                        .to_owned(),
                                });
                            }
                            *proof = Some(crate::stage::GatewayProof {
                                gateway_id: checked_gateway.clone(),
                                incarnation,
                            });
                            Ok(())
                        });
                    final_check = Some(Arc::clone(&check_gateway));
                    let prefix_check = Arc::clone(&check_gateway);
                    let prefix_store = Arc::clone(&store);
                    let prefix_keys = keys.backup.clone();
                    verify_prefix = Some(Arc::new(move |hashes| {
                        use centraid_vault::backup::store::Store;
                        prefix_check()?;
                        for page in hashes.chunks(centraid_vault::backup::store::NAMES_PER_CALL) {
                            let names = page
                                .iter()
                                .map(|hash| centraid_media::sealed::chunk_name(&prefix_keys, hash))
                                .collect::<Vec<_>>();
                            if !prefix_store
                                .exists(&names)
                                .map_err(crate::phone::store_error)?
                                .is_empty()
                            {
                                return Ok(false);
                            }
                        }
                        prefix_check()?;
                        Ok(true)
                    }));
                    let boundary_store = Arc::clone(&store);
                    let boundary_weak = self.me.clone();
                    let generation = self.file_generation.load(Ordering::SeqCst);
                    let boundary: crate::stage::Boundary = Arc::new(move || {
                        let handle = boundary_weak.upgrade().ok_or(CoreError::Closed)?;
                        if handle.file_generation.load(Ordering::SeqCst) != generation {
                            return Err(CoreError::Cancelled { request_id: 0 });
                        }
                        let state = handle.plane.state()?;
                        crate::phone::drive::flush_priority_blobs(
                            &handle,
                            &state,
                            boundary_store.as_ref(),
                            asked,
                        )
                    });
                    let for_missing = Arc::clone(&store);
                    let pending_key = partial_key.clone();
                    let upload_key = partial_key.clone();
                    let upload_ledger = self.plane.ledgers();
                    let upload_weak = self.me.clone();
                    let weak = self.me.clone();
                    let missing_check = Arc::clone(&check_gateway);
                    let missing: crate::stage::NeedsUpload = Arc::new(move |name| {
                        use centraid_vault::backup::store::Store;
                        missing_check()?;
                        if let Some(handle) = weak.upgrade()
                            && !crate::phone::drive::Conditions::remembered(&handle.plane, asked)
                                .admits(centraid_media::sealed::Class::Originals, video)
                        {
                            return Err(CoreError::Unavailable {
                                reason: "the file is waiting for its transfer rule".to_owned(),
                            });
                        }
                        if let Some(handle) = weak.upgrade()
                            && handle.plane.snapshot_owed()
                            && let Some(keys) = handle.keys.as_ref()
                        {
                            let state = handle.plane.state()?;
                            let now = handle.with_vault(|vault| {
                                Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0))
                            })?;
                            let conditions =
                                crate::phone::drive::Conditions::remembered(&handle.plane, asked);
                            crate::phone::drive::flush_records(
                                &handle,
                                keys,
                                &state,
                                for_missing.as_ref(),
                                now,
                                conditions,
                                None,
                            )?;
                        }
                        if let Some(handle) = weak.upgrade() {
                            let state = handle.plane.state()?;
                            let now = handle.with_vault(|vault| Ok(vault.clock().now_ms()))?;
                            state
                                .note_pending_ingest_name(&pending_key, name, now)
                                .map_err(crate::phone::plane_error)?;
                        }
                        let missing = for_missing
                            .exists(&[*name])
                            .map_err(crate::phone::store_error)?;
                        if for_missing.selected_path()
                            == centraid_gateway::client::SelectedPath::PublicRelay
                        {
                            return Err(CoreError::Unavailable {
                                reason: "the file is waiting for a direct connection".to_owned(),
                            });
                        }
                        Ok(!missing.is_empty())
                    });
                    (
                        Some(Arc::new(move |sealed, memory| {
                            use centraid_vault::backup::store::{FrameAnswer, Outgoing, Store};
                            check_gateway()?;
                            let state = upload_ledger.take().map_err(crate::phone::plane_error)?;
                            let now = upload_weak
                                .upgrade()
                                .map(|handle| handle.with_vault(|vault| Ok(vault.clock().now_ms())))
                                .transpose()?
                                .unwrap_or(0);
                            state
                                .note_pending_ingest_name(&upload_key, &sealed.name, now)
                                .map_err(crate::phone::plane_error)?;
                            let missing = store
                                .exists(&[sealed.name])
                                .map_err(crate::phone::store_error)?;
                            if missing.is_empty() {
                                return check_gateway();
                            }
                            let answer = store
                                .bundle(&[Outgoing::with_shared_memory(
                                    sealed.name,
                                    sealed.object,
                                    memory,
                                )])
                                .map_err(crate::phone::store_error)?;
                            if answer.len() == 1
                                && matches!(
                                    answer[0].1,
                                    FrameAnswer::Stored | FrameAnswer::There | FrameAnswer::Held
                                )
                            {
                                check_gateway()
                            } else {
                                Err(CoreError::Unavailable {
                                    reason: "the backup device did not acknowledge this file"
                                        .to_owned(),
                                })
                            }
                        })),
                        Some(missing),
                        Some(boundary),
                    )
                } else {
                    (None, None, None)
                }
            } else {
                (None, None, None)
            };
            let (saved, saved_memory) = match state
                .partial_ingest_budgeted(&partial_key)
                .map_err(crate::phone::plane_error)?
            {
                Some((saved, memory)) => (Some(saved), Some(memory)),
                None => (None, None),
            };
            let pause_key = partial_key.clone();
            let pause_version = format!(
                "{}:{}",
                begin.version_token,
                planned
                    .as_ref()
                    .map_or_else(String::new, |plan| plan.h.to_hex())
            );
            let pause_ledger = self.plane.ledgers();
            let save_ledger = pause_ledger.clone();
            let save_key = pause_key.clone();
            let save_version = pause_version.clone();
            let load_ledger = pause_ledger.clone();
            let load_key = pause_key.clone();
            let load_version = pause_version.clone();
            let weak_pause = self.me.clone();
            let pause = crate::stage::PauseStore {
                save: Arc::new(move |hashes| {
                    let state = save_ledger.take().map_err(crate::phone::plane_error)?;
                    let now = weak_pause
                        .upgrade()
                        .ok_or(CoreError::Closed)?
                        .with_vault(|vault| Ok(vault.clock().now_ms()))?;
                    state
                        .put_native_pause(&save_key, &save_version, hashes, now)
                        .map_err(crate::phone::plane_error)
                }),
                load: Arc::new(move || {
                    let state = load_ledger.take().map_err(crate::phone::plane_error)?;
                    state
                        .native_pause_budgeted(&load_key, &load_version)
                        .map_err(crate::phone::plane_error)?
                        .ok_or_else(|| CoreError::InvalidRequest {
                            detail: "the paused library metadata is no longer available".to_owned(),
                        })
                }),
                clear: Arc::new(move || {
                    if let Ok(state) = pause_ledger.take() {
                        let _ = state.remove_native_pause(&pause_key, &pause_version);
                    }
                }),
            };
            let resume_ledger = self.plane.ledgers();
            let weak = self.me.clone();
            let resume = Some(crate::stage::ResumeInto {
                source_key: partial_key,
                version_token: begin.version_token.clone(),
                declared_size: if begin.byte_size > 0 {
                    begin.byte_size
                } else {
                    planned.as_ref().map_or(0, |plan| plan.len)
                },
                saved,
                saved_memory,
                verify_prefix,
                save: Arc::new(move |partial, hashes| {
                    let state = resume_ledger.take().map_err(crate::phone::plane_error)?;
                    let mut partial = partial.clone();
                    partial.updated_at_ms = weak
                        .upgrade()
                        .map(|handle| handle.with_vault(|vault| Ok(vault.clock().now_ms())))
                        .transpose()?
                        .unwrap_or(0);
                    state
                        .put_partial_ingest_hashes(&partial, hashes)
                        .map_err(crate::phone::plane_error)
                }),
            });
            Some(crate::stage::SealInto {
                keys: keys.backup.clone(),
                gateway: Some(gateway_session),
                final_check,
                upload,
                missing,
                boundary,
                pause: Some(pause),
                planned,
                resume,
            })
        } else {
            None
        };
        Ok(crate::stage::Doors {
            store,
            seal,
            export,
        })
    }

    /// The plan the last pass made for the library item `os_ref`, taken: one
    /// stream uses it (R-1080-C39).
    fn take_planned(&self, os_ref: &str) -> Option<crate::stage::Planned> {
        self.library_plan
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(os_ref)
    }

    pub(crate) fn library_planned(&self) -> bool {
        !self
            .library_plan
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// What a pass planned for the library items it asked for, in place of
    /// the last pass's plan (R-1080-C39).
    pub(crate) fn plan_library(
        &self,
        plan: std::collections::BTreeMap<String, crate::stage::Planned>,
    ) {
        *self
            .library_plan
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = plan;
    }

    pub(crate) fn require_camera_candidate(&self, source_key: &str, version: &str) -> Result<()> {
        if self
            .plane
            .state()?
            .candidate_by_source_key(source_key)
            .map_err(crate::phone::plane_error)?
            .is_some_and(|row| row.state == 0 && row.version_token == version)
        {
            Ok(())
        } else {
            Err(CoreError::Cancelled { request_id: 0 })
        }
    }

    /// Record a closed session: owned bytes are held for the command that names
    /// and claims them, a derivative is claimed beside its parent, and a library
    /// item is in the ledger — where it lives, and its sealed parts in the queue.
    fn record_staged(&self, staged: crate::stage::Staged) -> Result<wire::StageHandle> {
        use crate::stage::Staged;
        match staged {
            Staged::Owned {
                stored,
                media_type,
                derivative,
            } => {
                let hash = stored.hash.to_hex();
                if let Err(error) = self.plane.state().and_then(|ledger| {
                    crate::phone::fetch::found_again(
                        &ledger,
                        &centraid_media::sealed::PlaintextHash::from_bytes(*stored.hash.as_bytes()),
                    )
                }) {
                    tracing::warn!(%error, "a copy that came back was not noted for the backup");
                }
                // A derivative is claimed beside its parent; an original is claimed
                // by the command that names it (`document.add`, `photo.add`), so
                // bytes staged and never named leave no row to collect.
                if let Some((variant_of, variant)) = derivative {
                    let byte_size = i64::try_from(stored.bytes).unwrap_or(i64::MAX);
                    self.record_derivative(centraid_vault::blob::StagedDerivative {
                        hash: hash.clone(),
                        byte_size,
                        media_type,
                        variant,
                        variant_of,
                    })?;
                }
                Ok(wire::StageHandle {
                    content_hash: hash,
                    byte_size: stored.bytes,
                    already_held: stored.already_held,
                    derivatives_held: Vec::new(),
                    export_disposition: 0,
                    export_stage_id: String::new(),
                })
            }
            Staged::Library(original) => self.record_original(*original),
            Staged::HashOnly { hash, len } => Ok(wire::StageHandle {
                content_hash: hash.to_hex(),
                byte_size: len,
                already_held: false,
                derivatives_held: Vec::new(),
                export_disposition: 0,
                export_stage_id: String::new(),
            }),
            Staged::ExportArchive {
                path,
                staging_id,
                job_id,
                photo_id,
                hash,
                len,
                ..
            } => {
                use wire::stage_handle::ExportDisposition as W;
                let cancelled = self
                    .vault_export_cancellations
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&job_id)
                    .cloned();
                let mut sessions = self
                    .vault_export_stage_sessions
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut stages = self
                    .vault_export_stages
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let staged_for = sessions.remove(&staging_id).ok_or_else(|| {
                    let _ = std::fs::remove_file(&path);
                    CoreError::InvalidRequest {
                        detail: "this export stage session is no longer open".to_owned(),
                    }
                })?;
                if staged_for != (job_id.clone(), photo_id.clone()) {
                    let _ = std::fs::remove_file(&path);
                    self.release_export_claim(&job_id, &photo_id);
                    return Err(CoreError::InvalidRequest {
                        detail: "the staged original does not match its export session".to_owned(),
                    });
                }
                if cancelled.is_none_or(|cancelled| cancelled.load(Ordering::SeqCst)) {
                    let _ = std::fs::remove_file(&path);
                    self.release_export_claim(&job_id, &photo_id);
                    return Err(CoreError::InvalidRequest {
                        detail: "this export job was cancelled".to_owned(),
                    });
                }
                stages.insert(
                    staging_id.clone(),
                    PendingExportOriginal {
                        job_id,
                        photo_id,
                        path,
                    },
                );
                drop(stages);
                drop(sessions);
                Ok(wire::StageHandle {
                    content_hash: hash.to_hex(),
                    byte_size: len,
                    already_held: false,
                    derivatives_held: Vec::new(),
                    export_disposition: W::Staged as i32,
                    export_stage_id: staging_id,
                })
            }
        }
    }

    /// **THE DERIVATIVES THIS CORE HOLDS FOR AN ORIGINAL** (#1080, the
    /// simulator run): the tiers whose row the vault has AND whose bytes the
    /// store has. A restored phone's first walk finds the original absent —
    /// it is the gateway's, not the phone's — while the restore brought every
    /// thumbnail and preview back with its row, so the walk would render and
    /// stage again what the vault holds. A row without its bytes (a derivative
    /// the restore could not fetch) is not held: the shell renders it, and
    /// staging replaces the row.
    pub(crate) fn tiers_held(&self, derivatives: Vec<(String, String)>) -> Vec<String> {
        let Some(door) = self.bytes() else {
            return Vec::new();
        };
        derivatives
            .into_iter()
            .filter(|(_, hash)| {
                centraid_blobs::ContentHash::parse_hex(hash)
                    .ok()
                    .is_some_and(|hash| door.store().is_complete(hash).unwrap_or(false))
            })
            .map(|(variant, _)| variant)
            .collect()
    }

    fn hello(&self, _peer: &wire::Hello) -> wire::Hello {
        let mut hello = crate::protocol::local_hello(env!("CARGO_PKG_VERSION"), CAPABILITIES);
        hello.identity = Some(crate::identity::ArtifactIdentity::current().to_wire());
        hello
    }

    fn forget_cancel(&self, request_id: u64) {
        self.lock_cancelled().retain(|id| *id != request_id);
    }

    fn lock_session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn lock_forwarded(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeMap<u64, Handle>> {
        self.forwarded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn lock_cancelled(&self) -> std::sync::MutexGuard<'_, Vec<u64>> {
        self.cancelled
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn response(kind: wire::response::Kind) -> wire::Response {
    wire::Response { kind: Some(kind) }
}

/// What a core that only fills answers: the handshake, the fill desk, and the rooms the desk names.
fn answers_a_filler(request: &wire::Request) -> bool {
    use wire::request::Kind as K;
    match &request.kind {
        Some(K::Hello(_) | K::LockerFill(_)) => true,
        Some(K::Room(room)) => match &room.kind {
            Some(wire::room_request::Kind::Open(open)) => {
                open.deep_link.is_empty() && open.key.starts_with(crate::locker_fill::ROOM)
            }
            Some(_) => true,
            None => false,
        },
        _ => false,
    }
}

/// Whether a request is cancellable.
///
/// A paged read, a command and a handshake are **bounded**: they finish on
/// their own, bounded by their own limit. Sync, media and search indexing are
/// unbounded and cancellable. The classification lives here, next to the
/// dispatch, rather than at each call site — a kind chosen per call site is a
/// kind that gets chosen wrongly once.
fn request_kind(request: &wire::Request) -> RequestKind {
    use wire::request::Kind as K;
    match &request.kind {
        Some(
            K::Hello(_)
            | K::Page(_)
            // A LOCATION LOOKUP IS BOUNDED: it is capped at
            // `api::MAX_CONTENT_URLS` rows of index reads and moves no bytes.
            | K::ContentUrls(_)
            | K::DocumentText(_)
            // ONE STAGING FRAME IS BOUNDED, whatever the whole object costs:
            // a chunk is at most `stage::MAX_CHUNK_BYTES` and `end` hashes
            // what is already in memory. The UNBOUNDED thing is the shell's
            // loop, which the shell already owns and can stop between frames.
            | K::Stage(_)
            // FOUNDING IS ONE COMMIT and it is the shortest write this ABI
            // takes: two rows, the relation vocabulary, a calendar and two
            // policy rows. A cancel arriving mid-found could not stop it
            // anyway — the commit guard is what decides, and it is
            // all-or-nothing.
            | K::Found(_)
            // HANDING THE CORE ITS GATEWAY TOKENS is one read of the device
            // state and a map in memory (#1191, E12).
            | K::GatewayTokens(_)
            // AN UNDO IS ONE LISTING OF THE HOLDS (200 a page) AND ONE SIGNED REQUEST.
            | K::UndoHeld(_)
            // PAIRING IS BOUNDED: one payload, one pairing, a claim retried
            // at most three times. It talks to the network, which is not the
            // same question — `Bounded` is "finishes on its own bounded by its
            // own limit", and a pairing that cannot reach the gateway fails
            // rather than running on.
            | K::PairPhone(_)
            // Status reads indexed ledger summaries and the vault write counter.
            | K::BackupStatus(_)
            // WHICH GATEWAYS HOLD ONE ORIGINAL WHOLE reads the device state and dials nothing.
            | K::HeldWhole(_)
            // WHAT A RESTORE STILL OWES reads the same device state: counts and at most 2,000 keys.
            | K::RestoreState(_)
            // THE ORIGINALS ASK IS BOUNDED: one small file, and for a census
            // one listing of the store and one read of the library's rows. It
            // moves no byte and dials nothing.
            | K::Originals(_)
            // AN APP QUERY IS BOUNDED BY ITS OWN STATED CEILINGS: every join
            // walks a declared fan-out and every expansion a declared instance
            // cap, and reaching one is `ReadBoundReached`, not a longer read.
            | K::AppQuery(_)
            // `load` IS AN APP QUERY BY THE MANIFEST'S NAME, with the same
            // ceilings; `act` IS ONE COMMAND, one commit.
            | K::Load(_)
            | K::Act(_)
            // A SCREEN EVENT IS A HANDFUL OF `load`s and `act`s, each bounded.
            | K::Screen(_)
            // A ROOM EVENT IS A HANDFUL OF READS AND ONE ACTION; THE NOTIFICATION SERVICE'S
            // DOORS READ THE ALERT INDEX AND RUN IDEMPOTENT COMMANDS, EACH BOUNDED.
            | K::Room(_)
            // A FILL ASK KEEPS WHAT THE PHONE SENT AND NAMES A ROOM; what was left for the app before
            // it is at most `handoff::MOST_WAITING` commands.
            | K::LockerFill(_)
            | K::Device(_)
            | K::Follow(_)
            | K::Notify(_)
            // A PHRASE STEP IS 24 WORDS AND ONE PBKDF2 (#1047 E1).
            | K::Phrase(_)
            // EIGHT OF THE BACKUP PLANE'S DOORS ARE BOUNDED (#1080).
            // `handoff` answers at most the batch it was asked for, `settle`
            // records what the shell already heard, `pins` is one read of the
            // device's ledger and `forget_destination` one read, one revoke
            // and one write, `reconcile` asks `exists` once per thousand names
            // the ledger holds — a count the ledger bounds, and the network is
            // not the same question, as with `pair_phone` — `releasable` reads
            // the ledger and the rows up to its limit, and `released` forgets
            // the hashes it was handed.
            | K::Pins(_)
            | K::ForgetDestination(_)
            // `refresh_destination` DIALS AT MOST EIGHT CANDIDATES, each for
            // at most three seconds, and writes one row (Q-1080-D3).
            | K::RefreshDestination(_)
            | K::Releasable(_)
            | K::LibraryRefs(_)
            | K::RollRefs(_)
            | K::Released(_)
            // `library_assets` IS ONE READ OF THE LEDGER and one of the vault,
            // for at most a hundred refs (#1127).
            | K::LibraryAssets(_)
            | K::VaultExport(_)
            // A CHAT TURN IS BOUNDED BY ITS CEILINGS: `STEP_CAP` (6) steps of at most
            // 512 tokens, each read from memory, and a free reply of at most 256.
            // It stops through `AssistCancel`, not through this registry, so it
            // is not classed cancellable here.
            | K::Assist(_),
        )
        | None => RequestKind::Bounded,
        // A DRAIN IS AS LONG AS THE SPOOL IS and a RESTORE as long as the
        // vault is. Both are cancellable, and a drain has a deadline of its
        // own besides — the two are different stops and a shell may use
        // either: `Cancel` is the member leaving the screen, the deadline is
        // the operating system taking the window back.
        //
        // AND A FETCHED ORIGINAL IS AS LONG AS THE ORIGINAL IS (#1080): a
        // film can be gigabytes, and a member who leaves the lightbox has
        // stopped wanting it.
        // A CHECK READS EVERY DEVICE'S BACKUP BACK, as long as the backup is large; asking how
        // far it has got is one atomic read.
        Some(K::CheckBackup(request)) if request.progress_only || request.stop => {
            RequestKind::Bounded
        }
        Some(
            K::Drain(_) | K::Restore(_) | K::FetchOriginal(_) | K::CheckBackup(_) | K::ShareIn(_),
        ) => {
            RequestKind::Unbounded
        }
    }
}

const MAX_SHELF_SCAN_DIRS: usize = 64;
const MAX_SIBLING_SHELF_PROBES: usize = 4;

/// One home that cannot be put right does not stop the others: it is left as it is, and the
/// shelf's own survey skips it.
fn recover_shelf(dir: &std::path::Path) {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return;
    };
    let mut homes: Vec<std::path::PathBuf> = listing
        .flatten()
        .take(MAX_SHELF_SCAN_DIRS)
        .map(|entry| entry.path())
        .filter(|home| home.is_dir())
        .collect();
    homes.sort();
    for home in homes {
        if let Err(error) = Core::recover_replacement(&home.join("vault.db")) {
            tracing::error!(%error, home = %home.display(), "a cut-short replacement of a vault could not be put right; it is left as it is");
        }
    }
}

/// **A DAMAGED VAULT ON A SHELF WITH NONE THAT OPENS IS THE OPEN'S ANSWER** (#1214, S-1): the
/// shelf skips a file that will not open, and a shelf with nothing on it is first run, which would
/// found a new vault over the member's. So the door answers `Damaged`, the shell draws the damaged
/// screen, and `without_vault` is the handle its restore asks for. A shelf holding a vault that
/// opens launches as before.
///
/// Cold-start watchdog mitigation: when `shelf.foreground` names the active vault, inspect that
/// active vault thoroughly and return immediately on success without running `quick_check` or
/// full `Vault::open` on non-active siblings; non-active sibling probes use the lightweight
/// read-only header check and are strictly bounded.
fn refuse_a_damaged_shelf(dir: &std::path::Path) -> Result<()> {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    let mut files: Vec<std::path::PathBuf> = listing
        .flatten()
        .take(MAX_SHELF_SCAN_DIRS)
        .map(|entry| entry.path().join("vault.db"))
        .filter(|file| file.is_file())
        .collect();
    files.sort();
    if files.is_empty() {
        return Ok(());
    }

    let foreground_id = std::fs::read_to_string(dir.join("shelf.foreground"))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|id| !id.is_empty());

    let mut damaged = None;

    if let Some(active_id) = foreground_id.as_deref() {
        let mut sibling_probes = 0usize;
        for file in &files {
            match centraid_vault::Vault::probe_shelf_entry(file) {
                Ok(Some(id)) if id == active_id => {
                    return match centraid_vault::Vault::open(file) {
                        Ok(_) => Ok(()),
                        Err(error @ centraid_vault::VaultError::Damaged { .. }) => {
                            Err(CoreError::Vault(error))
                        }
                        Err(_) => Ok(()),
                    };
                }
                Ok(_) => {
                    sibling_probes = sibling_probes.saturating_add(1);
                }
                Err(error @ centraid_vault::VaultError::Damaged { .. }) => {
                    if sibling_probes < MAX_SIBLING_SHELF_PROBES {
                        damaged.get_or_insert(error);
                        sibling_probes += 1;
                    }
                }
                Err(_) => {
                    sibling_probes = sibling_probes.saturating_add(1);
                }
            }
        }
        return damaged.map_or(Ok(()), |error| Err(CoreError::Vault(error)));
    }

    for (idx, file) in files.iter().enumerate() {
        if idx == 0 {
            match centraid_vault::Vault::open(file) {
                Ok(_) => return Ok(()),
                Err(error @ centraid_vault::VaultError::Damaged { .. }) => {
                    damaged.get_or_insert(error);
                }
                Err(_) => {}
            }
            continue;
        }
        if idx > MAX_SIBLING_SHELF_PROBES {
            break;
        }
        match centraid_vault::Vault::probe_shelf_entry(file) {
            Ok(_) => return Ok(()),
            Err(error @ centraid_vault::VaultError::Damaged { .. }) => {
                damaged.get_or_insert(error);
            }
            Err(_) => {}
        }
    }
    damaged.map_or(Ok(()), |error| Err(CoreError::Vault(error)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    pub(super) struct Progress {
        pub(super) trash_finished: Signal,
        pub(super) repeats_finished: Signal,
        pub(super) route_locked: Signal,
        pub(super) route_registered: Signal,
    }

    #[derive(Default)]
    pub(super) struct Signal {
        reached: Mutex<bool>,
        changed: std::sync::Condvar,
    }

    impl Signal {
        pub(super) fn signal(&self) {
            *self.reached.lock().expect("progress lock") = true;
            self.changed.notify_all();
        }

        fn wait(&self, message: &str) {
            let reached = self.reached.lock().expect("progress lock");
            let (reached, _) = self
                .changed
                .wait_timeout_while(reached, Duration::from_secs(10), |done| !*done)
                .expect("progress lock");
            assert!(*reached, "{message}");
        }
    }

    #[test]
    fn trash_tidy_releases_a_zero_progress_empty_cursor_instead_of_spinning() {
        let calls = std::cell::Cell::new(0);
        let purged = tidy_all_by(Tidy::Trash, |after| {
            assert!(after.is_empty());
            calls.set(calls.get() + 1);
            Ok(Some((0, Some(String::new()))))
        })
        .expect("a deferred closure is not a pass failure");
        assert_eq!(purged, 0);
        assert_eq!(calls.get(), 1, "the stalled cursor is not retried");
    }

    #[test]
    fn trash_tidy_continues_collection_even_when_a_piece_deletes_no_rows() {
        let calls = std::cell::Cell::new(0);
        let purged = tidy_all_by(Tidy::Trash, |after| {
            let call = calls.get();
            calls.set(call + 1);
            match call {
                0 => {
                    assert!(after.is_empty(), "the scan begins at the empty cursor");
                    Ok(Some((0, Some(COLLECTING.to_owned()))))
                }
                1 | 2 => {
                    assert_eq!(after, COLLECTING);
                    Ok(Some((0, Some(COLLECTING.to_owned()))))
                }
                3 => {
                    assert_eq!(after, COLLECTING);
                    Ok(Some((0, None)))
                }
                _ => panic!("collection continued after its final piece"),
            }
        })
        .expect("collection completes");
        assert_eq!(purged, 0);
        assert_eq!(calls.get(), 4, "all collection pages are consumed");
    }

    struct Scratch {
        dir: std::path::PathBuf,
        pub handle: Handle,
    }

    impl Scratch {
        fn founded() -> Self {
            let dir = centraid_ontology::scratch::scratch_dir();
            std::fs::create_dir_all(&dir).expect("the directory is made");
            let handle = Core::open(CoreConfig::new(dir.join("vault.db"))).expect("it opens");
            handle
                .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
                .expect("it founds");
            Self { dir, handle }
        }
    }

    #[test]
    fn money_repeat_catches_missed_days_on_open_without_writing_them_again() {
        use centraid_domain::apps::money::TXN_ACTIVITY;
        use centraid_domain::read::{Args, Reader};
        use centraid_vault::clock::{FixedClock, SeededIds};
        use serde_json::json;

        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("vault.db");
        let clock = Arc::new(FixedClock::frozen());
        let ids = Arc::new(SeededIds::new("money-repeat-open"));
        let config = || CoreConfig::new(&file).with_clock(clock.clone(), ids.clone());
        let handle = Core::open(config()).expect("opens");
        let id = handle
            .with_vault(|vault| {
                vault.found("Test", "Owner")?;
                Ok(vault.ids().next())
            })
            .expect("founds");
        let account = handle
            .command(
                "account.add",
                &json!({
                    "title":"Everyday","type":"checking","currency":"USD"
                }),
                "repeat-account",
            )
            .expect("creates an account");
        let added = handle
            .command(
                "txn.add_repeat",
                &json!({
                    "id":id,"account_id":account.output["id"],
                    "term":{"starts_on":"2026-01-02","mode":"auto","rrule":"FREQ=DAILY;COUNT=3",
                            "payment":{"title":"Bus","amount_minor":-220}}
                }),
                "repeat-plan",
            )
            .expect("creates a repeat");
        assert_eq!(added.output["added"], json!([]));
        handle.close();
        clock.advance_days(6);
        for _ in 0..2 {
            let opened = Core::open(config()).expect("reopens");
            opened
                .progress
                .repeats_finished
                .wait("the launch pass never finished");
            let rows = Reader::open(&file)
                .expect("read door")
                .all(&TXN_ACTIVITY, &Args::new())
                .expect("activity");
            assert_eq!(
                rows.iter()
                    .map(|row| row.posted_on.as_str())
                    .collect::<Vec<_>>(),
                ["2026-01-04", "2026-01-03", "2026-01-02"]
            );
            assert!(
                rows.iter()
                    .all(|row| row.expected && row.amount_minor == -220)
            );
            opened.close();
        }
    }

    #[test]
    fn room_system_clock_does_not_need_the_writer() {
        let scratch = Scratch::founded();
        let handle = scratch.handle.clone();
        let (send, receive) = std::sync::mpsc::channel();
        let writer = scratch.handle.vault.lock().expect("the writer is held");
        scratch.handle.last_used.store(u64::MAX, Ordering::Relaxed);
        let reader = std::thread::spawn(move || {
            let _ = send.send(crate::rooms::RoomCtx::now_ms(&*handle));
        });
        // Only the order matters. Release the guard even if the reader wrongly waits for it.
        let tick = receive.recv_timeout(Duration::from_secs(5));
        drop(writer);
        tick.expect("the room clock answers while the writer is held");
        reader.join().expect("the reader finished");
        assert_ne!(scratch.handle.last_used.load(Ordering::Relaxed), u64::MAX);
    }

    #[test]
    fn room_clock_respects_the_mounted_vault_and_handle_state() {
        use centraid_vault::clock::{FixedClock, SeededIds};
        let dir = tempfile::tempdir().expect("a directory");
        let clock = Arc::new(FixedClock::at(1234));
        let config = || {
            CoreConfig::new(dir.path().join("vault.db"))
                .with_clock(clock.clone(), Arc::new(SeededIds::new("room-clock")))
        };
        let empty = Core::open(config().without_vault()).expect("unmounted");
        assert_eq!(crate::screens::ScreenCtx::now_ms(&*empty), None);
        assert_ne!(crate::rooms::RoomCtx::now_ms(&*empty), 1234);
        let handle = Core::open(config()).expect("mounted");
        assert_eq!(crate::rooms::RoomCtx::now_ms(&*handle), 1234);
        clock.advance_ms(20);
        assert_eq!(crate::rooms::RoomCtx::now_ms(&*handle), 1254);
        handle.close();
        assert_eq!(crate::screens::ScreenCtx::now_ms(&*handle), None);
        assert_ne!(crate::rooms::RoomCtx::now_ms(&*handle), 1254);

        let scratch = Scratch::founded();
        let _ = scratch.handle.poison("clock");
        scratch.handle.last_used.store(u64::MAX, Ordering::Relaxed);
        assert_eq!(crate::screens::ScreenCtx::now_ms(&*scratch.handle), None);
        let _ = crate::rooms::RoomCtx::now_ms(&*scratch.handle);
        assert_eq!(scratch.handle.last_used.load(Ordering::Relaxed), u64::MAX);
    }

    #[test]
    fn restore_keeps_the_writer_slot_through_swap_and_reopens_retained_handles() {
        use centraid_gateway::rules::ids::{GatewayId, Token};
        use centraid_vault::clock::{Clock, FixedClock, SeededIds};
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir).expect("directory");
        let clock = Arc::new(FixedClock::at(1_795_687_200_000));
        let handle = Core::open(CoreConfig::new(dir.join("vault.db")).with_clock(
            clock.clone(),
            Arc::new(SeededIds::new("restore-writer-slot")),
        ))
        .expect("held core");
        handle
            .with_vault(|vault| Ok(vault.found("Held", "Owner")?))
            .expect("held vault");
        handle
            .open_own_bytes(dir.join("vault.bytes"))
            .expect("existing ByteStore");
        let scratch = Scratch { dir, handle };
        let incoming = scratch.dir.join("incoming.db");
        let vault = Vault::create(&incoming).expect("restored file");
        vault.found("Restored", "Owner").expect("restored vault");
        centraid_vault::testdoor::seed_backup_notes(&vault, 1, 16).expect("restored note");
        vault.finish().expect("pristine restored file");
        let paired = crate::phone::pair::GrantedToken {
            token: Token::from_bytes([0x31; 32]),
            epoch: 2,
            gateway_id: GatewayId::from_bytes([0x51; 32]),
        };
        let gateway_id = paired.gateway_id.hex();
        scratch
            .handle
            .plane
            .state()
            .expect("ledger")
            .add_gateway(&centraid_vault::backup::state::Gateway::paired(
                gateway_id.clone(),
                Vec::new(),
                None,
                false,
                "local".to_owned(),
                1,
                1,
            ))
            .expect("old gateway epoch");
        let stale = scratch.handle.registered_cancellation(900);
        let restore_cancellation = Cancellation {
            file_generation: None,
            ..scratch.handle.registered_cancellation(902)
        };
        let (checked_tx, checked_rx) = std::sync::mpsc::sync_channel(0);
        let (install_tx, install_rx) = std::sync::mpsc::sync_channel(0);
        let restore = scratch.handle.clone();
        let path = restore.path().to_owned();
        let restore_thread = std::thread::spawn(move || {
            restore.install_restored_file(&path, &paired, Some(&restore_cancellation), || {
                checked_tx.send(()).expect("final held-file check");
                install_rx.recv().expect("install permitted");
                std::fs::rename(&path, path.with_extension("previous.db")).expect("old file aside");
                std::fs::rename(incoming, &path).expect("restored file installs");
                Ok(())
            })
        });
        checked_rx.recv().expect("restore owns the writer slot");
        let writer = scratch.handle.clone();
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(0);
        let writer_thread = std::thread::spawn(move || {
            started_tx.send(()).expect("writer starts");
            writer
                .with_vault(|vault| Ok(centraid_vault::testdoor::seed_backup_notes(vault, 1, 16)?))
        });
        started_rx.recv().expect("concurrent writer queued");
        install_tx.send(()).expect("finish the swap");
        restore_thread
            .join()
            .expect("restore thread")
            .expect("restore installs");
        writer_thread
            .join()
            .expect("writer thread")
            .expect("writer reaches installed file");
        let (titles, now) = scratch
            .handle
            .with_vault(|vault| {
                Ok((
                    vault
                        .read(|connection| Ok(centraid_vault::testdoor::note_titles(connection)))?,
                    vault.clock().now_ms(),
                ))
            })
            .expect("retained handle reads installed vault");
        assert_eq!(
            titles.len(),
            2,
            "the queued edit lands in the installed file"
        );
        assert_eq!(now, clock.now_ms(), "the injected clock survives reopen");
        assert!(
            scratch.handle.bytes().is_some(),
            "the same ByteStore remains attached"
        );
        assert!(
            matches!(stale.check(), Err(CoreError::Cancelled { .. })),
            "old work cannot reuse the replaced file generation"
        );
        assert!(scratch.handle.registered_cancellation(901).check().is_ok());
        assert_eq!(
            scratch.handle.plane.tokens().get(&gateway_id),
            Some(&Token::from_bytes([0x31; 32]))
        );
        assert_eq!(
            scratch
                .handle
                .plane
                .state()
                .expect("new ledger")
                .gateway(&gateway_id)
                .expect("gateway")
                .expect("held gateway")
                .epoch,
            2
        );
    }

    fn token() -> crate::phone::pair::GrantedToken {
        crate::phone::pair::GrantedToken {
            token: centraid_gateway::rules::ids::Token::from_bytes([0x32; 32]),
            epoch: 2,
            gateway_id: centraid_gateway::rules::ids::GatewayId::from_bytes([0x52; 32]),
        }
    }

    fn note_count(handle: &Handle) -> usize {
        handle
            .with_vault(|vault| {
                Ok(vault.read(|connection| {
                    Ok(centraid_vault::testdoor::note_titles(connection).len())
                })?)
            })
            .expect("the handle holds an open vault")
    }

    #[test]
    fn a_restored_file_that_will_not_open_brings_the_old_copy_back_and_leaves_the_handle_open() {
        let scratch = Scratch::founded();
        let path = scratch.handle.path().to_owned();
        scratch
            .handle
            .with_vault(|vault| Ok(centraid_vault::testdoor::seed_backup_notes(vault, 1, 8)?))
            .expect("an unsent note");
        let notes = note_count(&scratch.handle);
        assert!(notes > 0);
        let _ = scratch.handle.plane.state().expect("a ledger exists");
        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("a byte store");
        let photo = scratch
            .handle
            .bytes()
            .expect("the store")
            .store()
            .put_bytes(b"bytes only the unsent change names")
            .expect("stored")
            .hash;

        let answer = scratch
            .handle
            .install_restored_file(&path, &token(), None, || {
                crate::phone::swap::begin(&path)?;
                assert!(
                    scratch
                        .handle
                        .bytes()
                        .expect("the store")
                        .store()
                        .is_complete(photo)
                        .expect("reads"),
                    "the bytes stay while the old copy is set aside"
                );
                std::fs::write(&path, b"not a database").expect("a file that will not open");
                crate::phone::swap::placed(&path)?;
                Ok(())
            });

        assert!(
            answer.is_err(),
            "a restored file that will not open is refused"
        );
        assert_eq!(
            note_count(&scratch.handle),
            notes,
            "the old copy is open again"
        );
        assert!(
            scratch
                .handle
                .bytes()
                .expect("the store")
                .store()
                .is_complete(photo)
                .expect("reads"),
            "the bytes of the unsent change are still there"
        );
        assert!(
            scratch.handle.plane.state_path().exists(),
            "its ledger came back"
        );
        let mut left: Vec<String> = std::fs::read_dir(&scratch.dir)
            .expect("lists")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.contains("replaced") || name.contains("swap"))
            .collect();
        left.sort();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn the_old_copy_is_deleted_only_once_the_restored_one_is_open() {
        let scratch = Scratch::founded();
        let path = scratch.handle.path().to_owned();
        let incoming = scratch.dir.join("incoming.db");
        let vault = Vault::create(&incoming).expect("restored file");
        vault.found("Restored", "Owner").expect("restored vault");
        vault.finish().expect("pristine restored file");
        let aside = path.with_file_name("vault.db.replaced");

        let answer = scratch
            .handle
            .install_restored_file(&path, &token(), None, || {
                crate::phone::swap::begin(&path)?;
                std::fs::rename(&incoming, &path).expect("restored file installs");
                crate::phone::swap::placed(&path)?;
                assert!(
                    aside.exists(),
                    "the old copy still exists while the new one installs"
                );
                Ok(())
            });

        answer.expect("installs");
        assert!(
            !aside.exists(),
            "the old copy goes once the new one is open"
        );
        assert!(!path.with_file_name("vault.db.swap").exists());
        let _ = note_count(&scratch.handle);
    }

    #[test]
    fn a_failed_restore_that_cannot_be_undone_opens_nothing_until_launch() {
        let scratch = Scratch::founded();
        let path = scratch.handle.path().to_owned();
        let incoming = scratch.dir.join("incoming.db");
        let vault = Vault::create(&incoming).expect("restored file");
        vault.found("Restored", "Owner").expect("restored vault");
        vault.finish().expect("pristine restored file");
        let journal = path.with_file_name("vault.db.swap");

        let answer: Result<()> =
            scratch
                .handle
                .install_restored_file(&path, &token(), None, || {
                    crate::phone::swap::begin(&path)?;
                    std::fs::rename(&incoming, &path).expect("restored file installs");
                    std::fs::write(&journal, b"unreadable").expect("a journal nobody can read");
                    Err(CoreError::Invariant {
                        context: "the restore failed".to_owned(),
                    })
                });

        assert!(answer.is_err());
        assert!(
            scratch.handle.with_vault(|_| Ok(())).is_err(),
            "a copy the next launch replaces takes no writes"
        );
        assert!(path.with_file_name("vault.db.replaced").exists());
        assert!(journal.exists(), "launch still has the swap to put right");
    }

    #[test]
    fn a_launch_after_a_kill_between_the_set_aside_and_the_install_finds_the_old_vault() {
        let scratch = Scratch::founded();
        let path = scratch.handle.path().to_owned();
        scratch
            .handle
            .with_vault(|vault| Ok(centraid_vault::testdoor::seed_backup_notes(vault, 1, 8)?))
            .expect("an unsent note");
        let notes = note_count(&scratch.handle);
        let _ = scratch.handle.plane.state().expect("a ledger exists");
        scratch.handle.close();
        crate::phone::swap::begin(&path).expect("set aside, then the process died");
        crate::phone::swap::forget_running(&path);
        assert!(!path.exists(), "no vault stands where it was");

        let relaunched = Core::open(CoreConfig::new(&path).opening_existing()).expect("opens");
        assert_eq!(note_count(&relaunched), notes, "the old vault is back");
    }

    #[test]
    fn a_recovery_that_fails_leaves_every_file_and_founds_nothing() {
        let dir = centraid_ontology::scratch::scratch_dir().join("recovery-fails");
        std::fs::create_dir_all(&dir).expect("a directory");
        let path = dir.join("vault.db");
        std::fs::write(dir.join("vault.db.replaced"), b"the old vault").expect("aside");
        std::fs::write(dir.join("vault.db.swap"), b"a journal nobody can read").expect("journal");
        let before: Vec<_> = std::fs::read_dir(&dir)
            .expect("lists")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();

        assert!(
            Core::open(CoreConfig::new(&path)).is_err(),
            "it refuses to open"
        );
        assert!(!path.exists(), "and founds nothing");
        let mut after: Vec<_> = std::fs::read_dir(&dir)
            .expect("lists")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        let mut before = before;
        before.sort();
        after.sort();
        assert_eq!(before, after);
        assert_eq!(
            std::fs::read(dir.join("vault.db.replaced")).expect("reads"),
            b"the old vault"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_runs_on_the_shelf_before_a_vault_there_is_judged_damaged() {
        let dir = centraid_ontology::scratch::scratch_dir().join("recover-before-judging");
        std::fs::create_dir_all(dir.join("01-home")).expect("a home");
        let path = dir.join("01-home").join("vault.db");
        let old = centraid_vault::Vault::create(&path).expect("creates");
        old.found("Old", "Owner").expect("founds");
        old.finish().expect("finishes");
        crate::phone::swap::begin(&path).expect("set aside");
        std::fs::write(&path, vec![0xa5; 32 * 1024]).expect("a new vault that will not open");
        crate::phone::swap::placed(&path).expect("placed");
        crate::phone::swap::forget_running(&path);
        let _ = std::fs::remove_file(dir.join("shelf.foreground"));

        recover_shelf(&dir);
        refuse_a_damaged_shelf(&dir).expect("the old vault is back and is whole");
        assert!(centraid_vault::Vault::open(&path).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_finished_restore_is_not_failed_by_a_deletion_left_for_launch() {
        let scratch = Scratch::founded();
        let path = scratch.handle.path().to_owned();
        let incoming = scratch.dir.join("incoming.db");
        let vault = Vault::create(&incoming).expect("restored file");
        vault.found("Restored", "Owner").expect("restored vault");
        vault.finish().expect("pristine restored file");

        let answer = scratch
            .handle
            .install_restored_file(&path, &token(), None, || {
                crate::phone::swap::begin(&path)?;
                std::fs::rename(&incoming, &path).expect("restored file installs");
                crate::phone::swap::placed(&path)?;
                let aside = path.with_file_name("vault.db.replaced");
                std::fs::remove_file(&aside).expect("the old copy");
                std::fs::create_dir(&aside)
                    .expect("a directory where the old copy was: it cannot be removed as a file");
                Ok(())
            });

        answer.expect("the restore still succeeded");
        assert!(
            path.with_file_name("vault.db.swap").exists(),
            "launch finishes the deletion"
        );
    }

    fn export_call(
        handle: &Handle,
        action: centraid_api_proto::core_v1::vault_export_request::Action,
        job_id: &str,
    ) -> Result<centraid_api_proto::core_v1::VaultExportResponse> {
        let response = handle.call(&wire::Request {
            kind: Some(wire::request::Kind::VaultExport(wire::VaultExportRequest {
                action: action as i32,
                job_id: job_id.to_owned(),
                ..wire::VaultExportRequest::default()
            })),
        })?;
        let Some(wire::response::Kind::VaultExport(answer)) = response.kind else {
            panic!("the vault export returns its typed response");
        };
        Ok(answer)
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn cancelling_a_pending_begin_refuses_a_late_build_and_releases_the_next_job() {
        use wire::vault_export_request::Action as A;

        let scratch = Scratch::founded();
        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("the byte store opens");
        let begun = export_call(&scratch.handle, A::Begin, "").expect("begin");
        let id = begun.job_id;
        assert!(!id.is_empty());
        let other_vault = Scratch::founded();
        other_vault
            .handle
            .open_own_bytes(other_vault.dir.join("vault.bytes"))
            .expect("the second byte store opens");
        let other = export_call(&other_vault.handle, A::Begin, "").expect("second begin");
        assert_ne!(id, other.job_id, "job IDs are unique across vault cores");

        scratch.handle.cancel_vault_export(&id);
        assert!(
            export_call(&scratch.handle, A::Build, &id).is_err(),
            "a build that completes after screen close cannot create an archive"
        );
        assert!(
            export_call(&other_vault.handle, A::Build, &other.job_id)
                .expect("the other vault is untouched")
                .ready
        );
        other_vault.handle.cancel_vault_export(&other.job_id);
        let next = export_call(&scratch.handle, A::Begin, "").expect("the lease was released");
        assert_ne!(next.job_id, id, "export identities are process-wide unique");
        scratch.handle.cancel_vault_export(&next.job_id);
    }

    #[test]
    fn a_duplicate_build_is_refused_without_replacing_the_first_archive() {
        use wire::vault_export_request::Action as A;

        let scratch = Scratch::founded();
        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("the byte store opens");
        let begun = export_call(&scratch.handle, A::Begin, "").expect("begin");
        let id = begun.job_id;
        assert!(
            export_call(&scratch.handle, A::Build, &id)
                .expect("the first build")
                .ready
        );
        let first = scratch
            .handle
            .vault_exports
            .lock()
            .expect("the job map")
            .get(&id)
            .cloned()
            .expect("the first archive is registered");

        assert!(export_call(&scratch.handle, A::Build, &id).is_err());
        let after_duplicate = scratch
            .handle
            .vault_exports
            .lock()
            .expect("the job map")
            .get(&id)
            .cloned()
            .expect("the first archive remains registered");
        assert!(
            Arc::ptr_eq(&first, &after_duplicate),
            "a duplicate Build preserves the original writer"
        );
        drop(after_duplicate);
        drop(first);
        assert!(
            export_call(&scratch.handle, A::Next, &id)
                .expect("the first job advances")
                .complete
        );
        let finished = export_call(&scratch.handle, A::Finish, &id).expect("finish");
        let archive = std::path::PathBuf::from(finished.path);
        assert!(archive.exists(), "the original writer completed its ZIP");
        scratch.handle.cancel_vault_export(&id);
        assert!(
            !archive.exists(),
            "cancellation removes the completed archive"
        );
    }

    #[test]
    fn release_of_an_active_export_is_refused_without_deregistering_the_job() {
        use wire::vault_export_request::Action as A;

        let scratch = Scratch::founded();
        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("the byte store opens");
        let begun = export_call(&scratch.handle, A::Begin, "").expect("begin");
        let id = begun.job_id;

        assert!(export_call(&scratch.handle, A::Release, &id).is_err());
        assert!(
            scratch
                .handle
                .vault_export_cancellations
                .lock()
                .expect("the cancellation registry")
                .contains_key(&id)
        );
        assert!(
            export_call(&scratch.handle, A::Build, &id)
                .expect("the active job remains buildable")
                .ready
        );
        scratch.handle.cancel_vault_export(&id);
        assert!(export_call(&scratch.handle, A::Release, &id).is_ok());
    }

    #[test]
    fn concurrent_build_claims_have_one_winner() {
        let claims = Arc::new(ExportBuildClaims::with_directories(Arc::new(
            ActiveExportDirectories::default(),
        )));
        let start = Arc::new(std::sync::Barrier::new(8));
        let contenders = (0..8)
            .map(|_| {
                let claims = Arc::clone(&claims);
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    claims.claim("vault-export-race")
                })
            })
            .collect::<Vec<_>>();
        let winners = contenders
            .into_iter()
            .map(|contender| contender.join().expect("claim thread finishes"))
            .filter(|winner| *winner)
            .count();
        assert_eq!(winners, 1, "one Build owns the job's filesystem work");
    }

    #[test]
    fn startup_sweep_preserves_a_live_job_registered_before_its_directory() {
        let root = tempfile::tempdir().expect("a staging root");
        let live_id = "vault-export-live";
        let live_dir = root.path().join(live_id);
        let stale_dir = root.path().join("vault-export-stale");
        std::fs::create_dir_all(&live_dir).expect("the live folder");
        std::fs::create_dir_all(&stale_dir).expect("the stale folder");

        let registry = Arc::new(ActiveExportDirectories::default());
        let claims = Arc::new(ExportBuildClaims::with_directories(Arc::clone(&registry)));
        assert!(claims.claim(live_id));
        registry.clear_stale(root.path());

        assert!(
            live_dir.exists(),
            "startup cleanup keeps registered job data"
        );
        assert!(!stale_dir.exists(), "startup cleanup removes crash residue");
        claims.release(live_id);
    }

    #[test]
    fn registration_and_startup_sweep_race_cannot_remove_the_winning_job_dir() {
        let root = tempfile::tempdir().expect("a staging root");
        let staging = root.path().to_path_buf();
        let job_id = "vault-export-racing";
        let job_dir = staging.join(job_id);
        let registry = Arc::new(ActiveExportDirectories::default());
        let claims = Arc::new(ExportBuildClaims::with_directories(Arc::clone(&registry)));
        let start = Arc::new(std::sync::Barrier::new(3));

        let builder = {
            let start = Arc::clone(&start);
            let claims = Arc::clone(&claims);
            let job_dir = job_dir.clone();
            std::thread::spawn(move || {
                start.wait();
                assert!(claims.claim(job_id));
                std::fs::create_dir_all(&job_dir).expect("the winning build creates its folder");
            })
        };
        let cleaner = {
            let start = Arc::clone(&start);
            let registry = Arc::clone(&registry);
            std::thread::spawn(move || {
                start.wait();
                registry.clear_stale(&staging);
            })
        };

        start.wait();
        builder.join().expect("the build claim finishes");
        cleaner.join().expect("the startup sweep finishes");
        assert!(
            job_dir.exists(),
            "cleanup cannot erase the claimed job folder"
        );
        claims.release(job_id);
    }

    #[test]
    fn cancelling_after_finish_removes_the_unsaved_plaintext_zip() {
        use wire::vault_export_request::Action as A;

        let scratch = Scratch::founded();
        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("the byte store opens");
        let begun = export_call(&scratch.handle, A::Begin, "").expect("begin");
        let id = begun.job_id;
        assert!(
            export_call(&scratch.handle, A::Build, &id)
                .expect("build")
                .ready
        );
        assert!(
            export_call(&scratch.handle, A::Next, &id)
                .expect("next")
                .complete
        );
        let finished = export_call(&scratch.handle, A::Finish, &id).expect("finish");
        let archive = std::path::PathBuf::from(finished.path);
        assert!(archive.exists(), "the OS save sheet's source is staged");

        // This is the synchronous cleanup hook used when a screen is forcibly closed, including
        // after Finish replied but before a save-sheet effect is delivered.
        scratch.handle.cancel_vault_export(&id);
        assert!(
            !archive.exists(),
            "the undelivered plaintext ZIP is removed"
        );
        assert!(
            !archive.parent().expect("job folder").exists(),
            "per-job original and ZIP staging is removed together"
        );
    }

    #[test]
    fn dropping_a_core_removes_an_uncommitted_export_original_receipt() {
        let dir = tempfile::tempdir().expect("a directory");
        let handle = Core::open(CoreConfig::new(dir.path().join("vault.db"))).expect("opens");
        let path = dir.path().join("one.original");
        std::fs::write(&path, b"one staged photo").expect("staged bytes");
        handle
            .vault_export_stages
            .lock()
            .expect("stage map")
            .insert(
                "stage-1".to_owned(),
                PendingExportOriginal {
                    job_id: "vault-export-1".to_owned(),
                    photo_id: "photo-1".to_owned(),
                    path: path.clone(),
                },
            );

        drop(handle);
        while path.exists() {
            std::thread::yield_now();
        }
    }

    #[test]
    fn cancel_racing_stage_end_cannot_leave_an_export_receipt() {
        use wire::vault_export_request::Action as A;

        let scratch = Scratch::founded();
        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("the byte store opens");
        let begun = export_call(&scratch.handle, A::Begin, "").expect("begin");
        let job_id = begun.job_id;
        let staging_id = "stage-racing-cancel".to_owned();
        let photo_id = "photo-racing-cancel".to_owned();
        let path = scratch.dir.join("racing.original");
        std::fs::write(&path, b"racing photo").expect("staged original");
        scratch
            .handle
            .vault_export_stage_sessions
            .lock()
            .expect("stage sessions")
            .insert(staging_id.clone(), (job_id.clone(), photo_id.clone()));

        let start = Arc::new(std::sync::Barrier::new(3));
        let end_handle = scratch.handle.clone();
        let end_start = Arc::clone(&start);
        let end_job_id = job_id.clone();
        let end_staging_id = staging_id.clone();
        let end_photo_id = photo_id.clone();
        let end_path = path.clone();
        let end = std::thread::spawn(move || {
            end_start.wait();
            end_handle.record_staged(crate::stage::Staged::ExportArchive {
                path: end_path,
                staging_id: end_staging_id,
                job_id: end_job_id,
                photo_id: end_photo_id,
                hash: centraid_media::sealed::PlaintextHash::of(b"racing photo"),
                len: b"racing photo".len() as u64,
                media_type: "image/jpeg".to_owned(),
                expected: centraid_media::sealed::PlaintextHash::of(b"racing photo"),
                expected_len: b"racing photo".len() as u64,
            })
        });
        let cancel_handle = scratch.handle.clone();
        let cancel_start = Arc::clone(&start);
        let cancel_job_id = job_id.clone();
        let cancel = std::thread::spawn(move || {
            cancel_start.wait();
            cancel_handle.cancel_vault_export(&cancel_job_id);
        });

        start.wait();
        let _ = end.join().expect("StageEnd finishes");
        cancel.join().expect("Cancel finishes");
        assert!(!path.exists(), "Cancel removes the staged plaintext");
        assert!(
            !scratch
                .handle
                .vault_export_stages
                .lock()
                .expect("stage receipts")
                .values()
                .any(|stage| stage.job_id == job_id),
            "no receipt remains after Cancel completes"
        );
        assert!(
            !scratch
                .handle
                .vault_export_stage_sessions
                .lock()
                .expect("stage sessions")
                .values()
                .any(|(owner, _)| owner == &job_id),
            "no open session remains after Cancel completes"
        );
    }

    #[test]
    fn cancel_between_stage_begin_and_registration_aborts_the_late_session() {
        let scratch = Scratch::founded();
        let job_id = "vault-export-begin-race".to_owned();
        let photo_id = "photo-begin-race".to_owned();
        let hash = *blake3::hash(b"staged photo").as_bytes();
        let staging_dir = scratch.dir.join("staging");
        let job_dir = staging_dir.join(&job_id);
        std::fs::create_dir_all(&job_dir).expect("staging directory");
        let cancelled = Arc::new(AtomicBool::new(false));
        let begin = wire::StageBegin {
            media_type: "image/jpeg".to_owned(),
            byte_size: b"staged photo".len() as u64,
            source: wire::StageSource::ExportArchive as i32,
            export_job_id: job_id.clone(),
            export_photo_id: photo_id.clone(),
            export_hash: hash.to_vec(),
            ..wire::StageBegin::default()
        };
        let begun = scratch
            .handle
            .staging
            .begin(
                &begin,
                crate::stage::Doors {
                    store: None,
                    seal: None,
                    export: Some(crate::stage::ExportArchiveInto {
                        job_id: job_id.clone(),
                        photo_id: photo_id.clone(),
                        hash,
                        byte_size: b"staged photo".len() as u64,
                        media_type: "image/jpeg".to_owned(),
                        staging_dir: job_dir.clone(),
                        cancelled: Arc::clone(&cancelled),
                    }),
                },
            )
            .expect("the export stage begins before Cancel");
        let partial = job_dir.join(format!("{}.original", begun.staging_id));
        assert!(partial.exists(), "the first stage has a partial file");

        // This is the window after Staging::begin has inserted and checked its
        // session, but before HandleState registers the export session id.
        cancelled.store(true, Ordering::SeqCst);
        assert!(
            scratch
                .handle
                .register_export_stage_session(
                    begun.staging_id.clone(),
                    job_id.clone(),
                    photo_id,
                    &cancelled,
                )
                .is_err()
        );
        assert!(
            !partial.exists(),
            "late registration aborts its partial file"
        );
        assert!(
            !scratch
                .handle
                .vault_export_stage_sessions
                .lock()
                .expect("stage sessions")
                .contains_key(&begun.staging_id),
            "late registration leaves no session map entry"
        );
    }

    #[test]
    fn an_invalid_commit_and_cancel_both_drop_the_pending_original() {
        use wire::vault_export_request::Action as A;

        let scratch = Scratch::founded();
        let invalid_path = scratch.dir.join("invalid.original");
        std::fs::write(&invalid_path, b"invalid receipt").expect("bytes");
        scratch
            .handle
            .vault_export_stages
            .lock()
            .expect("stage map")
            .insert(
                "stage-invalid".to_owned(),
                PendingExportOriginal {
                    job_id: "vault-export-invalid".to_owned(),
                    photo_id: "photo-right".to_owned(),
                    path: invalid_path.clone(),
                },
            );
        let refused = scratch.handle.call(&wire::Request {
            kind: Some(wire::request::Kind::VaultExport(wire::VaultExportRequest {
                action: A::Commit as i32,
                job_id: "vault-export-invalid".to_owned(),
                photo_id: "photo-wrong".to_owned(),
                stage_id: "stage-invalid".to_owned(),
                ..wire::VaultExportRequest::default()
            })),
        });
        assert!(refused.is_err());
        assert!(!invalid_path.exists(), "a refused receipt is discarded");

        let cancelled_path = scratch.dir.join("cancelled.original");
        std::fs::write(&cancelled_path, b"cancelled receipt").expect("bytes");
        scratch
            .handle
            .vault_export_stages
            .lock()
            .expect("stage map")
            .insert(
                "stage-cancelled".to_owned(),
                PendingExportOriginal {
                    job_id: "vault-export-cancelled".to_owned(),
                    photo_id: "photo-1".to_owned(),
                    path: cancelled_path.clone(),
                },
            );
        scratch.handle.cancel_vault_export("vault-export-cancelled");
        assert!(!cancelled_path.exists(), "cancel drops its pending receipt");
    }

    fn trashed_note(handle: &Handle, id: &str, overdue: bool) {
        handle
            .with_vault(|vault| {
                Ok(centraid_vault::testdoor::add_trashed_note(
                    vault, id, overdue,
                )?)
            })
            .expect("a trashed note");
    }

    fn rows(handle: &Handle, id: &str) -> i64 {
        handle
            .with_vault(|vault| {
                Ok(vault.read(|c| Ok(centraid_vault::testdoor::entity_rows(c, id)))?)
            })
            .expect("a count")
    }

    /// DECISION T (#1146): the pass takes what is overdue, in bounded batches, and
    /// leaves a row still inside its window. (That an overdue row restores until
    /// the pass runs is `trash_and_bytes.rs`'s: the pass `open` starts races a
    /// test that would restore here.)
    #[test]
    fn the_launch_pass_purges_what_is_overdue_and_spares_the_rest() {
        let scratch = Scratch::founded();
        let handle = &scratch.handle;
        trashed_note(handle, "note:kept", false);
        trashed_note(handle, "note:doomed", true);
        handle.tidy_trash().expect("the pass runs");
        assert_eq!(
            rows(handle, "note:doomed"),
            0,
            "the overdue note was purged"
        );
        assert_eq!(
            rows(handle, "note:kept"),
            1,
            "the one inside its window was not"
        );
    }

    /// The pass is started by `open` itself, on a thread of its own: a vault
    /// reopened with an overdue row empties it with nobody asking.
    #[test]
    fn open_starts_the_pass_without_a_request() {
        let scratch = Scratch::founded();
        trashed_note(&scratch.handle, "note:doomed", true);
        let path = scratch.handle.path().to_path_buf();
        scratch.handle.close();
        let reopened = Core::open(CoreConfig::new(&path)).expect("reopens");
        reopened
            .progress
            .trash_finished
            .wait("the launch pass never finished");
        assert_eq!(rows(&reopened, "note:doomed"), 0);
    }

    /// A file no row claims is swept at launch, and a file written since the
    /// core opened is left for the command that is about to name it.
    #[test]
    fn the_launch_sweep_takes_stray_files_and_spares_what_a_staging_owns() {
        use centraid_vault::bytes::BlobStore as _;

        let scratch = Scratch::founded();
        let store = scratch.dir.join("vault.bytes");
        // The old stray is on disk before the core attaches its store.
        let stray = {
            let bytes = centraid_blobs::ByteStore::open(&store).expect("opens");
            let stored = bytes
                .put_bytes(b"left by a crashed command")
                .expect("stored");
            std::fs::File::options()
                .write(true)
                .open(&stored.path)
                .and_then(|file| {
                    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(86_400))
                })
                .expect("ages it");
            stored.hash.to_hex()
        };
        scratch
            .handle
            .open_own_bytes(&store)
            .expect("opens its bytes");
        let door = scratch.handle.bytes().expect("attached");
        // A staging that ended after the open: new, and spared.
        let staged = door.put(b"staged a moment ago").expect("stored");
        scratch.handle.tidy_files().expect("the sweep runs");
        assert!(!door.has(&stray).expect("asks"), "the stray was swept");
        assert!(
            door.has(&staged).expect("asks"),
            "the staged file was spared"
        );
    }

    /// **HAND-OFF 2, ANSWERED.** A core that opens its own byte store holds
    /// photographs; one that does not holds text and says so. The store is
    /// `<vault>.bytes`, and its door reads the backup ledger beside the vault
    /// for what the operating system's library holds (#1080).
    #[test]
    fn a_core_that_opens_its_own_bytes_can_hold_a_photograph() {
        use centraid_vault::bytes::BlobStore as _;

        let scratch = Scratch::founded();
        assert!(
            !scratch.handle.owns_its_bytes(),
            "a core holds text until it is asked for a store"
        );
        assert!(scratch.handle.bytes().is_none());

        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("the byte store opens");
        assert!(scratch.handle.owns_its_bytes());

        let door = scratch.handle.bytes().expect("a door is attached");
        let photograph = b"a camera original's bytes".repeat(64);
        let id = door.put(&photograph).expect("the store takes it");
        assert!(door.has(&id).expect("it answers"), "the store lost it");
        assert_eq!(door.get(&id).expect("it reads back"), photograph);
        assert!(
            door.path_of(&id).expect("it answers").is_some(),
            "nothing is inlined, so a grid has a file to open"
        );
        assert!(door.state().is_some(), "the door reads the backup ledger");
        assert!(
            scratch.dir.join("vault.state.db").is_file(),
            "the ledger is beside the vault, where the backup plane keeps it"
        );
    }

    #[test]
    fn document_text_wire_rejects_results_after_switching_vaults() {
        let scratch = Scratch::founded();
        let handle = &scratch.handle;
        handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("a byte store");
        let bytes = b"%PDF-1.7";
        let blob = centraid_vault::bytes::BlobStore::put(&handle.bytes().expect("a door"), bytes)
            .expect("a staged PDF");
        handle.command(
            "document.add",
            &serde_json::json!({"title":"Board", "blob":blob, "size":bytes.len(), "media_type":"application/pdf"}),
            "document-text-test",
        ).expect("document added");
        let ask = |owner: &str, text: Option<&str>| {
            let query = wire::DocumentTextRequest {
                owner_vault_id: owner.to_owned(),
                before_row: 0,
                result: text.map(|words| wire::DocumentTextResult {
                    content_id: blob.clone(),
                    text: words.to_owned(),
                }),
            };
            let request = wire::Request {
                kind: Some(wire::request::Kind::DocumentText(query)),
            };
            let Some(wire::response::Kind::DocumentText(page)) =
                handle.call(&request).expect("answer").kind
            else {
                panic!("missing document text page");
            };
            page
        };
        let page = ask("", None);
        assert_eq!(page.files.len(), 1);
        assert_eq!(page.files[0].content_id, blob);
        assert!(ask("other", None).files.is_empty());
        assert!(ask("other", Some("foreign")).owner_vault_id.is_empty());
        assert!(ask("", Some("anonymous")).owner_vault_id.is_empty());
        assert_eq!(ask("", None).files.len(), 1);
        let changes = || {
            let mut tables = Vec::new();
            while let Ok(Some(event)) = handle.next_event(Duration::from_millis(20)) {
                if let Some(wire::event::Kind::Change(change)) = event.kind {
                    tables.push(change.table);
                }
            }
            tables
        };
        assert!(changes().iter().any(|name| name == "document"));
        ask(&page.owner_vault_id, Some("orchard"));
        assert!(ask("", None).files.is_empty());
        let updated = changes();
        assert!(updated.iter().any(|name| name == "derivative"));
        assert!(updated.iter().any(|name| name.starts_with("search:")));
        assert!(!updated.iter().any(|name| name == "document"));
    }

    /// A PHOTOGRAPH'S BYTES, LOCATED OVER THE WIRE (#1080 ruling 6): a path for
    /// the store's own file, the library's identifier for an original the
    /// operating system's library holds and the phone never copied, and
    /// neither for bytes that are on this device nowhere.
    #[test]
    fn content_urls_answer_the_store_the_library_or_nowhere() {
        const ONE_PIXEL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
        let scratch = Scratch::founded();
        scratch
            .handle
            .open_own_bytes(scratch.dir.join("vault.bytes"))
            .expect("the byte store opens");
        // The bytes a shell staged: in the store, named by their hash, and claimed
        // by the command that names them.
        let png = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(ONE_PIXEL_PNG)
                .expect("a PNG")
        };
        let blob =
            centraid_vault::bytes::BlobStore::put(&scratch.handle.bytes().expect("a door"), &png)
                .expect("the store takes it");
        let outcome = scratch
            .handle
            .command(
                "photo.add",
                &serde_json::json!({
                    "blob": blob,
                    "size": png.len(),
                    "media_type": "image/png",
                }),
                "content-urls-library",
            )
            .expect("the command answers");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "{:?}",
            outcome.reason
        );
        let output = outcome.output;
        let reference = wire::ContentRef {
            content_id: blob.clone(),
            owner_type: "photo".to_owned(),
            owner_id: output["id"].as_str().expect("a photograph id").to_owned(),
            picture: false,
            tile: false,
        };
        let locate = || {
            let Some(wire::response::Kind::ContentUrls(urls)) = scratch
                .handle
                .call(&wire::Request {
                    kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                        refs: vec![reference.clone()],
                    })),
                })
                .expect("the lookup answers")
                .kind
            else {
                panic!("a lookup answers with locations");
            };
            urls.urls.into_iter().next().expect("one answer per ref")
        };

        let stored = locate();
        assert_eq!(stored.source, wire::ContentSource::Store as i32);
        let path = std::path::PathBuf::from(stored.path.expect("a path for the store"));
        assert!(stored.os_ref.is_empty());

        let door = scratch.handle.bytes().expect("a door");
        let shard = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|name| name.to_str())
            .expect("a blob sits under its two-hex shard");
        let tail = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a blob is named by its hash suffix");
        let hash = format!("{shard}{tail}");
        std::fs::remove_file(&path).expect("the store's copy goes");
        let local = centraid_vault::backup::state::LocalBytes {
            hash: centraid_vault::backup::naming::PlaintextHash::from_hex(&hash).expect("a hash"),
            source: centraid_vault::backup::state::LocalSource::Os,
            os_ref: Some("library-item-1".to_owned()),
            edited: false,
        };
        let ledger = door.state().expect("the door reads the ledger");
        ledger
            .lock()
            .expect("the ledger")
            .put_local(&local)
            .expect("records");
        let in_library = locate();
        assert_eq!(in_library.source, wire::ContentSource::OsLibrary as i32);
        assert_eq!(in_library.os_ref, "library-item-1");
        assert_eq!(
            in_library.path, None,
            "a path is answered for the store only"
        );
        assert!(
            in_library.absent_reason.is_empty(),
            "the bytes are on this device"
        );

        assert!(in_library.kept_path.is_none(), "no picture was kept of it");

        for (variant, bytes) in [
            ("preview", &b"its preview"[..]),
            ("thumb", &b"its thumb"[..]),
        ] {
            let hash =
                centraid_vault::bytes::BlobStore::put(&door, bytes).expect("the store takes it");
            scratch
                .handle
                .with_vault(|vault| {
                    Ok(
                        vault.stage_derivative(&centraid_vault::blob::StagedDerivative {
                            hash,
                            byte_size: i64::try_from(bytes.len()).expect("a small picture"),
                            media_type: "image/jpeg".to_owned(),
                            variant: variant.to_owned(),
                            variant_of: blob.clone(),
                        })?,
                    )
                })
                .expect("the picture is staged");
        }
        let draw = |tile: bool| {
            let Some(wire::response::Kind::ContentUrls(urls)) = scratch
                .handle
                .call(&wire::Request {
                    kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                        refs: vec![wire::ContentRef {
                            picture: true,
                            tile,
                            ..reference.clone()
                        }],
                    })),
                })
                .expect("the lookup answers")
                .kind
            else {
                panic!("a lookup answers with locations");
            };
            urls.urls.into_iter().next().expect("one answer per ref")
        };
        let whole = draw(false);
        assert_eq!(whole.source, wire::ContentSource::OsLibrary as i32);
        assert_eq!(whole.os_ref, "library-item-1");
        assert!(whole.path.is_none() && whole.stand_in.is_empty());
        assert_eq!(
            std::fs::read(whole.kept_path.expect("the picture kept of it")).expect("reads"),
            b"its preview",
            "drawn when the phone's library does not answer"
        );
        let tile = draw(true);
        assert_eq!(tile.source, wire::ContentSource::Store as i32);
        assert_eq!(
            tile.stand_in, "thumb",
            "a grid never asks the phone's library"
        );
        assert!(tile.kept_path.is_none() && tile.os_ref.is_empty());

        ledger
            .lock()
            .expect("the ledger")
            .forget_local(&local.hash)
            .expect("forgets");
        let nowhere = locate();
        assert_eq!(nowhere.source, wire::ContentSource::None as i32);
        assert!(nowhere.path.is_none() && nowhere.os_ref.is_empty());
        assert!(!nowhere.absent_reason.is_empty());

        let picture = draw(false);
        assert_eq!(picture.source, wire::ContentSource::Store as i32);
        assert_eq!(picture.stand_in, "preview");
        assert_eq!(picture.byte_size, 11);
        assert!(picture.path.is_some());
        let own = locate();
        assert_eq!(own.source, wire::ContentSource::None as i32);
        assert!(
            own.stand_in.is_empty(),
            "an export is never handed a preview"
        );
    }

    /// A core over a file `create` made and nothing has founded.
    ///
    /// The state a phone's shelf is in between [`Core::open`] with `create` and
    /// the found that follows it — which is a state nothing could leave over
    /// this ABI until #1029 W5 added the door.
    fn unfounded() -> Scratch {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir).expect("the directory is made");
        let handle = Core::open(CoreConfig::new(dir.join("vault.db"))).expect("it opens");
        Scratch { dir, handle }
    }

    /// HAND-OFF 1, OVER THE ENVELOPE AND NOT JUST THE FUNCTION.
    ///
    /// `crates/core`'s `api::found` has its own tests; this is the one that
    /// proves a SHELL can reach it — the `Request` arm dispatches, the
    /// `Response` arm comes back, and the file names itself afterwards.
    #[test]
    fn a_found_request_over_the_envelope_makes_the_file_a_vault() {
        let scratch = unfounded();
        assert_eq!(
            scratch
                .handle
                .with_vault(|vault| Ok(vault.vault_id()?))
                .expect("the vault answers"),
            None,
            "a created file holds no vault"
        );

        let request = wire::Request {
            kind: Some(wire::request::Kind::Found(wire::FoundRequest {
                display_name: "Tahoe".to_owned(),
                owner_name: "Me".to_owned(),
                ..wire::FoundRequest::default()
            })),
        };
        let Some(wire::response::Kind::Found(answer)) =
            scratch.handle.call(&request).expect("it answers").kind
        else {
            panic!("a found response comes back");
        };
        assert!(!answer.vault_id.is_empty());

        assert_eq!(
            scratch
                .handle
                .with_vault(|vault| Ok(vault.vault_id()?))
                .expect("the vault answers"),
            Some(answer.vault_id),
            "the file now names the vault the found made"
        );

        // A SECOND FOUND OVER THE SAME ENVELOPE IS REFUSED, and a shell
        // branches on the code rather than on a sentence.
        let refusal = scratch
            .handle
            .call(&request)
            .expect_err("a second found is refused");
        assert_eq!(refusal.code(), wire::ErrorCode::VaultAlreadyHeld);
    }

    fn hello() -> wire::Request {
        wire::Request {
            kind: Some(wire::request::Kind::Hello(wire::Hello {
                identity: None,
                schema_version: 1,
                min_supported: 1,
                product_version: "test".to_owned(),
                capabilities: Vec::new(),
            })),
        }
    }

    /// Opening and founding use only the supplied file; the phone has no inbound endpoint.
    #[test]
    fn open_returns_with_a_vault_and_no_second_surface() {
        let scratch = Scratch::founded();
        assert!(scratch.handle.holds_a_replica());
        assert!(
            scratch
                .handle
                .with_vault(|vault| Ok(vault.vault_id()?))
                .expect("the vault answers")
                .is_some()
        );
    }

    #[test]
    fn a_handshake_is_answered_with_what_this_build_is() {
        let scratch = Scratch::founded();
        let Some(wire::response::Kind::Hello(answer)) =
            scratch.handle.call(&hello()).expect("it answers").kind
        else {
            panic!("a hello comes back");
        };
        assert_eq!(answer.schema_version, crate::protocol::SCHEMA_VERSION);
        assert_eq!(answer.min_supported, crate::protocol::MIN_SUPPORTED);
        assert!(!answer.product_version.is_empty());

        // AND WHAT ARTIFACT IT IS (#1020 Artifacts, D-1020-G2; wave 3 lane E
        // finding 3). Without this a released shell that linked a prebuilt
        // core could never check what it loaded — the case the whole mechanism
        // exists for — and `mobile/core`'s `identityOf` had to report `dev`.
        let identity = answer.identity.expect("the handshake carries an identity");
        assert!(!identity.digest.is_empty(), "never an empty digest");
        assert!(!identity.git_sha.is_empty());
        assert_eq!(
            identity.schema_version,
            centraid_vault::head_version(),
            "the vault user_version this build writes, not a second copy of it"
        );
        let read_back = crate::identity::ArtifactIdentity::from_wire(&identity);
        assert_eq!(read_back, crate::identity::ArtifactIdentity::current());
    }

    /// THE EXPECTATION IS CHECKED AT `open`, and an unmet one refuses before a
    /// handle exists.
    ///
    /// On a developer machine the core's digest is the `dev` marker, so the
    /// refusal cannot be reached from here without faking the stamp — which
    /// would be testing the fake. What IS asserted here: a `dev` core with an
    /// expectation still OPENS (a development shell must be able to load a
    /// development core) and the refusal it would otherwise return is typed and
    /// carries both digests. `identity::require_digest`'s own tests cover the
    /// released case, which is the one that matters in production.
    #[test]
    fn an_expected_digest_is_carried_into_open_and_a_mismatch_is_typed() {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir).expect("the directory is made");
        let handle =
            Core::open(CoreConfig::new(dir.join("vault.db")).expecting_digest("aaaa1111bbbb2222"))
                .expect("a dev core loads for a dev shell, loudly");
        assert!(handle.holds_a_replica());
        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);

        let refusal = CoreError::StaleCore {
            expected: "aaaa1111bbbb2222".to_owned(),
            found: "cccc3333dddd4444".to_owned(),
        };
        // THE VERSION WINDOW, not `Internal`: the remedy is to update one side,
        // and a shell branching on `Internal` would offer a restart instead.
        assert_eq!(
            refusal.code(),
            centraid_api_proto::core_v1::ErrorCode::VersionWindow
        );
        let text = refusal.to_string();
        assert!(text.contains("aaaa1111bbbb2222"), "{text}");
        assert!(text.contains("cccc3333dddd4444"), "{text}");
    }

    #[test]
    fn every_request_carries_a_monotonic_never_reused_id() {
        let scratch = Scratch::founded();
        let mut session = Session::new();
        let first = session.begin(RequestKind::Bounded);
        session.settle(first);
        let second = session.begin(RequestKind::Bounded);
        assert!(second > first, "ids are monotonic");
        assert_ne!(first, 0, "zero is the handshake's and not a request's");
        // And the handle's own minter behaves the same, which is what the two
        // `call`s prove: neither is refused for a reused id.
        scratch.handle.call(&hello()).expect("the first");
        scratch.handle.call(&hello()).expect("the second");
    }

    #[test]
    fn a_request_with_no_kind_is_unsupported_and_not_a_panic() {
        let scratch = Scratch::founded();
        assert!(matches!(
            scratch.handle.call(&wire::Request { kind: None }),
            Err(CoreError::Unsupported { .. })
        ));
    }

    #[test]
    fn a_bounded_read_refuses_to_be_cancelled_and_says_so() {
        let scratch = Scratch::founded();
        let id = scratch.handle.lock_session().begin(RequestKind::Bounded);
        assert!(matches!(
            scratch.handle.cancel(id),
            Err(CoreError::NotCancellable { request_id }) if request_id == id
        ));
        assert!(scratch.handle.lock_session().settle(id));
        assert!(scratch.handle.cancel(id).is_ok());
        assert!(
            scratch.handle.cancel(9_999).is_ok(),
            "a cancel for an id nobody is waiting for is a no-op, not an error"
        );
    }

    struct Foreground(Option<Handle>);
    impl crate::vaults::Vaults for Foreground {
        fn foreground_id(&self) -> Option<String> {
            Some("new".to_owned())
        }
        fn foreground_core(&self) -> Option<Handle> {
            self.0.clone()
        }
        fn held(&self) -> Vec<crate::vaults::HeldVault> {
            Vec::new()
        }
        fn core_of(&self, _: &str) -> Option<Handle> {
            None
        }
        fn awake(&self) -> Vec<Handle> {
            self.0.iter().cloned().collect()
        }
        fn holdings(&self) -> wire::Holdings {
            wire::Holdings::default()
        }
        fn bring_to_front(&self, _: &str) -> bool {
            false
        }
        fn freeze(&self, _: &str, _: &str, _: u64) {}
        fn close_all(&self) {}
    }

    #[test]
    fn a_setting_kept_beside_the_vault_is_not_called_unset_before_a_vault_is_open() {
        let read = |scratch: &Scratch| {
            scratch.handle.call(&wire::Request {
                kind: Some(wire::request::Kind::Device(wire::DeviceRequest {
                    kind: Some(wire::device_request::Kind::Get(wire::DeviceGet {
                        key: "settings.appearance".to_owned(),
                    })),
                })),
            })
        };
        let opening = Scratch::founded();
        opening.handle.attach_vaults(Arc::new(Foreground(None)));
        assert!(matches!(read(&opening), Err(CoreError::Unavailable { .. })));

        let vault = Scratch::founded();
        crate::rooms::RoomCtx::device_core_write(
            &*vault.handle,
            "settings.appearance",
            Some(r#"{"v":1,"value":"dark"}"#),
        )
        .expect("a kept choice");
        let open = Scratch::founded();
        open.handle
            .attach_vaults(Arc::new(Foreground(Some(vault.handle.clone()))));
        let Some(wire::response::Kind::Device(answer)) = read(&open).expect("an answer").kind
        else {
            panic!("not a device answer");
        };
        assert!(answer.found && answer.value.contains("dark"));
    }

    #[test]
    fn a_shelf_load_stays_reserved_until_the_front_delivers_its_status() {
        use centraid_assist::host::ModelHost;
        use centraid_assist::model::{BundlePaths, EngineHandle, ModelError, ModelLoader};

        struct StubLoader;
        impl ModelLoader for StubLoader {
            fn load(&self, _: &BundlePaths) -> std::result::Result<EngineHandle, ModelError> {
                Err(ModelError::NoEngine)
            }
        }

        let child = Scratch::founded();
        child
            .handle
            .assist()
            .use_host(Arc::new(ModelHost::new(Box::new(StubLoader))));
        let shelf = Scratch::founded();
        let front = &shelf.handle;
        front.attach_vaults(Arc::new(Foreground(Some(child.handle.clone()))));
        let load = |path: &str| {
            front.call(&wire::Request {
                kind: Some(wire::request::Kind::Assist(wire::AssistRequest {
                    kind: Some(wire::assist_request::Kind::Load(wire::AssistLoadRequest {
                        model_path: path.to_owned(),
                        detach: true,
                        ..Default::default()
                    })),
                })),
            })
        };
        let path = child.dir.join("model");
        std::fs::write(&path, b"model").expect("model file");
        load(path.to_str().expect("path")).expect("first load");

        let queue = front.events();
        let Next::Event(loaded) = queue.next(Duration::from_secs(10)) else {
            panic!("the status must reach the front without a child event pump");
        };
        let other = wire::Event {
            kind: Some(wire::event::Kind::Assist(wire::AssistEvent::default())),
        };
        assert!(queue.push(other.clone()));
        assert!(queue.push(loaded));
        assert_eq!(front.next_event(Duration::ZERO).expect("open"), Some(other));
        assert!(load("second").is_err(), "the first status is still queued");
        let Some(wire::event::Kind::Assist(wire::AssistEvent {
            kind: Some(wire::assist_event::Kind::Loaded(status)),
            ..
        })) = front
            .next_event(Duration::ZERO)
            .expect("open")
            .expect("loaded")
            .kind
        else {
            panic!("expected the model status");
        };
        assert_eq!(
            status.state(),
            wire::AssistModelState::Present,
            "the child's loader was used"
        );
        load("second").expect("the prior load has been delivered");
        front.close();
    }

    #[test]
    fn forwarded_completion_and_a_reused_id_keep_registration_and_cancellation_together() {
        let shelf = Scratch::founded();
        let original = Scratch::founded();
        let next = Scratch::founded();
        shelf
            .handle
            .attach_vaults(Arc::new(Foreground(Some(next.handle.clone()))));
        shelf
            .handle
            .lock_forwarded()
            .insert(42, original.handle.clone());
        let mut session = shelf.handle.lock_session();
        session
            .accept(42, RequestKind::Bounded)
            .expect("the original request");
        // Hold the next read in the vault after its registration, so its
        // route can be checked before it completes.
        let vault = next.handle.vault.lock().expect("the next vault lock");
        let completing = shelf.handle.clone();
        let completion = std::thread::spawn(move || completing.finish_forwarded(42));
        shelf
            .handle
            .progress
            .route_locked
            .wait("cleanup did not reach settlement");
        assert!(
            matches!(
                shelf.handle.forwarded.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ),
            "cleanup must hold the route through settlement"
        );
        let registering = shelf.handle.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let request = std::thread::spawn(move || {
            started_tx.send(()).expect("the registrar is observed");
            registering.call_with_id(
                &wire::Request {
                    kind: Some(wire::request::Kind::Page(wire::PageRequest::default())),
                },
                42,
            )
        });
        started_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the next request started");
        drop(session);
        completion
            .join()
            .expect("completion finishes before registration proceeds");
        shelf
            .handle
            .progress
            .route_registered
            .wait("the next route was not registered");
        assert!(next.handle.lock_session().is_in_flight(42));
        assert_eq!(
            shelf
                .handle
                .lock_forwarded()
                .get(&42)
                .expect("the next route is retained")
                .path(),
            next.handle.path()
        );
        assert!(matches!(
            shelf.handle.cancel(42),
            Err(CoreError::NotCancellable { request_id: 42 })
        ));
        assert!(
            shelf.handle.lock_cancelled().is_empty(),
            "no cancellation was stranded on the shelf"
        );
        drop(vault);
        assert!(
            request.join().expect("the next request completes").is_err(),
            "the deliberately empty page is refused after taking the vault"
        );
        assert!(!shelf.handle.lock_session().is_in_flight(42));
        assert!(shelf.handle.lock_forwarded().is_empty());
    }

    #[test]
    fn cancellation_keeps_its_original_vault_and_shelf_requests_stay_on_the_shelf() {
        let shelf = Scratch::founded();
        let original = Scratch::founded();
        let current = Scratch::founded();
        let original_stop = original.handle.registered_cancellation(42);
        let current_stop = current.handle.registered_cancellation(42);
        let shelf_stop = shelf.handle.registered_cancellation(43);
        shelf
            .handle
            .lock_forwarded()
            .insert(42, original.handle.clone());
        shelf
            .handle
            .attach_vaults(Arc::new(Foreground(Some(current.handle.clone()))));
        shelf
            .handle
            .cancel(42)
            .expect("the original request cancels");
        assert!(matches!(
            original_stop.check(),
            Err(CoreError::Cancelled { request_id: 42 })
        ));
        current_stop
            .check()
            .expect("the current vault's unrelated request is untouched");
        shelf
            .handle
            .cancel(43)
            .expect("the shelf's restore cancels");
        assert!(matches!(
            shelf_stop.check(),
            Err(CoreError::Cancelled { request_id: 43 })
        ));
        shelf.handle.lock_forwarded().remove(&42);
    }

    #[test]
    fn an_unbounded_request_is_cancellable_and_a_bounded_one_is_not() {
        // The classification, directly: it lives in one function so a call site
        // cannot choose wrongly.
        // THE PHONE'S TWO FLOWS ARE UNBOUNDED (#1029 W15). `backup_now` was
        // the only one and it is retired; `snapshot_head` was the other and
        // went in #1025 S7, item 5.
        assert_eq!(
            request_kind(&wire::Request {
                kind: Some(wire::request::Kind::Drain(wire::DrainRequest {
                    deadline_ms: 0,
                    ..wire::DrainRequest::default()
                })),
            }),
            RequestKind::Unbounded
        );
        assert_eq!(
            request_kind(&wire::Request {
                kind: Some(wire::request::Kind::Restore(wire::RestoreRequest::default())),
            }),
            RequestKind::Unbounded
        );
        // A FETCHED ORIGINAL IS AS LONG AS THE ORIGINAL (#1080), and the
        // backup plane's other doors are bounded.
        assert_eq!(
            request_kind(&wire::Request {
                kind: Some(wire::request::Kind::FetchOriginal(
                    wire::FetchOriginalRequest::default()
                )),
            }),
            RequestKind::Unbounded
        );
        for bounded in [
            wire::request::Kind::Pins(wire::PinsRequest {}),
            wire::request::Kind::ForgetDestination(wire::ForgetDestinationRequest::default()),
            wire::request::Kind::RefreshDestination(wire::RefreshDestinationRequest::default()),
            wire::request::Kind::Releasable(wire::ReleasableRequest::default()),
            wire::request::Kind::Released(wire::ReleasedRequest::default()),
        ] {
            assert_eq!(
                request_kind(&wire::Request {
                    kind: Some(bounded.clone()),
                }),
                RequestKind::Bounded,
                "{bounded:?} is one batch, one ledger read or write, or a ledger-bounded ask"
            );
        }
        // A status read uses cached ledger summaries; a pairing is one ticket
        // and one redemption. Talking to
        // the network is not the same question as being unbounded.
        assert_eq!(
            request_kind(&wire::Request {
                kind: Some(wire::request::Kind::BackupStatus(
                    wire::BackupStatusRequest {}
                )),
            }),
            RequestKind::Bounded
        );
        assert_eq!(
            request_kind(&wire::Request {
                kind: Some(wire::request::Kind::PairPhone(wire::PairRequest::default())),
            }),
            RequestKind::Bounded
        );
        assert_eq!(request_kind(&hello()), RequestKind::Bounded);
        assert_eq!(
            request_kind(&wire::Request {
                kind: Some(wire::request::Kind::Act(Box::default())),
            }),
            RequestKind::Bounded
        );
        // AND A REQUEST WITH NO KIND IS BOUNDED, so an unknown message cannot
        // be used to register a cancellable slot that never finishes.
        assert_eq!(
            request_kind(&wire::Request { kind: None }),
            RequestKind::Bounded
        );
    }

    #[test]
    fn a_peer_id_request_announces_backup_changes_even_when_refused() {
        let scratch = Scratch::founded();
        let request = wire::Request {
            kind: Some(wire::request::Kind::Drain(wire::DrainRequest::default())),
        };
        assert!(scratch.handle.call_with_id(&request, 4_242).is_err());
        assert_eq!(
            scratch
                .handle
                .next_event(Duration::from_millis(10))
                .expect("an event"),
            Some(wire::Event {
                kind: Some(wire::event::Kind::Change(wire::ChangeEvent {
                    table: crate::phone::backup_reads::TABLE.to_owned(),
                    pk_set: Vec::new(),
                })),
            })
        );
    }

    /// A founded core holding the vault's keys, its content store open.
    fn unlocked() -> Scratch {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir).expect("the directory is made");
        let words = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
        let seed = centraid_identity::RecoveryPhrase::parse(words)
            .expect("the BIP39 vector parses")
            .seed();
        let handle =
            Core::open(CoreConfig::new(dir.join("vault.db")).with_seed(seed, 0)).expect("it opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("it founds");
        handle
            .open_own_bytes(dir.join("vault.bytes"))
            .expect("the byte store opens");
        Scratch { dir, handle }
    }

    #[test]
    fn pdf_signature_requires_the_open_vault_and_uses_one_guarded_undo() {
        use crate::rooms::RoomCtx;
        let drawing = centraid_vault::pdf::Drawing {
            strokes: vec![vec![[0.0, 0.7], [0.5, 0.3], [1.0, 1.0]]],
        };
        let unkeyed = Scratch::founded();
        assert!(unkeyed.handle.seal_pdf_signature(&drawing).is_err());
        assert!(unkeyed.handle.pdf_signature().is_err());
        let keyed = unlocked();
        let handle = &keyed.handle;
        let sealed = handle.seal_pdf_signature(&drawing).unwrap();
        let initial = handle.pdf_signature().unwrap();
        assert_eq!(initial.rev, 0);
        assert!(initial.drawing.is_none());
        let input = serde_json::json!({"expected_rev":initial.rev,"sealed":sealed});
        let save = || {
            RoomCtx::command(
                &**handle,
                "document.set_signature",
                &input,
                "save-signature",
            )
        };
        let saved = save().unwrap();
        assert_eq!(saved.status, centraid_vault::CommandStatus::Executed);
        assert!(matches!(
            save(),
            Err(CoreError::Vault(centraid_vault::VaultError::Refused { .. }))
        ));
        let actual = handle.pdf_signature().unwrap();
        assert_eq!(actual.rev, 1);
        assert_eq!(actual.drawing.unwrap().strokes, drawing.strokes);
        let cleared = RoomCtx::command(
            &**handle,
            "document.set_signature",
            &saved.output["replaced"],
            "undo-signature",
        )
        .unwrap();
        assert_eq!(cleared.status, centraid_vault::CommandStatus::Executed);
        assert!(handle.pdf_signature().unwrap().drawing.is_none());
    }

    fn ask(scratch: &Scratch, kind: wire::request::Kind) -> Result<wire::response::Kind> {
        scratch
            .handle
            .call(&wire::Request { kind: Some(kind) })
            .map(|answer| answer.kind.expect("an answer has a kind"))
    }

    /// THE BACKUP PLANE'S DOORS ANSWER OVER A PHONE THAT IS PAIRED WITH
    /// NOTHING (#1080): nothing to hand off, nothing settled, no pin, no
    /// gateway to reconcile with, a pass that reaches nobody — each an answer a
    /// shell draws, none an error. The refusals left are the request's own.
    #[test]
    fn the_backup_doors_answer_an_unpaired_phone() {
        let scratch = unlocked();
        let Ok(wire::response::Kind::Pins(pins)) =
            ask(&scratch, wire::request::Kind::Pins(wire::PinsRequest {}))
        else {
            panic!("pins answer");
        };
        assert!(pins.destinations.is_empty());
        let Ok(wire::response::Kind::ForgetDestination(forgot)) = ask(
            &scratch,
            wire::request::Kind::ForgetDestination(wire::ForgetDestinationRequest {
                gateway_id: "a-gateway".to_owned(),
            }),
        ) else {
            panic!("a forget answers");
        };
        assert!(!forgot.forgotten);
        // A DRAIN CARRIES THE MEMBER'S RULE; a request without one is refused (#1191).
        let Ok(wire::response::Kind::Drain(drained)) = ask(
            &scratch,
            wire::request::Kind::Drain(wire::DrainRequest {
                rule: wire::TransferRule::WifiOnly as i32,
                ..wire::DrainRequest::default()
            }),
        ) else {
            panic!("a drain answers");
        };
        assert_eq!(drained.stopped, wire::DrainStop::Unreachable as i32);
        let Ok(wire::response::Kind::Releasable(releasable)) = ask(
            &scratch,
            wire::request::Kind::Releasable(wire::ReleasableRequest { limit: 10 }),
        ) else {
            panic!("releasable answers");
        };
        assert!(releasable.items.is_empty() && releasable.total_bytes == 0);
        let Ok(wire::response::Kind::Released(released)) = ask(
            &scratch,
            wire::request::Kind::Released(wire::ReleasedRequest {
                locators: vec![wire::ReleasedLocator {
                    content_hash: vec![7; 32],
                    os_ref: "unknown".to_owned(),
                }],
            }),
        ) else {
            panic!("released answers");
        };
        assert_eq!(released.recorded, 0, "a hash never recorded is not counted");
        let Ok(wire::response::Kind::BackupStatus(status)) = ask(
            &scratch,
            wire::request::Kind::BackupStatus(wire::BackupStatusRequest {}),
        ) else {
            panic!("a status answers");
        };
        assert!(status.destinations.is_empty() && !status.frozen);
        assert_eq!(
            status.acked_at_ms, None,
            "never acknowledged is no moment at all"
        );

        for (kind, code) in [
            (
                wire::request::Kind::Releasable(wire::ReleasableRequest { limit: 0 }),
                wire::ErrorCode::InvalidRequest,
            ),
            (
                wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
                    paint_marks: false,
                    content_hash: vec![7; 31],
                }),
                wire::ErrorCode::InvalidRequest,
            ),
            (
                wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
                    paint_marks: false,
                    content_hash: vec![7; 32],
                }),
                wire::ErrorCode::InvalidRequest,
            ),
            (
                wire::request::Kind::Restore(wire::RestoreRequest {
                    phrase: "abandon abandon abandon".to_owned(),
                    payload: "{}".to_owned(),
                    ..wire::RestoreRequest::default()
                }),
                wire::ErrorCode::InvalidRequest,
            ),
            (
                wire::request::Kind::PairPhone(wire::PairRequest {
                    credentials: None,
                    payload: "not-a-pairing-code".to_owned(),
                    short_code: String::new(),
                    ..Default::default()
                }),
                wire::ErrorCode::InvalidRequest,
            ),
        ] {
            let refusal = ask(&scratch, kind.clone()).expect_err("refused");
            assert_eq!(refusal.code(), code, "{kind:?} answered {refusal}");
        }
    }

    /// A CORE WITH NO KEYS CANNOT BACK UP, AND SAYS SO: the doors that seal,
    /// sign or name answer "unlock to back up" (`PEER_UNREACHABLE`, a state a
    /// shell draws), and the ones that only read the ledger still answer.
    #[test]
    fn a_core_without_keys_says_unlock_to_back_up() {
        let scratch = Scratch::founded();
        for kind in [
            wire::request::Kind::Drain(wire::DrainRequest::default()),
            wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
                content_hash: vec![7; 32],
                ..Default::default()
            }),
            wire::request::Kind::Releasable(wire::ReleasableRequest { limit: 1 }),
        ] {
            let refusal = ask(&scratch, kind.clone()).expect_err("refused");
            assert_eq!(
                refusal.code(),
                wire::ErrorCode::PeerUnreachable,
                "{kind:?} answered {refusal}"
            );
            assert!(refusal.to_string().contains("seed"), "{refusal}");
        }
        assert!(matches!(
            ask(&scratch, wire::request::Kind::Pins(wire::PinsRequest {})),
            Ok(wire::response::Kind::Pins(_))
        ));
        assert!(
            !scratch.dir.join("vault.scratch").exists(),
            "a refused pass took no snapshot"
        );
    }

    /// THE STAGE DOOR V2 OVER THE ENVELOPE: owned bytes and a derivative
    /// land in the store and are staged for the rows that name them; a begin
    /// that contradicts itself is refused, and a source this build has no
    /// name for too.
    #[test]
    fn the_stage_door_takes_owned_bytes_and_derivatives() {
        let scratch = unlocked();
        let stage = |request: wire::stage_request::Kind| {
            ask(
                &scratch,
                wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(request),
                    owner_vault_id: String::new(),
                }),
            )
        };
        let put = |begin: wire::StageBegin, bytes: &[u8]| -> wire::StageHandle {
            let Ok(wire::response::Kind::Stage(wire::StageResponse {
                kind: Some(wire::stage_response::Kind::Begun(begun)),
            })) = stage(wire::stage_request::Kind::Begin(begin.into()))
            else {
                panic!("begun");
            };
            stage(wire::stage_request::Kind::Chunk(wire::StageChunk {
                staging_id: begun.staging_id.clone(),
                seq: 0,
                payload: bytes.to_vec(),
            }))
            .expect("chunked");
            let Ok(wire::response::Kind::Stage(wire::StageResponse {
                kind: Some(wire::stage_response::Kind::Handle(handle)),
            })) = stage(wire::stage_request::Kind::End(wire::StageEnd {
                staging_id: begun.staging_id,
            }))
            else {
                panic!("a handle");
            };
            handle
        };
        let original = put(
            wire::StageBegin {
                media_type: "image/heic".to_owned(),
                byte_size: 9,
                source: wire::StageSource::Owned as i32,
                ..wire::StageBegin::default()
            },
            b"a picture",
        );
        assert!(!original.already_held);
        let again = put(
            wire::StageBegin {
                media_type: "image/heic".to_owned(),
                ..wire::StageBegin::default()
            },
            b"a picture",
        );
        assert!(again.already_held, "the same bytes again are held already");
        // A derivative is claimed beside its parent, so the parent is named first,
        // as the command that files it would.
        scratch
            .handle
            .with_vault(|vault| {
                Ok(vault.stage_bytes(&[centraid_vault::blob::NeededBytes {
                    hash: original.content_hash.clone(),
                    byte_size: 9,
                }])?)
            })
            .expect("the original is claimed");
        let thumb = put(
            wire::StageBegin {
                media_type: "image/jpeg".to_owned(),
                byte_size: 7,
                for_hash: hex::decode(&original.content_hash).expect("hex"),
                tier: "thumb".to_owned(),
                ..wire::StageBegin::default()
            },
            b"a thumb",
        );
        let door = scratch.handle.bytes().expect("a door");
        for handle in [&original, &thumb] {
            assert!(
                door.store()
                    .is_complete(
                        centraid_blobs::ContentHash::parse_hex(&handle.content_hash).expect("hex")
                    )
                    .expect("answers"),
                "staged bytes are in the store"
            );
        }
        let refusal = stage(wire::stage_request::Kind::Begin(
            wire::StageBegin {
                media_type: "image/jpeg".to_owned(),
                source: 9,
                ..wire::StageBegin::default()
            }
            .into(),
        ))
        .expect_err("an unknown source");
        assert_eq!(refusal.code(), wire::ErrorCode::InvalidRequest);
    }

    #[test]
    fn hash_only_stage_reports_measured_bytes_without_persisting_or_mutating_backup_state() {
        let scratch = unlocked();
        let bytes = b"read-only photo bytes";
        let stage = |request: wire::stage_request::Kind| {
            ask(
                &scratch,
                wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(request),
                    owner_vault_id: String::new(),
                }),
            )
        };
        let Ok(wire::response::Kind::Stage(wire::StageResponse {
            kind: Some(wire::stage_response::Kind::Begun(begun)),
        })) = stage(wire::stage_request::Kind::Begin(
            wire::StageBegin {
                media_type: "image/jpeg".to_owned(),
                byte_size: 0,
                source: wire::StageSource::HashOnly as i32,
                ..wire::StageBegin::default()
            }
            .into(),
        ))
        else {
            panic!("stage begin response");
        };
        stage(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }))
        .expect("chunk");
        let ended = stage(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
        .expect("end");
        let wire::response::Kind::Stage(wire::StageResponse {
            kind: Some(wire::stage_response::Kind::Handle(handle)),
        }) = ended
        else {
            panic!("stage handle");
        };
        let expected = centraid_blobs::ContentHash::of(bytes);
        assert_eq!(handle.content_hash, expected.to_hex());
        assert_eq!(handle.byte_size, bytes.len() as u64);
        assert!(!handle.already_held);
        assert!(
            scratch
                .handle
                .bytes()
                .expect("byte door")
                .store()
                .hashes()
                .expect("hash listing")
                .is_empty()
        );
        assert!(!scratch.handle.plane().snapshot_owed());
        let wire::response::Kind::Releasable(releasable) = ask(
            &scratch,
            wire::request::Kind::Releasable(wire::ReleasableRequest { limit: 10 }),
        )
        .expect("releasable query") else {
            panic!("releasable response");
        };
        assert!(releasable.items.is_empty() && releasable.total_bytes == 0);

        let Ok(wire::response::Kind::Stage(wire::StageResponse {
            kind: Some(wire::stage_response::Kind::Begun(cancelled)),
        })) = stage(wire::stage_request::Kind::Begin(
            wire::StageBegin {
                source: wire::StageSource::HashOnly as i32,
                ..wire::StageBegin::default()
            }
            .into(),
        ))
        else {
            panic!("second hash-only stage begins");
        };
        stage(wire::stage_request::Kind::Abort(wire::StageAbort {
            staging_id: cancelled.staging_id.clone(),
        }))
        .expect("abort clears the stream");
        let cancelled_end = stage(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: cancelled.staging_id,
        }))
        .expect_err("an aborted hash-only stream cannot produce a digest");
        assert_eq!(cancelled_end.code(), wire::ErrorCode::InvalidRequest);

        let refused = stage(wire::stage_request::Kind::Begin(
            wire::StageBegin {
                source: wire::StageSource::HashOnly as i32,
                os_ref: "must-not-name-a-library-resource".to_owned(),
                ..wire::StageBegin::default()
            }
            .into(),
        ))
        .expect_err("contradictory hash-only metadata is refused");
        assert_eq!(refused.code(), wire::ErrorCode::InvalidRequest);
    }

    #[test]
    fn roll_refs_pages_the_known_library_refs_in_order_and_ends() {
        let scratch = unlocked();
        for (n, os_ref) in ["lib-b", "lib-a", "lib-c"].iter().enumerate() {
            let bytes = format!("original {n}");
            let stage = |request: wire::stage_request::Kind| {
                ask(
                    &scratch,
                    wire::request::Kind::Stage(wire::StageRequest {
                        kind: Some(request),
                        ..Default::default()
                    }),
                )
            };
            let Ok(wire::response::Kind::Stage(wire::StageResponse {
                kind: Some(wire::stage_response::Kind::Begun(begun)),
            })) = stage(wire::stage_request::Kind::Begin(
                wire::StageBegin {
                    media_type: "image/jpeg".to_owned(),
                    source: wire::StageSource::OsLibrary as i32,
                    os_ref: (*os_ref).to_owned(),
                    ..wire::StageBegin::default()
                }
                .into(),
            ))
            else {
                panic!("a library stage begins");
            };
            stage(wire::stage_request::Kind::Chunk(wire::StageChunk {
                staging_id: begun.staging_id.clone(),
                seq: 0,
                payload: bytes.into_bytes(),
            }))
            .expect("chunk");
            stage(wire::stage_request::Kind::End(wire::StageEnd {
                staging_id: begun.staging_id,
            }))
            .expect("end");
        }
        let page = |after: &str, limit: u32| {
            let wire::response::Kind::RollRefs(page) = ask(
                &scratch,
                wire::request::Kind::RollRefs(wire::RollRefsRequest {
                    after: after.to_owned(),
                    limit,
                }),
            )
            .expect("roll refs") else {
                panic!("roll refs response");
            };
            page
        };
        let first = page("", 2);
        assert_eq!(first.os_refs, ["lib-a", "lib-b"]);
        assert_eq!(first.next, "lib-b");
        let second = page(&first.next, 2);
        assert_eq!(second.os_refs, ["lib-c"]);
        assert!(second.next.is_empty(), "the last page ends");
    }

    #[test]
    fn library_refs_names_the_library_item_that_holds_an_original_and_nothing_else() {
        let scratch = unlocked();
        let bytes = b"a camera roll original";
        let stage = |request: wire::stage_request::Kind| {
            ask(
                &scratch,
                wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(request),
                    ..Default::default()
                }),
            )
        };
        let Ok(wire::response::Kind::Stage(wire::StageResponse {
            kind: Some(wire::stage_response::Kind::Begun(begun)),
        })) = stage(wire::stage_request::Kind::Begin(
            wire::StageBegin {
                media_type: "image/jpeg".to_owned(),
                byte_size: 0,
                source: wire::StageSource::OsLibrary as i32,
                os_ref: "library-item-1".to_owned(),
                ..wire::StageBegin::default()
            }
            .into(),
        ))
        else {
            panic!("a library stage begins");
        };
        stage(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }))
        .expect("chunk");
        stage(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
        .expect("end");
        let held = centraid_blobs::ContentHash::of(bytes);
        let other = centraid_blobs::ContentHash::of(b"somewhere else");
        let wire::response::Kind::LibraryRefs(refs) = ask(
            &scratch,
            wire::request::Kind::LibraryRefs(wire::LibraryRefsRequest {
                content_hashes: vec![held.as_bytes().to_vec(), other.as_bytes().to_vec()],
            }),
        )
        .expect("library refs") else {
            panic!("library refs response");
        };
        assert_eq!(refs.items.len(), 1, "{refs:?}");
        assert_eq!(refs.items[0].os_ref, "library-item-1");
        assert_eq!(refs.items[0].content_hash, held.as_bytes().to_vec());

        let refused = ask(
            &scratch,
            wire::request::Kind::LibraryRefs(wire::LibraryRefsRequest {
                content_hashes: vec![vec![0; 32]; crate::phone::MAX_LIBRARY_REFS + 1],
            }),
        )
        .expect_err("more than the bound is refused");
        assert_eq!(refused.code(), wire::ErrorCode::InvalidRequest);
    }

    #[test]
    fn trusted_core_room_device_write_persists_and_emits_the_registered_effect() {
        let scratch = Scratch::founded();
        crate::rooms::RoomCtx::device_core_write(
            &*scratch.handle,
            "settings.appearance",
            Some(r#"{"v":1,"value":"dark"}"#),
        )
        .expect("registered Core settings write");
        assert_eq!(
            scratch
                .handle
                .device()
                .expect("device store")
                .get("settings.appearance")
                .expect("read")
                .as_deref(),
            Some(r#"{"v":1,"value":"dark"}"#)
        );
        let event = scratch
            .handle
            .next_event(Duration::from_millis(1))
            .expect("event query")
            .expect("registered side effect");
        assert!(matches!(
            event.kind,
            Some(wire::event::Kind::Change(wire::ChangeEvent { table, .. }))
                if table == "appearance"
        ));
        assert!(
            crate::rooms::RoomCtx::device_core_write(
                &*scratch.handle,
                "grant.folder",
                Some("bookmark")
            )
            .is_err()
        );
    }

    #[test]
    fn a_closed_handle_answers_every_call_with_a_typed_error() {
        let scratch = Scratch::founded();
        scratch.handle.close();
        assert!(matches!(
            scratch.handle.call(&hello()),
            Err(CoreError::Closed)
        ));
        assert!(matches!(
            scratch.handle.next_event(Duration::from_millis(1)),
            Err(CoreError::Closed)
        ));
        // AND CLOSING TWICE IS NOT AN ERROR.
        scratch.handle.close();
        assert!(scratch.handle.is_closed());
    }

    #[test]
    fn close_unblocks_a_thread_parked_in_next_event() {
        let scratch = Scratch::founded();
        let queue = scratch.handle.events();
        let waiter =
            std::thread::spawn(move || matches!(queue.next(Duration::from_secs(30)), Next::Closed));
        std::thread::sleep(Duration::from_millis(50));
        scratch.handle.close();
        assert!(waiter.join().expect("the waiter returns"));
    }

    #[test]
    fn a_timeout_with_no_event_is_not_an_error() {
        let scratch = Scratch::founded();
        assert_eq!(
            scratch
                .handle
                .next_event(Duration::from_millis(1))
                .expect("a timeout is Ok(None)"),
            None
        );
    }

    #[test]
    fn exhausting_the_callback_reserve_reports_a_terminal_diagnostic() {
        let scratch = Scratch::founded();
        let events = scratch.handle.events();
        for _ in 0..=2 * crate::events::EVENT_QUEUE_CAP {
            events.respond(wire::Event::default());
        }
        let Err(CoreError::Poisoned { diagnostic_id }) = scratch.handle.next_event(Duration::MAX)
        else {
            panic!("an exhausted callback reserve must refuse the handle");
        };
        assert!(events.is_closed());
        assert_eq!(scratch.handle.poisoned_as(), Some(diagnostic_id));
    }

    /// POISON OUTRANKS CLOSED. A poisoned handle that was then closed is still
    /// poisoned, because the shell needs the diagnostic id to file a report.
    #[test]
    fn a_poisoned_handle_answers_with_its_diagnostic_id_even_after_close() {
        let scratch = Scratch::founded();
        let filed = scratch.handle.poison("call");
        scratch.handle.close();
        let Err(CoreError::Poisoned { diagnostic_id }) = scratch.handle.call(&hello()) else {
            panic!("a poisoned handle refuses with its id");
        };
        assert_eq!(diagnostic_id, filed);
    }

    #[test]
    fn the_first_panic_is_the_one_filed() {
        let scratch = Scratch::founded();
        let first = scratch.handle.poison("call");
        let second = scratch.handle.poison("next_event");
        assert_eq!(
            first, second,
            "a later panic is a symptom of running on poisoned state; \
             overwriting would lose the cause"
        );
    }

    #[test]
    fn a_page_request_runs_through_the_access_plane_and_the_probe() {
        let scratch = Scratch::founded();
        let request = wire::Request {
            kind: Some(wire::request::Kind::Page(wire::PageRequest {
                query: Some(wire::PageQuery {
                    name: "people".to_owned(),
                    select: vec!["id".to_owned(), "created_at".to_owned()],
                    from: "entity".to_owned(),
                    r#where: Some("kind = ?".to_owned()),
                    bind: vec![wire::Value {
                        kind: Some(wire::value::Kind::Text("person".to_owned())),
                    }],
                    order: Some(wire::PageOrder {
                        sort_column: "created_at".to_owned(),
                        pk_column: "id".to_owned(),
                        descending: false,
                    }),
                    with_held_thumbnail: false,
                    with_document_size: false,
                    with_minor_units: false,
                    local_day_columns: Vec::new(),
                    tz: String::new(),
                }),
                limit: 10,
                after: None,
            })),
        };
        let Some(wire::response::Kind::Page(page)) =
            scratch.handle.call(&request).expect("it answers").kind
        else {
            panic!("a page comes back");
        };
        // The founded vault has its owner and nothing else, so the rows
        // ended and `next` is ABSENT — never a cursor past the end.
        assert!(!page.rows.is_empty());
        assert!(page.next.is_none());
    }

    /// A WRITE PUSHES A CHANGE EVENT (#1029 §1).
    ///
    /// The last hole in the loop: `EventQueue` was bounded, coalescing and
    /// fully tested, and the only thing that ever pushed a change event into
    /// it was the SEAT's applier. On a phone with no seat nothing pushed one,
    /// so a shell that waited for a row to arrive waited forever. The commit
    /// guard's `update_hook` says which tables moved and `api::invoke` offers
    /// them here.
    #[test]
    fn a_command_that_writes_pushes_a_change_event_naming_the_table() {
        let scratch = Scratch::founded();
        let outcome = scratch
            .handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Ada Lovelace" }),
                "w2-change-event",
            )
            .expect("the command runs");
        assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);

        let mut tables = Vec::new();
        while let Ok(Some(event)) = scratch.handle.next_event(Duration::from_millis(20)) {
            if let Some(wire::event::Kind::Change(change)) = event.kind {
                tables.push(change.table);
            }
        }
        assert!(
            tables.iter().any(|table| table == "person"),
            "the write produced no change event for the table it wrote: {tables:?}"
        );
    }

    /// THE PRINCIPAL COMES OFF THE HANDLE (#1029 §1).
    ///
    /// A command once carried its caller's principal on the request, and one
    /// carrying none was refused, because a gateway serving seats had a second
    /// caller to authorise. There is no second caller and no field to state
    /// one in: a command runs as [`Handle::owner`], and running one states
    /// nothing about who is asking.
    #[test]
    fn a_command_runs_as_the_handles_owner_without_being_told() {
        let scratch = Scratch::founded();
        let outcome = scratch
            .handle
            .command(
                "person.add",
                &serde_json::json!({ "title": "Ada", "cadence_days": 0 }),
                "w1-principal-from-the-handle",
            )
            .expect("the command is answered");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "the command ran; reason was `{:?}`",
            outcome.reason
        );
    }

    #[test]
    fn camera_roll_status_cannot_count_an_original_as_both_pending_and_imported() {
        let scratch = Scratch::founded();
        let handle = &scratch.handle;
        let state = handle.plane().state().expect("ledger");
        let candidate = centraid_vault::backup::state::DiscoveryCandidate {
            origin_id: [8; 16],
            external_id: "photo-1".to_owned(),
            version_token: "v1".to_owned(),
            media_type: "image/jpeg".to_owned(),
            size_hint: Some(5),
            paired_roles: "[]".to_owned(),
            metadata_json: "{}".to_owned(),
            ..Default::default()
        };
        state
            .put_discovery_candidates(std::slice::from_ref(&candidate))
            .expect("queued");
        let counts = || {
            let status = handle.backup_standing().expect("status");
            (status.photos_total, status.discovery_pending)
        };
        assert_eq!(counts(), (1, 1));
        let input = serde_json::json!({
            "origin":{"ref":"camera-roll","label":"Camera roll","device_id":"this-phone"},
            "records":[{
                "external_id":candidate.external_id,"device_id":"this-phone","size":5,
                "fields":{"blob":"aa".repeat(32),"media_type":"image/jpeg","taken_at":"2025-07-01T10:00:00.000Z"}
            }],
            "complete":false
        });
        handle
            .command_then(
                "follow.camera_roll",
                &input,
                "camera-count",
                false,
                |vault, outcome| {
                    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
                    let midway = state.blob_status().expect("ledger during publication");
                    assert_eq!(midway.tiers.iter().map(|t| t.photos).sum::<u64>(), 1);
                    assert_eq!(midway.discovery_pending, 1);
                    assert!(matches!(
                        handle.vault.try_lock(),
                        Err(std::sync::TryLockError::WouldBlock)
                    ));
                    let (writes, _) = vault.read(centraid_vault::clock::writes_and_written_at)?;
                    assert!(
                        state
                            .commit_discovery_candidate(
                                &candidate.origin_id,
                                &candidate.external_id,
                                &candidate.version_token,
                                u64::try_from(writes).expect("nonnegative writes"),
                            )
                            .expect("candidate is committed")
                    );
                    Ok(())
                },
            )
            .expect("camera import");
        assert_eq!(counts(), (1, 0));
    }

    /// THE KEY IS REQUIRED: it is the caller's correlation key, and a command
    /// with none is a request error rather than a run.
    #[test]
    fn a_command_with_no_invoke_key_is_refused_before_it_runs() {
        let scratch = Scratch::founded();
        let refused =
            scratch
                .handle
                .command("person.add", &serde_json::json!({ "title": "Ada" }), "");
        assert!(
            matches!(refused, Err(CoreError::InvalidRequest { .. })),
            "{refused:?}"
        );
    }

    #[test]
    fn damaged_active_shelf_is_refused_while_healthy_active_skips_sibling_opens() {
        let dir = centraid_ontology::scratch::scratch_dir().join("shelf-watchdog");
        std::fs::create_dir_all(&dir).expect("shelf dir");

        let active_dir = dir.join("01-active");
        std::fs::create_dir_all(&active_dir).expect("active dir");
        let active_path = active_dir.join("vault.db");
        let active_vault =
            centraid_vault::Vault::create(&active_path).expect("creates active vault");
        active_vault
            .found("Active", "Owner")
            .expect("founds active");
        let active_id = active_vault
            .self_id()
            .expect("self_id")
            .expect("founded self_id");
        active_vault.finish().expect("finishes active");

        let sibling_dir = dir.join("02-sibling");
        std::fs::create_dir_all(&sibling_dir).expect("sibling dir");
        let sibling_path = sibling_dir.join("vault.db");
        let sibling_vault =
            centraid_vault::Vault::create(&sibling_path).expect("creates sibling vault");
        sibling_vault
            .found("Sibling", "Owner")
            .expect("founds sibling");
        sibling_vault.finish().expect("finishes sibling");

        // Corrupt a non-active sibling and add more sibling directories than the cap.
        let mut sibling_bytes = std::fs::read(&sibling_path).expect("reads sibling");
        sibling_bytes[..16 * 1024].fill(0xa5);
        std::fs::write(&sibling_path, &sibling_bytes).expect("damages sibling");
        for i in 3..12 {
            let extra_dir = dir.join(format!("{i:02}-extra"));
            std::fs::create_dir_all(&extra_dir).expect("extra dir");
            std::fs::write(extra_dir.join("vault.db"), b"not a sqlite file").expect("dummy");
        }

        // With `shelf.foreground` pointing at the healthy active vault, cold launch succeeds
        // immediately without failing on the damaged siblings.
        std::fs::write(dir.join("shelf.foreground"), &active_id).expect("writes foreground");
        refuse_a_damaged_shelf(&dir).expect("healthy active vault skips damaged siblings");

        // Corrupting the active vault itself must be refused even when a healthy sibling exists.
        std::fs::remove_dir_all(&sibling_dir).expect("removes damaged sibling");
        let healthy_sibling_dir = dir.join("00-healthy-sibling");
        std::fs::create_dir_all(&healthy_sibling_dir).expect("healthy sibling dir");
        let healthy_sibling =
            centraid_vault::Vault::create(healthy_sibling_dir.join("vault.db")).expect("creates");
        healthy_sibling.found("Healthy", "Owner").expect("founds");
        healthy_sibling.finish().expect("finishes");

        let mut active_bytes = std::fs::read(&active_path).expect("reads active");
        active_bytes[..16 * 1024].fill(0xa5);
        std::fs::write(&active_path, &active_bytes).expect("damages active");

        let err = refuse_a_damaged_shelf(&dir).expect_err("damaged active vault must be refused");
        assert!(
            matches!(
                err,
                CoreError::Vault(centraid_vault::VaultError::Damaged { .. })
            ),
            "{err:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
