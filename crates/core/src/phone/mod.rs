pub(crate) mod backup_reads;
pub mod check;
mod dev_adopt;
pub mod drive;
pub mod fetch;
pub mod link;
pub(crate) mod native;
pub mod pair;
pub mod phrase;
pub mod restore;
pub(crate) mod shell_reads;
mod status;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use centraid_gateway::rules::ids::VaultId;
use centraid_vault::Vault;
use centraid_vault::backup::PlaneError;
use centraid_vault::backup::naming::{BackupKeys, PlaintextHash, keys_from_root};
use centraid_vault::backup::state::{DeviceState, Gateway, LocalSource, Reach};
use centraid_vault::backup::store::StoreError;

use crate::error::{CoreError, Result};

/// EVERY KEY THIS CORE HOLDS FOR ONE VAULT, and none of them on disk.
///
/// Built at `centraid_open` from the seed the shell handed in
/// (`CONTRACT.md` §4b), and dropped when the handle is.
pub struct Keyring {
    /// The vault's long-lived non-Locker keys.
    pub vault: PhoneVaultKeys,
    /// `K_backup` and `K_name`: every part is sealed under the first and
    /// named under the second (#1080, "Identity, keys and names").
    pub backup: BackupKeys,
    pub(crate) locker_seed: Option<centraid_identity::Seed>,
}

/// The keys the phone keeps available outside a Locker unlock session.
pub struct PhoneVaultKeys {
    /// The vault's derivation index.
    pub index: u32,
    /// The vault identity used to sign requests.
    pub identity: centraid_identity::VaultIdentityKey,
    /// The root key used for backup sealing.
    pub root: centraid_identity::VaultRootKey,
}

impl Keyring {
    /// Derive everything from a seed and an index.
    ///
    /// # Errors
    /// [`CoreError::InvalidRequest`] when the index is the reserved account
    /// index, which is the one thing `restore_vault_keys` refuses.
    pub fn derive(seed: &centraid_identity::Seed, index: u32) -> Result<Self> {
        let vault =
            centraid_identity::derive::restore_vault_keys(seed, index).map_err(|error| {
                CoreError::InvalidRequest {
                    detail: format!("the vault seed will not derive: {error}"),
                }
            })?;
        let mut keyring = Self::of(vault);
        keyring.locker_seed = Some(seed.clone());
        Ok(keyring)
    }

    /// The keyring over keys already derived.
    #[must_use]
    pub fn of(vault: centraid_identity::VaultKeys) -> Self {
        let centraid_identity::VaultKeys {
            index,
            identity,
            root,
            locker,
        } = vault;
        drop(locker);
        let vault = PhoneVaultKeys {
            index,
            identity,
            root,
        };
        let backup = keys_from_root(vault.root.as_bytes(), &vault.identity.public().to_bytes());
        Self {
            vault,
            backup,
            locker_seed: None,
        }
    }

    /// The vault's id: its identity public key.
    #[must_use]
    pub fn vault_id(&self) -> VaultId {
        VaultId::from_bytes(self.vault.identity.public().to_bytes())
    }

    /// The vault's id in its one spelling, 64 lowercase hex characters.
    #[must_use]
    pub fn vault_hex(&self) -> String {
        hex::encode(self.vault.identity.public().to_bytes())
    }
}

/// What a pass learned of one gateway that the status draws without dialling (#1191): the
/// deletes it is holding, the last read-back, whether a kept manifest could not be read.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GatewayNotes {
    pub held_count: u32,
    /// The earliest purge among the holds, on the gateway's clock; 0 when none is held.
    pub held_purge_at_ms: i64,
    pub sample_checked: u32,
    pub sample_of: u32,
    pub manifest_unreadable: bool,
    /// When retention last collected there, on the phone's clock; 0 until the gateway was first
    /// seen by a pass.
    pub collected_ms: u64,
    /// Why the last pass stopped at this gateway when it refused (its disk is full, an object
    /// too large, another code): the reason the status names, until a pass is not refused there.
    pub refusal: Option<wire::WaitReason>,
    /// Whether the last read-back found missing or damaged chunks at this gateway, until a clean
    /// repair or clean read-back clears it.
    pub damaged: bool,
}

#[derive(Debug)]
pub struct Plane {
    vault_file: PathBuf,
    /// The byte ceiling for temporary exports.
    ceiling: u64,
    /// Whether a pass the member asked for ("Back up now") is running now.
    /// The status read draws the work as the tap's, not as waiting for a link
    /// the tap already let it past ([`Plane::ask`]).
    asked: std::sync::atomic::AtomicBool,
    /// Free bytes a test pretends the volume has; `u64::MAX` reads the volume.
    pretend_free: std::sync::atomic::AtomicU64,
    /// The gateway tokens the shell handed over (#1191, E12), in memory only.
    tokens: std::sync::Mutex<link::Tokens>,
    /// What the last drain request told this core, kept for the status read, which carries no
    /// request of its own: the member's rule and the link as that pass saw them. In memory
    /// only: the rule is the shell's to send again with every request (#1191).
    conditions: std::sync::Mutex<Option<drive::Conditions>>,
    /// A snapshot something asked for that no pass has taken yet: the shell, or a library item
    /// whose chunks were just sealed (the tree lists them only in the next snapshot).
    snapshot_owed: std::sync::atomic::AtomicBool,
    /// What the last pass learned of each gateway that the status shows and does not dial for.
    notes: std::sync::Mutex<BTreeMap<String, GatewayNotes>>,
    /// Whether an unlocked snapshot is actively running in this process, so in-process writes
    /// skip `fold_wal_if_oversized` while the snapshot pins the WAL.
    snapshot_in_flight: std::sync::atomic::AtomicBool,
    snapshot_wait: std::sync::Mutex<()>,
    snapshot_ready: std::sync::Condvar,
    /// Optional Pkarr relay override (`CoreConfig::pkarr_relays`).
    pkarr_relays: Option<Vec<String>>,
}

impl Plane {
    /// The plane of the vault at `vault_file`.
    #[must_use]
    pub fn of(vault_file: &Path) -> Self {
        Self {
            vault_file: vault_file.to_path_buf(),
            ceiling: 512 * 1024 * 1024,
            asked: std::sync::atomic::AtomicBool::new(false),
            pretend_free: std::sync::atomic::AtomicU64::new(u64::MAX),
            tokens: std::sync::Mutex::new(link::Tokens::new()),
            conditions: std::sync::Mutex::new(None),
            snapshot_owed: std::sync::atomic::AtomicBool::new(false),
            notes: std::sync::Mutex::new(BTreeMap::new()),
            snapshot_in_flight: std::sync::atomic::AtomicBool::new(false),
            snapshot_wait: std::sync::Mutex::new(()),
            snapshot_ready: std::sync::Condvar::new(),
            pkarr_relays: None,
        }
    }

    /// Override the Pkarr relay URLs for short-code pairing and encrypted discovery.
    #[must_use]
    pub fn with_pkarr_relays(mut self, relays: Option<Vec<String>>) -> Self {
        self.pkarr_relays = relays;
        self
    }

    /// Configured Pkarr relay override, if any.
    #[must_use]
    pub fn pkarr_relays(&self) -> Option<&[String]> {
        self.pkarr_relays.as_deref()
    }

    /// Remember what a drain request said (the rule and the link).
    pub(crate) fn remember(&self, conditions: drive::Conditions) {
        *self
            .conditions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(conditions);
    }

