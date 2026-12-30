//! THE DOOR THE SCREEN RUNTIME STANDS ON (#1135, lane C2).
//!
//! `crates/screens` depends on this crate for `load` and `act`, so this crate
//! cannot depend on it: the runtime attaches itself through [`ScreenHost`], and
//! the core hands it [`ScreenCtx`] — the core's own `load`, `act`, a way to push
//! a finished update to the shell, and a way to be woken later. Nothing here
//! knows what a screen is.
//!
//! The runtime holds no reference to the handle between calls. It is driven
//! from three places, all with `&Handle` in hand: a `Request::Screen`
//! ([`ScreenHost::call`]), a change event ([`ScreenHost::changed`]) and a wake
//! ([`ScreenHost::wake`]) — the last two from [`crate::Handle::next_event`],
//! on the shell's event thread.

use std::time::Duration;

use centraid_api_proto::core_v1 as wire;

use crate::error::{CoreError, Result};
use crate::handle::{Handle, HandleState};

static ROOM_EXPORT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static ROOM_EXPORT_FILES: std::sync::OnceLock<
    std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>>,
> = std::sync::OnceLock::new();
static ROOM_EXPORT_BUDGET_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> =
    std::sync::OnceLock::new();

fn room_export_files() -> &'static std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>>
{
    ROOM_EXPORT_FILES.get_or_init(|| std::sync::Mutex::new(std::collections::BTreeSet::new()))
}

fn room_export_budget_lock() -> std::sync::MutexGuard<'static, ()> {
    ROOM_EXPORT_BUDGET_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn room_export_bytes(dir: &std::path::Path) -> std::io::Result<u64> {
    let mut bytes = 0_u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(0);
    };
    for entry in entries {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if metadata.is_file() {
            bytes = bytes.saturating_add(metadata.len());
        }
    }
    Ok(bytes)
}

fn room_export_over_budget(
    blob_staging_dir: &std::path::Path,
    export_dir: &std::path::Path,
    additional: u64,
    ceiling: u64,
) -> bool {
    let Ok(exports) = room_export_bytes(export_dir) else {
        return true;
    };
    let Ok(blob_staging) = room_export_bytes(blob_staging_dir) else {
        return true;
    };
    blob_staging
        .saturating_add(exports)
        .saturating_add(additional)
        > ceiling
}

trait HeldContent {
    fn size(&self, hash: &str) -> Result<u64>;
    fn get(&self, hash: &str) -> Result<Vec<u8>>;
}

impl HeldContent for centraid_blobs::ContentBytes {
    fn size(&self, hash: &str) -> Result<u64> {
        centraid_vault::bytes::BlobStore::size(self, hash).map_err(|_| {
            crate::error::CoreError::Unavailable {
                reason: "held content is unavailable".to_owned(),
            }
        })
    }

    fn get(&self, hash: &str) -> Result<Vec<u8>> {
        centraid_vault::bytes::BlobStore::get(self, hash).map_err(|_| {
            crate::error::CoreError::Unavailable {
                reason: "held content is unavailable".to_owned(),
            }
        })
    }
}

fn read_held_bounded(store: &dyn HeldContent, hash: &str, max_bytes: u64) -> Result<Vec<u8>> {
    if store.size(hash)? > max_bytes {
        return Err(crate::error::CoreError::InvalidRequest {
            detail: "held content exceeds the import limit".to_owned(),
        });
    }
    let bytes = store.get(hash)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(crate::error::CoreError::InvalidRequest {
            detail: "held content exceeds the import limit".to_owned(),
        });
    }
    Ok(bytes)
}

