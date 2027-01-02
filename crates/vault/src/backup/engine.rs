use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use centraid_media::sealed::{
    self, BackupKeys, BlobManifest, Class, Name, PlaintextHash, RecordsRef, Ref,
};

use super::content;
use super::state::send::RecordQueue;
use super::state::walk::TreeWindow;
use super::state::{BlobRow, DeviceState, Gateway, Reach};
use super::store::{
    FrameAnswer, Head, NAMES_PER_CALL, NameState, Outgoing, Refusal, Store, StoreError,
};
use super::tree;
use super::{Result, invariant};
use crate::file::Vault;

pub const BUNDLE_TARGET_BYTES: u64 = 8 * 1024 * 1024;
pub const BUNDLE_MAX_FRAMES: usize = 32;
pub const SAMPLE_CHUNKS: usize = 64;
pub const SAMPLE_CHUNKS_METERED: usize = 8;
pub const SCRUB_NAMES: usize = 32;
pub const UNDO_KEEP_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const NEWEST_QUANTUM_BYTES: u64 = 64 * 1024 * 1024;
pub const OLDEST_QUANTUM_BYTES: u64 = 16 * 1024 * 1024;

pub const HEAD_RECHECK_STEPS: u64 = 4;

#[cfg(feature = "plant-bugs")]
#[derive(Debug, Clone, Copy, Default)]
pub struct Bugs {
    pub ack_taken: bool,
    pub ack_interrupted_bundle: bool,
    pub skip_head_check: bool,
    pub no_full_read: bool,
    pub head_before_records: bool,
    pub unbound_delete: bool,
}
#[cfg(not(feature = "plant-bugs"))]
#[derive(Debug, Clone, Copy, Default)]
pub struct Bugs;
impl Bugs {
    pub fn none() -> Self {
        #[cfg(feature = "plant-bugs")]
        {
            Self::default()
        }
        #[cfg(not(feature = "plant-bugs"))]
        {
            Self
        }
    }
    pub(crate) fn no_full_read(&self) -> bool {
        #[cfg(feature = "plant-bugs")]
        {
            self.no_full_read
        }
        #[cfg(not(feature = "plant-bugs"))]
        {
            false
        }
    }
    pub(crate) fn unbound_delete(&self) -> bool {
        #[cfg(feature = "plant-bugs")]
        {
            self.unbound_delete
        }
        #[cfg(not(feature = "plant-bugs"))]
        {
            false
        }
    }
    fn skip_head_check(&self) -> bool {
        #[cfg(feature = "plant-bugs")]
        {
            self.skip_head_check
        }
        #[cfg(not(feature = "plant-bugs"))]
        {
            false
        }
    }
    fn ack_taken(&self) -> bool {
        #[cfg(feature = "plant-bugs")]
        {
            self.ack_taken
        }
        #[cfg(not(feature = "plant-bugs"))]
        {
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Unmetered,
    Metered,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitReason {
    Metered,
    Relayed,
    MissingBytes,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub manual: bool,
    pub link: Link,
    pub photos_on_cellular: bool,
    pub asked: bool,
}
impl Policy {
    pub const WIFI: Self = Self {
        manual: false,
        link: Link::Unmetered,
        photos_on_cellular: false,
        asked: false,
    };
    pub const fn allows(&self, class: Class, video: bool) -> bool {
        if matches!(class, Class::Originals) && self.manual && !self.asked {
            return false;
        }
        match (self.link, class) {
            (Link::Unmetered, _) => true,
            (Link::Metered, Class::Records) => self.asked || self.photos_on_cellular,
            (Link::Metered, Class::Thumbnails) => self.photos_on_cellular,
            (Link::Metered, Class::Originals) => self.photos_on_cellular && !video,
        }
    }
    pub const fn wait_reason(
        &self,
        class: Class,
        video: bool,
        relayed: bool,
        custom_relay: bool,
    ) -> Option<WaitReason> {
        if !self.allows(class, video) {
            Some(WaitReason::Metered)
        } else if matches!(class, Class::Originals) && relayed && !custom_relay {
            Some(WaitReason::Relayed)
        } else {
            None
        }
    }
}

pub struct Env<'a> {
    pub keys: &'a BackupKeys,
    pub state: &'a DeviceState,
    pub policy: Policy,
    pub now_ms: u64,
    pub bugs: Bugs,
    records_path: &'a Path,
    db_key: Option<crate::file::DbKey>,
    blobs: Option<&'a dyn crate::bytes::BlobStore>,
    source_reads: std::sync::Arc<std::sync::atomic::AtomicU64>,
    source_bytes: std::sync::Arc<std::sync::atomic::AtomicU64>,
}
impl<'a> Env<'a> {
    pub fn new(
        vault: &'a Vault,
        keys: &'a BackupKeys,
        state: &'a DeviceState,
        policy: Policy,
        now_ms: u64,
    ) -> Self {
        Self {
            keys,
            state,
            policy,
            now_ms,
            bugs: Bugs::none(),
            records_path: vault.path(),
            db_key: vault.db_key().copied().map(crate::file::DbKey),
            blobs: vault.blobs().map(|s| s as &dyn crate::bytes::BlobStore),
            source_reads: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            source_bytes: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }
    pub fn from_sources(
        records_path: &'a Path,
        blobs: Option<&'a dyn crate::bytes::BlobStore>,
        keys: &'a BackupKeys,
        state: &'a DeviceState,
        policy: Policy,
        now_ms: u64,
    ) -> Self {
        Self {
            keys,
            state,
            policy,
            now_ms,
            bugs: Bugs::none(),
            records_path,
            db_key: None,
            blobs,
            source_reads: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            source_bytes: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }
    pub(super) fn read_local_chunk(
        &self,
        hash: &PlaintextHash,
        index: u64,
    ) -> Result<Option<Vec<u8>>> {
        content::read_chunk_from(self.blobs, hash, index)
    }

    pub fn source_reads(&self) -> u64 {
        self.source_reads.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn source_bytes(&self) -> u64 {
        self.source_bytes.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn newest(&self) -> Result<Option<RecordsRef>> {
        self.state
            .device()?
            .newest
            .map(|(name, _)| self.node_ref(&name))
            .transpose()
            .map(Option::flatten)
    }
    fn node_ref(&self, name: &Name) -> Result<Option<RecordsRef>> {
        self.state
            .get_node(name)?
            .map(|p| Ok(sealed::records_ref(self.keys, name, &p)?.try_into()?))
            .transpose()
    }
    pub fn rebuild(
        &self,
        reference: &Ref,
        lookup: &BTreeMap<Name, (PlaintextHash, u64)>,
    ) -> Result<Option<Vec<u8>>> {
        if reference.class == Class::Records {
            if let Some(p) = self.state.get_node(&reference.name)? {
                let object =
                    sealed::seal_with_profile(self.keys, Class::Records, reference.profile, &p)?;
                return Ok((object.reference() == *reference).then_some(object.object));
            }
        } else if let Some((hash, index)) = lookup.get(&reference.name) {
            self.source_reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(object) =
                content::seal_chunk_from(self.blobs, self.keys, hash, *index, reference.class)?
            {
                return Ok((object.reference() == *reference).then_some(object.object));
            }
        }
        Ok(None)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Unreachable,
    Untrusted,
    TooOld,
    PairAgain,
    Moved { epoch: u64 },
    Frozen,
    Busy,
    Full,
    Refused(String),
}
impl Stop {
    fn reach(&self) -> Option<(Reach, Option<u64>)> {
        match self {
            Self::Unreachable => Some((Reach::Unreachable, None)),
            Self::Untrusted => Some((Reach::Untrusted, None)),
            Self::TooOld => Some((Reach::TooOld, None)),
            Self::PairAgain => Some((Reach::PairAgain, None)),
            Self::Moved { epoch } => Some((Reach::Moved, Some(*epoch))),
            Self::Frozen => Some((Reach::Frozen, None)),
            Self::Busy => Some((Reach::Busy, None)),
            Self::Full | Self::Refused(_) => None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Worked,
    Done,
    Stopped(Stop),
    Restarted,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PassStats {
    pub stored: u64,
    pub there: u64,
    pub held: u64,
    pub bundles: u64,
    pub exists_calls: u64,
    pub heads_set: u64,
    pub freed: u64,
    pub restarts: u64,
    pub waiting: u64,
    pub waiting_relayed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Start,
    Records,
    Commit,
    Blobs,
    Finished,
}
struct BlobUpload {
    row: BlobRow,
    next: u64,
    hashes: Arc<content::ChunkHashes>,
    known: bool,
    frontier: content::frontier::Frontier,
    path: Option<std::path::PathBuf>,
    version_token: String,
    first_64k_hash: Option<[u8; 32]>,
    boundary_64k_hash: Option<[u8; 32]>,
    held: Arc<content::HeldChunks>,
}

struct UploadCheckpoint {
    hash: PlaintextHash,
    next: u64,
    hashes_len: usize,
    frontier: content::frontier::Frontier,
    first_64k_hash: Option<[u8; 32]>,
    boundary_64k_hash: Option<[u8; 32]>,
}

pub struct GatewayPass<'e, 's> {
    env: &'e Env<'e>,
    store: &'s dyn Store,
    id: String,
    target: RecordsRef,
    head: Option<Head>,
    incarnation: Option<[u8; 16]>,
    phase: Phase,
    records: RecordQueue<'e>,
    stop: Option<Stop>,
    stop_error: Option<StoreError>,
    last_wait: Option<WaitReason>,
    active: BTreeMap<PlaintextHash, BlobUpload>,
    pipeline: Option<(PlaintextHash, content::pipeline::ChunkPipeline)>,
    oldest_turn: bool,
    max_tier: u8,
    last_media_tier: Option<u8>,
    memory: Option<Arc<content::MemoryPool>>,
    selection_pending: bool,
    steps: u64,
    pub stats: PassStats,
}
pub type SyncEngine<'e, 's> = GatewayPass<'e, 's>;

impl<'e, 's> GatewayPass<'e, 's> {
    pub fn new(env: &'e Env<'e>, store: &'s dyn Store) -> Result<Self> {
        let id = store.gateway_id().to_owned();
        let gateway = env
            .state
            .gateway(&id)?
            .ok_or_else(|| invariant("the gateway is not paired"))?;
        env.state
            .refresh_transfer_conditions(env.policy, store.is_relayed() && !gateway.relay_custom)?;
        let target = env
            .newest()?
            .ok_or_else(|| invariant("there is no snapshot to back up"))?;
        env.state.retry_blobs(env.now_ms)?;
        Ok(Self {
            env,
            store,
            id,
            target,
            head: None,
            incarnation: None,
            phase: Phase::Start,
            records: RecordQueue::new(env.state)?,
            stop: None,
            stop_error: None,
            last_wait: None,
            active: BTreeMap::new(),
            pipeline: None,
            oldest_turn: false,
            max_tier: 2,
            last_media_tier: None,
            memory: None,
            selection_pending: false,
            steps: 0,
            stats: PassStats::default(),
        })
    }
    fn priority_only(
        env: &'e Env<'e>,
        store: &'s dyn Store,
        memory: Arc<content::MemoryPool>,
    ) -> Result<Self> {
        let mut pass = Self::new(env, store)?;
        pass.max_tier = 1;
        pass.memory = Some(memory);
        Ok(pass)
    }

    fn memory(&self, bytes: usize) -> Result<content::MemoryBudget> {
        if let Some(pool) = &self.memory {
            pool.acquire(bytes)
        } else {
            content::MemoryBudget::acquire(bytes)
        }
    }

    pub fn gateway_id(&self) -> &str {
        &self.id
    }
    pub const fn target(&self) -> &RecordsRef {
        &self.target
    }
    pub const fn next_class(&self) -> Option<Class> {
        match self.phase {
            Phase::Start | Phase::Records | Phase::Commit => Some(Class::Records),
            Phase::Blobs => Some(Class::Originals),
            Phase::Finished => None,
        }
    }
    pub const fn current_tier(&self) -> Option<u8> {
        self.last_media_tier
    }

    pub fn wait_reason(&self) -> Option<WaitReason> {
        self.last_wait
    }
    pub const fn stop_reason(&self) -> Option<&Stop> {
        self.stop.as_ref()
    }
    pub const fn is_over(&self) -> bool {
        matches!(self.phase, Phase::Finished)
    }
    pub const fn past_records(&self) -> bool {
        matches!(self.phase, Phase::Blobs | Phase::Finished)
    }
    fn gateway(&self) -> Result<Gateway> {
        self.env
            .state
            .gateway(&self.id)?
            .ok_or_else(|| invariant("the gateway pairing was removed"))
    }
    fn stopped(&mut self, error: StoreError) -> Result<Step> {
        let stop = match &error {
            StoreError::Unreachable(_) | StoreError::Io(_) => Stop::Unreachable,
            StoreError::Untrusted(_) => Stop::Untrusted,
            StoreError::GatewayOld { .. } => Stop::TooOld,
            StoreError::Moved { epoch } => Stop::Moved { epoch: *epoch },
            StoreError::Refused(Refusal::Unauthorized) => Stop::PairAgain,
            StoreError::Refused(Refusal::Frozen) => Stop::Frozen,
            StoreError::Refused(Refusal::Busy) => Stop::Busy,
            StoreError::Refused(Refusal::DiskFull) => Stop::Full,
            StoreError::Refused(reason) => Stop::Refused(reason.code().into()),
            _ => return Err(error.into()),
        };
        self.stop_error = Some(error);
        self.stop_with(stop)
    }
    fn stop_with(&mut self, stop: Stop) -> Result<Step> {
        if let Some((reach, moved)) = stop.reach() {
            self.env
                .state
                .set_reach(&self.id, reach, moved, self.env.now_ms)?;
        }
        if self.stop_error.is_none() {
            self.stop_error = Some(match &stop {
                Stop::Full => StoreError::Refused(Refusal::DiskFull),
                Stop::Refused(code) => StoreError::Refused(
                    centraid_gateway::rules::code::Code::parse(code)
                        .map(Refusal::from_wire_code)
                        .unwrap_or_else(|| Refusal::Other(code.clone())),
                ),
                _ => return Err(invariant("a transport stop lost its typed cause")),
            });
        }
        self.phase = Phase::Finished;
        self.stop = Some(stop.clone());
        Ok(Step::Stopped(stop))
    }
    fn observe_incarnation(&self, incarnation: &[u8; 16]) -> Result<bool> {
        if self.env.bugs.skip_head_check() {
            #[cfg(feature = "plant-bugs")]
            self.env.state.connection().execute(
                "UPDATE gateway SET incarnation=?2 WHERE gateway_id=?1 AND incarnation IS NULL",
                rusqlite::params![self.id, incarnation.as_slice()],
            )?;
            return Ok(false);
        }
        self.env
            .state
            .observe_gateway_store(self.store, incarnation)
    }

    pub fn recheck_head(&mut self) -> Result<Step> {
        let incarnation = match self.store.incarnation() {
            Ok(incarnation) => incarnation,
            Err(error) => return self.stopped(error),
        };
        if self.observe_incarnation(&incarnation)? {
            self.phase = Phase::Start;
            self.stats.restarts += 1;
            return Ok(Step::Restarted);
        }
        match self.store.head() {
            Ok(head) => {
                if !self.env.bugs.skip_head_check()
                    && head.map(|h| h.name) != self.gateway()?.conf.map(|h| h.0)
                {
                    self.phase = Phase::Start;
                    self.stats.restarts += 1;
                    return Ok(Step::Restarted);
                }
                Ok(Step::Worked)
            }
            Err(error) => self.stopped(error),
        }
    }
    pub fn step(&mut self) -> Result<Step> {
        if let Some(stop) = &self.stop {
            return Ok(Step::Stopped(stop.clone()));
        }
        if let Some(newest) = self.env.newest()?
            && newest.name != self.target.name
        {
            self.target = newest;
            self.phase = Phase::Start;
            self.records.reset()?;
            self.stats.restarts += 1;
            return Ok(Step::Restarted);
        }
        self.steps += 1;
        let result = match self.phase {
            Phase::Start => self.start(),
            Phase::Records => self.records_step(),
            Phase::Commit => self.commit(),
            Phase::Blobs => self.blob_step(),
            Phase::Finished => Ok(Step::Done),
        };
        match result {
            Err(super::PlaneError::Store(error)) => self.stopped(error),
            other => other,
        }
    }
    fn start(&mut self) -> Result<Step> {
        if !self.env.policy.allows(Class::Records, false) {
            self.last_wait = Some(WaitReason::Metered);
            self.stats.waiting += 1;
            self.phase = Phase::Finished;
            return Ok(Step::Done);
        }
        let incarnation = match self.store.incarnation() {
            Ok(incarnation) => incarnation,
            Err(error) => return self.stopped(error),
        };
        self.observe_incarnation(&incarnation)?;
        self.incarnation = Some(incarnation);
        let gateway = self.gateway()?;
        self.head = match self.store.head() {
            Ok(head) => head,
            Err(error) => return self.stopped(error),
        };
        self.env
            .state
            .observe_incarnation_head(&self.id, self.head.as_ref())?;
        let remembered = gateway
            .conf
            .map(|head| head.0)
            .or(self.env.state.incarnation_checkpoint(&self.id)?);
        let same = self.head.map(|h| h.name) == remembered || self.env.bugs.skip_head_check();
        if !same && !self.env.bugs.skip_head_check() && remembered.is_some() {
            self.env.state.set_regressed(
                &self.id,
                self.head.is_none_or(|head| {
                    (head.epoch, head.generation) <= (gateway.epoch, gateway.generation)
                }),
            )?;
            if gateway.conf.is_some() {
                self.env.state.withdraw(&self.id)?;
            }
        }
        self.env
            .state
            .set_reach(&self.id, Reach::Ok, None, self.env.now_ms)?;
        if gateway.conf.is_some() && same && self.head.is_some_and(|h| h.name == self.target.name) {
            let root = tree::root_of(self.env, &self.target)?;
            self.env.state.confirm_records_writes(
                &self.id,
                &self.target.name,
                root.writes,
                self.env.now_ms,
            )?;
            self.phase = Phase::Blobs;
            return Ok(Step::Worked);
        }
        let prior = if same {
            gateway
                .conf
                .and_then(|(name, _)| self.env.node_ref(&name).ok().flatten())
        } else {
            None
        };
        let _memory = content::MemoryBudget::acquire_records(768 * 1024)?;
        self.records.reset()?;
        self.records.enqueue(&self.target, prior.as_ref())?;
        while let Some((reference, prior)) = self.records.next_walk()? {
            tree::expand_records_diff(
                self.env,
                &reference,
                prior.as_ref(),
                &mut |reference| self.records.emit(reference),
                &mut |reference, prior| self.records.enqueue(reference, prior),
            )?;
            self.records.expanded(&reference.name)?;
        }
        loop {
            let batch = self.records.unchecked()?;
            if batch.is_empty() {
                break;
            }
            let names = batch
                .iter()
                .map(|reference| reference.name)
                .collect::<Vec<_>>();
            self.stats.exists_calls += 1;
            let missing = match self.store.exists(&names) {
                Ok(missing) => missing.into_iter().collect::<BTreeSet<_>>(),
                Err(error) => return self.stopped(error),
            };
            self.records.checked(&batch, &missing)?;
        }
        #[cfg(feature = "plant-bugs")]
        if self.env.bugs.head_before_records && self.records.has_needed()? {
            let root = tree::root_of(self.env, &self.target)?;
            self.store.set_head(
                &self.target.name,
                self.head.as_ref().map(|head| &head.name),
                root.taken_at_ms,
                root.writes,
            )?;
        }
        self.phase = Phase::Records;
        Ok(Step::Worked)
    }
    fn records_step(&mut self) -> Result<Step> {
        if !self.records.has_needed()? {
            self.phase = Phase::Commit;
            return Ok(Step::Worked);
        }
        let mut frames = Vec::new();
        let mut references = Vec::new();
        let mut bytes = 0;
        let _memory = content::MemoryBudget::acquire_records(512 * 1024)?;
        for reference in self.records.needed(BUNDLE_MAX_FRAMES)? {
            if frames.len() >= BUNDLE_MAX_FRAMES || bytes + u64::from(reference.len) > 256 * 1024 {
                break;
            }
            let plaintext = self.env.state.get_node(&reference.name)?;
            let object = if let Some(plaintext) = plaintext {
                let object = sealed::seal_with_profile(
                    self.env.keys,
                    Class::Records,
                    reference.profile,
                    &plaintext,
                )?;
                if object.records_reference()? != reference {
                    return Err(invariant("a cached records object changed"));
                }
                object.object
            } else {
                let Some(index) = self.env.state.range_index_for_name(&reference.name)? else {
                    return Err(super::PlaneError::SnapshotRestart);
                };
                let mut pin = crate::pagesource::PinnedPages::begin_with_key(
                    self.env.records_path,
                    self.env.db_key.as_ref().map(|k| &k.0),
                )?;
                if index >= pin.range_count() {
                    pin.end()?;
                    return Err(super::PlaneError::SnapshotRestart);
                }
                let object = sealed::seal_with_profile(
                    self.env.keys,
                    Class::Records,
                    reference.profile,
                    pin.range(index)?,
                )?;
                pin.end()?;
                if object.records_reference()? != reference {
                    return Err(super::PlaneError::SnapshotRestart);
                }
                object.object
            };
            bytes += object.len() as u64;
            frames.push(Outgoing::of(reference.name, object));
            references.push(reference);
        }
        if frames.is_empty() {
            return Err(invariant("a records object exceeds the bundle bound"));
        }
        if !self.send(&frames)? {
            return Ok(self.stop.clone().map_or(Step::Worked, Step::Stopped));
        }
        self.records.sent(&references)?;
        Ok(Step::Worked)
    }
    fn commit(&mut self) -> Result<Step> {
        if self.records.has_needed()? {
            return Err(invariant("records remain unacknowledged before SetHead"));
        }
        let root = tree::root_of(self.env, &self.target)?;
        let already_current = self.head.is_some_and(|head| head.name == self.target.name);
        let committed = if already_current {
            match self.store.head() {
                Ok(Some(head)) if Some(head) == self.head => Ok(head),
                Ok(_) => {
                    self.phase = Phase::Start;
                    self.stats.restarts += 1;
                    return Ok(Step::Restarted);
                }
                Err(error) => Err(error),
            }
        } else {
            self.store.set_head(
                &self.target.name,
                self.head.as_ref().map(|h| &h.name),
                root.taken_at_ms,
                root.writes,
            )
        };
        match committed {
            Ok(head) => {
                if !self.refresh_after_ack()? {
                    return Ok(self.stop.clone().map_or(Step::Restarted, Step::Stopped));
                }
                self.env.state.confirm_records_writes(
                    &self.id,
                    &head.name,
                    root.writes,
                    head.set_at_ms,
                )?;
                self.env.state.set_generation(&self.id, head.generation)?;
                self.head = Some(head);
                self.stats.heads_set += u64::from(!already_current);
                self.phase = Phase::Blobs;
                Ok(Step::Worked)
            }
            Err(StoreError::HeadConflict { .. }) => {
                self.phase = Phase::Start;
                self.stats.restarts += 1;
                Ok(Step::Restarted)
            }
            Err(error) => self.stopped(error),
        }
    }
    fn send(&mut self, frames: &[Outgoing]) -> Result<bool> {
        let answers = match self.store.bundle(frames) {
            Ok(answers) => answers,
            #[cfg(feature = "plant-bugs")]
            Err(StoreError::Unreachable(_)) if self.env.bugs.ack_interrupted_bundle => frames
                .iter()
                .map(|f| (f.name, FrameAnswer::Stored))
                .collect(),
            Err(error) => {
                self.stopped(error)?;
                return Ok(false);
            }
        };
        self.stats.bundles += 1;
        let mut acknowledged = BTreeSet::new();
        for (name, answer) in answers {
            let Some(frame) = frames.iter().find(|f| f.name == name) else {
                continue;
            };
            match answer {
                FrameAnswer::Stored => {
                    self.stats.stored += 1;
                    acknowledged.insert(name);
                }
                FrameAnswer::There => {
                    self.stats.there += 1;
                    acknowledged.insert(name);
                }
                FrameAnswer::Held => {
                    self.stats.held += 1;
                    acknowledged.insert(name);
                }
                FrameAnswer::Taken { digest, state } => {
                    if digest == frame.digest || self.env.bugs.ack_taken() {
                        acknowledged.insert(name);
                    } else if state == NameState::Damaged {
                        let deleted = self
                            .store
                            .delete(&[name], self.head.as_ref().map(|h| &h.name))?;
                        self.stats.freed += deleted.freed.len() as u64;
                        return Ok(false);
                    } else {
                        self.stop_with(Stop::Refused("NAME_TAKEN".into()))?;
                        return Ok(false);
                    }
                }
                FrameAnswer::Full => {
                    self.stop_with(Stop::Full)?;
                    return Ok(false);
                }
                FrameAnswer::TooLarge => {
                    self.stop_with(Stop::Refused("TOO_LARGE".into()))?;
                    return Ok(false);
                }
                FrameAnswer::Refused(reason) => {
                    self.stop_with(Stop::Refused(reason.code().into()))?;
                    return Ok(false);
                }
            }
        }
        if !frames
            .iter()
            .all(|frame| acknowledged.contains(&frame.name))
        {
            return Ok(false);
        }
        self.refresh_after_ack()
    }
    fn refresh_after_ack(&mut self) -> Result<bool> {
        let incarnation = match self.store.incarnation() {
            Ok(incarnation) => incarnation,
            Err(error) => {
                self.stopped(error)?;
                return Ok(false);
            }
        };
        self.observe_incarnation(&incarnation)?;
        if self.incarnation != Some(incarnation) {
            self.phase = Phase::Start;
            self.stats.restarts += 1;
            return Ok(false);
        }
        Ok(true)
    }

    fn choose_blobs(&mut self) -> Result<Vec<BlobRow>> {
        self.oldest_turn = self.env.state.library_schedule()?.oldest;
        self.selection_pending = false;
        let gateway = self.gateway()?;
        for tier in 0..=self.max_tier {
            let candidates = self.env.state.ready_blobs(
                tier,
                tier == 2 && self.oldest_turn,
                BUNDLE_MAX_FRAMES as u32,
            )?;
            let full_page = candidates.len() == BUNDLE_MAX_FRAMES;
            let mut selected = Vec::new();
            let mut bytes = 0;
            for row in candidates {
                let class = if tier == 0 {
                    Class::Thumbnails
                } else {
                    Class::Originals
                };
                if let Some(reason) = self.env.policy.wait_reason(
                    class,
                    row.forbid_metered,
                    self.store.is_relayed(),
                    gateway.relay_custom,
                ) {
                    self.stats.waiting += 1;
                    self.last_wait = Some(reason);
                    if reason == WaitReason::Relayed {
                        self.stats.waiting_relayed += 1;
                    }
                    self.env.state.set_blob_wait(
                        &row.hash,
                        if reason == WaitReason::Metered {
                            10
                        } else {
                            11
                        },
                        0,
                    )?;
                    continue;
                }
                if row.size > sealed::CHUNK_BYTES as u64 {
                    if selected.is_empty() {
                        return Ok(vec![row]);
                    }
                    continue;
                }
                if bytes + row.size > BUNDLE_TARGET_BYTES {
                    break;
                }
                bytes += row.size;
                selected.push(row);
            }
            if !selected.is_empty() {
                return Ok(selected);
            }
            self.selection_pending |= full_page;
        }
        Ok(Vec::new())
    }

    fn missing_small_blobs(&mut self, rows: Vec<BlobRow>) -> Result<Vec<BlobRow>> {
        let names: Vec<_> = rows
            .iter()
            .map(|row| sealed::chunk_name(self.env.keys, &row.hash))
            .collect();
        let now = i64::try_from(self.env.now_ms).unwrap_or(i64::MAX);
        self.env.state.transaction(|state| {
            for (row, name) in rows.iter().zip(&names) {
                state.note_pending_ingest_name(&format!("store:{}", row.hash), name, now)?;
            }
            Ok(())
        })?;
        self.stats.exists_calls += 1;
        let missing = self
            .store
            .exists(&names)?
            .into_iter()
            .collect::<BTreeSet<_>>();
        let mut send = Vec::new();
        let mut held = Vec::new();
        for (row, name) in rows.into_iter().zip(names) {
            if missing.contains(&name) {
                send.push(row);
            } else {
                held.push(row.hash);
            }
        }
        if !held.is_empty() {
            if !self.refresh_after_ack()? {
                return Ok(Vec::new());
            }
            self.confirm_sources(&held)?;
            self.stats.there += held.len() as u64;
        }
        Ok(send)
    }

    fn begin_blob(&mut self, row: BlobRow) -> Result<BlobUpload> {
        self.pipeline.take();
        self.active.clear();
        let count = content::chunk_count(row.size).max(1);
        if count > sealed::MAX_MANIFEST_CHUNKS as u64 {
            return Err(invariant("a blob exceeds the manifest chunk bound"));
        }
        let source_key = format!("store:{}", row.hash);
        if row.size > sealed::CHUNK_BYTES as u64 {
            self.env.state.note_pending_ingest_name(
                &source_key,
                &sealed::manifest_name(self.env.keys, &row.hash),
                i64::try_from(self.env.now_ms).unwrap_or(i64::MAX),
            )?;
        }
        let hash_bytes = count as usize * std::mem::size_of::<PlaintextHash>();
        let mut metadata_memory = self.memory(2 * hash_bytes)?;
        let mut manifest = if row.size > sealed::CHUNK_BYTES as u64 {
            self.env
                .state
                .verified_blob_manifest(self.env.keys, &row.hash)?
        } else {
            None
        };
        if manifest.is_none() && row.size > sealed::CHUNK_BYTES as u64 {
            drop(metadata_memory);
            metadata_memory = self.memory(sealed::MAX_OBJECT_BYTES + hash_bytes)?;
            let name = sealed::manifest_name(self.env.keys, &row.hash);
            match self.store.get_owned(&name) {
                Ok(object) => {
                    if let Ok(held) =
                        sealed::open_blob_manifest_owned(self.env.keys, &row.hash, row.size, object)
                    {
                        self.env
                            .state
                            .put_verified_blob_manifest(self.env.keys, &held)?;
                        manifest = Some(held);
                    } else {
                        let _ = self.store.check_name(&name);
                    }
                }
                Err(StoreError::Missing(_)) => {}
                Err(StoreError::Damaged(_)) => {
                    let _ = self.store.check_name(&name);
                }
                Err(error) => return Err(error.into()),
            }
        }
        let known = row.size <= sealed::CHUNK_BYTES as u64 || manifest.is_some();
        let mut hashes = if row.size <= sealed::CHUNK_BYTES as u64 {
            vec![row.hash]
        } else {
            manifest.map(|m| m.chunk_hashes).unwrap_or_default()
        };
        let path = self
            .env
            .blobs
            .and_then(|store| store.path_of(&row.hash.to_hex()).ok().flatten());
        let version_token = path
            .as_deref()
            .map(content::pipeline::version_token)
            .transpose()?
            .unwrap_or_default();
        let mut next = 0;
        let mut frontier = content::frontier::Frontier::new();
        let mut first_64k_hash = None;
        let mut boundary_64k_hash = None;
        if !known {
            metadata_memory.resize(2 * hash_bytes)?;
            if let (Some(path), Some(partial)) = (
                path.as_deref(),
                self.env
                    .state
                    .partial_ingest(&format!("store:{}", row.hash))?,
            ) {
                let _proof_memory = self.memory(128 * 1024)?;
                let offset = partial.confirmed_chunks * sealed::CHUNK_BYTES as u64;
                if partial.version_token == version_token
                    && partial.declared_size == row.size
                    && partial.chunk_hashes.len() as u64 == partial.confirmed_chunks
                    && (self.env.state.trusted_partial_ingest(&partial)
                        || self.chunk_hashes_held(&partial.chunk_hashes)?
                            && content::pipeline::verify_resume(
                                path,
                                row.size,
                                offset,
                                partial.first_64k_hash.as_ref(),
                                partial.boundary_64k_hash.as_ref(),
                                &self.env.source_reads,
                                &self.env.source_bytes,
                            )?)
                    && let Ok(resumed) =
                        content::frontier::Frontier::decode(&partial.blake3_frontier)
                    && resumed.len() == offset
                {
                    next = partial.confirmed_chunks;
                    hashes = partial.chunk_hashes;
                    frontier = resumed;
                    first_64k_hash = partial.first_64k_hash;
                    boundary_64k_hash = partial.boundary_64k_hash;
                }
            }
            hashes.reserve_exact(count as usize - hashes.len());
        }
        let hashes = Arc::new(content::ChunkHashes::new(hashes, metadata_memory)?);
        let mut held =
            content::HeldChunks::new(count, self.memory(count.div_ceil(64) as usize * 8)?)?;
        if known && row.size > sealed::CHUNK_BYTES as u64 {
            for (batch_index, batch) in hashes.values().chunks(NAMES_PER_CALL).enumerate() {
                let names = batch
                    .iter()
                    .map(|h| sealed::chunk_name(self.env.keys, h))
                    .collect::<Vec<_>>();
                self.env.state.note_pending_ingest_names(
                    &source_key,
                    &names,
                    i64::try_from(self.env.now_ms).unwrap_or(i64::MAX),
                )?;
                self.stats.exists_calls += 1;
                let missing = self
                    .store
                    .exists(&names)?
                    .into_iter()
                    .collect::<BTreeSet<_>>();
                for (index, name) in names.into_iter().enumerate() {
                    if !missing.contains(&name) {
                        held.insert((batch_index * NAMES_PER_CALL + index) as u64)?;
                    }
                }
            }
        }
        Ok(BlobUpload {
            row,
            next,
            hashes,
            known,
            frontier,
            path,
            version_token,
            first_64k_hash,
            boundary_64k_hash,
            held: Arc::new(held),
        })
    }

    fn chunk_hashes_held(&mut self, hashes: &[PlaintextHash]) -> Result<bool> {
        for batch in hashes.chunks(NAMES_PER_CALL) {
            let names = batch
                .iter()
                .map(|hash| sealed::chunk_name(self.env.keys, hash))
                .collect::<Vec<_>>();
            self.stats.exists_calls += 1;
            if !self.store.exists(&names)?.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn prepared_chunk(
        &mut self,
        upload: &BlobUpload,
    ) -> Result<Option<content::pipeline::PreparedChunk>> {
        if let Some(path) = &upload.path {
            if self
                .pipeline
                .as_ref()
                .is_none_or(|(hash, _)| hash != &upload.row.hash)
            {
                self.pipeline.take();
                let plan = content::pipeline::ReadPlan {
                    path: path.clone(),
                    size: upload.row.size,
                    start_index: upload.next,
                    end_index: (!upload.known && upload.hashes.bytes() > 128 * 1024)
                        .then_some(upload.next + 1),
                    known_hashes: upload.known.then(|| Arc::clone(&upload.hashes)),
                    held: Arc::clone(&upload.held),
                    memory: self.memory.clone(),
                    frontier: upload.frontier.clone(),
                    first_64k_hash: upload.first_64k_hash,
                    read_calls: std::sync::Arc::clone(&self.env.source_reads),
                    read_bytes: std::sync::Arc::clone(&self.env.source_bytes),
                };
                self.pipeline = Some((
                    upload.row.hash,
                    content::pipeline::ChunkPipeline::start(plan)?,
                ));
            }
            let prepared = self
                .pipeline
                .as_ref()
                .ok_or_else(|| invariant("the file producer is absent"))?
                .1
                .next_chunk()?;
            if prepared.index != upload.next {
                return Err(invariant("the file producer skipped a chunk"));
            }
            return Ok(Some(prepared));
        }
        self.pipeline.take();
        let capacity = content::sealed_capacity(chunk_len(upload.row.size, upload.next) as usize);
        let mut memory = self.memory(2 * capacity)?;
        self.env
            .source_reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(bytes) = content::read_chunk_from(self.env.blobs, &upload.row.hash, upload.next)?
        else {
            return Ok(None);
        };
        self.env
            .source_bytes
            .fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
        let mut prepared = Vec::with_capacity(capacity);
        prepared.extend_from_slice(&bytes);
        drop(bytes);
        memory.resize(capacity)?;
        let mut frontier = upload.frontier.clone();
        let hash = if upload.known {
            PlaintextHash::of(&prepared)
        } else {
            frontier.push_chunk(&prepared)?
        };
        let first_64k_hash = if upload.next == 0 && prepared.len() >= 64 * 1024 {
            Some(*blake3::hash(&prepared[..64 * 1024]).as_bytes())
        } else {
            upload.first_64k_hash
        };
        let boundary_64k_hash = (prepared.len() >= 64 * 1024)
            .then(|| *blake3::hash(&prepared[prepared.len() - 64 * 1024..]).as_bytes());
        Ok(Some(content::pipeline::PreparedChunk {
            index: upload.next,
            hash,
            bytes: prepared,
            frontier: (!upload.known).then_some(frontier),
            first_64k_hash,
            boundary_64k_hash,
            memory,
        }))
    }

    fn remember_partial(&self, upload: &BlobUpload) -> Result<()> {
        if upload.known
            || upload.row.size <= sealed::CHUNK_BYTES as u64
            || !upload
                .frontier
                .len()
                .is_multiple_of(sealed::CHUNK_BYTES as u64)
        {
            return Ok(());
        }
        self.env.state.put_partial_ingest_hashes(
            &super::state::PartialIngest {
                source_key: format!("store:{}", upload.row.hash),
                version_token: upload.version_token.clone(),
                declared_size: upload.row.size,
                confirmed_chunks: upload.next,
                chunk_hashes: Vec::new(),
                first_64k_hash: upload.first_64k_hash,
                boundary_64k_hash: upload.boundary_64k_hash,
                blake3_frontier: upload.frontier.encode()?,
                updated_at_ms: i64::try_from(self.env.now_ms).unwrap_or(i64::MAX),
            },
            upload.hashes.values(),
        )
    }

    fn finish_blob(&mut self, upload: BlobUpload) -> Result<Step> {
        self.pipeline.take();
        if !upload.known && upload.frontier.finalize() != *upload.row.hash.as_bytes() {
            self.env.state.set_blob_wait(&upload.row.hash, 3, 0)?;
            return Ok(Step::Worked);
        }
        if upload.row.size > sealed::CHUNK_BYTES as u64 {
            let hash = upload.row.hash;
            let body_bytes = content::sealed_capacity(48 + 32 * upload.hashes.len());
            let memory = self.memory(body_bytes)?;
            let hashes = Arc::try_unwrap(upload.hashes)
                .map_err(|_| invariant("a finished manifest is still shared with a reader"))?;
            let (chunk_hashes, metadata_memory) = hashes.into_parts();
            let manifest = BlobManifest {
                blob_hash: hash,
                total_size: upload.row.size,
                chunk_hashes,
            };
            self.env
                .state
                .put_verified_blob_manifest(self.env.keys, &manifest)?;
            if !self.chunk_hashes_held(&manifest.chunk_hashes)? {
                return Ok(Step::Worked);
            }
            let object = sealed::seal_blob_manifest_owned(self.env.keys, manifest)?;
            drop(metadata_memory);
            self.stats.exists_calls += 1;
            let missing = self.store.exists(&[object.name])?;
            if !missing.is_empty()
                && !self.send(&[Outgoing::with_memory(object.name, object.object, memory)])?
            {
                return Ok(self.stop.clone().map_or(Step::Worked, Step::Stopped));
            }
        }
        if self.refresh_after_ack()? {
            self.confirm_sources(&[upload.row.hash])?;
        }
        Ok(Step::Worked)
    }

    fn confirm_sources(&self, hashes: &[PlaintextHash]) -> Result<()> {
        let incarnation = self
            .incarnation
            .as_ref()
            .ok_or_else(|| invariant("a blob acknowledgement has no gateway incarnation"))?;
        self.env.state.transaction(|state| {
            let writes = state.applied_vault_writes()?;
            let acknowledged = state
                .gateway(&self.id)?
                .is_some_and(|gateway| gateway.acked_writes >= writes);
            for hash in hashes {
                if !state.mark_blob_confirmed_at_incarnation(&self.id, incarnation, hash)? {
                    continue;
                }
                let source_key = format!("store:{hash}");
                state.remove_partial_ingest(&source_key)?;
                state.commit_pending_ingest(&source_key, writes)?;
                if acknowledged {
                    state.clear_pending_ingest_names(&source_key)?;
                }
            }
            Ok(())
        })
    }

    fn blob_step(&mut self) -> Result<Step> {
        if self.steps.is_multiple_of(HEAD_RECHECK_STEPS)
            && matches!(self.recheck_head()?, Step::Restarted | Step::Stopped(_))
        {
            return Ok(self.stop.clone().map_or(Step::Restarted, Step::Stopped));
        }
        let mut candidates = self.choose_blobs()?;
        let Some(first) = candidates.first() else {
            if self.selection_pending {
                return Ok(Step::Worked);
            }
            self.pipeline.take();
            self.phase = Phase::Finished;
            return Ok(Step::Done);
        };
        self.last_media_tier = Some(first.tier);
        let small = first.size <= sealed::CHUNK_BYTES as u64;
        if small {
            candidates = self.missing_small_blobs(candidates)?;
            if candidates.is_empty() {
                return Ok(self.stop.clone().map_or(Step::Worked, Step::Stopped));
            }
        }
        let mut frames = Vec::new();
        let mut prepared = Vec::new();
        let mut checkpoints = Vec::new();
        let mut payload = 0u64;
        for row in candidates {
            if frames.len() >= BUNDLE_MAX_FRAMES {
                break;
            }
            let hash = row.hash;
            let mut upload = match self.active.remove(&hash) {
                Some(upload) => upload,
                None => self.begin_blob(row)?,
            };
            let count = content::chunk_count(upload.row.size).max(1);
            while upload.next < count && upload.held.contains(upload.next) {
                self.stats.there += 1;
                upload.next += 1;
            }
            if upload.next == count {
                if frames.is_empty() {
                    return self.finish_blob(upload);
                }
                self.active.insert(hash, upload);
                break;
            }
            let checkpoint = UploadCheckpoint {
                hash: upload.row.hash,
                next: upload.next,
                hashes_len: upload.hashes.len(),
                frontier: upload.frontier.clone(),
                first_64k_hash: upload.first_64k_hash,
                boundary_64k_hash: upload.boundary_64k_hash,
            };
            let mut sent_chunks = 0;
            let chunk_limit = if small || upload.hashes.bytes() > 128 * 1024 {
                1
            } else {
                2
            };
            while upload.next < count && sent_chunks < chunk_limit {
                if upload.held.contains(upload.next) {
                    self.stats.there += 1;
                    upload.next += 1;
                    continue;
                }
                let wanted = chunk_len(upload.row.size, upload.next);
                if payload + wanted > BUNDLE_TARGET_BYTES {
                    break;
                }
                let Some(chunk) = self.prepared_chunk(&upload)? else {
                    self.last_wait = Some(WaitReason::MissingBytes);
                    self.stats.waiting += 1;
                    self.env.state.mark_bytestore_missing(&hash)?;
                    break;
                };
                if chunk.bytes.len() as u64 != wanted
                    || upload.known
                        && upload.hashes.values().get(upload.next as usize) != Some(&chunk.hash)
                {
                    self.pipeline.take();
                    self.env.state.set_blob_wait(&hash, 3, 0)?;
                    break;
                }
                let name = sealed::chunk_name(self.env.keys, &chunk.hash);
                let missing = if small {
                    true
                } else {
                    self.env.state.note_pending_ingest_name(
                        &format!("store:{}", hash),
                        &name,
                        i64::try_from(self.env.now_ms).unwrap_or(i64::MAX),
                    )?;
                    self.stats.exists_calls += 1;
                    !self.store.exists(&[name])?.is_empty()
                };
                let content::pipeline::PreparedChunk {
                    bytes,
                    frontier,
                    first_64k_hash,
                    boundary_64k_hash,
                    memory,
                    ..
                } = chunk;
                if !upload.known {
                    Arc::get_mut(&mut upload.hashes)
                        .ok_or_else(|| invariant("unknown chunk hashes are shared with a reader"))?
                        .push(chunk.hash)?;
                    upload.frontier =
                        frontier.ok_or_else(|| invariant("an unknown file has no rolling hash"))?;
                }
                upload.first_64k_hash = first_64k_hash;
                upload.boundary_64k_hash = boundary_64k_hash;
                if missing {
                    let object = sealed::seal_blob_chunk_owned(self.env.keys, bytes)?;
                    frames.push(Outgoing::with_memory(name, object.object, memory));
                    payload += wanted;
                } else {
                    drop(bytes);
                    drop(memory);
                    self.stats.there += 1;
                }
                upload.next += 1;
                sent_chunks += 1;
            }
            checkpoints.push(checkpoint);
            prepared.push(upload);
            if !small || payload >= BUNDLE_TARGET_BYTES {
                break;
            }
        }
        if !frames.is_empty() && !self.send(&frames)? {
            drop(frames);
            self.pipeline.take();
            for (mut upload, checkpoint) in prepared.into_iter().zip(checkpoints) {
                upload.next = checkpoint.next;
                upload.frontier = checkpoint.frontier;
                upload.first_64k_hash = checkpoint.first_64k_hash;
                upload.boundary_64k_hash = checkpoint.boundary_64k_hash;
                if !upload.known {
                    Arc::get_mut(&mut upload.hashes)
                        .ok_or_else(|| invariant("unknown chunk hashes are shared with a reader"))?
                        .truncate(checkpoint.hashes_len);
                }
                self.active.insert(checkpoint.hash, upload);
            }
            return Ok(self.stop.clone().map_or(Step::Worked, Step::Stopped));
        }
        drop(frames);
        self.advance_quantum(self.last_media_tier.unwrap_or(1), payload)?;
        let mut confirmed = Vec::new();
        for upload in prepared {
            let count = content::chunk_count(upload.row.size).max(1);
            if !upload.known && upload.hashes.bytes() > 128 * 1024 {
                self.pipeline.take();
            }
            self.remember_partial(&upload)?;
            if upload.next == count && upload.row.size <= sealed::CHUNK_BYTES as u64 {
                confirmed.push(upload.row.hash);
            } else {
                self.active.insert(upload.row.hash, upload);
            }
        }
        if !confirmed.is_empty() {
            self.confirm_sources(&confirmed)?;
        }
        Ok(Step::Worked)
    }
    pub fn yield_after_bundle(&mut self) -> Result<()> {
        match self.drain_prefetched() {
            Err(super::PlaneError::Store(error)) => {
                self.stopped(error)?;
                Ok(())
            }
            other => other,
        }
    }

    fn drain_prefetched(&mut self) -> Result<()> {
        let Some((hash, pipeline)) = self.pipeline.take() else {
            return Ok(());
        };
        let Some(chunk) = pipeline.drain() else {
            return Ok(());
        };
        let mut upload = self
            .active
            .remove(&hash)
            .ok_or_else(|| invariant("a prefetched source has no active upload"))?;
        let wanted = chunk_len(upload.row.size, upload.next);
        if chunk.index != upload.next
            || chunk.bytes.len() as u64 != wanted
            || upload.known && upload.hashes.values().get(upload.next as usize) != Some(&chunk.hash)
        {
            self.env.state.set_blob_wait(&hash, 3, 0)?;
            return Ok(());
        }
        let checkpoint = UploadCheckpoint {
            hash,
            next: upload.next,
            hashes_len: upload.hashes.len(),
            frontier: upload.frontier.clone(),
            first_64k_hash: upload.first_64k_hash,
            boundary_64k_hash: upload.boundary_64k_hash,
        };
        let name = sealed::chunk_name(self.env.keys, &chunk.hash);
        self.env.state.note_pending_ingest_name(
            &format!("store:{hash}"),
            &name,
            i64::try_from(self.env.now_ms).unwrap_or(i64::MAX),
        )?;
        self.stats.exists_calls += 1;
        let missing = !self.store.exists(&[name])?.is_empty();
        if !upload.known {
            Arc::get_mut(&mut upload.hashes)
                .ok_or_else(|| invariant("prefetched hashes are shared with a reader"))?
                .push(chunk.hash)?;
            upload.frontier = chunk
                .frontier
                .ok_or_else(|| invariant("an unknown prefetched chunk has no frontier"))?;
        }
        upload.first_64k_hash = chunk.first_64k_hash;
        upload.boundary_64k_hash = chunk.boundary_64k_hash;
        let acknowledged = if missing {
            let object = sealed::seal_blob_chunk_owned(self.env.keys, chunk.bytes)?;
            self.send(&[Outgoing::with_memory(name, object.object, chunk.memory)])?
        } else {
            self.stats.there += 1;
            drop(chunk.bytes);
            drop(chunk.memory);
            true
        };
        if !acknowledged {
            upload.next = checkpoint.next;
            upload.frontier = checkpoint.frontier;
            upload.first_64k_hash = checkpoint.first_64k_hash;
            upload.boundary_64k_hash = checkpoint.boundary_64k_hash;
            if !upload.known {
                Arc::get_mut(&mut upload.hashes)
                    .ok_or_else(|| invariant("prefetched hashes are shared with a reader"))?
                    .truncate(checkpoint.hashes_len);
            }
            self.active.insert(hash, upload);
            return Ok(());
        }
        upload.next += 1;
        self.advance_quantum(upload.row.tier, if missing { wanted } else { 0 })?;
        if !upload.known && upload.next == content::chunk_count(upload.row.size).max(1) {
            if upload.frontier.finalize() != *hash.as_bytes() {
                self.env.state.set_blob_wait(&hash, 3, 0)?;
                return Ok(());
            }
            self.env.state.put_verified_blob_manifest_hashes(
                self.env.keys,
                &hash,
                upload.row.size,
                upload.hashes.values(),
            )?;
        } else {
            self.remember_partial(&upload)?;
            self.active.insert(hash, upload);
        }
        Ok(())
    }

    fn advance_quantum(&mut self, tier: u8, bytes: u64) -> Result<()> {
        if tier == 2 && bytes > 0 {
            self.env.state.charge_library(self.oldest_turn, bytes)?;
        }
        Ok(())
    }
}
fn chunk_len(size: u64, index: u64) -> u64 {
    size.saturating_sub(index * sealed::CHUNK_BYTES as u64)
        .min(sealed::CHUNK_BYTES as u64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    pub records: Option<u64>,
    pub thumbnails: bool,
    pub originals: bool,
}
pub fn standing(state: &DeviceState, gateway_id: &str) -> Result<Standing> {
    let gateway = state
        .gateway(gateway_id)?
        .ok_or_else(|| invariant("an unpaired gateway has no standing"))?;
    let counts = state.blob_status()?;
    Ok(Standing {
        records: gateway.conf.map(|(_, at)| at),
        thumbnails: counts.tiers[0].held == counts.tiers[0].total,
        originals: counts.tiers[1..].iter().all(|t| t.held == t.total),
    })
}
pub fn held_whole(env: &Env<'_>, gateway_id: &str, h: &PlaintextHash) -> Result<bool> {
    Ok(env.state.gateway(gateway_id)?.is_some() && env.state.blob_confirmed(h)?)
}
pub fn holders(env: &Env<'_>, h: &PlaintextHash) -> Result<Vec<String>> {
    Ok(if env.state.blob_confirmed(h)? {
        env.state
            .paired_gateway()?
            .into_iter()
            .map(|g| g.gateway_id)
            .collect()
    } else {
        Vec::new()
    })
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Debt {
    pub records: u64,
    pub thumbnails: u64,
    pub originals: u64,
}
pub fn debt(env: &Env<'_>, gateway_id: &str) -> Result<Debt> {
    let Some(gateway) = env.state.gateway(gateway_id)? else {
        return Ok(Debt::default());
    };
    let stats = env.state.blob_status()?;
    Ok(Debt {
        records: u64::from(gateway.acked_writes < env.state.applied_vault_writes()?),
        thumbnails: stats.tiers[0].total - stats.tiers[0].held,
        originals: stats.tiers[1..].iter().map(|t| t.total - t.held).sum(),
    })
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadBack {
    pub deferred: bool,
    pub read: u64,
    pub damaged: Vec<Name>,
    pub population: u64,
    pub drawn: u64,
}
pub fn draw(keys: &BackupKeys, counter: u64, n: u64, k: usize) -> Vec<u64> {
    if n == 0 {
        return Vec::new();
    }
    let sample_key = blake3::derive_key("centraid backup v5 sample", keys.k_backup());
    let mut out = Vec::new();
    let mut at = 0u64;
    while out.len() < k.min(usize::try_from(n).unwrap_or(usize::MAX)) {
        let mut preimage = counter.to_be_bytes().to_vec();
        preimage.extend_from_slice(&at.to_be_bytes());
        let digest = blake3::keyed_hash(&sample_key, &preimage);
        let mut first = [0; 8];
        first.copy_from_slice(&digest.as_bytes()[..8]);
        let index = u64::from_be_bytes(first) % n;
        at += 1;
        if !out.contains(&index) {
            out.push(index);
        }
    }
    out
}
pub fn read_back(env: &Env<'_>, store: &dyn Store) -> Result<ReadBack> {
    let Some(gateway) = env.state.gateway(store.gateway_id())? else {
        return Ok(ReadBack::default());
    };
    let Some((conf, _)) = gateway.conf else {
        return Ok(ReadBack::default());
    };
    let Some(pool) = content::MemoryPool::try_new(2 * sealed::MAX_OBJECT_BYTES + 768 * 1024)?
    else {
        return Ok(ReadBack {
            deferred: true,
            ..ReadBack::default()
        });
    };
    let _window_memory = pool.acquire(768 * 1024)?;
    let Some(reference) = env.node_ref(&conf)? else {
        return Ok(ReadBack::default());
    };
    let window = TreeWindow::new(env.state)?;
    tree::visit_records(env, &reference, tree::WalkMode::Records, &mut |reference| {
        window.insert(reference)
    })?;
    let records = window.count()?;
    let population = records
        .checked_add(env.state.confirmed_object_count()?)
        .ok_or_else(|| invariant("the sampled object population overflowed"))?;
    let k = if env.policy.link == Link::Metered {
        SAMPLE_CHUNKS_METERED
    } else {
        SAMPLE_CHUNKS
    };
    let selected = draw(env.keys, gateway.sample_counter, population, k)
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut report = ReadBack {
        population,
        drawn: selected.len() as u64,
        ..ReadBack::default()
    };
    let mut records_damaged = false;
    let ordinals = selected
        .iter()
        .copied()
        .take_while(|index| *index < records)
        .collect::<Vec<_>>();
    let chosen_records = window.select(&ordinals)?;
    drop(window);
    for reference in chosen_records {
        let _memory = pool.acquire(512 * 1024)?;
        let opened = match store.get_owned(&reference.name) {
            Ok(object) => sealed::open_records(env.keys, &reference, &object).is_ok(),
            Err(StoreError::Missing(_) | StoreError::Damaged(_)) => false,
            Err(error) => return Err(error.into()),
        };
        report.read += 1;
        if !opened {
            report.damaged.push(reference.name);
            records_damaged = true;
            let _ = store.check_name(&reference.name);
        }
    }
    let mut selected = selected
        .into_iter()
        .filter_map(|index| index.checked_sub(records))
        .peekable();
    let mut cursor = None;
    let mut base = 0u64;
    while selected.peek().is_some() {
        let page = env.state.confirmed_blob_page(cursor.as_ref(), 500)?;
        if page.is_empty() {
            return Err(invariant("the sampled blob population changed"));
        }
        for row in page {
            let chunks = content::chunk_count(row.size).max(1);
            let slots = chunks + u64::from(row.size > sealed::CHUNK_BYTES as u64);
            let mut chosen = Vec::new();
            while selected.peek().is_some_and(|index| *index < base + slots) {
                if let Some(index) = selected.next() {
                    chosen.push(index - base);
                }
            }
            base += slots;
            cursor = Some(row.hash);
            if chosen.is_empty() {
                continue;
            }
            let mut tasks = Vec::new();
            if row.size <= sealed::CHUNK_BYTES as u64 {
                tasks.push((sealed::chunk_name(env.keys, &row.hash), row.hash));
            } else {
                let _memory = pool.acquire(2 * sealed::MAX_OBJECT_BYTES)?;
                let name = sealed::manifest_name(env.keys, &row.hash);
                let manifest = match store.get_owned(&name) {
                    Ok(object) => {
                        sealed::open_blob_manifest_owned(env.keys, &row.hash, row.size, object).ok()
                    }
                    Err(StoreError::Missing(_) | StoreError::Damaged(_)) => None,
                    Err(error) => return Err(error.into()),
                };
                report.read += 1;
                let Some(manifest) = manifest else {
                    report.damaged.push(name);
                    env.state.mark_blob_confirmed(&row.hash, false)?;
                    let _ = store.check_name(&name);
                    continue;
                };
                for index in chosen {
                    if index < chunks {
                        let hash = manifest.chunk_hashes[index as usize];
                        tasks.push((sealed::chunk_name(env.keys, &hash), hash));
                    }
                }
            }
            for (name, hash) in tasks {
                let _memory = pool.acquire(sealed::MAX_OBJECT_BYTES)?;
                let opened = match store.get_owned(&name) {
                    Ok(object) => sealed::open_blob_chunk_owned(env.keys, &hash, object).is_ok(),
                    Err(StoreError::Missing(_) | StoreError::Damaged(_)) => false,
                    Err(error) => return Err(error.into()),
                };
                report.read += 1;
                if !opened {
                    report.damaged.push(name);
                    env.state.mark_blob_confirmed(&row.hash, false)?;
                    let _ = store.check_name(&name);
                }
            }
        }
    }
    env.state
        .set_sample_counter(store.gateway_id(), gateway.sample_counter + 1)?;
    if let Some(last) = cursor {
        env.state.set_scrub_cursor(
            store.gateway_id(),
            Some(&Name::from_bytes(*last.as_bytes())),
        )?;
    }
    if records_damaged {
        env.state.withdraw(store.gateway_id())?;
    }
    Ok(report)
}
pub fn housekeeping(env: &Env<'_>, extra_roots: &[RecordsRef]) -> Result<(usize, usize)> {
    let Some(pool) = content::MemoryPool::try_new(768 * 1024)? else {
        return Ok((0, 0));
    };
    let _window_memory = pool.acquire(768 * 1024)?;
    let window = TreeWindow::new(env.state)?;
    for root in extra_roots {
        window.root(root)?;
    }
    if let Some(root) = env.newest()? {
        window.root(&root)?;
    }
    if let Some((name, _)) = env.state.paired_gateway()?.and_then(|gateway| gateway.conf)
        && let Some(root) = env.node_ref(&name)?
    {
        window.root(&root)?;
    }
    window.pinned_roots()?;
    let mut cursor = None;
    loop {
        let roots = window.root_page(cursor.as_ref())?;
        if roots.is_empty() {
            break;
        }
        for (name, reference) in roots {
            cursor = Some(name);
            let pinned = reference.is_none();
            let Some(root) = reference.or(env.node_ref(&name)?) else {
                continue;
            };
            match tree::visit_records(env, &root, tree::WalkMode::Nodes, &mut |reference| {
                window.insert(reference)
            }) {
                // The gateway has what this phone does not hold of a checkpoint it keeps.
                Err(super::PlaneError::NodeMissing(_)) if pinned => {}
                walked => walked?,
            }
        }
    }
    Ok((0, window.prune_nodes()?))
}

pub fn sync_priority_blobs(env: &Env<'_>, store: &dyn Store) -> Result<PassStats> {
    let Some(memory) = content::MemoryPool::try_new(8 * 1024 * 1024 + 256 * 1024)? else {
        return Ok(PassStats::default());
    };
    let mut pass = GatewayPass::priority_only(env, store, memory)?;
    let mut media_start = None;
    for _ in 0..BUNDLE_MAX_FRAMES * 4 {
        if pass.past_records() && media_start.is_none() {
            media_start = Some(pass.stats.bundles);
        }
        if media_start.is_some_and(|start| pass.stats.bundles > start) {
            pass.yield_after_bundle()?;
            if pass.stop_reason().is_some() {
                return Err(pass
                    .stop_error
                    .take()
                    .ok_or_else(|| invariant("a stopped priority pass has no cause"))?
                    .into());
            }
            break;
        }
        match pass.step()? {
            Step::Done => break,
            Step::Stopped(_) => {
                return Err(pass
                    .stop_error
                    .take()
                    .ok_or_else(|| invariant("a stopped priority pass has no cause"))?
                    .into());
            }
            Step::Worked | Step::Restarted => {}
        }
    }
    Ok(pass.stats)
}

impl tree::NodeSource for Env<'_> {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        tree::NodeSource::plaintext(
            &tree::VerifiedSource {
                keys: self.keys,
                source: self.state,
            },
            name,
        )
    }
}