    /// What the last drain request said, when one has run in this core's life.
    pub(crate) fn remembered(&self) -> Option<drive::Conditions> {
        *self
            .conditions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// What the last pass learned of `gateway_id`.
    pub(crate) fn notes(&self, gateway_id: &str) -> GatewayNotes {
        let mut current = self
            .notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(gateway_id)
            .copied()
            .unwrap_or_default();
        if let Ok(state) = self.state()
            && let Ok(rec) = state.gateway_notes(gateway_id)
        {
            current.collected_ms = rec.collected_ms;
            current.held_count = u32::try_from(rec.held_count).unwrap_or(u32::MAX);
            current.held_purge_at_ms = rec.held_purge_at_ms.unwrap_or(0);
            current.refusal = rec
                .refusal_code
                .and_then(|c| wire::WaitReason::try_from(c).ok())
                .filter(|r| *r != wire::WaitReason::Unspecified);
            current.damaged = rec.damaged;
            current.sample_checked = u32::try_from(rec.sample_checked).unwrap_or(u32::MAX);
            current.sample_of = u32::try_from(rec.sample_of).unwrap_or(u32::MAX);
            current.manifest_unreadable = rec.manifest_unreadable;
        }
        current
    }

    /// Change what is known of `gateway_id`.
    pub(crate) fn note(&self, gateway_id: &str, change: impl FnOnce(&mut GatewayNotes)) {
        let mut current = self.notes(gateway_id);
        change(&mut current);
        self.notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(gateway_id.to_owned(), current);
        if let Ok(state) = self.state() {
            let _ = state.set_gateway_notes(
                gateway_id,
                &centraid_vault::backup::state::GatewayNotesRecord {
                    collected_ms: current.collected_ms,
                    held_count: u64::from(current.held_count),
                    held_purge_at_ms: (current.held_purge_at_ms > 0)
                        .then_some(current.held_purge_at_ms),
                    refusal_code: current.refusal.map(|r| r as i32),
                    damaged: current.damaged,
                    sample_checked: u64::from(current.sample_checked),
                    sample_of: u64::from(current.sample_of),
                    manifest_unreadable: current.manifest_unreadable,
                },
            );
        }
    }

    /// Whether a snapshot something asked for is still owed.
    #[doc(hidden)]
    pub fn snapshot_owed(&self) -> bool {
        self.snapshot_owed.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn set_snapshot_owed(&self, owed: bool) {
        self.snapshot_owed
            .store(owed, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether an unlocked snapshot is currently in flight in this process.
    pub(crate) fn snapshot_in_flight(&self) -> bool {
        self.snapshot_in_flight
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn try_begin_snapshot(&self) -> Option<SnapshotGuard<'_>> {
        self.snapshot_in_flight
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .ok()
            .map(|_| SnapshotGuard(self))
    }

    pub(crate) fn begin_snapshot(
        &self,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<SnapshotGuard<'_>> {
        let mut waiting = self
            .snapshot_wait
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            check()?;
            if let Some(guard) = self.try_begin_snapshot() {
                return Ok(guard);
            }
            self.set_snapshot_owed(true);
            waiting = self
                .snapshot_ready
                .wait_timeout(waiting, std::time::Duration::from_millis(50))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// Replace the gateway tokens held in memory (#1191, E12).
    pub fn set_tokens(&self, tokens: link::Tokens) {
        *self
            .tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = tokens;
    }

    pub(crate) fn restored(&self, tokens: link::Tokens) {
        self.set_tokens(tokens);
        self.notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        *self
            .conditions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.set_snapshot_owed(false);
    }

    /// The gateway tokens held in memory.
    #[must_use]
    pub fn tokens(&self) -> link::Tokens {
        self.tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Pretend the volume has `bytes` free (`None`: read it again). For tests only.
    #[doc(hidden)]
    pub fn pretend_free_bytes(&self, bytes: Option<u64>) {
        self.pretend_free.store(
            bytes.unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::SeqCst,
        );
    }

    /// Mark a pass the member asked for as running until the answer drops.
    /// One pass runs at a time (`Handle::drain`), so a flag is enough.
    #[must_use]
    pub fn ask(&self) -> Asked<'_> {
        self.asked.store(true, std::sync::atomic::Ordering::SeqCst);
        Asked(self)
    }

    /// Whether a pass the member asked for is running now.
    #[must_use]
    pub fn asking(&self) -> bool {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Limit temporary exports on this phone.
    #[must_use]
    pub fn with_export_ceiling(mut self, ceiling: Option<u64>) -> Self {
        if let Some(ceiling) = ceiling {
            self.ceiling = ceiling;
        }
        self
    }

    /// `<stem>.state.db`.
    #[must_use]
    pub fn state_path(&self) -> PathBuf {
        DeviceState::path_for(&self.vault_file)
    }

    /// `<stem>.scratch/`: where a check restores a backup to prove it opens.
    #[must_use]
    pub fn scratch_dir(&self) -> PathBuf {
        self.vault_file.with_extension("scratch")
    }

    /// Remove what a crash left in `<stem>.scratch/` (a check's restore). A core calls this
    /// when it opens, before any pass can begin.
    pub fn sweep_scratch(&self) {
        if let Err(error) = std::fs::remove_dir_all(self.scratch_dir())
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "the scratch directory could not be removed");
        }
    }

    /// Open the device state, creating it when absent.
    ///
    /// # Errors
    /// An unsupported device state format or SQLite's refusal.
    pub fn state(&self) -> Result<DeviceState> {
        DeviceState::open_beside(&self.vault_file).map_err(plane_error)
    }

    /// Temporary exports use at most one tenth of the free disk space.
    #[must_use]
    pub fn export_budget(&self) -> u64 {
        (self.free_bytes() / 10).min(self.ceiling)
    }

    /// How many bytes are free on the staging area's volume; zero for a volume that will not say,
    /// which reads as full.
    #[must_use]
    pub fn free_bytes(&self) -> u64 {
        let dir = self
            .vault_file
            .parent()
            .unwrap_or(Path::new("."))
            .to_path_buf();
        // `statvfs` is POSIX, which covers both phones; on any other target the volume is read
        // as full, which gives staging nothing (C-D23) rather than a budget the target cannot
        // vouch for.
        #[cfg(unix)]
        let free =
            rustix::fs::statvfs(&dir).map_or(0, |stat| stat.f_bavail.saturating_mul(stat.f_frsize));
        #[cfg(not(unix))]
        let free = {
            let _ = &dir;
            0_u64
        };
        free.min(self.pretend_free.load(std::sync::atomic::Ordering::SeqCst))
    }
}

/// A pass the member asked for, running ([`Plane::ask`]). Dropping it, on
/// any path out of the pass, is what ends it.
#[derive(Debug)]
pub struct Asked<'plane>(&'plane Plane);

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        let _waiting = self
            .0
            .snapshot_wait
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.0
            .asked
            .store(false, std::sync::atomic::Ordering::SeqCst);
        self.0.snapshot_ready.notify_all();
    }
}

/// An unlocked snapshot running in this process ([`Plane::try_begin_snapshot`]).
/// Dropping it on any exit path clears `snapshot_in_flight`.
#[derive(Debug)]
pub(crate) struct SnapshotGuard<'plane>(&'plane Plane);

impl Drop for SnapshotGuard<'_> {
    fn drop(&mut self) {
        self.0
            .snapshot_in_flight
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The phone's clock, in milliseconds since the Unix epoch. Never a moment a
/// member is shown as "backed up": that is always the gateway's.
#[must_use]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// What a plane refusal is to a shell.
///
/// A gateway that could not be reached is [`CoreError::Unavailable`], one
/// that superseded this phone is [`CoreError::VaultMoved`], one that refused is
/// [`CoreError::GatewayRefused`], and the rest — the ledger, a seal
/// that would not open — is the core's own [`CoreError::Invariant`].
pub(crate) fn plane_error(error: PlaneError) -> CoreError {
    match error {
        PlaneError::Store(store) => store_error(store),
        // A DAMAGED VAULT is not backed up and says so by its own code, never as a plane fault:
        // no head is signed over a page that fails the quick check (#1191, V21).
        PlaneError::Vault(damaged @ centraid_vault::VaultError::Damaged { .. }) => {
            CoreError::Vault(damaged)
        }
        other => CoreError::Invariant {
            context: format!("the backup plane: {other}"),
        },
    }
}

/// What a store refusal is to a shell. See [`plane_error`].
pub(crate) fn store_error(error: StoreError) -> CoreError {
    match error {
        StoreError::Unreachable(reason) => CoreError::Unavailable { reason },
        StoreError::Untrusted(reason) => CoreError::GatewayRefused { reason },
        StoreError::Moved { epoch } => CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        },
        StoreError::Refused(refusal) => CoreError::GatewayRefused {
            reason: refusal.code().to_owned(),
        },
        other => CoreError::Invariant {
            context: format!("the gateway: {other}"),
        },
    }
}

