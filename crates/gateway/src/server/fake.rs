//! A GATEWAY A PERSON CAN PAIR A PHONE WITH, THAT ANSWERS ONE NAMED CONDITION (#1273).
//!
//! The real gateway's rules, store and QUIC server (through [`crate::server::harness`]), on an
//! address a phone or an emulator can dial, printing what `pair` prints. A [`Condition`] only
//! sets a knob a test could set, cuts the cable, or signs a claim with the vault's own key: the
//! phone always has a real protocol conversation, never a flag in the shipped binary. Nothing
//! here is reachable without the `test-harness` feature, and `cargo xtask rules` fails if the
//! gateway a member runs could link it.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use ed25519_dalek::SigningKey;

use crate::rules::ids::{Name, VaultId};
use crate::rules::payload::PairPayload;
use crate::rules::short_code::ShortCode;
use crate::server::harness::{self, Spawned};
use crate::server::serve::Advertisement;
use crate::server::{Announcer, OpenError, addrs, report, system_now_ms};

/// Copy a data directory the gateway is not serving to `to`, replacing what is there: yesterday's
/// disk.
///
/// # Errors
///
/// If a file cannot be read or written.
pub fn keep_copy(data_dir: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    copy_tree(data_dir, to)
}

/// Put a copy made by [`keep_copy`] back as the data directory a gateway is not serving: the
/// machine restored from an older backup of itself.
///
/// # Errors
///
/// If a file cannot be read, removed or written.
pub fn put_back(data_dir: &Path, from: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(data_dir)? {
        let path = entry?.path();
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
    }
    copy_tree(from, data_dir)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// What the gateway does once it is armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    /// Nothing: a gateway that keeps every promise.
    Healthy,
    /// Answers `Info` as a gateway nobody updated.
    TooOld,
    /// Refuses uploads as over its size limit.
    TooLarge,
    /// Refuses uploads for want of room.
    Full,
    /// Another phone claims the vault, signed by the vault's own key.
    MovedOn,
    /// Goes dark: every connection is cut and every new one refused.
    Failed,
    /// Flips one bit of the first piece it stores.
    Damaged,
    /// Holds a backup a newer Centraid made: its newest root says a newer schema.
    RestoreNewer,
    /// Holds a backup no snapshot of which opens: every snapshot's root rotted on disk.
    RestoreNone,
    /// Holds a backup whose newest root rotted and an older one that opens.
    RestoreOlder,
    /// Answers every read late, so a restore stays on its records.
    RestoreRecords,
    /// Answers reads of big pieces late, so a restore stays on its photos.
    RestorePhotos,
    /// Serves a data directory that a copy of an earlier moment can replace.
    RolledBack,
}

impl Condition {
    /// Every condition, in the order the docs list them.
    pub const ALL: [Self; 13] = [
        Self::Healthy,
        Self::TooOld,
        Self::TooLarge,
        Self::Full,
        Self::MovedOn,
        Self::Failed,
        Self::Damaged,
        Self::RestoreNewer,
        Self::RestoreNone,
        Self::RestoreOlder,
        Self::RestoreRecords,
        Self::RestorePhotos,
        Self::RolledBack,
    ];

    /// The word on the command line.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::TooOld => "too-old",
            Self::TooLarge => "too-large",
            Self::Full => "full",
            Self::MovedOn => "moved-on",
            Self::Failed => "failed",
            Self::Damaged => "damaged",
            Self::RestoreNewer => "restore-newer",
            Self::RestoreNone => "restore-none",
            Self::RestoreOlder => "restore-older",
            Self::RestoreRecords => "restore-records",
            Self::RestorePhotos => "restore-photos",
            Self::RolledBack => "rolled-back",
        }
    }

    /// The condition a command-line word names.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|condition| condition.name() == word)
    }

    /// Whether the condition needs the vault's own key to be produced.
    #[must_use]
    pub const fn needs_vault_key(self) -> bool {
        matches!(self, Self::MovedOn | Self::RestoreNewer)
    }

    /// How long a frame must be to count as a big piece unless told otherwise: every frame for
    /// the refusals, and for a rot a piece as long as a photo's, so the first record piece (which
    /// no read-back samples) is left alone.
    #[must_use]
    pub const fn default_big_bytes(self) -> u64 {
        match self {
            Self::Damaged | Self::RestorePhotos => 100_000,
            _ => 0,
        }
    }

    /// When the condition starts unless told otherwise: after the first backup a phone makes
    /// there, so the member has a good backup to be told about. A rotted piece has to be on disk
    /// before that backup's read-back, so it starts at once.
    #[must_use]
    pub const fn default_arm(self) -> Arm {
        match self {
            Self::Damaged
            | Self::RestoreNewer
            | Self::RestoreNone
            | Self::RestoreOlder
            | Self::RestoreRecords
            | Self::RestorePhotos
            | Self::RolledBack => Arm::Now,
            _ => Arm::FirstBackup,
        }
    }
}

