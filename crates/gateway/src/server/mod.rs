//! THE GATEWAY A MEMBER RUNS (#1080).
//!
//! What is here is a certificate, a socket, a SQLite file, a directory of
//! objects, two timers and the CLI's pieces — the things a rule cannot be.
//! Every decision is [`crate::rules`]', reached through
//! [`crate::rules::engine::Gateway`]; a handler that grows an `if` about what
//! is allowed has put a rule in the wrong module.
//!
//! # THE DATA DIRECTORY IS THE WHOLE BACKUP
//!
//! | Path | What |
//! | --- | --- |
//! | `tls.key`, `tls.crt`, `gateway.id` | the identity, minted together at first `serve`, mode 0600 ([`tls`]) |
//! | `nonce.key` | the key nonces are MAC'd under, minted with the identity, mode 0600; never leaves |
//! | `state.db` (with `-wal`, `-shm`) | vaults, hashed tokens and secrets, heads, snapshots, the object index; `application_id` `CGW5` and a `user_version` ladder ([`state`]) |
//! | `packs/<vault>/<pack>.pack` | append-only sealed object packfiles ([`store`]) |
//! | `staging/` | packfiles being staged or compacted; emptied at start |
//! | `serve.json` | the bound address, name and announced addresses `serve` last recorded, which `pair` and `health` read |
//! | `sweeps.json` | when the purge and the scrub last finished ([`sweeps`]) |
//!
//! Plain files: copying the directory anywhere — a VPS, a NAS, a disk in a
//! drawer — copies everything a gateway has. A stolen copy yields ciphertext
//! under names nobody can invert, sizes, times and device labels.
//!
//! | Module | What it holds |
//! | --- | --- |
//! | [`tls`] | the certificate and gateway id, minted once |
//! | [`state`], [`sql`] | `State` over SQLite, its statements as files |
//! | [`store`] | objects as files: staged, verified, renamed |
//! | [`http`] | axum over the rules |
//! | [`serve`] | the one bind and accept loop, and the in-process Bonjour advertisement |
//! | [`bonjour`] | who advertises: the system's `dns-sd` on macOS, [`serve`]'s advertisement elsewhere |
//! | [`sweeps`] | purge hourly, scrub quarterly |
//! | [`operator`] | `freeze`, `unfreeze`, `undo`, `purge-now`, `delete-vault`: the member's last word |
//! | [`harness`] | a real gateway on an ephemeral port, for tests in any crate |
//! | [`fake`] | the harness's gateway answering one named condition, for a person pairing a phone (`cargo xtask backup-fake`) |
//! | [`addrs`] | the addresses the pairing QR lists |
//! | [`report`] | what the terminal says: the payload, the safety number, `pairings` |
//! | [`service`], [`qr`] | the unit files `install` writes, the terminal QR |

pub mod addrs;
pub mod bonjour;
#[cfg(feature = "test-harness")]
pub mod fake;
#[cfg(feature = "test-harness")]
pub mod harness;
pub mod identity;
#[cfg(feature = "test-harness")]
pub mod knobs;
pub mod operator;
pub mod qr;
pub mod recovery;
pub mod report;
pub mod rpc;
pub mod serve;
pub mod service;
pub mod sql;
pub mod state;
pub mod store;
pub mod sweeps;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rand::TryRngCore as _;

use crate::rules::engine::Gateway;
use crate::rules::ids::{Secret, Token, VaultId};
use crate::rules::limits::SECRET_TTL_MS;
use crate::rules::payload::{PAYLOAD_VERSION, PairPayload};
use crate::rules::short_code::ShortCode;
use crate::rules::state::{Fault, StoreFault};
use crate::rules::wire::PairKind;
use crate::server::identity::{Identity, IdentityError};
use crate::server::state::{OpenStateError, STATE_FILE, SqliteState};
use crate::server::store::ObjectStore;