/// A paired gateway as a shell draws it. Nothing here is a token.
#[must_use]
pub fn wire_destination(gateway: &Gateway) -> wire::Destination {
    wire::Destination {
        gateway_id: gateway.gateway_id.clone(),
        label: gateway.label.clone(),
        addrs: gateway.addrs.clone(),
        last_seen_ms: gateway
            .reach_ms
            .and_then(|ms| i64::try_from(ms).ok())
            .unwrap_or(0),
        last_ack_ms: gateway
            .conf
            .and_then(|(_, ms)| i64::try_from(ms).ok())
            .unwrap_or(0),
        // `backup_status` reads the row's reach; a pairing's answer and the
        // pins are the gateway as it was written.
        pair_again: gateway.reach == Reach::PairAgain,
        held_bytes: 0,
        behind_files: 0,
        behind_bytes: 0,
        records_behind: false,
        head_snapshot_ms: None,
        reach: wire::WaitReason::Unspecified as i32,
        rolled_back: gateway.regressed,
        paired_at_ms: i64::try_from(gateway.paired_ms).unwrap_or(0),
        refused_limit_bytes: 0,
        reach_state: wire::DestinationReach::Unspecified as i32,
        held_count: 0,
        held_purge_at_ms: 0,
        held_undoable: 0,
        sample_checked: 0,
        sample_of: 0,
        manifest_unreadable: false,
        classes: Vec::new(),
        relay_url: gateway.relay_url.clone().unwrap_or_default(),
    }
}

/// How long a best-effort Pkarr discovery publish may wait so air-gapped
/// `--relay off` pairing or forgetting never stalls or fails.
const DISCOVERY_PUBLISH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether `relay` names a custom (self-hosted) relay rather than iroh's
/// default public relay network (`*.iroh.network` / `*.iroh.link`).
#[must_use]
pub(crate) fn is_custom_relay_url(relay: Option<&str>) -> bool {
    let Some(raw) = relay.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let without_scheme = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let authority = without_scheme.split('/').next().unwrap_or("");
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let lower = host.to_ascii_lowercase();
    !(lower.ends_with(".iroh.network")
        || lower == "iroh.network"
        || lower.ends_with(".iroh.link")
        || lower == "iroh.link")
}

pub(crate) fn allocate_discovery_slot(
    state: &DeviceState,
    existing_gateway_id: Option<&str>,
) -> Result<u8> {
    if state
        .gateways()
        .map_err(plane_error)?
        .iter()
        .any(|gateway| Some(gateway.gateway_id.as_str()) != existing_gateway_id)
    {
        return Err(CoreError::InvalidRequest {
            detail: "one vault pairs with one backup device; forget it before pairing another"
                .to_owned(),
        });
    }
    Ok(0)
}

/// Publish one gateway's `CD2` discovery slot (or an `active: false` tombstone)
/// to Pkarr and, for non-`--relay off` active gateways, push the signed packet
/// bytes to the gateway for hourly blind re-announcement.
///
/// Clears `discovery_dirty` via `set_discovery_published` only when publish
/// succeeds; on failure leaves `discovery_dirty = true` so the next drain
/// retries.
pub(crate) fn publish_discovery_slot_for(
    plane: &Plane,
    keyring: &Keyring,
    state: &DeviceState,
    row: &centraid_vault::backup::state::Gateway,
    active: bool,
    runtime: &tokio::runtime::Handle,
) -> bool {
    use centraid_gateway::client::pkarr::{
        build_discovery_slot_packet, default_pkarr_client, pkarr_client_with_relays,
        publish_discovery_slot,
    };
    use centraid_gateway::client::{Client, Destination};
    use centraid_gateway::rules::discovery::{DISCOVERY_VERSION, DiscoverySlot};

    let Some(slot_num) = row.discovery_slot else {
        return true;
    };
    let Ok(gw) = link::gateway_of(&row.gateway_id) else {
        return false;
    };
    let updated_ms = i64::try_from(now_ms()).unwrap_or(i64::MAX);
    let slot = DiscoverySlot {
        v: DISCOVERY_VERSION,
        slot: slot_num,
        updated_ms,
        active,
        gw,
        relay_custom: row.relay_custom,
        relay: active.then(|| row.relay_url.clone()).flatten(),
        addrs: if active {
            row.addrs.clone()
        } else {
            Vec::new()
        },
    };
    let k_backup = *keyring.backup.k_backup();
    let relays = plane.pkarr_relays().map(ToOwned::to_owned);
    let packet = if matches!(relays.as_deref(), Some([])) {
        match build_discovery_slot_packet(&k_backup, &slot) {
            Ok(packet) => Some(packet),
            Err(error) => {
                tracing::debug!(%error, slot = slot_num, "CD2 discovery packet build failed");
                None
            }
        }
    } else {
        let pkarr = match relays.as_deref() {
            Some(list) => {
                let refs: Vec<&str> = list.iter().map(String::as_str).collect();
                pkarr_client_with_relays(&refs)
            }
            None => default_pkarr_client(),
        };
        match pkarr {
            Ok(pkarr) => {
                let outcome = runtime.block_on(async {
                    tokio::time::timeout(DISCOVERY_PUBLISH_TIMEOUT, async {
                        let packet = publish_discovery_slot(&k_backup, &slot, &pkarr).await?;
                        let visible = centraid_gateway::client::pkarr::resolve_discovery_slot(
                            &k_backup, slot_num, &pkarr,
                        )
                        .await?;
                        Ok::<_, centraid_gateway::client::pkarr::PkarrError>(
                            visible.filter(|read| read == &slot).map(|_| packet),
                        )
                    })
                    .await
                });
                match outcome {
                    Ok(Ok(packet)) => packet,
                    Ok(Err(error)) => {
                        tracing::debug!(%error, slot = slot_num, "Pkarr CD2 slot publish failed");
                        None
                    }
                    Err(_) => {
                        tracing::debug!(slot = slot_num, "Pkarr CD2 slot publish timed out");
                        None
                    }
                }
            }
            Err(error) => {
                tracing::debug!(%error, slot = slot_num, "Pkarr client creation failed");
                None
            }
        }
    };
    let Some(packet) = packet else {
        return false;
    };
    if active && row.relay_url.is_some() {
        let Some(token) = plane.tokens().get(&row.gateway_id).copied() else {
            return false;
        };
        let client = Client::new(
            &Destination {
                gateway_id: gw,
                relay_url: row.relay_url.clone(),
                addrs: row.addrs.clone(),
                custom_relay: row.relay_custom,
            },
            token,
        );
        let bytes = packet.as_bytes().to_vec();
        let push = runtime.block_on(async {
            tokio::time::timeout(
                DISCOVERY_PUBLISH_TIMEOUT,
                client.put_discovery_packet(&keyring.vault_id(), slot_num, bytes),
            )
            .await
        });
        match push {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::debug!(%error, slot = slot_num, "gateway discovery packet push failed");
                return false;
            }
            Err(_) => {
                tracing::debug!(slot = slot_num, "gateway discovery packet push timed out");
                return false;
            }
        }
    }
    if active {
        let _ = state.set_discovery_published(&row.gateway_id, updated_ms);
    }
    true
}

/// Retry publishing every active gateway whose `CD2` discovery slot is marked
/// dirty.
pub(crate) fn sync_dirty_discovery_slots(
    plane: &Plane,
    keyring: &Keyring,
    state: &DeviceState,
    runtime: &tokio::runtime::Handle,
) {
    let Ok(rows) = state.gateways() else {
        return;
    };
    for row in rows {
        let expired = row.discovery_published_ms.is_none_or(|stamp| {
            i64::try_from(now_ms())
                .unwrap_or(i64::MAX)
                .saturating_sub(stamp)
                >= 24 * 60 * 60 * 1000
        });
        if (row.discovery_dirty || expired) && row.moved_epoch.is_none() {
            let _ = publish_discovery_slot_for(plane, keyring, state, &row, true, runtime);
        }
    }
    for (slot, id) in state.discovery_removals().unwrap_or_default() {
        let mut row = centraid_vault::backup::state::Gateway::paired(
            id.clone(),
            Vec::new(),
            None,
            false,
            String::new(),
            1,
            now_ms(),
        );
        row.discovery_slot = Some(slot);
        if publish_discovery_slot_for(plane, keyring, state, &row, false, runtime) {
            let _ = state.finish_discovery_removal(slot, &id);
        }
    }
}