/// When a [`Condition`] starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm {
    /// As soon as the gateway serves.
    Now,
    /// When a phone has paired.
    Paired,
    /// When a phone's first head is stored.
    FirstBackup,
}

impl Arm {
    /// The word on the command line.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "now" => Some(Self::Now),
            "paired" => Some(Self::Paired),
            "first-backup" => Some(Self::FirstBackup),
            _ => None,
        }
    }
}

/// How far a condition has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// No phone has paired.
    Unpaired,
    /// A phone paired and has not stored a head.
    Paired,
    /// A phone stored its first head; the condition is not in force yet.
    Backed,
    /// The condition is in force.
    Armed,
}

type Resealer = dyn Fn(&Name, &[u8]) -> Result<(Name, Vec<u8>), String> + Send + Sync;

/// What a newer Centraid does to a backup's root: given the root's name and sealed bytes, the name
/// and sealed bytes of the same root saying a newer schema. It needs the vault's backup keys, which
/// this crate does not link, so whoever runs the fake brings it.
#[derive(Clone)]
pub struct Reseal(pub std::sync::Arc<Resealer>);

impl core::fmt::Debug for Reseal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("Reseal")
    }
}

/// What to serve.
#[derive(Debug, Clone)]
pub struct Options {
    pub condition: Condition,
    pub arm: Arm,
    /// Where to listen; port `0` takes any.
    pub bind: SocketAddr,
    /// Addresses the pairing payload lists first, as `serve --announce`.
    pub announce: Vec<String>,
    /// The vault's identity key, for the conditions that act as the member's other device.
    pub vault_key: Option<SigningKey>,
    /// How long a frame must be to count as a big piece: the length over which `too-large` and
    /// `full` refuse and from which `damaged` rots one. `0` refuses every frame; see
    /// [`Condition::default_big_bytes`].
    pub big_bytes: u64,
    /// For the conditions that slow reads: how long each read waits, in milliseconds.
    pub delay_ms: u64,
    /// For `restore-newer`: how a newer Centraid writes the root.
    pub reseal: Option<Reseal>,
    /// What this gateway calls itself.
    pub name: String,
}

impl Options {
    /// A gateway on the loopback with the condition's own start.
    #[must_use]
    pub fn new(condition: Condition) -> Self {
        Self {
            condition,
            arm: condition.default_arm(),
            bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            announce: Vec::new(),
            vault_key: None,
            big_bytes: condition.default_big_bytes(),
            delay_ms: 4_000,
            reseal: None,
            name: "Fake gateway".to_owned(),
        }
    }
}