/// The port `serve` binds when told nothing.
pub const DEFAULT_PORT: u16 = 8443;

/// Where `serve` records the address, name, relay and announced addresses it ran
/// with, for `pair` and `health`.
pub const SERVE_FILE: &str = "serve.json";

/// Configuration persisted by `serve` in [`SERVE_FILE`] so `pair` and `health`
/// inherit the bound address, `--name`, `--relay`, and `--announce` entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServeRecord {
    pub bind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub announce: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default)]
    pub relay_custom: bool,
}

/// Write `bytes` to `path` atomically: write a sibling `.tmp`, `sync_all()`,
/// optionally set Unix permissions, rename into place, and sync the parent dir.
///
/// # Errors
///
/// Any I/O error creating, syncing, setting permissions, or renaming the file.
pub(crate) fn atomic_write_synced(
    path: &Path,
    bytes: &[u8],
    unix_mode: Option<u32>,
) -> std::io::Result<()> {
    use std::io::Write as _;

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid path"))?;
    let staged = path.with_file_name(format!("{file_name}.tmp"));
    let write_outcome = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(mode);
        }
        let mut file = opts.open(&staged)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::PermissionsExt as _;
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = unix_mode;
        drop(file);
        std::fs::rename(&staged, path)?;
        if let Some(parent) = path.parent() {
            crate::server::store::sync_dir(parent)?;
        }
        Ok(())
    })();
    if write_outcome.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    write_outcome
}

/// Record the bound address, optional gateway name, and announced addresses
/// `serve` started with. Written whole and renamed into place, so a reader
/// never sees half of it; it holds no key.
///
/// # Errors
///
/// If the data directory cannot be written.
pub fn record_served(
    data_dir: &Path,
    bound: SocketAddr,
    name: Option<&str>,
    announce: &[String],
) -> std::io::Result<()> {
    record_served_with_relay(data_dir, bound, name, announce, None)
}

/// Record the bound address, optional gateway name, announced addresses, and
/// relay configuration `serve` started with.
///
/// # Errors
///
/// If the data directory cannot be written.
pub fn record_served_with_relay(
    data_dir: &Path,
    bound: SocketAddr,
    name: Option<&str>,
    announce: &[String],
    relay: Option<&str>,
) -> std::io::Result<()> {
    record_served_relay_policy(data_dir, bound, name, announce, relay, false)
}

/// Persist the selected relay and whether the operator configured it explicitly.
pub fn record_served_relay_policy(
    data_dir: &Path,
    bound: SocketAddr,
    name: Option<&str>,
    announce: &[String],
    relay: Option<&str>,
    relay_custom: bool,
) -> std::io::Result<()> {
    let text = serde_json::to_string(&ServeRecord {
        bind: bound.to_string(),
        name: name.map(str::to_owned),
        announce: announce.to_vec(),
        relay: relay.map(str::to_owned),
        relay_custom,
    })
    .map_err(std::io::Error::other)?;
    atomic_write_synced(&data_dir.join(SERVE_FILE), text.as_bytes(), None)
}

/// Record the address `serve` bound.
///
/// # Errors
///
/// If the data directory cannot be written.
pub fn record_bound(data_dir: &Path, bound: SocketAddr) -> std::io::Result<()> {
    let existing = last_served(data_dir);
    record_served(
        data_dir,
        bound,
        existing.as_ref().and_then(|s| s.name.as_deref()),
        existing.as_ref().map_or(&[], |s| s.announce.as_slice()),
    )
}

/// Everything `serve` last recorded in [`SERVE_FILE`], if it ever ran here.
#[must_use]
pub fn last_served(data_dir: &Path) -> Option<ServeRecord> {
    let text = std::fs::read_to_string(data_dir.join(SERVE_FILE)).ok()?;
    serde_json::from_str::<ServeRecord>(&text).ok()
}