/// The gateway this phone was superseded at, and the epoch that superseded
/// it, when one did: what the status line reads ("another phone has taken
/// over", as soon as any row is moved). **It stops nothing by itself** (#1191,
/// E4): a gateway that proved a takeover stops the pass to that gateway only,
/// and [`superseded_everywhere`] is what refuses a whole door.
///
/// # Errors
/// The ledger's refusal.
pub fn moved(state: &DeviceState) -> Result<Option<(String, u64)>> {
    for gateway in state.gateways().map_err(plane_error)? {
        if let Some(epoch) = gateway.moved_epoch {
            return Ok(Some((gateway.gateway_id, epoch)));
        }
    }
    Ok(None)
}

/// The epoch that superseded this phone **at every paired gateway**, when it
/// was superseded at all of them: only then is there nowhere left to write,
/// and a door that writes refuses [`CoreError::VaultMoved`] (#1191, E4).
///
/// # Errors
/// The device state's refusal.
pub fn superseded_everywhere(state: &DeviceState) -> Result<Option<u64>> {
    let mut highest = None;
    for gateway in state.gateways().map_err(plane_error)? {
        match gateway.moved_epoch {
            Some(epoch) => highest = Some(highest.map_or(epoch, |seen: u64| seen.max(epoch))),
            None => return Ok(None),
        }
    }
    Ok(highest)
}

/// A raw 32-byte content hash off the wire.
pub(crate) fn hash_of(raw: &[u8]) -> Result<PlaintextHash> {
    <[u8; 32]>::try_from(raw)
        .map(PlaintextHash::from_bytes)
        .map_err(|_| CoreError::InvalidRequest {
            detail: format!("a content hash is 32 bytes, and this one is {}", raw.len()),
        })
}

// ─── gateway tokens ─────────────────────────────────────────────────────────

/// **The tokens the shell keeps for this vault** (`gateway_tokens`, #1191,
/// E12): the core replaces its in-memory set with the ones for this vault and
/// answers every paired gateway it was handed none for, which the next pass
/// treats as pair again. Nothing is written: a token is never in a file the
/// core owns.
///
/// # Errors
/// [`CoreError::InvalidRequest`] for a token or an id that is not hex of its
/// length; the device state's refusal.
pub fn gateway_tokens(
    plane: &Plane,
    keyring: Option<&Keyring>,
    request: &wire::GatewayTokensRequest,
) -> Result<wire::GatewayTokensResponse> {
    let vault_hex = keyring.map(Keyring::vault_hex);
    let mut held = link::Tokens::new();
    for given in &request.tokens {
        if vault_hex
            .as_deref()
            .is_some_and(|vault| vault != given.vault_id)
        {
            continue;
        }
        let token: centraid_gateway::rules::ids::Token =
            given.token.parse().map_err(|_| CoreError::InvalidRequest {
                detail: format!("the token for gateway {} is not 64 hex", given.gateway_id),
            })?;
        link::gateway_of(&given.gateway_id)?;
        held.insert(given.gateway_id.clone(), token);
    }
    let paired: Vec<String> = plane
        .state()?
        .gateways()
        .map_err(plane_error)?
        .into_iter()
        .map(|gateway| gateway.gateway_id)
        .collect();
    let pair_again = paired
        .into_iter()
        .filter(|gateway_id| !held.contains_key(gateway_id))
        .collect();
    plane.set_tokens(held);
    Ok(wire::GatewayTokensResponse { pair_again })
}

// ─── undo ───────────────────────────────────────────────────────────────────

/// How long retention leaves a name be after the member's Undo lifted its hold: the gateway's own
/// week, so an Undo is not undone by the next pass.
const UNDO_KEEP_MS: u64 = centraid_vault::backup::engine::UNDO_KEEP_MS;

/// Every delete a gateway is holding for this vault, in the gateway's order.
pub(crate) fn held_entries(
    store: &link::GatewayStore,
) -> Result<Vec<centraid_vault::backup::store::HeldEntry>> {
    use centraid_vault::backup::store::Store as _;
    let mut entries = Vec::new();
    let mut after = None;
    loop {
        let page = store.held(after.as_ref(), 200).map_err(store_error)?;
        let Some(last) = page.last().map(|entry| entry.name) else {
            break;
        };
        entries.extend(page);
        after = Some(last);
    }
    Ok(entries)
}

/// **Lift every hold a gateway has for this vault** (`undo_held`, #1191, E6), signed by the vault
/// key, and remember the names so retention does not delete them again at once.
///
/// # Errors
/// [`CoreError::VaultMoved`] for a gateway that proved a takeover; [`CoreError::Unavailable`] for
/// one that does not answer or has no token here; the device state's refusal.
pub fn undo_held(
    plane: &Plane,
    keyring: &Keyring,
    runtime: &tokio::runtime::Handle,
    request: &wire::UndoHeldRequest,
) -> Result<wire::UndoHeldResponse> {
    use centraid_vault::backup::store::Store as _;
    let state = plane.state()?;
    let Some(row) = state.gateway(&request.gateway_id).map_err(plane_error)? else {
        return Ok(wire::UndoHeldResponse::default());
    };
    if let Some(epoch) = row.moved_epoch {
        return Err(CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        });
    }
    let Some(token) = plane.tokens().get(&row.gateway_id).copied() else {
        return Err(CoreError::Unavailable {
            reason: "pair this gateway again to undo what it holds".to_owned(),
        });
    };
    let store =
        link::GatewayStore::for_gateway(&row, token, keyring.vault.identity.signing(), runtime)?;
    // THE NAMES FIRST, so retention knows what the Undo restored.
    let names: Vec<_> = held_entries(&store)?
        .iter()
        .map(|entry| entry.name)
        .collect();
    let restored = store.undo(None).map_err(store_error)?;
    state
        .undone_add(
            &row.gateway_id,
            &names,
            now_ms().saturating_add(UNDO_KEEP_MS),
        )
        .map_err(plane_error)?;
    plane.note(&row.gateway_id, |notes| {
        notes.held_count = 0;
        notes.held_purge_at_ms = 0;
    });
    Ok(wire::UndoHeldResponse {
        restored: u32::try_from(restored).unwrap_or(u32::MAX),
    })
}

// ─── pins and forget ────────────────────────────────────────────────────────

/// **The certificates a shell's own TLS pins** (`pins`). Read from the
/// ledger; nothing is dialled.
///
/// # Errors
/// The ledger's refusal.
pub fn pins(plane: &Plane) -> Result<wire::PinsResponse> {
    let state = plane.state()?;
    Ok(wire::PinsResponse {
        destinations: state
            .gateways()
            .map_err(plane_error)?
            .iter()
            .map(wire_destination)
            .collect(),
    })
}