pub(crate) fn clear_stale_room_exports(staging: &std::path::Path) {
    let export_dir = staging.parent().unwrap_or(staging).join("room-exports");
    let active = room_export_files()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let warn = |error: std::io::Error| {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(kind = ?error.kind(), "could not clean up a room export");
        }
    };
    let entries = match std::fs::read_dir(export_dir) {
        Ok(entries) => entries,
        Err(error) => return warn(error),
    };
    for entry in entries {
        let result = entry.and_then(|entry| {
            let path = entry.path();
            if !active.contains(&path) {
                std::fs::remove_file(path)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            warn(error);
        }
    }
}

/// The work of an off-thread job: it gets its own handle to the core and
/// answers bytes.
pub type OffThreadWork = Box<dyn FnOnce(&Handle) -> Vec<u8> + Send + 'static>;

pub(crate) const MAX_SCREEN_JOBS: usize = 8;

/// The vault lifecycle doors a screen may call: `vault.proto` and `phone.proto`
/// request kinds, and nothing else.
#[derive(Clone, Debug)]
pub enum VaultRequest {
    Phrase(wire::PhraseRequest),
    Found(wire::FoundRequest),
    Drain(wire::DrainRequest),
    CheckBackup(wire::CheckBackupRequest),
    PairPhone(wire::PairRequest),
    Restore(wire::RestoreRequest),
    RefreshDestination(wire::RefreshDestinationRequest),
    ForgetDestination(wire::ForgetDestinationRequest),
    UndoHeld(wire::UndoHeldRequest),
    Pins(wire::PinsRequest),
    FetchOriginal(wire::FetchOriginalRequest),
    Releasable(wire::ReleasableRequest),
    /// Which gateways hold one original whole, read from the device state (#1209, R4): the
    /// delete warning asks it. Nothing is dialled, so it is a quick door.
    HeldWhole(wire::HeldWholeRequest),
    Released(wire::ReleasedRequest),
    LibraryRefs(wire::LibraryRefsRequest),
    RollRefs(wire::RollRefsRequest),
    LibraryAssets(wire::LibraryAssetsRequest),
    Export(wire::VaultExportRequest),
}

impl VaultRequest {
    /// The wire request this is.
    #[must_use]
    pub fn into_request(self) -> wire::Request {
        use wire::request::Kind as K;
        let kind = match self {
            Self::Phrase(r) => K::Phrase(r),
            Self::Found(r) => K::Found(r),
            Self::Drain(r) => K::Drain(r),
            Self::CheckBackup(r) => K::CheckBackup(r),
            Self::PairPhone(r) => K::PairPhone(r),
            Self::Restore(r) => K::Restore(r),
            Self::RefreshDestination(r) => K::RefreshDestination(r),
            Self::ForgetDestination(r) => K::ForgetDestination(r),
            Self::UndoHeld(r) => K::UndoHeld(r),
            Self::Pins(r) => K::Pins(r),
            Self::FetchOriginal(r) => K::FetchOriginal(r),
            Self::Releasable(r) => K::Releasable(r),
            Self::HeldWhole(r) => K::HeldWhole(r),
            Self::Released(r) => K::Released(r),
            Self::LibraryRefs(r) => K::LibraryRefs(r),
            Self::RollRefs(r) => K::RollRefs(r),
            Self::LibraryAssets(r) => K::LibraryAssets(r),
            Self::Export(r) => K::VaultExport(r),
        };
        wire::Request { kind: Some(kind) }
    }
}

/// What a screen runtime may ask of the core.
pub trait ScreenCtx {
    /// The mounted foreground vault's injected UTC clock, in milliseconds.
    /// A host without a mounted vault clock reports absence rather than inventing an instant.
    fn now_ms(&self) -> Option<i64> {
        None
    }

    /// Offer notices to Core's one notification scheduler.
    ///
    /// # Errors
    /// Refuses when this Core has no notification service.
    fn notify_offer(&self, producer: &str, offer: crate::notify::Offer) -> Result<()> {
        let _ = (producer, offer);
        Err(crate::error::CoreError::Unsupported {
            type_url: "centraid.core.v1.NotifyRequest".to_owned(),
        })
    }

    /// Ask for notification permission through Core's one scheduler.
    ///
    /// # Errors
    /// Refuses when this Core has no notification service.
    fn notify_ask_permission(&self) -> Result<()> {
        Err(crate::error::CoreError::Unsupported {
            type_url: "centraid.core.v1.NotifyRequest".to_owned(),
        })
    }

    /// The latest OS facts accepted by Core's scheduler, if the shell has answered yet.
    fn notify_facts(&self) -> Option<wire::NotificationsScheduled> {
        None
    }

    /// Cancel a Rust-owned whole-vault export when its screen is destroyed,
    /// including forced foreground replacement where no `Left` event is sent.
    fn cancel_vault_export(&self, _job_id: &str) {}

    /// The one read.
    ///
    /// # Errors
    /// Whatever [`Handle::load`] refuses with.
    fn load(&self, request: &wire::LoadRequest) -> Result<wire::LoadResponse>;

    /// The one write.
    ///
    /// # Errors
    /// Whatever [`Handle::act`] refuses with.
    fn act(&self, request: &wire::ActRequest) -> Result<wire::ActResponse>;

    /// One registered command by name, for the shell's own verbs that no app's
    /// manifest declares (`vault.export_all`): the write path `act` takes, without
    /// the manifest. An app's write is [`Self::act`]. A host without the door
    /// refuses.
    ///
    /// # Errors
    /// Whatever [`HandleState::command`] refuses with.
    fn command(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
    ) -> Result<centraid_vault::commands::CommandOutcome> {
        let _ = (name, input, invoke_key);
        Err(crate::error::CoreError::Unavailable {
            reason: "this door runs no shell commands".to_owned(),
        })
    }

    fn stage_room_file(&self, bytes: &[u8]) -> Result<String> {
        let _ = bytes;
        Err(crate::error::CoreError::Unavailable {
            reason: "this door cannot stage a room export".to_owned(),
        })
    }

    fn stage_room_archive(&self) -> Result<String> {
        Err(crate::error::CoreError::Unavailable {
            reason: "this door cannot stage a room archive".to_owned(),
        })
    }

    fn held_bytes(&self, hash: &str, max_bytes: u64) -> Result<Vec<u8>> {
        let _ = (hash, max_bytes);
        Err(crate::error::CoreError::Unavailable {
            reason: "held content is unavailable".to_owned(),
        })
    }

    fn remove_room_file(&self, path: &str) {
        let _ = path;
    }

    /// The keep list and the census of originals on this phone
    /// (`originals.proto`): a fact about this phone's disk, so it has no
    /// catalogue query. A host that does not carry the door refuses.
    ///
    /// # Errors
    /// Whatever [`Handle::call`] refuses with.
    fn originals(&self, _request: &wire::OriginalsRequest) -> Result<wire::OriginalsResponse> {
        Err(crate::error::CoreError::Unsupported {
            type_url: "originals".to_owned(),
        })
    }

    /// Where each content item's bytes are on this phone, one answer per ref in
    /// order (`content.proto`): the path a hand-off to the platform opens.
    ///
    /// # Errors
    /// Whatever [`Handle::call`] refuses with.
    fn content_urls(&self, _request: &wire::ContentUrlRequest) -> Result<wire::ContentUrls> {
        Err(crate::error::CoreError::Unsupported {
            type_url: "content_urls".to_owned(),
        })
    }

    /// A vault lifecycle door that is neither a read nor a write of an app's
    /// rows, and is quick: the 24 words (`phrase`), founding a vault. The type
    /// limits what a screen can send to `vault.proto` and `phone.proto`; there
    /// is no way through it to a write, which is `act`.
    ///
    /// # Errors
    /// Whatever the door refuses with.
    /// Whether this core holds the vault's keys.
    ///
    /// # Errors
    /// Refuses with no vault open.
    fn keyed(&self) -> Result<bool> {
        Err(crate::error::CoreError::Unavailable {
            reason: "this door holds no keys".to_owned(),
        })
    }

    fn vault(&self, request: VaultRequest) -> Result<wire::Response> {
        let _ = request;
        Err(crate::error::CoreError::Unavailable {
            reason: "this door carries no vault doors".to_owned(),
        })
    }

    /// One BOUNDED assistant call (status, start, suggest, cancel, clear, confirm, dismiss,
    /// documents), made inline. A load or a send blocks for seconds and runs from a job
    /// ([`ScreenCtx::off_thread`]) instead. A door with no assistant says so.
    ///
    /// # Errors
    /// Whatever the call refuses with.
    fn assist(&self, request: &wire::AssistRequest) -> Result<wire::AssistResponse> {
        let _ = request;
        Err(crate::error::CoreError::Unsupported {
            type_url: "assist".to_owned(),
        })
    }

    /// Run `work` on its own thread with a handle to this core, and when it is
    /// done tell the runtime ([`ScreenHost::job_done`], from `next_event`).
    /// `job` is the runtime's own number for it. For a door that waits on a
    /// gateway (a pass, a pairing, a restore): the runtime's lock is never held
    /// across the wait.
    ///
    /// # Errors
    /// Refuses immediately if the core cannot start another worker.
    fn off_thread(&self, _job: u64, _work: OffThreadWork) -> Result<()> {
        Err(CoreError::Unsupported {
            type_url: "screen jobs".to_owned(),
        })
    }

    /// The shelf, when this core is the door to a directory of vaults
    /// ([`crate::vaults`]): which vaults the phone holds, and a way to run a
    /// door on one that is not in front.
    fn vaults(&self) -> Option<std::sync::Arc<dyn crate::vaults::Vaults>> {
        None
    }

    /// Push a finished update to the shell's event stream.
    fn push(&self, update: wire::ScreenUpdate);

    /// Run [`ScreenHost::wake`] after `after`, on the core's tokio runtime.
    fn wake_after(&self, after: Duration);
}

/// A screen runtime, as the core sees it.
pub trait ScreenHost: Send + Sync {
    /// Answer one request from the shell.
    ///
    /// # Errors
    /// A refusal the shell should see as a typed error.
    fn call(
        &self,
        ctx: &dyn ScreenCtx,
        request: &wire::ScreenRequest,
    ) -> Result<wire::ScreenResponse>;

    /// These tables changed: re-render the screens that read them.
    fn changed(&self, ctx: &dyn ScreenCtx, tables: &[String]);

    /// A [`ScreenCtx::wake_after`] elapsed: fire the timers that are due.
    fn wake(&self, ctx: &dyn ScreenCtx);

    /// A [`ScreenCtx::off_thread`] job finished with `bytes`.
    fn job_done(&self, ctx: &dyn ScreenCtx, job: u64, bytes: Vec<u8>);

    /// The assistant's running turn said something: tell the screens that listen.
    fn assist(&self, ctx: &dyn ScreenCtx, event: &wire::AssistEvent) {
        let _ = (ctx, event);
    }
}

impl ScreenCtx for HandleState {
    fn now_ms(&self) -> Option<i64> {
        if let Some(front) = self.foreground_if_shelved() {
            return front.now_ms();
        }
        self.with_vault(|vault| Ok(vault.clock().now_ms())).ok()
    }

    fn notify_offer(&self, producer: &str, offer: crate::notify::Offer) -> Result<()> {
        if let Some(front) = self.foreground_if_shelved() {
            return front.notify_offer(producer, offer);
        }
        self.screen_notify_offer(producer, offer)
    }

    fn notify_ask_permission(&self) -> Result<()> {
        if let Some(front) = self.foreground_if_shelved() {
            return front.notify_ask_permission();
        }
        self.screen_notify_ask()
    }

    fn notify_facts(&self) -> Option<wire::NotificationsScheduled> {
        if let Some(front) = self.foreground_if_shelved() {
            return front.notify_facts();
        }
        self.screen_notify_facts()
    }

    fn cancel_vault_export(&self, job_id: &str) {
        HandleState::cancel_vault_export(self, job_id);
    }

    fn load(&self, request: &wire::LoadRequest) -> Result<wire::LoadResponse> {
        HandleState::load(self, request)
    }

    fn act(&self, request: &wire::ActRequest) -> Result<wire::ActResponse> {
        HandleState::act(self, request)
    }

    fn command(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
    ) -> Result<centraid_vault::commands::CommandOutcome> {
        HandleState::command(self, name, input, invoke_key)
    }

    fn stage_room_file(&self, bytes: &[u8]) -> Result<String> {
        self.with_vault(|vault| {
            let _budget_guard = room_export_budget_lock();
            let staging = vault
                .blobs()
                .and_then(centraid_vault::bytes::BlobStore::staging_dir)
                .ok_or_else(|| crate::error::CoreError::Unavailable {
                    reason: "this vault has no file staging area".to_owned(),
                })?;
            let export_dir = staging
                .parent()
                .unwrap_or(staging.as_path())
                .join("room-exports");
            if room_export_over_budget(
                &staging,
                &export_dir,
                u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                self.plane().export_budget(),
            ) {
                return Err(crate::error::CoreError::Unavailable {
                    reason: "the vault staging area is full".to_owned(),
                });
            }
            std::fs::create_dir_all(&export_dir).map_err(|error| {
                crate::error::CoreError::InvalidRequest {
                    detail: format!("could not prepare export staging: {error}"),
                }
            })?;
            let id = ROOM_EXPORT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = export_dir.join(format!("room-export-{}-{id}.tmp", std::process::id()));
            room_export_files()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(path.clone());
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| {
                    room_export_files()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .remove(&path);
                    crate::error::CoreError::InvalidRequest {
                        detail: format!("could not stage export: {error}"),
                    }
                })?;
            use std::io::Write as _;
            if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                let _ = std::fs::remove_file(&path);
                room_export_files()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&path);
                return Err(crate::error::CoreError::InvalidRequest {
                    detail: format!("could not stage export: {error}"),
                });
            }
            Ok(path.to_string_lossy().into_owned())
        })
    }

    fn stage_room_archive(&self) -> Result<String> {
        self.with_vault(|vault| {
            let _budget_guard = room_export_budget_lock();
            let staging = vault
                .blobs()
                .and_then(centraid_vault::bytes::BlobStore::staging_dir)
                .ok_or_else(|| crate::error::CoreError::Unavailable {
                    reason: "this vault has no file staging area".to_owned(),
                })?;
            let source = staging.join("export.zip");
            let source_size = std::fs::metadata(&source)
                .map_err(|_| crate::error::CoreError::Unavailable {
                    reason: "the prepared archive is unavailable".to_owned(),
                })?
                .len();
            let export_dir = staging
                .parent()
                .unwrap_or(staging.as_path())
                .join("room-exports");
            // The ordinary archive is already counted in `used`; this extra reservation accounts
            // for its private copy until the ordinary staging file is removed below.
            if room_export_over_budget(
                &staging,
                &export_dir,
                source_size,
                self.plane().export_budget(),
            ) {
                return Err(crate::error::CoreError::Unavailable {
                    reason: "the vault staging area is full".to_owned(),
                });
            }
            std::fs::create_dir_all(&export_dir).map_err(|error| {
                crate::error::CoreError::InvalidRequest {
                    detail: format!("could not prepare export staging: {error}"),
                }
            })?;
            let id = ROOM_EXPORT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let target = export_dir.join(format!("room-export-{}-{id}.tmp", std::process::id()));
            room_export_files()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(target.clone());
            let result = (|| {
                let mut input = std::fs::File::open(&source).map_err(|error| {
                    crate::error::CoreError::InvalidRequest {
                        detail: format!("could not read prepared archive: {error}"),
                    }
                })?;
                let mut output = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .map_err(|error| crate::error::CoreError::InvalidRequest {
                        detail: format!("could not stage archive: {error}"),
                    })?;
                std::io::copy(&mut input, &mut output).map_err(|error| {
                    crate::error::CoreError::InvalidRequest {
                        detail: format!("could not stage archive: {error}"),
                    }
                })?;
                output
                    .sync_all()
                    .map_err(|error| crate::error::CoreError::InvalidRequest {
                        detail: format!("could not stage archive: {error}"),
                    })?;
                std::fs::remove_file(&source).map_err(|error| {
                    crate::error::CoreError::InvalidRequest {
                        detail: format!("could not finish staging archive: {error}"),
                    }
                })?;
                Ok(target.to_string_lossy().into_owned())
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(&target);
                room_export_files()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&target);
            }
            result
        })
    }

    fn held_bytes(&self, hash: &str, max_bytes: u64) -> Result<Vec<u8>> {
        let bytes = self
            .bytes()
            .ok_or_else(|| crate::error::CoreError::Unavailable {
                reason: "held content is unavailable".to_owned(),
            })?;
        read_held_bounded(&bytes, hash, max_bytes)
    }

    fn remove_room_file(&self, path: &str) {
        let candidate = std::path::Path::new(path);
        let _ = self.with_vault(|vault| {
            let _budget_guard = room_export_budget_lock();
            let Some(staging) = vault
                .blobs()
                .and_then(centraid_vault::bytes::BlobStore::staging_dir)
            else {
                return Ok(());
            };
            let export_dir = staging
                .parent()
                .unwrap_or(staging.as_path())
                .join("room-exports");
            let file_name = candidate.file_name().and_then(std::ffi::OsStr::to_str);
            let generated_file = candidate.parent() == Some(export_dir.as_path())
                && file_name
                    .is_some_and(|name| name.starts_with("room-export-") && name.ends_with(".tmp"));
            let streamed_archive =
                candidate.parent() == Some(staging.as_path()) && file_name == Some("export.zip");
            let valid = generated_file || streamed_archive;
            if valid {
                let _ = std::fs::remove_file(candidate);
                room_export_files()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(candidate);
            }
            Ok(())
        });
    }

    fn originals(&self, request: &wire::OriginalsRequest) -> Result<wire::OriginalsResponse> {
        match HandleState::call(
            self,
            &wire::Request {
                kind: Some(wire::request::Kind::Originals(request.clone())),
            },
        )?
        .kind
        {
            Some(wire::response::Kind::Originals(answer)) => Ok(answer),
            _ => Err(crate::error::CoreError::Unsupported {
                type_url: "originals".to_owned(),
            }),
        }
    }

    fn content_urls(&self, request: &wire::ContentUrlRequest) -> Result<wire::ContentUrls> {
        match HandleState::call(
            self,
            &wire::Request {
                kind: Some(wire::request::Kind::ContentUrls(request.clone())),
            },
        )?
        .kind
        {
            Some(wire::response::Kind::ContentUrls(answer)) => Ok(answer),
            _ => Err(crate::error::CoreError::Unsupported {
                type_url: "content_urls".to_owned(),
            }),
        }
    }

    fn keyed(&self) -> Result<bool> {
        HandleState::keyed(self)
    }

    fn vault(&self, request: VaultRequest) -> Result<wire::Response> {
        HandleState::call(self, &request.into_request())
    }

    fn vaults(&self) -> Option<std::sync::Arc<dyn crate::vaults::Vaults>> {
        HandleState::vaults(self).cloned()
    }

    fn assist(&self, request: &wire::AssistRequest) -> Result<wire::AssistResponse> {
        match HandleState::call(
            self,
            &wire::Request {
                kind: Some(wire::request::Kind::Assist(request.clone())),
            },
        )?
        .kind
        {
            Some(wire::response::Kind::Assist(answer)) => Ok(answer),
            _ => Err(crate::error::CoreError::Unsupported {
                type_url: "assist".to_owned(),
            }),
        }
    }

    fn off_thread(&self, job: u64, work: OffThreadWork) -> Result<()> {
        // THE JOB GETS THE FRONT: a call on it goes to the vault in front when
        // the call is MADE, except the words and a restore, which are the
        // front's own. A job that must finish on the vault it began on binds its
        // core when it is asked (`Ctx::vault_async`, `ScreenCtx::vaults`).
        let handle = Handle::of(self).ok_or(CoreError::Closed)?;
        let slot = self
            .screen_jobs
            .clone()
            .try_acquire_owned()
            .map_err(|err| match err {
                tokio::sync::TryAcquireError::Closed => CoreError::Closed,
                tokio::sync::TryAcquireError::NoPermits => CoreError::InvalidRequest {
                    detail: "too many screen jobs in progress".to_owned(),
                },
            })?;
        let events = self.events();
        std::thread::Builder::new()
            .spawn(move || {
                if handle.is_closed() {
                    return;
                }
                // A job that panics still answers, with nothing: the screen waiting on it reads that as
                // a failure instead of spinning for good.
                let bytes =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&handle)))
                        .unwrap_or_default();
                drop(handle);
                events.publish_when_ready(
                    wire::Event {
                        kind: Some(wire::event::Kind::JobDone(wire::ScreenJobDone {
                            job,
                            bytes,
                        })),
                    },
                    move || drop(slot),
                );
            })
            .map_err(|error| CoreError::Invariant {
                context: format!("cannot start a screen job: {error}"),
            })?;
        Ok(())
    }

    fn push(&self, update: wire::ScreenUpdate) {
        self.events().respond(wire::Event {
            kind: Some(wire::event::Kind::Screen(Box::new(update))),
        });
    }

    fn wake_after(&self, after: Duration) {
        let Ok(runtime) = self.runtime_handle() else {
            return;
        };
        let events = self.events();
        runtime.spawn(async move {
            tokio::time::sleep(after).await;
            events.wake();
        });
    }
}