/// The address `serve` last recorded, if it ever ran here.
#[must_use]
pub fn last_bound(data_dir: &Path) -> Option<SocketAddr> {
    last_served(data_dir)?.bind.parse().ok()
}

/// The gateway's clock, in milliseconds since the Unix epoch. The rules take
/// time as an argument; this is where the argument comes from.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The wall clock.
#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(system_now_ms)
}

/// Milliseconds since the Unix epoch, now.
#[must_use]
pub fn system_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Something the member at the gateway's terminal should hear about. The
/// library prints nothing; the binary decides what to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A phone paired, claimed or was granted reads.
    Paired {
        vault: VaultId,
        kind: PairKind,
        epoch: u64,
        label: String,
    },
}

/// What hears [`Event`]s.
pub type Announcer = Arc<dyn Fn(&Event) + Send + Sync>;

/// Why a gateway could not open its data directory.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Identity(#[from] IdentityError),
    #[error(transparent)]
    State(#[from] StoreFault),
    /// The data folder is an earlier gateway's, or a newer one's, and was
    /// left as it was. The text is the sentence to print; the binary exits 2.
    #[error("{0}")]
    Refused(String),
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("the transport configuration: {0}")]
    Transport(String),
}

/// One running gateway: its identity, its rules over its state, its objects
/// and its clock. Shared by every connection as [`Handle`].
pub struct Shared {
    gateway: Mutex<Gateway<SqliteState>>,
    store: ObjectStore,
    identity: Identity,
    clock: Clock,
    data_dir: PathBuf,
    announcer: Option<Announcer>,
    /// How many commits are between a file's rename and its row, in this
    /// process: the orphan sweep stands aside while any is.
    committing: std::sync::atomic::AtomicUsize,
    /// Detached bundle workers still streaming or committing completed frames
    /// after an HTTP/2 stream reset.
    active_bundles: (Mutex<usize>, std::sync::Condvar),
    /// Non-empty when intact packs exist without matching catalog rows: all
    /// destructive sweeps and mutating RPCs stand aside until rebuilt.
    recovery_reason: Mutex<Option<String>>,
}

/// A commit between rename and row. While one is alive the orphan sweep
/// removes nothing.
#[derive(Debug)]
pub struct CommitGuard<'a>(&'a std::sync::atomic::AtomicUsize);

impl Drop for CommitGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A detached bundle worker in flight.
pub struct BundleGuard<'a>(&'a (Mutex<usize>, std::sync::Condvar));

impl Drop for BundleGuard<'_> {
    fn drop(&mut self) {
        let mut count = self
            .0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.0.1.notify_all();
        }
    }
}

impl core::fmt::Debug for Shared {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Shared")
            .field("identity", &self.identity)
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

/// The handle every route takes.
pub type Handle = Arc<Shared>;

/// Bytes from the operating system's generator: tokens, pairing secrets and
/// the gateway id are the values whose predictability would hand over a
/// vault, so a failure to read it is an error and never a fallback.
///
/// # Errors
///
/// A store fault if the generator cannot be read.
pub fn os_random<const N: usize>() -> Result<[u8; N], StoreFault> {
    let mut bytes = [0_u8; N];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|error| StoreFault::new(format!("the OS generator: {error}")))?;
    Ok(bytes)
}

/// The file the nonce MAC key lives in, beside the identity, mode 0600. It
/// never leaves the machine and is in no answer.
pub const NONCE_KEY_FILE: &str = "nonce.key";

fn load_or_mint_nonce_key(data_dir: &Path) -> Result<[u8; 32], OpenError> {
    let path = data_dir.join(NONCE_KEY_FILE);
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
    {
        return Ok(key);
    }
    let key = os_random::<32>()?;
    let io = |error| OpenError::Io(path.display().to_string(), error);
    atomic_write_synced(&path, &key, Some(0o600)).map_err(io)?;
    Ok(key)
}