/// **Forget one gateway** (`forget_destination`, the root's ruling A5). Its
/// row and every confirmation it gave leave the device state; what it stores is left as it is.
///
/// **It also revokes this phone's token there, best-effort** (#1080, the
/// audit's finding 2): a forgotten gateway that still honoured the token would
/// keep answering anyone who copied the ledger. Any answer from the pinned
/// gateway that the token opens nothing — the revoke, or `UNAUTHORIZED`
/// because its operator already revoked it — is `revoked`; an unreachable
/// gateway, a machine that is not the pinned one, or a core with no vault keys
/// to name the vault with is not, and the row goes anyway.
///
/// **The row goes before the token is revoked**, with the token read first: a
/// pass running meanwhile is refused only once the gateway forgot the token,
/// and by then finds its gateway forgotten here too, which it answers as a
/// pass with nothing paired (`drain::run`) rather than as a refusal.
///
/// **A superseded phone forgets nothing** (#1080, the sweep's R6): the row is
/// what carries its `MOVED` mark. Gone, the phone would read as no longer
/// frozen, and pairing again would find no record of the gateway and take
/// the vault over with this phone's older copy (`pair`'s "superseded").
///
/// # Errors
/// [`CoreError::VaultMoved`] for a phone a gateway superseded; the ledger's
/// refusal.
pub fn forget_destination(
    plane: &Plane,
    keyring: Option<&Keyring>,
    runtime: &tokio::runtime::Handle,
    request: &wire::ForgetDestinationRequest,
) -> Result<wire::ForgetDestinationResponse> {
    let state = plane.state()?;
    let Some(destination) = state.gateway(&request.gateway_id).map_err(plane_error)? else {
        return Ok(wire::ForgetDestinationResponse::default());
    };
    // ONLY THE GATEWAY THAT PROVED A TAKEOVER is refused (E4): its row is what
    // carries the mark.
    if let Some(epoch) = destination.moved_epoch {
        return Err(CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        });
    }
    // The row goes (with what it confirmed); the token is read from memory first.
    let token = plane.tokens().get(&request.gateway_id).copied();
    state
        .forget_gateway(&request.gateway_id)
        .map_err(plane_error)?;
    plane
        .notes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&request.gateway_id);
    plane.set_snapshot_owed(true);
    if let Some(keyring) = keyring
        && let Some(slot) = destination.discovery_slot
        && publish_discovery_slot_for(plane, keyring, &state, &destination, false, runtime)
    {
        state
            .finish_discovery_removal(slot, &destination.gateway_id)
            .map_err(plane_error)?;
    }
    let revoked = keyring.is_some_and(|keyring| revoke(&destination, token, keyring, runtime));
    Ok(wire::ForgetDestinationResponse {
        forgotten: true,
        revoked,
        // THE SHELL DELETES THE TOKEN IT KEEPS (#1191, E12), named by its key.
        forget_token: keyring.map(|keyring| wire::GatewayToken {
            vault_id: keyring.vault_hex(),
            gateway_id: destination.gateway_id.clone(),
            token: String::new(),
        }),
    })
}

/// The most candidates one refresh dials, and the most addresses the ledger
/// keeps for a gateway: a LAN advertises a handful of interface addresses, and
/// a list that only grows would dial its dead ones for ever.
const ADDRESS_CAP: usize = 8;

/// How long one candidate may take to answer. A browse's addresses are on the
/// LAN or nowhere, so this is far shorter than a pass's own dial.
const REFRESH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// **A paired gateway found again at new addresses** (`refresh_destination`,
/// Q-1080-D3). Each candidate is dialled over iroh authenticating the gateway's
/// 32-byte Ed25519 EndpointId and must answer `info` with this gateway's own
/// id. The ones that did are recorded first, ahead of what the ledger had; the
/// ones that did not are not recorded at all.
///
/// # Errors
/// [`CoreError::VaultMoved`] for a phone a gateway superseded; the ledger's
/// refusal.
pub fn refresh_destination(
    plane: &Plane,
    runtime: &tokio::runtime::Handle,
    request: &wire::RefreshDestinationRequest,
) -> Result<wire::RefreshDestinationResponse> {
    use centraid_gateway::client::{Client, Destination};

    let state = plane.state()?;
    let Some(destination) = state.gateway(&request.gateway_id).map_err(plane_error)? else {
        return Ok(wire::RefreshDestinationResponse::default());
    };
    // ONLY THE GATEWAY THAT PROVED A TAKEOVER is refused (E4): its row is what
    // carries the mark.
    if let Some(epoch) = destination.moved_epoch {
        return Err(CoreError::VaultMoved {
            current_epoch: epoch,
            moved_at_ms: 0,
        });
    }
    let gateway_id = link::gateway_of(&destination.gateway_id)?;
    let candidates = refresh_candidates(&request.candidates);
    let mut answered: Vec<String> = Vec::new();
    for candidate in candidates {
        let client = Client::first_contact(&Destination {
            gateway_id,
            relay_url: None,
            addrs: vec![candidate.clone()],
            custom_relay: false,
        });
        let info = runtime.block_on(async {
            tokio::time::timeout(REFRESH_TIMEOUT, client.info())
                .await
                .ok()
                .and_then(std::result::Result::ok)
        });
        if info.is_some_and(|info| info.gateway_id.hex() == destination.gateway_id) {
            answered.push(candidate);
        }
    }
    if answered.is_empty() {
        return Ok(wire::RefreshDestinationResponse {
            refreshed: false,
            addrs: destination.addrs,
        });
    }
    let addrs = merge_refreshed_addrs(answered, &destination.addrs);
    let mut renewed = destination.clone();
    renewed.addrs.clone_from(&addrs);
    if renewed.addrs != destination.addrs {
        renewed.discovery_dirty = true;
    }
    // The row is written over, and what it confirmed stays (the epoch is the same): only where
    // to reach it changed, which the directory records, so it is marked stale.
    state.add_gateway(&renewed).map_err(plane_error)?;
    Ok(wire::RefreshDestinationResponse {
        refreshed: true,
        addrs,
    })
}

/// The candidates a refresh will dial: IP socket addresses only (a name is the
/// platform's to resolve and the core never resolves one here), no duplicates,
/// and no IPv6 link-local address, which cannot be dialled without a scope the
/// advertisement does not carry. At most [`ADDRESS_CAP`].
pub(crate) fn refresh_candidates(given: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for text in given {
        let Ok(address) = text.trim().parse::<std::net::SocketAddr>() else {
            continue;
        };
        if address.port() == 0 || address.ip().is_unspecified() || address.ip().is_multicast() {
            continue;
        }
        if let std::net::IpAddr::V6(v6) = address.ip()
            && (v6.segments()[0] & 0xffc0) == 0xfe80
        {
            continue;
        }
        let canonical = address.to_string();
        if !kept.contains(&canonical) {
            kept.push(canonical);
        }
        if kept.len() == ADDRESS_CAP {
            break;
        }
    }
    kept
}

/// Merge newly answered IP socket addresses with previously recorded addresses,
/// keeping non-IP hostnames (e.g. `.local`, Tailscale DNS) within [`ADDRESS_CAP`].
pub(crate) fn merge_refreshed_addrs(answered: Vec<String>, recorded: &[String]) -> Vec<String> {
    let hostnames: Vec<String> = recorded
        .iter()
        .filter(|addr| addr.parse::<std::net::SocketAddr>().is_err() && !answered.contains(addr))
        .cloned()
        .collect();
    let mut addrs = Vec::new();
    for addr in answered {
        if !addrs.contains(&addr) {
            addrs.push(addr);
        }
    }
    for old in recorded {
        if old.parse::<std::net::SocketAddr>().is_ok() && !addrs.contains(old) {
            addrs.push(old.clone());
        }
    }
    addrs.truncate(ADDRESS_CAP.saturating_sub(hostnames.len().min(2)));
    for hostname in hostnames {
        if addrs.len() >= ADDRESS_CAP {
            break;
        }
        if !addrs.contains(&hostname) {
            addrs.push(hostname);
        }
    }
    addrs
}

/// Ask `destination` to revoke this phone's token for `vault`. Whether the
/// pinned gateway answered that the token opens nothing there now.
fn revoke(
    destination: &Gateway,
    token: Option<centraid_gateway::rules::ids::Token>,
    keyring: &Keyring,
    runtime: &tokio::runtime::Handle,
) -> bool {
    use centraid_gateway::client::ClientError;
    use centraid_gateway::rules::Refusal;
    // NO TOKEN IN MEMORY (the shell never handed one): there is nothing to revoke with.
    let Some(token) = token else {
        return false;
    };
    let vault = keyring.vault_id();
    let store = match link::GatewayStore::for_gateway(
        destination,
        token,
        keyring.vault.identity.signing(),
        runtime,
    ) {
        Ok(store) => store,
        Err(error) => {
            tracing::debug!(%error, "a forgotten gateway's store does not open");
            return false;
        }
    };
    match runtime.block_on(store.client().revoke(&vault)) {
        Ok(answer) => answer.revoked,
        Err(ClientError::Refused(Refusal::Unauthorized)) => true,
        Err(error) => {
            tracing::debug!(
                gateway = %destination.gateway_id,
                %error,
                "a forgotten gateway did not revoke this phone's token"
            );
            false
        }
    }
}