impl crate::rooms::RoomCtx for HandleState {
    fn member_widgets(
        &self,
        request: &wire::MemberWidgetRequest,
    ) -> Result<wire::MemberWidgetResult> {
        self.member_widget_request(request)
    }

    fn now_ms(&self) -> i64 {
        self.room_now_ms()
    }

    fn hour_cycle_12(&self) -> bool {
        HandleState::hour_cycle_12(self)
    }

    fn notify_facts(&self) -> Option<wire::NotificationsScheduled> {
        ScreenCtx::notify_facts(self)
    }

    fn notify_ask_permission(&self) {
        if let Err(error) = ScreenCtx::notify_ask_permission(self) {
            tracing::warn!(%error, "notification permission request could not reach Core scheduler");
        }
    }

    fn command(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
    ) -> Result<centraid_vault::commands::CommandOutcome> {
        if name == "locker.export" {
            if let Some(front) = self.foreground_if_shelved() {
                return crate::rooms::RoomCtx::command(&*front, name, input, invoke_key);
            }
            if !self.locker_session_live(true) {
                return Err(crate::error::CoreError::Refused {
                    sentence: crate::words::locker_locked().to_owned(),
                });
            }
            let (key, expected_key_id) = {
                let session = self
                    .locker_session
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(active) = session.as_ref() else {
                    return Err(crate::error::CoreError::Refused {
                        sentence: crate::words::locker_locked().to_owned(),
                    });
                };
                (active.key.clone(), active.key_id.clone())
            };
            let mut outcome = HandleState::command(self, name, input, invoke_key)?;
            if let Some(items) = outcome
                .output
                .get_mut("items")
                .and_then(serde_json::Value::as_array_mut)
            {
                for item in items {
                    if let Some(fields) = item
                        .get_mut("fields")
                        .and_then(serde_json::Value::as_array_mut)
                    {
                        for field in fields {
                            let sealed = field
                                .get("sealed")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            let key_id = field
                                .get("key_id")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            let field_id = field
                                .get("field_id")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            if let (Some(ct), Some(kid), Some(fid)) = (sealed, key_id, field_id) {
                                if kid != expected_key_id {
                                    return Err(crate::error::CoreError::InvalidRequest {
                                        detail: "a Locker field belongs to a different key"
                                            .to_owned(),
                                    });
                                }
                                let plaintext =
                                    centraid_vault::custody::locker_key::decrypt_under_locker_key(
                                        key.as_bytes(),
                                        &kid,
                                        &fid,
                                        &ct,
                                    )
                                    .map_err(|error| {
                                        crate::error::CoreError::InvalidRequest {
                                            detail: error.to_string(),
                                        }
                                    })?;
                                if let Some(obj) = field.as_object_mut() {
                                    obj.remove("sealed");
                                    obj.remove("key_id");
                                    obj.insert(
                                        "value".to_owned(),
                                        serde_json::Value::String(plaintext),
                                    );
                                }
                            }
                        }
                    }
                    if let Some(passkeys) = item
                        .get_mut("passkeys")
                        .and_then(serde_json::Value::as_array_mut)
                    {
                        for passkey in passkeys {
                            let sealed = passkey
                                .get("private_key")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            let key_id = passkey
                                .get("key_id")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            let passkey_id = passkey
                                .get("passkey_id")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            if let (Some(ct), Some(kid), Some(pid)) = (sealed, key_id, passkey_id) {
                                if kid != expected_key_id {
                                    return Err(crate::error::CoreError::InvalidRequest {
                                        detail: "a Locker passkey belongs to a different key"
                                            .to_owned(),
                                    });
                                }
                                let plaintext =
                                    centraid_vault::custody::locker_key::decrypt_under_locker_key(
                                        key.as_bytes(),
                                        &kid,
                                        &pid,
                                        &ct,
                                    )
                                    .map_err(|error| {
                                        crate::error::CoreError::InvalidRequest {
                                            detail: error.to_string(),
                                        }
                                    })?;
                                if let Some(obj) = passkey.as_object_mut() {
                                    obj.remove("key_id");
                                    obj.insert(
                                        "private_key".to_owned(),
                                        serde_json::Value::String(plaintext),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            if let Some(passphrase) = input.get("passphrase").and_then(serde_json::Value::as_str) {
                let inner = serde_json::json!({
                    "schema": centraid_vault::custody::locker_key::LOCKER_EXPORT_SCHEMA,
                    "version": centraid_vault::custody::locker_key::LOCKER_EXPORT_VERSION,
                    "exported_at": outcome.output.get("exported_at").cloned().unwrap_or(serde_json::Value::Null),
                    "item_count": outcome.output.get("item_count").cloned().unwrap_or(serde_json::Value::Null),
                    "items": outcome.output.get("items").cloned().unwrap_or_else(|| serde_json::Value::Array(Vec::new())),
                });
                let mut bytes = serde_json::to_vec(&inner).map_err(|error| {
                    crate::error::CoreError::InvalidRequest {
                        detail: error.to_string(),
                    }
                })?;
                let sealed =
                    centraid_vault::custody::locker_key::seal_locker_export(passphrase, &bytes)
                        .map_err(|error| crate::error::CoreError::InvalidRequest {
                            detail: error.to_string(),
                        });
                zeroize::Zeroize::zeroize(&mut bytes);
                outcome.output = sealed?;
            }
            return Ok(outcome);
        }
        HandleState::command(self, name, input, invoke_key)
    }

    fn autosave_command(
        &self,
        name: &str,
        input: &serde_json::Value,
        invoke_key: &str,
    ) -> Result<centraid_vault::commands::CommandOutcome> {
        HandleState::command_as(self, name, input, invoke_key, true)
    }

    fn stage_room_file(&self, bytes: &[u8]) -> Result<String> {
        if let Some(front) = self.foreground_if_shelved() {
            return ScreenCtx::stage_room_file(&*front, bytes);
        }
        ScreenCtx::stage_room_file(self, bytes)
    }

    fn stage_room_archive(&self) -> Result<String> {
        if let Some(front) = self.foreground_if_shelved() {
            return ScreenCtx::stage_room_archive(&*front);
        }
        ScreenCtx::stage_room_archive(self)
    }

    fn held_bytes(&self, hash: &str, max_bytes: u64) -> Result<Vec<u8>> {
        if let Some(front) = self.foreground_if_shelved() {
            return ScreenCtx::held_bytes(&*front, hash, max_bytes);
        }
        ScreenCtx::held_bytes(self, hash, max_bytes)
    }

    fn remove_room_file(&self, path: &str) {
        if let Some(vaults) = HandleState::vaults(self).cloned() {
            // A save sheet may finish after the foreground changes. Ask each
            // awake child to apply its own staging-root and generated-name
            // checks; only the child that created this path can remove it.
            for front in vaults.awake() {
                ScreenCtx::remove_room_file(&*front, path);
            }
            return;
        }
        ScreenCtx::remove_room_file(self, path)
    }

    fn call(&self, request: &wire::Request) -> Result<wire::Response> {
        HandleState::call(self, request)
    }

    fn device(&self) -> Result<std::sync::Arc<crate::device::Checked<crate::device::DirStore>>> {
        if let Some(front) = self.foreground_if_shelved() {
            return HandleState::device(&front);
        }
        HandleState::device(self)
    }

    fn device_core_write(&self, key: &str, value: Option<&str>) -> Result<()> {
        if let Some(front) = self.foreground_if_shelved() {
            return front.device_core_write(key, value);
        }
        HandleState::device_core_write(self, key, value)
    }

    fn set_creation_place(
        &self,
        owner: &str,
        id: &str,
        place: Option<centraid_vault::creation_place::CreationPlace>,
    ) -> Result<bool> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::set_creation_place(&*front, owner, id, place);
        }
        if owner.is_empty() || self.device_vault_id() != owner {
            return Ok(false);
        }
        let result = self.with_vault(|vault| Ok(vault.set_creation_place(id, place)?))?;
        crate::events::ChangeFeed::new(self.events()).committed(&result.tables);
        Ok(result.value)
    }

    fn vault_id(&self) -> String {
        self.foreground_if_shelved()
            .map_or_else(|| self.device_vault_id(), |front| front.device_vault_id())
    }

    fn founded(&self) -> bool {
        self.foreground_if_shelved().is_some() || (self.vaults().is_none() && self.path().exists())
    }

    fn opening(&self) -> bool {
        self.vaults()
            .is_some_and(|vaults| !vaults.holdings().loaded)
    }

    fn reader(&self) -> Result<centraid_domain::read::Reader> {
        let reader = if let Some(front) = self.foreground_if_shelved() {
            centraid_domain::read::Reader::open(front.path())
        } else {
            centraid_domain::read::Reader::open(self.path())
        };
        reader.map_err(|error| crate::error::CoreError::InvalidRequest {
            detail: error.to_string(),
        })
    }

    fn search(
        &self,
        request: &centraid_search::EachRequest,
    ) -> Result<Vec<centraid_search::Target>> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search(&*front, request);
        }
        use centraid_search::{Principal, Search as _};
        self.with_vault(|vault| {
            let result = vault
                .read(|connection| {
                    let result = (|| {
                        let door = centraid_search::SqliteDoor::open(connection, vault.words())
                            .map_err(|error| error.to_string())?;
                        match door.query_each(&Principal::Owner, request) {
                            Ok(rows) => Ok(rows),
                            Err(centraid_search::SearchError::NoSearchableWords { .. }) => {
                                Ok(Vec::new())
                            }
                            Err(error) => Err(error.to_string()),
                        }
                    })();
                    Ok(result)
                })
                .map_err(|_| crate::error::CoreError::InvalidRequest {
                    detail: "vault search failed".to_owned(),
                })?;
            result.map_err(|_| crate::error::CoreError::InvalidRequest {
                detail: "vault search failed".to_owned(),
            })
        })
    }

    fn search_invalidate(&self) {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search_invalidate(&*front);
        }
        self.search_runner.invalidate();
    }

    fn search_cancel(&self, channel: u64) {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search_cancel(&*front, channel);
        }
        self.search_runner.cancel(channel);
    }

    fn search_latest(
        &self,
        job: &centraid_search::runner::Job,
    ) -> Option<centraid_search::runner::Status> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search_latest(&*front, job);
        }
        let changes = crate::events::ChangeFeed::new(self.events());
        Some(self.search_runner.submit(self.path(), job, move |channel| {
            changes.tables_changed(&[format!("search_complete:{channel}")]);
        }))
    }

    fn search_ready(&self, channel: u64) -> bool {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search_ready(&*front, channel);
        }
        self.search_runner.is_ready(channel)
    }

    fn search_ready_channel(&self) -> Option<u64> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search_ready_channel(&*front);
        }
        self.search_runner.ready_channel()
    }

    fn search_page(
        &self,
        request: &centraid_search::SearchRequest,
    ) -> Result<centraid_search::Answer> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search_page(&*front, request);
        }
        use centraid_search::{Principal, Search as _};
        self.with_vault(|vault| {
            let result = vault
                .read(|connection| {
                    let result = (|| {
                        let door = centraid_search::SqliteDoor::open(connection, vault.words())
                            .map_err(|error| error.to_string())?;
                        match door.query(&Principal::Owner, request) {
                            Ok(answer) => Ok(answer),
                            Err(centraid_search::SearchError::NoSearchableWords { .. }) => {
                                Ok(centraid_search::Answer::Data {
                                    page: centraid_search::Page {
                                        rows: Vec::new(),
                                        next: None,
                                    },
                                    window: request.page.limit,
                                })
                            }
                            Err(error) => Err(error.to_string()),
                        }
                    })();
                    Ok(result)
                })
                .map_err(|_| crate::error::CoreError::InvalidRequest {
                    detail: "vault search failed".to_owned(),
                })?;
            result.map_err(|_| crate::error::CoreError::InvalidRequest {
                detail: "vault search failed".to_owned(),
            })
        })
    }

    fn search_correction(
        &self,
        kinds: &[String],
        query: &str,
        thin: bool,
    ) -> Result<Option<String>> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::search_correction(&*front, kinds, query, thin);
        }
        use centraid_search::{Principal, Search as _};
        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
        self.with_vault(|vault| {
            let result = vault
                .read(|connection| {
                    let result = (|| {
                        let door = centraid_search::SqliteDoor::open(connection, vault.words())
                            .map_err(|error| error.to_string())?;
                        let answer = if thin {
                            door.correct_thin(&Principal::Owner, &kinds, query)
                        } else {
                            door.correct(&Principal::Owner, &kinds, query)
                        };
                        match answer {
                            Ok(answer) => Ok(answer),
                            Err(centraid_search::SearchError::NoSearchableWords { .. }) => Ok(None),
                            Err(error) => Err(error.to_string()),
                        }
                    })();
                    Ok(result)
                })
                .map_err(|_| crate::error::CoreError::InvalidRequest {
                    detail: "vault search failed".to_owned(),
                })?;
            result.map_err(|_| crate::error::CoreError::InvalidRequest {
                detail: "vault search failed".to_owned(),
            })
        })
    }

    fn alerting(&self, ids: &[String]) -> Result<Vec<String>> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::alerting(&*front, ids);
        }
        self.with_vault(|vault| {
            Ok(vault.read(|connection| centraid_vault::alerts::alerting(connection, ids))?)
        })
    }

    fn place_turn(&self, task_id: &str) -> Result<centraid_vault::alerts::places::Turn> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::place_turn(&*front, task_id);
        }
        let most = self.screen_place_cap();
        self.with_vault(|vault| {
            Ok(vault.read(|connection| {
                centraid_vault::alerts::places::turn(connection, task_id, most)
            })?)
        })
    }

    fn locker_shared_password_items(&self) -> Result<Vec<String>> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_shared_password_items(&*front);
        }
        if !self.locker_session_live(false) {
            return Err(crate::error::CoreError::Refused {
                sentence: crate::words::locker_locked().to_owned(),
            });
        }
        use std::sync::atomic::Ordering;
        let epoch = self.locker_epoch.load(Ordering::SeqCst);
        let cells = {
            let vault = self
                .vault
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            vault
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "there is no vault to open Locker".to_owned(),
                })?
                .locker_password_fields()
                .map_err(|error| crate::error::CoreError::InvalidRequest {
                    detail: error.to_string(),
                })?
        };
        if let Some(cached) = self
            .locker_shared_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .filter(|cached| cached.epoch == epoch && cached.cells == cells)
        {
            return Ok(cached.shared.clone());
        }
        let mut opened: Vec<(zeroize::Zeroizing<String>, String)> = Vec::new();
        for (id, field_id, _) in &cells {
            self.locker_password_opens.fetch_add(1, Ordering::Relaxed);
            if let Ok(password) = self.locker_open_live_field(id, field_id, false, |vault| {
                vault.locker_sealed_field_cell(id, field_id)
            }) {
                opened.push((password, id.clone()));
            }
        }
        opened.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let mut shared = Vec::new();
        let mut start = 0;
        while start < opened.len() {
            let mut end = start + 1;
            while end < opened.len() && opened[end].0.as_str() == opened[start].0.as_str() {
                end += 1;
            }
            if end - start > 1 {
                shared.extend(opened[start..end].iter().map(|(_, id)| id.clone()));
            }
            start = end;
        }
        drop(opened);
        if self.locker_epoch.load(Ordering::SeqCst) == epoch {
            *self
                .locker_shared_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(SharedPasswordCache {
                epoch,
                cells,
                shared: shared.clone(),
            });
        }
        Ok(shared)
    }

    fn locker_unlocked(&self) -> bool {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_unlocked(&*front);
        }
        self.locker_session_live(false)
    }

    fn locker_epoch(&self) -> u64 {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_epoch(&*front);
        }
        self.locker_epoch.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn locker_activity(&self) {
        if let Some(front) = self.foreground_if_shelved() {
            crate::rooms::RoomCtx::locker_activity(&*front);
            return;
        }
        self.locker_session_live(true);
    }

    fn locker_locks_in_ms(&self) -> u64 {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_locks_in_ms(&*front);
        }
        let now = crate::rooms::RoomCtx::now_ms(self);
        self.locker_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map_or(0, |open| {
                let left = open
                    .touched_ms
                    .saturating_add(crate::handle::LOCKER_IDLE_MS)
                    .saturating_sub(now);
                u64::try_from(left).unwrap_or(0)
            })
    }

    fn locker_cancel_check(&self) {
        if let Some(front) = self.foreground_if_shelved() {
            crate::rooms::RoomCtx::locker_cancel_check(&*front);
            return;
        }
        self.locker_epoch.store(
            crate::handle::next_locker_epoch(),
            std::sync::atomic::Ordering::SeqCst,
        );
    }

    fn locker_unlock(&self) -> Result<(u32, Option<String>)> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_unlock(&*front);
        }
        use std::sync::atomic::Ordering;
        let epoch = self.locker_epoch.load(Ordering::SeqCst);
        let keyring =
            self.keys
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "Locker cannot open without this vault's key".to_owned(),
                })?;
        let seed = keyring.locker_seed.as_ref().ok_or_else(|| {
            crate::error::CoreError::InvalidRequest {
                detail: "Locker cannot open without this vault's seed".to_owned(),
            }
        })?;
        let key = centraid_identity::derive::derive_locker_key(seed, keyring.vault.index).map_err(
            |error| crate::error::CoreError::InvalidRequest {
                detail: error.to_string(),
            },
        )?;
        let key_id = {
            let mut vault = self
                .vault
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            vault
                .as_mut()
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "there is no vault to open Locker".to_owned(),
                })?
                .locker_generation()
                .map_err(|error| crate::error::CoreError::InvalidRequest {
                    detail: error.to_string(),
                })?
        };
        let invoke_key = format!(
            "locker-unlock-{}-{}",
            self.locker_command_nonce,
            crate::handle::NEXT_LOCKER_COMMAND_ID.fetch_add(1, Ordering::Relaxed),
        );
        let outcome = HandleState::command(
            self,
            "locker.mark_unlocked",
            &serde_json::json!({}),
            &invoke_key,
        )?;
        if outcome.status != centraid_vault::CommandStatus::Executed {
            return Err(crate::error::CoreError::Refused {
                sentence: outcome
                    .reason
                    .unwrap_or_else(|| crate::words::locker_not_saved().to_owned()),
            });
        }
        let cleared = outcome
            .output
            .get("failed_unlocks")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let at = outcome
            .output
            .get("failed_unlock_at")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let mut session = self
            .locker_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.locker_epoch.load(Ordering::SeqCst) != epoch {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "Locker was locked while the phone check was completing".to_owned(),
            });
        }
        *session = Some(crate::handle::LockerSession {
            key,
            key_id,
            epoch,
            touched_ms: crate::rooms::RoomCtx::now_ms(self),
            import: None,
        });
        Ok((u32::try_from(cleared).unwrap_or(u32::MAX), at))
    }

    fn locker_unlock_failed(&self) -> Result<u32> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_unlock_failed(&*front);
        }
        use std::sync::atomic::Ordering;
        {
            let mut vault = self
                .vault
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(vault) = vault.as_mut() {
                vault.locker_generation().map_err(|error| {
                    crate::error::CoreError::InvalidRequest {
                        detail: error.to_string(),
                    }
                })?;
            }
        }
        let invoke_key = format!(
            "locker-failed-{}-{}",
            self.locker_command_nonce,
            crate::handle::NEXT_LOCKER_COMMAND_ID.fetch_add(1, Ordering::Relaxed),
        );
        let outcome = HandleState::command(
            self,
            "locker.mark_unlock_failed",
            &serde_json::json!({}),
            &invoke_key,
        )?;
        if outcome.status != centraid_vault::CommandStatus::Executed {
            return Err(crate::error::CoreError::Refused {
                sentence: outcome
                    .reason
                    .unwrap_or_else(|| crate::words::locker_not_saved().to_owned()),
            });
        }
        Ok(outcome
            .output
            .get("failed_unlocks")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_default())
    }

    fn locker_failed_unlocks(&self) -> Result<(u32, Option<String>)> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_failed_unlocks(&*front);
        }
        let vault = self
            .vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(vault) = vault.as_ref() else {
            return Ok((0, None));
        };
        vault
            .locker_failed_unlocks()
            .map_err(|error| crate::error::CoreError::InvalidRequest {
                detail: error.to_string(),
            })
    }

    fn locker_lock(&self) -> Result<()> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_lock(&*front);
        }
        use std::sync::atomic::Ordering;
        self.locker_epoch
            .store(crate::handle::next_locker_epoch(), Ordering::SeqCst);
        self.locker_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.drop_shared_password_cache();
        Ok(())
    }

    fn locker_import_read(&self, path: &std::path::Path, name: &str) -> Result<()> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_import_read(&*front, path, name);
        }
        crate::locker_import::read(self, path, name)
    }

    fn locker_import_preview(&self) -> Option<std::sync::Arc<crate::locker_import::ImportPreview>> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_import_preview(&*front);
        }
        crate::locker_import::preview(self)
    }

    fn locker_import_sealed(&self) -> Result<serde_json::Value> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_import_sealed(&*front);
        }
        crate::locker_import::sealed(self)
    }

    fn locker_import_forget(&self) {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_import_forget(&*front);
        }
        crate::locker_import::forget(self);
    }

    fn locker_reveal_field(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> Result<zeroize::Zeroizing<String>> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_reveal_field(&*front, item_id, field_id);
        }
        self.locker_open_live_field(item_id, field_id, true, |vault| {
            vault.locker_sealed_field_cell(item_id, field_id)
        })
    }

    fn locker_otp_code(&self, item_id: &str, field_id: &str) -> Result<crate::rooms::LockerCode> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_otp_code(&*front, item_id, field_id);
        }
        let seed = self.locker_open_live_field(item_id, field_id, false, |vault| {
            vault.locker_otp_field_cell(item_id, field_id)
        })?;
        let code = crate::locker_totp::code_at(&seed, crate::rooms::RoomCtx::now_ms(self))
            .ok_or_else(|| crate::error::CoreError::Refused {
                sentence: crate::locker_totp::SeedRefusal::NotASeed
                    .sentence()
                    .to_owned(),
            })?;
        Ok(crate::rooms::LockerCode {
            code: code.code,
            remaining_seconds: u32::try_from(code.remaining).unwrap_or(30),
        })
    }

    fn locker_reveal_earlier_field(
        &self,
        item_id: &str,
        seq: i64,
        field_id: &str,
    ) -> Result<zeroize::Zeroizing<String>> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_reveal_earlier_field(
                &*front, item_id, seq, field_id,
            );
        }
        if !self.locker_session_live(true) {
            return Err(crate::error::CoreError::Refused {
                sentence: crate::words::locker_locked().to_owned(),
            });
        }
        use std::sync::atomic::Ordering;
        let (key, expected_key_id, epoch) = {
            let session = self
                .locker_session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let session = session
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::Refused {
                    sentence: crate::words::locker_locked().to_owned(),
                })?;
            (session.key.clone(), session.key_id.clone(), session.epoch)
        };
        let invoke_key = format!(
            "locker-used-{}-{}",
            self.locker_command_nonce,
            crate::handle::NEXT_LOCKER_COMMAND_ID.fetch_add(1, Ordering::Relaxed),
        );
        let outcome = HandleState::command(
            self,
            "locker.mark_used",
            &serde_json::json!({ "item_id": item_id }),
            &invoke_key,
        )?;
        if outcome.status != centraid_vault::CommandStatus::Executed {
            return Err(crate::error::CoreError::Refused {
                sentence: outcome
                    .reason
                    .unwrap_or_else(|| crate::words::locker_not_saved().to_owned()),
            });
        }
        let cell = {
            let vault = self
                .vault
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            vault
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "there is no vault to open Locker".to_owned(),
                })?
                .locker_sealed_earlier_cell(item_id, seq, field_id)
                .map_err(|error| crate::error::CoreError::InvalidRequest {
                    detail: error.to_string(),
                })?
        }
        .ok_or_else(|| crate::error::CoreError::InvalidRequest {
            detail: "that earlier sealed field is unavailable".to_owned(),
        })?;
        let ciphertext =
            cell.ciphertext
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "that earlier sealed field has no value".to_owned(),
                })?;
        let key_id = cell
            .key_id
            .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "that earlier sealed field has no key id".to_owned(),
            })?;
        if key_id != expected_key_id {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "that earlier sealed field belongs to a different Locker key".to_owned(),
            });
        }
        let plaintext = centraid_vault::custody::locker_key::decrypt_under_locker_key(
            key.as_bytes(),
            &key_id,
            field_id,
            &ciphertext,
        )
        .map_err(|error| crate::error::CoreError::InvalidRequest {
            detail: error.to_string(),
        })?;
        let plaintext = zeroize::Zeroizing::new(plaintext);
        if self.locker_epoch.load(Ordering::SeqCst) != epoch || !self.locker_unlocked() {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "Locker locked before the earlier value could be shown".to_owned(),
            });
        }
        Ok(plaintext)
    }

    fn painted_pdf(&self, hash: &str) -> Option<String> {
        if let Some(front) = self.foreground_if_shelved() {
            return HandleState::painted_pdf(&front, hash);
        }
        HandleState::painted_pdf(self, hash)
    }

    fn pdf_form(&self, id: &str) -> Result<centraid_vault::pdf::Form> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::pdf_form(&*front, id);
        }
        let args = centraid_domain::read::Args::new().text("id", id);
        let rev = self
            .reader()?
            .run(&centraid_domain::apps::docs::PDF_FORM, &args)
            .map_err(|_| CoreError::Unavailable {
                reason: "The PDF couldn’t be opened.".to_owned(),
            })?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| CoreError::Refused {
                sentence: "Open a live PDF in Docs.".to_owned(),
            })?;
        self.with_vault(|vault| Ok(vault.pdf_form(id, rev)?))
    }

    fn pdf_signature(&self) -> Result<centraid_vault::pdf::SavedSignature> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::pdf_signature(&*front);
        }
        let key = self.pdf_signature_key()?;
        let rev = self
            .reader()?
            .run(
                &centraid_domain::apps::docs::PDF_SIGNATURE,
                &centraid_domain::read::Args::new(),
            )
            .map_err(|_| CoreError::Unavailable {
                reason: "The saved signature couldn’t be opened.".to_owned(),
            })?
            .rows
            .into_iter()
            .next()
            .unwrap_or_default();
        self.with_vault(|vault| {
            let saved = vault.pdf_signature(&key)?;
            if saved.rev != rev {
                return Err(CoreError::Refused {
                    sentence: "The saved signature changed while you were opening it.".to_owned(),
                });
            }
            Ok(saved)
        })
    }

    fn seal_pdf_signature(&self, drawing: &centraid_vault::pdf::Drawing) -> Result<String> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::seal_pdf_signature(&*front, drawing);
        }
        self.pdf_signature_key()?
            .seal(drawing)
            .map_err(|e| CoreError::Refused {
                sentence: e.to_string(),
            })
    }

    fn live_state(&self, id: &str) -> Result<serde_json::Value> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::live_state(&*front, id);
        }
        self.with_vault(|vault| {
            Ok(vault.read(|connection| centraid_vault::history::current_state(connection, id))?)
        })?
        .filter(|state| state.get("locker_item").is_none())
        .ok_or_else(|| crate::error::CoreError::InvalidRequest {
            detail: "that record cannot be read here".to_owned(),
        })
    }

    fn locker_earlier_preview(
        &self,
        item_id: &str,
        seq: i64,
        against: Option<i64>,
    ) -> Result<crate::rooms::LockerEarlierPreview> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_earlier_preview(&*front, item_id, seq, against);
        }
        use centraid_domain::read::Args;
        use serde_json::Value;
        use std::sync::atomic::Ordering;

        let preview_epoch = {
            let session = self
                .locker_session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let session = session
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::Refused {
                    sentence: crate::words::locker_locked().to_owned(),
                })?;
            session.epoch
        };

        let reader = crate::rooms::RoomCtx::reader(self)?;
        let _current_item = reader
            .run(
                &centraid_domain::apps::locker::ITEM_BY_ID,
                &Args::new().text("id", item_id),
            )
            .map_err(|error| crate::error::CoreError::InvalidRequest {
                detail: error.to_string(),
            })?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "that Locker item is unavailable".to_owned(),
            })?;
        let vault_guard = self
            .vault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault =
            vault_guard
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "there is no vault to open Locker".to_owned(),
                })?;
        let (historical, current) = vault
            .read(|connection| {
                Ok((
                    centraid_vault::history::version_state(connection, item_id, seq)?,
                    match against {
                        Some(against) => {
                            centraid_vault::history::version_state(connection, item_id, against)?
                        }
                        None => centraid_vault::history::current_state(connection, item_id)?,
                    },
                ))
            })
            .map_err(|error| crate::error::CoreError::InvalidRequest {
                detail: error.to_string(),
            })?;
        let historical = historical.ok_or_else(|| crate::error::CoreError::InvalidRequest {
            detail: "that earlier Locker version is unavailable".to_owned(),
        })?;
        let current = current.ok_or_else(|| crate::error::CoreError::InvalidRequest {
            detail: "that Locker item is unavailable".to_owned(),
        })?;
        // Do not hold the vault lock while checking the session: lock order is session then vault.
        drop(vault_guard);
        let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
        let title = historical
            .get("entity")
            .and_then(|entity| entity.get("title"))
            .and_then(Value::as_str)
            .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "that earlier Locker version has no title".to_owned(),
            })?;
        let item_type = historical
            .get("locker_item")
            .and_then(|item| item.get("type"))
            .and_then(Value::as_str)
            .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "that earlier Locker version has no item type".to_owned(),
            })?;
        let historical_fields = historical
            .get("locker_item_field")
            .and_then(Value::as_array)
            .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "that earlier Locker version has invalid field metadata".to_owned(),
            })?;
        let current_fields = current
            .get("locker_item_field")
            .and_then(Value::as_array)
            .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "the current Locker item has invalid field metadata".to_owned(),
            })?;

        let holds = |row: &Value| {
            ["value_text", "value_sealed", "value_blob"]
                .iter()
                .any(|column| row.get(column).is_some_and(|value| !value.is_null()))
        };
        let mut fields = Vec::new();
        let mut passkeys = Vec::new();
        for value in historical_fields {
            let id = text(value, "id").ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "a historical Locker field has no id".to_owned(),
            })?;
            let kind = text(value, "kind").unwrap_or_default();
            let sealed_or_otp = matches!(kind.as_str(), "sealed" | "otp");
            let now = current_fields
                .iter()
                .find(|current| text(current, "id").as_deref() == Some(id.as_str()));
            let changed = match now {
                None => true,
                Some(current) => {
                    let metadata_changed = text(value, "field_key") != text(current, "field_key")
                        || text(value, "section").unwrap_or_default()
                            != text(current, "section").unwrap_or_default()
                        || text(value, "label").unwrap_or_default()
                            != text(current, "label").unwrap_or_default()
                        || kind != text(current, "kind").unwrap_or_default()
                        || value.get("position").and_then(Value::as_f64)
                            != current.get("position").and_then(Value::as_f64)
                        || (!sealed_or_otp
                            && kind != "file"
                            && text(value, "value_text") != text(current, "value_text"));
                    // Ciphertext equality is inspected only in Core and is never part of the
                    // typed preview. This is one in-memory comparison over the two loaded states.
                    let sealed_changed = if sealed_or_otp {
                        value.get("value_sealed") != current.get("value_sealed")
                            || value.get("key_id") != current.get("key_id")
                    } else if kind == "file" {
                        value.get("value_blob") != current.get("value_blob")
                            || value.get("value_sealed") != current.get("value_sealed")
                            || value.get("key_id") != current.get("key_id")
                    } else {
                        false
                    };
                    metadata_changed || sealed_changed
                }
            };
            fields.push(crate::rooms::LockerEarlierFieldPreview {
                id,
                field_key: text(value, "field_key"),
                section: text(value, "section").unwrap_or_default(),
                label: text(value, "label").unwrap_or_default(),
                kind: kind.clone(),
                position: value
                    .get("position")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                        detail: "a historical Locker field has an invalid position".to_owned(),
                    })?,
                value: if matches!(kind.as_str(), "sealed" | "otp" | "file") {
                    None
                } else {
                    text(value, "value_text")
                },
                revealable: kind == "sealed"
                    && value.get("value_sealed").and_then(Value::as_str).is_some()
                    && value.get("key_id").and_then(Value::as_str).is_some(),
                changed,
                gone: now.is_none_or(|now| holds(value) && !holds(now)),
            });
        }
        // The private_key column is deliberately never copied to the preview type.
        for value in historical
            .get("locker_item_passkey")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let rp_id =
                text(value, "rp_id").ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "a historical passkey has no relying party".to_owned(),
                })?;
            passkeys.push(crate::rooms::LockerEarlierPasskeyPreview {
                rp_id,
                display_name: text(value, "display_name"),
            });
        }
        fields.sort_by(|a, b| a.position.total_cmp(&b.position));
        if self.locker_epoch.load(Ordering::SeqCst) != preview_epoch || !self.locker_unlocked() {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "Locker locked before the earlier version could be shown".to_owned(),
            });
        }
        let added = current_fields
            .iter()
            .filter(|now| {
                !historical_fields
                    .iter()
                    .any(|then| text(then, "id") == text(now, "id"))
            })
            .filter_map(|now| text(now, "label"))
            .collect();
        Ok(crate::rooms::LockerEarlierPreview {
            added,
            title: title.to_owned(),
            item_type: item_type.to_owned(),
            fields,
            passkeys,
        })
    }

    fn locker_seal_field(&self, field_id: &str, plaintext: &str) -> Result<(String, String)> {
        if let Some(front) = self.foreground_if_shelved() {
            return crate::rooms::RoomCtx::locker_seal_field(&*front, field_id, plaintext);
        }
        if !self.locker_session_live(true) {
            return Err(crate::error::CoreError::Refused {
                sentence: crate::words::locker_locked().to_owned(),
            });
        }
        use std::sync::atomic::Ordering;
        let (key, key_id, epoch) = {
            let session = self
                .locker_session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let session = session
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::Refused {
                    sentence: crate::words::locker_locked().to_owned(),
                })?;
            (session.key.clone(), session.key_id.clone(), session.epoch)
        };
        let ciphertext = centraid_vault::custody::locker_key::encrypt_under_locker_key(
            key.as_bytes(),
            &key_id,
            field_id,
            plaintext,
        )
        .map_err(|error| crate::error::CoreError::InvalidRequest {
            detail: error.to_string(),
        })?;
        if self.locker_epoch.load(Ordering::SeqCst) != epoch || !self.locker_unlocked() {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "Locker locked before the field could be saved".to_owned(),
            });
        }
        Ok((ciphertext, key_id))
    }

    fn push(&self, shown: wire::RoomShown) {
        self.events().respond(wire::Event {
            kind: Some(wire::event::Kind::Room(Box::new(shown))),
        });
    }

    fn push_effect(&self, effect: wire::ShellEffect) {
        self.events().respond(wire::Event {
            kind: Some(wire::event::Kind::Effect(effect)),
        });
    }
}