impl Shared {
    /// Open the gateway whose data directory this is, minting its identity
    /// at first use.
    ///
    /// # Errors
    ///
    /// [`OpenError`] for an identity, state or directory that will not open.
    pub fn open(data_dir: &Path, clock: Clock) -> Result<Self, OpenError> {
        std::fs::create_dir_all(data_dir)
            .map_err(|error| OpenError::Io(data_dir.display().to_string(), error))?;
        // THE STATE IS OPENED FIRST. A data folder an earlier gateway made, or
        // a newer one, or another program's file, is refused before anything
        // else is written: no identity is minted beside it, no directory made
        // (#1191, R7), so the folder is exactly as the member left it.
        let state_path = data_dir.join(STATE_FILE);
        let state_existed = state_path.is_file();
        let state = SqliteState::open(&state_path).map_err(|error| match error {
            OpenStateError::Refused(sentence) => OpenError::Refused(sentence),
            OpenStateError::Fault(fault) => OpenError::State(fault),
        })?;
        let identity = Identity::load_or_mint(data_dir)?;
        let nonce_key = load_or_mint_nonce_key(data_dir)?;
        let store = ObjectStore::open(data_dir)
            .map_err(|error| OpenError::Io(data_dir.display().to_string(), error))?;
        let recovery_reason =
            recovery::catalog_needs_recovery(data_dir, state_existed, &state, &store)?;
        if let Some(ref reason) = recovery_reason {
            tracing::warn!(%reason, "gateway entered read-only recovery mode");
        }
        let persisted_name = last_served(data_dir).and_then(|record| record.name);
        let default_label = addrs::clean_gateway_name(persisted_name.as_deref());
        Ok(Self {
            gateway: Mutex::new(
                Gateway::new(
                    state,
                    identity.gateway_id(),
                    nonce_key,
                    crate::rules::ids::Incarnation::from_bytes(
                        os_random().map_err(OpenError::State)?,
                    ),
                )
                .with_label(Some(default_label)),
            ),
            store,
            identity,
            clock,
            data_dir: data_dir.to_path_buf(),
            announcer: None,
            committing: std::sync::atomic::AtomicUsize::new(0),
            active_bundles: (Mutex::new(0), std::sync::Condvar::new()),
            recovery_reason: Mutex::new(recovery_reason),
        })
    }

    /// Override the gateway's human-readable label (`/v1/info` and `PairPayload`).
    pub fn set_label(&self, label: String) {
        if let Ok(mut gateway) = self.gateway.lock() {
            gateway.set_label(Some(addrs::clean_gateway_name(Some(&label))));
        }
    }

    /// This gateway's human-readable label.
    #[must_use]
    pub fn label(&self) -> String {
        self.gateway
            .lock()
            .ok()
            .and_then(|gateway| gateway.label().map(str::to_owned))
            .unwrap_or_else(|| addrs::clean_gateway_name(None))
    }

    /// Tell `announcer` about every [`Event`].
    #[must_use]
    pub fn with_announcer(mut self, announcer: Announcer) -> Self {
        self.announcer = Some(announcer);
        self
    }

    /// The gateway's clock, now.
    #[must_use]
    pub fn now(&self) -> i64 {
        (self.clock)()
    }