// ─── status ─────────────────────────────────────────────────────────────────

pub use status::backup_status;
pub(crate) use status::{restore_progress, restore_state};

/// THE MEMBER'S FIRST ITEM: O(1) read of `vault.first_member_item_at`.
pub(crate) fn first_item_ms(vault: &Vault) -> Option<i64> {
    centraid_vault::first_item::first_item_at(vault)
        .and_then(|at| centraid_vault::clock::parse_iso_ms(&at))
}

// ─── held whole (R4) ────────────────────────────────────────────────────────

/// Whether the paired gateway acknowledged every chunk and the manifest of each requested
/// content hash. Reads the indexed per-hash confirmation flags without dialling the gateway.
///
/// # Errors
/// [`CoreError::InvalidRequest`] for a hash that is not 32 bytes; the device state's refusal.
pub fn held_whole(
    plane: &Plane,
    keyring: &Keyring,
    request: &wire::HeldWholeRequest,
) -> Result<wire::HeldWholeResponse> {
    let state = plane.state()?;
    let (gateway_ids, held_whole) =
        if request.content_hash.is_empty() && !request.content_hashes.is_empty() {
            (Vec::new(), false)
        } else {
            let h = hash_of(&request.content_hash)?;
            let gateway_ids = status::holders(&state, &keyring.backup, &h)?;
            let held = !gateway_ids.is_empty();
            (gateway_ids, held)
        };
    let many = request
        .content_hashes
        .iter()
        .map(|raw| hash_of(raw))
        .collect::<Result<Vec<_>>>()?;
    let not_held = if many.is_empty() {
        Vec::new()
    } else {
        status::unheld(&state, &keyring.backup, &many)?
            .into_iter()
            .map(|h| h.as_bytes().to_vec())
            .collect()
    };
    Ok(wire::HeldWholeResponse {
        held_whole,
        gateway_ids,
        not_held,
    })
}

// ─── free up space ──────────────────────────────────────────────────────────

/// The library item a ref names. A shell may suffix a ref with `#<part>` for
/// one part of a single item — iOS names a Live Photo's movie
/// `<identifier>#pairedVideo` beside the still's `<identifier>` — and A20's
/// "every hash under one item" groups by the part before the `#`, so a Live
/// Photo is offered whole or not at all whichever of its halves is confirmed.
fn item_of(os_ref: &str) -> &str {
    os_ref.split('#').next().unwrap_or(os_ref)
}

/// How long a photograph stays on the phone whatever the backup holds: the full photo opens from a
/// backup device only while one is reachable, so the newest month is not offered.
pub const RECENT_PHOTO_MS: u64 = 30 * 24 * 60 * 60 * 1000;

fn is_recent_ms(made: i64, now: u64) -> bool {
    u64::try_from(made)
        .ok()
        .is_some_and(|made| now.saturating_sub(made) < RECENT_PHOTO_MS)
}

/// **The originals a member may delete from the library** (`releasable`, the
/// root's rulings A19 and A20). See `ReleasableRequest` for the rule; the
/// kept albums are `<stem>.keep-originals.json` (`crate::originals`).
///
/// # Errors
/// [`CoreError::InvalidRequest`] for a zero limit; the ledger's refusal, or a
/// vault that will not read.
pub fn releasable(
    plane: &Plane,
    vault_file: &Path,
    vault: &Vault,
    keys: &Keyring,
    request: &wire::ReleasableRequest,
) -> Result<wire::ReleasableResponse> {
    if request.limit == 0 {
        return Err(CoreError::InvalidRequest {
            detail: "a releasable request names a limit; zero is never read as \"no limit\""
                .to_owned(),
        });
    }
    let state = plane.state()?;
    let _proof = state.check_read_snapshot().map_err(plane_error)?;
    let now = u64::try_from(vault.clock().now_ms()).unwrap_or(0);
    let gateway = state
        .gateways()
        .map_err(plane_error)?
        .into_iter()
        .find(|gateway| gateway.moved_epoch.is_none());
    let checked = if let Some(gateway) = gateway {
        let fresh = gateway.checked_ms.is_some_and(|time| {
            i64::try_from(now)
                .unwrap_or(i64::MAX)
                .checked_sub(time)
                .is_some_and(|age| (0..=centraid_gateway::rules::limits::GRACE_MS).contains(&age))
        });
        fresh
            && if let (Some(checked), Some((current, _))) = (gateway.checked_head, gateway.conf) {
                state
                    .checkpoint_follows(&keys.backup, &checked, &current)
                    .map_err(plane_error)?
            } else {
                false
            }
    } else {
        false
    };
    if !checked {
        return Ok(wire::ReleasableResponse::default());
    }
    let kept_albums = crate::originals::KeptAlbums::read(vault_file)?.album_ids;
    let kept = centraid_vault::originals::never_freed(vault, &kept_albums)?;
    let mut seen = BTreeSet::new();
    let mut cursor = 0;
    let mut selected: BTreeMap<(i64, String), Vec<wire::Releasable>> = BTreeMap::new();
    let limit = usize::try_from(request.limit.min(1000)).unwrap_or(1000);
    let mut total_bytes = 0_u64;
    loop {
        let page = state.local_os_page(cursor, 200).map_err(plane_error)?;
        if page.is_empty() {
            break;
        }
        for (seq, local) in page {
            cursor = seq;
            let Some(item) = local.os_ref.as_deref().map(item_of) else {
                continue;
            };
            if !seen.insert(item.to_owned()) {
                continue;
            }
            let versions = state.local_os_item(item).map_err(plane_error)?;
            let mut owners = BTreeSet::new();
            let mut safe = true;
            for version in &versions {
                if version.edited
                    || !state.blob_confirmed(&version.hash).map_err(plane_error)?
                    || !state.blob_was_checked(&version.hash).map_err(plane_error)?
                {
                    safe = false;
                    break;
                }
                for owner in state
                    .photo_owners_for_hash(&version.hash)
                    .map_err(plane_error)?
                {
                    if !state.entity_complete(&owner).map_err(plane_error)? {
                        safe = false;
                        break;
                    }
                    owners.insert(owner);
                }
            }
            if !safe {
                continue;
            }
            let mut group = Vec::new();
            let mut priority = i64::MAX;
            for owner in owners {
                let required = state
                    .owner_blobs(&owner)
                    .map_err(plane_error)?
                    .into_iter()
                    .filter(|(_, _, _, slot)| slot == "blob" || slot == "motion")
                    .collect::<Vec<_>>();
                let mut candidate = Vec::new();
                let mut age = i64::MAX;
                for (hash, size, media_type, _) in required {
                    let Some(row) = state.blob_row(&hash).map_err(plane_error)? else {
                        candidate.clear();
                        break;
                    };
                    if kept.contains(&hash.to_hex())
                        || !row.gateway_confirmed
                        || !state.blob_was_checked(&hash).map_err(plane_error)?
                        || is_recent_ms(row.priority_ts_ms, now)
                    {
                        candidate.clear();
                        break;
                    }
                    let Some(version) = versions.iter().find(|v| v.hash == hash && !v.edited)
                    else {
                        candidate.clear();
                        break;
                    };
                    age = age.min(row.priority_ts_ms);
                    candidate.push(wire::Releasable {
                        content_hash: hash.as_bytes().to_vec(),
                        os_ref: version.os_ref.clone().unwrap_or_default(),
                        size,
                        media_type,
                    });
                }
                if candidate.len() > group.len() {
                    group = candidate;
                    priority = age
                }
            }
            if group.is_empty() {
                continue;
            }
            total_bytes = group
                .iter()
                .fold(total_bytes, |n, item| n.saturating_add(item.size));
            selected.insert((priority, item.to_owned()), group);
            let count: usize = selected.values().map(Vec::len).sum();
            if count > limit && selected.len() > 1 {
                selected.pop_last();
            }
        }
    }
    let items: Vec<_> = selected.into_values().flatten().collect();
    Ok(wire::ReleasableResponse { items, total_bytes })
}