/// The reuse comparison kept for one open Locker session: the sealed password cells it was made
/// from and the item ids that share a password. In memory only, never a plaintext.
pub(crate) struct SharedPasswordCache {
    epoch: u64,
    cells: Vec<(String, String, String)>,
    shared: Vec<String>,
}

impl HandleState {
    fn drop_shared_password_cache(&self) {
        self.locker_shared_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }

    /// How many password fields the reuse comparison has opened since this core started.
    #[doc(hidden)]
    #[must_use]
    pub fn locker_password_opens(&self) -> u64 {
        self.locker_password_opens
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether Locker is open, locking it first when it sat idle past [`LOCKER_IDLE_MS`]; `touch`
    /// counts this call as use.
    ///
    /// [`LOCKER_IDLE_MS`]: crate::handle::LOCKER_IDLE_MS
    pub(crate) fn locker_session_live(&self, touch: bool) -> bool {
        let now = crate::rooms::RoomCtx::now_ms(self);
        let mut session = self
            .locker_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(open) = session.as_mut() else {
            return false;
        };
        if now.saturating_sub(open.touched_ms) >= crate::handle::LOCKER_IDLE_MS {
            session.take();
            self.drop_shared_password_cache();
            self.locker_epoch.store(
                crate::handle::next_locker_epoch(),
                std::sync::atomic::Ordering::SeqCst,
            );
            return false;
        }
        if touch {
            open.touched_ms = now;
        }
        true
    }

    fn locker_open_live_field(
        &self,
        item_id: &str,
        field_id: &str,
        stamp: bool,
        cell_of: impl FnOnce(
            &centraid_vault::Vault,
        ) -> centraid_vault::error::Result<
            Option<centraid_vault::custody::locker_key::SealedItemCell>,
        >,
    ) -> Result<zeroize::Zeroizing<String>> {
        if !self.locker_session_live(stamp) {
            return Err(crate::error::CoreError::Refused {
                sentence: crate::words::locker_locked().to_owned(),
            });
        }
        use std::sync::atomic::Ordering;
        let (key, expected_key_id, epoch) = {
            let session = self
                .locker_session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let session = session
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::Refused {
                    sentence: crate::words::locker_locked().to_owned(),
                })?;
            (session.key.clone(), session.key_id.clone(), session.epoch)
        };
        if stamp {
            let invoke_key = format!(
                "locker-used-{}-{}",
                self.locker_command_nonce,
                crate::handle::NEXT_LOCKER_COMMAND_ID.fetch_add(1, Ordering::Relaxed),
            );
            let outcome = HandleState::command(
                self,
                "locker.mark_used",
                &serde_json::json!({ "item_id": item_id }),
                &invoke_key,
            )?;
            if outcome.status != centraid_vault::CommandStatus::Executed {
                return Err(crate::error::CoreError::Refused {
                    sentence: outcome
                        .reason
                        .unwrap_or_else(|| crate::words::locker_not_saved().to_owned()),
                });
            }
        }
        let cell = {
            let vault = self
                .vault
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            vault
                .as_ref()
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "there is no vault to open Locker".to_owned(),
                })
                .and_then(|vault| {
                    cell_of(vault).map_err(|error| crate::error::CoreError::InvalidRequest {
                        detail: error.to_string(),
                    })
                })?
        }
        .ok_or_else(|| crate::error::CoreError::InvalidRequest {
            detail: "that sealed field is unavailable".to_owned(),
        })?;
        let ciphertext =
            cell.ciphertext
                .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                    detail: "that sealed field has no value".to_owned(),
                })?;
        let key_id = cell
            .key_id
            .ok_or_else(|| crate::error::CoreError::InvalidRequest {
                detail: "that sealed field has no key id".to_owned(),
            })?;
        if key_id != expected_key_id {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "that sealed field belongs to a different Locker key".to_owned(),
            });
        }
        let plaintext = centraid_vault::custody::locker_key::decrypt_under_locker_key(
            key.as_bytes(),
            &key_id,
            field_id,
            &ciphertext,
        )
        .map_err(|error| crate::error::CoreError::InvalidRequest {
            detail: error.to_string(),
        })?;
        let plaintext = zeroize::Zeroizing::new(plaintext);
        if self.locker_epoch.load(Ordering::SeqCst) != epoch
            || !crate::rooms::RoomCtx::locker_unlocked(self)
        {
            return Err(crate::error::CoreError::InvalidRequest {
                detail: "Locker locked before the value could be shown".to_owned(),
            });
        }
        Ok(plaintext)
    }
}