    /// Run one operation of the rules. The lock is a plain mutex held for one
    /// operation and never across an `await`: every call under it is a few
    /// SQLite statements and, for a bundle frame, one rename.
    ///
    /// # Errors
    ///
    /// Whatever the operation returns, or a store fault for a poisoned lock.
    pub fn rules<T>(
        &self,
        op: impl FnOnce(&mut Gateway<SqliteState>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let mut gateway = self
            .gateway
            .lock()
            .map_err(|_| StoreFault::new("the state lock was poisoned"))?;
        op(&mut gateway)
    }

    /// The object directory.
    #[must_use]
    pub const fn store(&self) -> &ObjectStore {
        &self.store
    }

    /// The certificate and gateway id.
    #[must_use]
    pub const fn identity(&self) -> &Identity {
        &self.identity
    }

    /// The data directory.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Whether the gateway started in read-only recovery mode due to missing or
    /// inconsistent catalog metadata beside intact packfiles.
    #[must_use]
    pub fn is_recovery_mode(&self) -> bool {
        self.recovery_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Why the gateway is in read-only recovery mode, if it is.
    #[must_use]
    pub fn recovery_reason(&self) -> Option<String> {
        self.recovery_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Exit read-only recovery mode after a successful catalog rebuild.
    pub fn clear_recovery_mode(&self) {
        *self
            .recovery_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The operator's `pair` verb: a fresh secret, good for one new vault for
    /// one hour. Its plaintext exists only in what this returns.
    ///
    /// # Errors
    ///
    /// A store fault.
    pub fn mint_secret(&self) -> Result<Secret, Fault> {
        let secret = Secret::from_bytes(os_random::<16>()?);
        let now = self.now();
        self.rules(|gateway| gateway.mint_secret(&secret, now))?;
        Ok(secret)
    }

    /// A fresh secret, as the QR payload that carries it to a phone.
    ///
    /// # Errors
    ///
    /// A store fault.
    pub fn payload(&self, addrs: Vec<String>, relay: Option<String>) -> Result<PairPayload, Fault> {
        let now = self.now();
        let secret = self.mint_secret()?;
        Ok(PairPayload {
            relay_custom: None,
            v: PAYLOAD_VERSION,
            gw: self.identity.gateway_id(),
            relay,
            addrs,
            secret,
            exp_ms: now.saturating_add(SECRET_TTL_MS),
            label: Some(self.label()),
        })
    }

    /// Mint a fresh 8-character Crockford Base32 short pairing code from OS entropy.
    ///
    /// # Errors
    ///
    /// A store fault if the OS RNG fails.
    pub fn mint_short_code(&self) -> Result<ShortCode, Fault> {
        Ok(ShortCode::generate(os_random::<5>()?))
    }

    /// A fresh bearer token, from the OS.
    ///
    /// # Errors
    ///
    /// A store fault if the generator cannot be read.
    pub fn fresh_token(&self) -> Result<Token, Fault> {
        Ok(Token::from_bytes(os_random::<32>()?))
    }

    /// Mark a commit as begun: held across the renames and the transaction
    /// that writes their rows, so the orphan sweep cannot take a file a commit
    /// in this process is about to list. The age check is the second margin,
    /// for a process that crashed.
    pub fn commit_guard(&self) -> CommitGuard<'_> {
        self.committing
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        CommitGuard(&self.committing)
    }

    /// Whether a commit is between its renames and its rows.
    #[must_use]
    pub fn commits_in_flight(&self) -> bool {
        self.committing.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// Whether any bundle upload worker is currently streaming or committing.
    #[must_use]
    pub fn bundles_in_flight(&self) -> bool {
        *self
            .active_bundles
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            > 0
    }

    /// Track an active bundle upload / partial-pack commit worker.
    pub fn bundle_guard(&self) -> BundleGuard<'_> {
        let mut count = self
            .active_bundles
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *count += 1;
        drop(count);
        BundleGuard(&self.active_bundles)
    }

    /// Wait until any in-flight bundle worker finishes committing completed frames.
    pub fn wait_active_bundles(&self) {
        let mut count = self
            .active_bundles
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *count > 0 {
            count = self
                .active_bundles
                .1
                .wait(count)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    /// A fresh nonce, from the OS.
    ///
    /// # Errors
    ///
    /// A store fault if the generator cannot be read.
    pub fn fresh_nonce_id(&self) -> Result<[u8; 16], Fault> {
        Ok(os_random::<16>()?)
    }

    pub(crate) fn announce(&self, event: &Event) {
        if let Some(announcer) = &self.announcer {
            announcer(event);
        }
    }
}