/// The most refs one `roll_refs` page answers.
pub const MAX_ROLL_REFS: usize = 200;

/// **THE LIBRARY REFS THIS PHONE KNOWS** (`roll_refs`, #1219): every library ref the ledger holds,
/// in order, a bounded page at a time, for a shell that re-checks them against the library.
///
/// # Errors
/// The ledger's refusal.
pub fn roll_refs(plane: &Plane, request: &wire::RollRefsRequest) -> Result<wire::RollRefsResponse> {
    let limit = match usize::try_from(request.limit) {
        Ok(0) | Err(_) => MAX_ROLL_REFS,
        Ok(limit) => limit.min(MAX_ROLL_REFS),
    };
    let state = plane.state()?;
    let refs = state
        .os_refs_after(&request.after, limit as u32)
        .map_err(plane_error)?;
    let next = if refs.len() == limit {
        refs.last().cloned().unwrap_or_default()
    } else {
        String::new()
    };
    Ok(wire::RollRefsResponse {
        os_refs: refs,
        next,
    })
}

/// The most hashes one `library_refs` request may name.
pub const MAX_LIBRARY_REFS: usize = 200;

/// **WHICH LIBRARY ITEMS HOLD THESE ORIGINALS** (`library_refs`, #1219). Every ledger row whose
/// bytes live in the operating system's library under one of the hashes asked, whole library
/// parts and nothing else: a read of the device state, no gateway.
///
/// # Errors
/// [`CoreError::InvalidRequest`] for more than [`MAX_LIBRARY_REFS`] hashes or one that is not 32
/// bytes; the ledger's refusal, or a vault that will not read.
pub fn library_refs(
    plane: &Plane,
    _vault: &Vault,
    request: &wire::LibraryRefsRequest,
) -> Result<wire::LibraryRefsResponse> {
    if request.content_hashes.len() > MAX_LIBRARY_REFS {
        return Err(CoreError::InvalidRequest {
            detail: format!("a library refs request names at most {MAX_LIBRARY_REFS} hashes"),
        });
    }
    let state = plane.state()?;
    let mut items = Vec::new();
    for raw in &request.content_hashes {
        let hash = hash_of(raw)?;
        for local in state.local_all(&hash).map_err(plane_error)? {
            if local.source != LocalSource::Os {
                continue;
            }
            let Some(os_ref) = local.os_ref.clone() else {
                continue;
            };
            let row = state.blob_row(&hash).map_err(plane_error)?;
            items.push(wire::Releasable {
                content_hash: raw.clone(),
                os_ref,
                size: row.map_or(0, |row| row.size),
                media_type: state
                    .blob_media_type(&hash)
                    .map_err(plane_error)?
                    .unwrap_or_default(),
            });
        }
    }
    Ok(wire::LibraryRefsResponse { items })
}

/// **The library items the member deleted** (`released`). Their bytes are no
/// longer on this phone: the ledger forgets them in the library, and a grid
/// is told through the ordinary change event, so it draws them as fetchable.
/// Answers the asset ids that changed, for the caller to announce.
///
/// # Errors
/// [`CoreError::InvalidRequest`] for a hash that is not 32 bytes; the
/// ledger's refusal, or a vault that will not read.
pub fn released(
    plane: &Plane,
    vault: &Vault,
    request: &wire::ReleasedRequest,
) -> Result<(wire::ReleasedResponse, Vec<String>)> {
    let ledger = plane.state()?;
    let mut recorded = 0_u32;
    let mut gone: BTreeSet<String> = BTreeSet::new();
    let mut locators = BTreeSet::new();
    for item in &request.locators {
        if item.os_ref.is_empty() {
            return Err(CoreError::InvalidRequest {
                detail: "a released library item needs its identifier".to_owned(),
            });
        }
        locators.insert((hash_of(&item.content_hash)?, item.os_ref.clone()));
    }
    for (hash, os_ref) in locators {
        if ledger
            .forget_local_ref(&hash, LocalSource::Os, Some(&os_ref))
            .map_err(plane_error)?
        {
            recorded = recorded.saturating_add(1);
            gone.insert(hash.to_hex());
        }
    }
    let assets =
        centraid_vault::originals::assets_for_hashes(vault, &gone.into_iter().collect::<Vec<_>>())?;
    Ok((wire::ReleasedResponse { recorded }, assets))
}

/// The most refs one `library_assets` request may name.
pub const MAX_LIBRARY_ASSET_REFS: usize = 100;

/// **WHICH ASSET A LIBRARY ITEM WAS BACKED UP AS** (`library_assets`, #1127,
/// A20). See `LibraryAssetsRequest` for the rule: the item most recently staged
/// under a ref, and only if a live asset wraps its bytes.
///
/// # Errors
/// [`CoreError::InvalidRequest`] for more refs than
/// [`MAX_LIBRARY_ASSET_REFS`] or a hash the ledger holds that is not 32 bytes;
/// the ledger's refusal, or a vault that will not read.
pub fn library_assets(
    plane: &Plane,
    vault: &Vault,
    request: &wire::LibraryAssetsRequest,
) -> Result<wire::LibraryAssetsResponse> {
    if request.os_ref.len() > MAX_LIBRARY_ASSET_REFS {
        return Err(CoreError::InvalidRequest {
            detail: format!("a library_assets request names at most {MAX_LIBRARY_ASSET_REFS} refs"),
        });
    }
    let wanted: BTreeSet<&str> = request
        .os_ref
        .iter()
        .map(String::as_str)
        .filter(|os_ref| !os_ref.is_empty())
        .collect();
    if wanted.is_empty() {
        return Ok(wire::LibraryAssetsResponse::default());
    }
    let state = plane.state()?;
    let mut newest = BTreeMap::new();
    for reference in wanted {
        if let Some(local) = state.latest_local_for_ref(reference).map_err(plane_error)? {
            newest.insert(reference, local);
        }
    }
    let hashes: Vec<String> = newest.values().map(|local| local.hash.to_hex()).collect();
    let live: BTreeMap<String, String> =
        centraid_vault::originals::live_assets_for_hashes(vault, &hashes)?
            .into_iter()
            .collect();
    let items = newest
        .into_iter()
        .filter_map(|(os_ref, local)| {
            let asset_id = live.get(&local.hash.to_hex())?;
            Some(wire::LibraryAsset {
                os_ref: os_ref.to_owned(),
                asset_id: asset_id.clone(),
                content_hash: local.hash.as_bytes().to_vec(),
            })
        })
        .collect();
    Ok(wire::LibraryAssetsResponse { items })
}

#[cfg(test)]
mod asked_tests {
    /// **THE TAP IS HELD FOR EXACTLY AS LONG AS ITS PASS** (#1080, the
    /// simulator smoke): the status read follows a running "Back up now", and
    /// a pass that ends on any path stops being one.
    #[test]
    fn the_members_tap_is_held_for_exactly_its_pass() {
        let plane = super::Plane::of(std::path::Path::new("vault.db"));
        assert!(!plane.asking(), "no pass runs on a fresh plane");
        let asked = plane.ask();
        assert!(plane.asking());
        drop(asked);
        assert!(!plane.asking(), "a pass that ended is not still asking");
    }
}

#[cfg(test)]
mod first_item_tests {
    use std::sync::Arc;

    use centraid_vault::Principal;
    use centraid_vault::clock::{Clock, FixedClock, SeededIds};
    use centraid_vault::commands::{Command, CommandStatus, Registry};
    use serde_json::json;

    fn note(
        vault: &centraid_vault::Vault,
        registry: &Registry,
        principal: &Principal,
        title: &str,
    ) {
        let outcome = vault
            .execute(
                registry,
                principal,
                &Command::new(
                    "note.create",
                    json!({"title": title, "body": "Typed note body"}),
                ),
            )
            .expect("typed note creation executes");
        assert_eq!(outcome.status, CommandStatus::Executed, "{outcome:?}");
        assert!(outcome.output["id"].as_str().is_some(), "{outcome:?}");
    }