#[cfg(test)]
mod job_tests {
    use super::*;
    use crate::events::{EVENT_QUEUE_CAP, Next};

    #[test]
    fn screen_jobs_hold_their_slots_until_the_queue_accepts_each_result() {
        let root = tempfile::tempdir().expect("tempdir");
        let handle =
            crate::Core::open(crate::CoreConfig::new(root.path().join("vault.db"))).expect("core");
        let queue = handle.events();
        for _ in 0..EVENT_QUEUE_CAP {
            assert!(queue.push(wire::Event::default()));
        }
        let mut expected = std::collections::BTreeSet::new();
        for job in 1..=MAX_SCREEN_JOBS as u64 {
            expected.insert(job);
            handle
                .off_thread(job, Box::new(move |_| job.to_be_bytes().to_vec()))
                .expect("admitted");
        }
        queue.wait_for_stall();
        assert!(handle.off_thread(0, Box::new(|_| Vec::new())).is_err());
        while !expected.is_empty() {
            let Next::Event(event) = queue.next(Duration::from_secs(10)) else {
                panic!("missing job completions: {expected:?}");
            };
            if let Some(wire::event::Kind::JobDone(done)) = event.kind {
                assert!(expected.remove(&done.job));
                assert_eq!(done.bytes, done.job.to_be_bytes());
            }
        }
        assert_eq!(handle.screen_jobs.available_permits(), MAX_SCREEN_JOBS);
        handle.close();
        assert!(matches!(
            handle.off_thread(0, Box::new(|_| Vec::new())),
            Err(CoreError::Closed)
        ));
    }
}