/// Why a fake gateway would not start.
#[derive(Debug, thiserror::Error)]
pub enum FakeError {
    #[error("{0}")]
    Open(#[from] OpenError),
    #[error("{0} needs the vault's recovery words or dev seed (--words, --seed)")]
    NeedsVaultKey(&'static str),
    #[error("{0}")]
    Gateway(String),
}

/// A running fake gateway.
pub struct Fake {
    spawned: Spawned,
    options: Options,
    armed: AtomicBool,
    announce: Vec<String>,
}

impl core::fmt::Debug for Fake {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Fake")
            .field("condition", &self.options.condition)
            .field("armed", &self.armed.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl Fake {
    /// Serve `options.condition` over `data_dir`.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if the directory will not open, the address will not bind, or the condition
    /// needs a vault key it was not given.
    pub async fn start(
        data_dir: &Path,
        options: Options,
        announcer: Option<Announcer>,
    ) -> Result<Self, FakeError> {
        if options.condition.needs_vault_key() && options.vault_key.is_none() {
            return Err(FakeError::NeedsVaultKey(options.condition.name()));
        }
        let spawned =
            harness::spawn_running(data_dir, announcer, options.bind, system_now_ms()).await?;
        spawned.shared().set_label(options.name.clone());
        let port = spawned.addr.port();
        let announce = options
            .announce
            .iter()
            .filter_map(|entry| addrs::normalize_announce(entry, port))
            .collect();
        let fake = Self {
            spawned,
            options,
            armed: AtomicBool::new(false),
            announce,
        };
        fake.step().await?;
        Ok(fake)
    }

    /// The gateway under the condition.
    #[must_use]
    pub const fn gateway(&self) -> &Spawned {
        &self.spawned
    }

    /// What was asked for.
    #[must_use]
    pub const fn options(&self) -> &Options {
        &self.options
    }

    /// Whether the condition is in force.
    #[must_use]
    pub fn armed(&self) -> bool {
        self.armed.load(Ordering::SeqCst)
    }

    /// A fresh pairing payload and its short code: what `pair` mints.
    ///
    /// # Panics
    ///
    /// If the gateway's state cannot be written.
    #[must_use]
    pub fn mint_pairing(&self) -> (PairPayload, ShortCode) {
        let mut payload = self
            .spawned
            .shared()
            .payload(
                addrs::advertised_with(self.spawned.addr, &self.announce),
                None,
            )
            .unwrap_or_else(|fault| panic!("the fake could not mint a payload: {fault}"));
        payload.relay_custom = Some(false);
        let code = self
            .spawned
            .shared()
            .mint_short_code()
            .unwrap_or_else(|fault| panic!("the fake could not mint a short code: {fault}"));
        (payload, code)
    }

    /// The lines `pair` prints for `payload` and `code`.
    #[must_use]
    pub fn pairing_lines(payload: &PairPayload, code: &ShortCode) -> Vec<String> {
        report::payload_lines(payload, code)
    }

    /// Advertise `code` on the local network the way `serve` does, so a phone on it can pair by
    /// typing the short code.
    ///
    /// # Errors
    ///
    /// If the responder cannot start.
    pub fn advertise_short_code(
        &self,
        payload: &PairPayload,
        code: &ShortCode,
        host: &str,
    ) -> Result<Advertisement, mdns_sd::Error> {
        Advertisement::start_short_code(
            code,
            &code.seal_pair_payload(payload, crate::client::pkarr::current_hour()),
            host,
            self.spawned.addr.port(),
        )
    }

    /// Where the phone has got to: the vault, its writer epoch and the manifest its head names.
    fn progress(&self) -> Result<Option<(VaultId, u64, Option<Name>)>, FakeError> {
        let pairings = self
            .spawned
            .shared()
            .rules(|gateway| gateway.pairings())
            .map_err(|fault| FakeError::Gateway(fault.to_string()))?;
        Ok(pairings.first().map(|pairing| {
            (
                pairing.vault.vault,
                pairing.vault.writer_epoch,
                pairing.head.as_ref().map(|head| head.name),
            )
        }))
    }

    /// Look at what the phone has done and put the condition in force when its time has come.
    /// Called again and again by whoever runs the gateway; it never waits.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if the gateway's state cannot be read, or a claim is refused.
    pub async fn step(&self) -> Result<Stage, FakeError> {
        if self.armed() {
            return Ok(Stage::Armed);
        }
        let progress = self.progress()?;
        let stage = match &progress {
            None => Stage::Unpaired,
            Some((_, _, None)) => Stage::Paired,
            Some((_, _, Some(_))) => Stage::Backed,
        };
        let due = match self.options.arm {
            Arm::Now => true,
            Arm::Paired => stage != Stage::Unpaired,
            Arm::FirstBackup => stage == Stage::Backed,
        };
        if !due {
            return Ok(stage);
        }
        self.arm(progress).await?;
        self.armed.store(true, Ordering::SeqCst);
        Ok(Stage::Armed)
    }

    async fn arm(&self, progress: Option<(VaultId, u64, Option<Name>)>) -> Result<(), FakeError> {
        let knobs = self.spawned.shared().store().knobs();
        match self.options.condition {
            Condition::Healthy => {}
            Condition::TooOld => knobs.answer_protocol(1),
            Condition::TooLarge => {
                knobs.refuse_frames_over(self.options.big_bytes);
                self.spawned.refuse_as_too_large(true);
            }
            Condition::Full => {
                knobs.refuse_frames_over(self.options.big_bytes);
                self.spawned.fill_disk(true);
            }
            Condition::Failed => self.spawned.cut_cable(),
            Condition::Damaged => knobs.rot_first_object_over(self.options.big_bytes.max(1)),
            Condition::RestoreNone => self.rot_snapshots(progress.as_ref(), usize::MAX)?,
            Condition::RestoreOlder => self.rot_snapshots(progress.as_ref(), 1)?,
            Condition::RestoreRecords | Condition::RestorePhotos => {
                self.slow(self.options.big_bytes, self.options.delay_ms);
            }
            Condition::RolledBack => {}
            Condition::RestoreNewer => self.newer_head(progress.as_ref()).await?,
            Condition::MovedOn => {
                let (Some(key), Some((vault, epoch, head))) =
                    (self.options.vault_key.as_ref(), progress)
                else {
                    return Err(FakeError::Gateway(
                        "a phone has to pair before another one can take the vault".to_owned(),
                    ));
                };
                if VaultId::from_bytes(key.verifying_key().to_bytes()) != vault {
                    return Err(FakeError::Gateway(
                        "the recovery words or seed are not the paired phone's vault".to_owned(),
                    ));
                }
                let client = self.spawned.first_contact();
                harness::pair_claim(&client, key, "Another phone", epoch + 1, head)
                    .await
                    .map_err(|error| FakeError::Gateway(error.to_string()))?;
            }
        }
        Ok(())
    }

    /// Answer every read of an object over `over` bytes only after `delay_ms`; `0` for the delay
    /// lets them through again.
    pub fn slow(&self, over: u64, delay_ms: u64) {
        self.spawned
            .shared()
            .store()
            .knobs()
            .slow_reads(over, delay_ms);
    }

    /// Put a head over the newest snapshot whose root says a newer schema, signed as the vault's
    /// other device would: the same snapshot in every other way.
    async fn newer_head(
        &self,
        progress: Option<&(VaultId, u64, Option<Name>)>,
    ) -> Result<(), FakeError> {
        use crate::rules::ids::Digest;
        use crate::rules::signing::{HeadFields, sign_head};
        use crate::rules::wire::SetHead;

        let (Some(key), Some(reseal), Some((vault, epoch, Some(head)))) = (
            self.options.vault_key.as_ref(),
            self.options.reseal.as_ref(),
            progress,
        ) else {
            return Err(FakeError::Gateway(
                "this data directory holds no backup: back a phone up to it first (condition healthy)"
                    .to_owned(),
            ));
        };
        if VaultId::from_bytes(key.verifying_key().to_bytes()) != *vault {
            return Err(FakeError::Gateway(
                "the recovery words or seed are not the backed-up phone's vault".to_owned(),
            ));
        }
        let fault = |text: String| FakeError::Gateway(text);
        let record = self
            .spawned
            .shared()
            .rules(|gateway| gateway.pairings())
            .map_err(|error| fault(error.to_string()))?
            .into_iter()
            .find(|pairing| pairing.vault.vault == *vault)
            .and_then(|pairing| pairing.head)
            .ok_or_else(|| fault("the gateway holds no head for this vault".to_owned()))?;
        let (path, offset, size) = self
            .spawned
            .object_slice(vault, head)
            .map_err(|error| fault(error.to_string()))?;
        let mut object =
            vec![0_u8; usize::try_from(size).map_err(|error| fault(error.to_string()))?];
        {
            use std::io::{Read as _, Seek as _, SeekFrom};
            let mut file = std::fs::File::open(path).map_err(|error| fault(error.to_string()))?;
            file.seek(SeekFrom::Start(offset))
                .and_then(|_| file.read_exact(&mut object))
                .map_err(|error| fault(error.to_string()))?;
        }
        let (name, newer) = (reseal.0)(head, &object).map_err(fault)?;
        let claimed = harness::pair_claim(
            &self.spawned.first_contact(),
            key,
            "A newer Centraid",
            epoch + 1,
            Some(*head),
        )
        .await
        .map_err(|error| fault(error.to_string()))?;
        let writer = self.spawned.client(claimed.token);
        harness::put(&writer, vault, &name, &Digest::of(&newer), newer)
            .await
            .map_err(|error| fault(error.to_string()))?;
        let generation = record.generation + 1;
        let fields = HeadFields {
            epoch: claimed.epoch,
            generation,
            writes: record.writes,
            taken_at_ms: record.taken_at_ms,
            manifest: name,
            prev: Some(*head),
        };
        writer
            .set_head(
                vault,
                &SetHead {
                    name,
                    prev: Some(*head),
                    taken_at_ms: record.taken_at_ms,
                    generation,
                    writes: record.writes,
                    signature: sign_head(key, &self.spawned.gateway_id, &fields),
                },
            )
            .await
            .map_err(|error| fault(error.to_string()))?;
        Ok(())
    }

    /// Refuse every upload for want of room, so a pass that finds the head gone backwards cannot
    /// mend it and the device keeps reading as rolled back.
    pub fn refuse_uploads(&self) {
        let knobs = self.spawned.shared().store().knobs();
        knobs.refuse_frames_over(0);
        self.spawned.fill_disk(true);
    }

    /// Let go of whatever slows or refuses: reads answer at once and uploads are taken again.
    pub fn release(&self) {
        self.slow(0, 0);
        self.spawned.fill_disk(false);
    }

    /// Flip a bit in the root of the newest `count` snapshots the vault holds, on disk.
    fn rot_snapshots(
        &self,
        progress: Option<&(VaultId, u64, Option<Name>)>,
        count: usize,
    ) -> Result<(), FakeError> {
        use crate::rules::state::State as _;

        let Some((vault, _, Some(_))) = progress else {
            return Err(FakeError::Gateway(
                "this data directory holds no backup: back a phone up to it first (condition healthy)"
                    .to_owned(),
            ));
        };
        let mut snapshots = self
            .spawned
            .shared()
            .rules(|gateway| Ok(gateway.state.snapshots(vault, None, 1000)?))
            .map_err(|fault| FakeError::Gateway(fault.to_string()))?;
        snapshots.sort_by_key(|snapshot| std::cmp::Reverse(snapshot.taken_at_ms));
        if count == 1 && snapshots.len() < 2 {
            return Err(FakeError::Gateway(
                "this data directory holds one snapshot: make an edit on the phone and back up again, then stop and run this"
                    .to_owned(),
            ));
        }
        for snapshot in snapshots.iter().take(count) {
            self.spawned
                .corrupt(vault, &snapshot.name)
                .map_err(|error| FakeError::Gateway(error.to_string()))?;
        }
        Ok(())
    }

    /// What the operator reads when the condition comes into force.
    #[must_use]
    pub fn armed_line(&self) -> String {
        let what = match self.options.condition {
            Condition::Healthy => "serving normally",
            Condition::TooOld => "answering as a gateway that was never updated",
            Condition::TooLarge => "refusing uploads as over its size limit",
            Condition::Full => "refusing uploads: no room left",
            Condition::MovedOn => "another phone took the vault",
            Condition::Failed => "gone dark: refusing every connection",
            Condition::Damaged => "the first piece stored will have a bit flipped on disk",
            Condition::RestoreNewer => "the newest backup was made by a newer Centraid",
            Condition::RestoreNone => "every snapshot's root rotted: no backup here will open",
            Condition::RestoreOlder => "the newest snapshot's root rotted; an older one opens",
            Condition::RestoreRecords => {
                "every read answers late: a restore lingers on its records"
            }
            Condition::RestorePhotos => {
                "reads of big pieces answer late: a restore lingers on its photos"
            }
            Condition::RolledBack => "serving; a data directory copy can replace it",
        };
        format!("condition {}: {what}", self.options.condition.name())
    }

    /// Stop serving.
    pub async fn shutdown(self) {
        self.spawned.shutdown().await;
    }
}