    /// **THE STATUS'S `first_item_ms`**: only the starter notes and the founding person give none;
    /// the member's first note gives its own time.
    #[test]
    fn the_first_item_is_the_first_note_in_milliseconds_and_never_a_starter() {
        let dir = tempfile::tempdir().expect("a directory");
        let clock = Arc::new(FixedClock::at(
            centraid_vault::clock::parse_iso_ms("2026-01-01T00:00:00.000Z").unwrap(),
        ));
        let vault = centraid_vault::Vault::create_with(
            dir.path().join("vault.db"),
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new("first-item-core")),
        )
        .expect("a vault");
        vault.found("Test", "Test Owner").expect("founded");
        let registry = Registry::with_system_commands().expect("the command registry");
        let principal = Principal::owner("test-device");
        for (index, (title, body)) in crate::starters::NOTES.iter().enumerate() {
            clock.set_ms(
                centraid_vault::clock::parse_iso_ms(if index == 0 {
                    "2026-01-01T00:00:00.000Z"
                } else {
                    "2026-01-01T00:00:01.000Z"
                })
                .unwrap(),
            );
            let outcome = vault
                .execute(
                    &registry,
                    &principal,
                    &Command::teaching_starter_note(json!({"title": title, "body": body})),
                )
                .expect("trusted teaching starter executes");
            assert_eq!(outcome.status, CommandStatus::Executed, "{outcome:?}");
            assert!(outcome.output["id"].as_str().is_some(), "{outcome:?}");
        }
        assert_eq!(super::first_item_ms(&vault), None);
        clock.set_ms(centraid_vault::clock::parse_iso_ms("2026-02-03T04:05:06.000Z").unwrap());
        note(&vault, &registry, &principal, "Groceries");
        let expected = clock.now_ms();
        clock.set_ms(centraid_vault::clock::parse_iso_ms("2026-03-01T00:00:00.000Z").unwrap());
        note(&vault, &registry, &principal, "Later");
        assert_eq!(super::first_item_ms(&vault), Some(expected));
    }

    #[test]
    fn a_teaching_note_becomes_member_content_on_real_edit_and_undo_restores_its_marker() {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = centraid_vault::Vault::create_with(
            dir.path().join("vault.db"),
            Box::new(FixedClock::frozen()),
            Box::new(SeededIds::new("teaching-starter-edit")),
        )
        .expect("a vault");
        vault.found("Test", "Test Owner").expect("founded");
        let registry = Registry::with_system_commands().expect("the registry");
        let principal = Principal::owner("test-device");
        let written = crate::starters::write(&vault, &registry, &principal);
        assert!(written.is_whole(), "starter writes: {:?}", written.refused);

        let reader =
            centraid_domain::read::Reader::open(vault.path()).expect("the typed reader opens");
        let starter = reader
            .run(
                &centraid_domain::apps::entity::TITLES_BY_KIND_PAGE,
                &centraid_domain::read::Args::new().text("kind", "note"),
            )
            .expect("the typed title read finds the starter");
        let id = starter
            .rows
            .iter()
            .find(|row| row.title == crate::starters::NOTES[0].0)
            .expect("the trusted starter is stored")
            .id
            .clone();
        let detail = reader
            .run(
                &centraid_domain::apps::notes::BY_ID,
                &centraid_domain::read::Args::new().text("id", &id),
            )
            .expect("the typed note read succeeds");
        assert_eq!(detail.rows[0].body, crate::starters::NOTES[0].1);
        assert_eq!(super::first_item_ms(&vault), None);

        let noop = vault
            .execute(
                &registry,
                &principal,
                &Command::new(
                    "note.edit",
                    json!({"id":id,"body":crate::starters::NOTES[0].1}),
                ),
            )
            .expect("no-op note edit");
        assert_eq!(noop.status, CommandStatus::Executed);
        assert!(
            noop.settled_entities.is_empty(),
            "a no-op has no settled receipt"
        );
        assert_eq!(super::first_item_ms(&vault), None);

        let edit = vault
            .execute(
                &registry,
                &principal,
                &Command::new("note.edit", json!({"id":id,"body":"My own words"})),
            )
            .expect("real note edit");
        assert_eq!(edit.status, CommandStatus::Executed);
        let settled = edit
            .settled_entities
            .iter()
            .find(|entity| entity.id == id && !entity.created)
            .expect("the edit receipt is transaction-settled");
        let expected_rev = settled.revision_head;
        assert!(expected_rev >= 1);
        assert!(super::first_item_ms(&vault).is_some());

        let undone = vault
            .execute(
                &registry,
                &principal,
                &Command::new(
                    "history.restore_many",
                    json!({"items":[{"id":id,"seq":expected_rev,"expected_rev":expected_rev}]}),
                ),
            )
            .expect("guarded inverse");
        assert_eq!(undone.status, CommandStatus::Executed);
        let restored = reader
            .run(
                &centraid_domain::apps::notes::BY_ID,
                &centraid_domain::read::Args::new().text("id", &id),
            )
            .expect("starter state is restored");
        assert_eq!(restored.rows[0].body, crate::starters::NOTES[0].1);
        assert_eq!(super::first_item_ms(&vault), None);
    }
}

#[cfg(test)]
mod item_tests {
    #[test]
    fn a_live_photo_is_one_item_under_both_its_refs() {
        assert_eq!(super::item_of("ABC-123"), "ABC-123");
        assert_eq!(super::item_of("ABC-123#pairedVideo"), "ABC-123");
        assert_eq!(
            super::item_of("content://media/external/images/media/42"),
            "content://media/external/images/media/42"
        );
    }
}

#[cfg(test)]
mod refresh_tests {
    fn given(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    /// **THE CORE DIALS IP SOCKET ADDRESSES AND NOTHING ELSE** (Q-1080-D3): a
    /// name is the platform's to resolve, a link-local IPv6 address cannot be
    /// dialled without a scope, and the list is bounded.
    #[test]
    fn only_dialable_ip_addresses_are_candidates() {
        let kept = super::refresh_candidates(&given(&[
            "192.168.1.44:7443",
            " 192.168.1.44:7443 ",
            "[2001:db8::7]:7443",
            "[fe80::1]:7443",
            "laptop.local:7443",
            "192.168.1.44",
            "192.168.1.44:0",
            "0.0.0.0:7443",
            "224.0.0.251:5353",
            "",
        ]));
        assert_eq!(kept, given(&["192.168.1.44:7443", "[2001:db8::7]:7443"]));
        let many: Vec<String> = (1..=20).map(|n| format!("10.0.0.{n}:7443")).collect();
        assert_eq!(super::refresh_candidates(&many).len(), super::ADDRESS_CAP);
    }

    #[test]
    fn merge_refreshed_addrs_preserves_hostnames_within_cap() {
        let answered = (1..=8).map(|n| format!("10.0.0.{n}:8443")).collect();
        let recorded = given(&[
            "192.168.1.9:8443",
            "nas.tailnet.ts.net:8443",
            "desk.local:8443",
        ]);
        let merged = super::merge_refreshed_addrs(answered, &recorded);
        assert_eq!(merged.len(), super::ADDRESS_CAP);
        assert!(merged.contains(&"nas.tailnet.ts.net:8443".to_owned()));
        assert!(merged.contains(&"desk.local:8443".to_owned()));
        assert_eq!(
            merged
                .iter()
                .filter(|addr| addr.parse::<std::net::SocketAddr>().is_ok())
                .count(),
            super::ADDRESS_CAP - 2
        );
    }
}

#[cfg(test)]
mod recent_photo_tests {
    use super::{RECENT_PHOTO_MS, is_recent_ms};

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn a_photo_inside_thirty_days_is_recent_and_older_or_undated_ones_are_not() {
        assert!(is_recent_ms((NOW - 1) as i64, NOW));
        assert!(is_recent_ms((NOW - RECENT_PHOTO_MS + 1) as i64, NOW));
        assert!(!is_recent_ms((NOW - RECENT_PHOTO_MS) as i64, NOW));
        assert!(!is_recent_ms((NOW - 2 * RECENT_PHOTO_MS) as i64, NOW));
        assert!(!is_recent_ms(0, NOW));
        assert!(!is_recent_ms(-1, NOW));
    }
}