#[cfg(test)]
mod room_export_budget_tests {
    use super::{
        HeldContent, ScreenCtx, read_held_bounded, room_export_budget_lock, room_export_over_budget,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct CountedContent {
        size: u64,
        gets: AtomicUsize,
    }

    impl HeldContent for CountedContent {
        fn size(&self, _: &str) -> crate::Result<u64> {
            Ok(self.size)
        }

        fn get(&self, _: &str) -> crate::Result<Vec<u8>> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            Ok(vec![0; usize::try_from(self.size).unwrap_or(usize::MAX)])
        }
    }

    #[test]
    fn held_text_import_checks_size_before_allocating_blob_bytes() {
        let store = CountedContent {
            size: 1024,
            gets: AtomicUsize::new(0),
        };
        assert!(read_held_bounded(&store, "hash", 32).is_err());
        assert_eq!(store.gets.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn private_exports_share_the_plane_budget_and_release_it_on_cleanup() {
        let root = tempfile::tempdir().expect("tempdir");
        let blob_staging_dir = root.path().join("vault.exports");
        let export_dir = root.path().join("room-exports");
        std::fs::create_dir_all(&export_dir).expect("export dir");
        std::fs::create_dir_all(&blob_staging_dir).expect("blob staging dir");

        std::fs::write(export_dir.join("one.tmp"), b"12345").expect("private export");
        assert!(room_export_over_budget(
            &blob_staging_dir,
            &export_dir,
            6,
            10
        ));
        std::fs::remove_file(export_dir.join("one.tmp")).expect("cleanup");
        assert!(!room_export_over_budget(
            &blob_staging_dir,
            &export_dir,
            10,
            10
        ));

        // `export.zip` remains in ordinary staging until its adopted copy is complete, so the
        // requested extra reservation must count both copies at once.
        std::fs::write(blob_staging_dir.join("export.zip"), b"123456").expect("archive source");
        assert!(room_export_over_budget(
            &blob_staging_dir,
            &export_dir,
            6,
            10
        ));
    }

    #[test]
    fn concurrent_private_exports_cannot_both_spend_the_same_remaining_budget() {
        let root = tempfile::tempdir().expect("tempdir");
        let blob_staging_dir = root.path().join("vault.exports");
        let export_dir = root.path().join("room-exports");
        std::fs::create_dir_all(&export_dir).expect("export dir");
        std::fs::create_dir_all(&blob_staging_dir).expect("blob staging dir");
        let accepted = Arc::new(AtomicUsize::new(0));
        let mut workers = Vec::new();
        for index in 0..2 {
            let accepted = Arc::clone(&accepted);
            let dir = export_dir.clone();
            let blob_dir = blob_staging_dir.clone();
            workers.push(std::thread::spawn(move || {
                let _guard = room_export_budget_lock();
                if !room_export_over_budget(&blob_dir, &dir, 5, 8) {
                    std::fs::write(dir.join(format!("{index}.tmp")), b"12345")
                        .expect("private export");
                    accepted.fetch_add(1, Ordering::SeqCst);
                }
            }));
        }
        for worker in workers {
            worker.join().expect("worker");
        }
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn actual_core_stage_file_refuses_over_budget_without_partial_and_cleanup_releases_budget() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("vault.db");
        let handle =
            crate::Core::open(crate::CoreConfig::new(&path).with_export_ceiling(5)).expect("core");
        handle
            .open_own_bytes(root.path().join("vault.bytes"))
            .expect("byte store");

        assert!(ScreenCtx::stage_room_file(&*handle, b"123456").is_err());
        assert!(!root.path().join("room-exports").exists());

        let first = ScreenCtx::stage_room_file(&*handle, b"12345").expect("fits the ceiling");
        assert!(std::path::Path::new(&first).is_file());
        assert!(ScreenCtx::stage_room_file(&*handle, b"x").is_err());
        ScreenCtx::remove_room_file(&*handle, &first);
        let after_cleanup = ScreenCtx::stage_room_file(&*handle, b"12345")
            .expect("cleanup returns the reserved space");
        assert!(std::path::Path::new(&after_cleanup).is_file());
        ScreenCtx::remove_room_file(&*handle, &after_cleanup);
    }

    #[test]
    fn two_core_handles_cannot_overcommit_one_vaults_private_export_budget() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("vault.db");
        let bytes = root.path().join("vault.bytes");
        let open = || {
            let handle = crate::Core::open(crate::CoreConfig::new(&path).with_export_ceiling(5))
                .expect("core");
            handle.open_own_bytes(&bytes).expect("byte store");
            handle
        };
        let left = open();
        let right = open();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let mut workers = Vec::new();
        for handle in [left, right] {
            let barrier = Arc::clone(&barrier);
            workers.push(std::thread::spawn(move || {
                barrier.wait();
                ScreenCtx::stage_room_file(&*handle, b"12345")
            }));
        }
        let paths: Vec<String> = workers
            .into_iter()
            .filter_map(|worker| worker.join().expect("worker").ok())
            .collect();
        assert_eq!(paths.len(), 1);
        let export_dir = root.path().join("room-exports");
        let entries: Vec<_> = std::fs::read_dir(&export_dir)
            .expect("room exports")
            .collect::<std::io::Result<Vec<_>>>()
            .expect("entries");
        assert_eq!(entries.len(), 1);
        ScreenCtx::remove_room_file(&*open(), &paths[0]);
        assert!(ScreenCtx::stage_room_file(&*open(), b"12345").is_ok());
    }
}
