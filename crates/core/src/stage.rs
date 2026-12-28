use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::{self, BackupKeys, CHUNK_BYTES, Name, PlaintextHash};

use crate::error::{CoreError, Result};
use centraid_vault::backup::content::frontier::Frontier;
use centraid_vault::backup::content::{ChunkHashes, MemoryBudget};
use centraid_vault::backup::state::PartialIngest;

/// How many bytes one `chunk` frame may carry.
///
/// 512 KiB, because the C ABI copies each request buffer across the boundary,
/// so a frame is a transient allocation on both sides of it. A shell that
/// wants fewer round trips raises its own read size, not this.
pub const MAX_CHUNK_BYTES: usize = 512 * 1024;

/// How often an uploading file's progress is saved: a kill costs reading at most this many
/// chunks again, and the gateway already holds what they sealed to.
pub const SAVE_EVERY_CHUNKS: usize = 4;

/// How many sessions one core may hold open at once.
///
/// Five: three library readers, the previews of the photo before, and one file the member adds.
/// Every open session holds a file and, for a library item, its sealed chunks so far.
pub const MAX_OPEN_SESSIONS: usize = 5;

/// How long a session may sit without a frame before the next `begin` may
/// reap it. Ten minutes: a 100 MB file on a slow cloud provider still sends a
/// chunk well inside it, and a session past it has lost its sender.
pub const IDLE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// The tiers a shell may stage a derivative as.
pub const TIERS: [&str; 3] = ["thumb", "preview", "poster"];

/// What the door needs from the core to take a session.
pub struct Doors {
    /// The app's content store; `None` refuses owned bytes.
    pub store: Option<centraid_blobs::ByteStore>,
    /// Where a library item the pass asked for is sealed as it streams: present only when a
    /// gateway is paired and this core holds the vault's keys.
    pub seal: Option<SealInto>,
    /// A single OS original selected by an active Rust-owned whole-vault export.
    pub export: Option<ExportArchiveInto>,
}

/// The immutable photo descriptor the Rust export job is waiting for.
pub struct ExportArchiveInto {
    pub job_id: String,
    pub photo_id: String,
    pub hash: [u8; 32],
    pub byte_size: u64,
    pub media_type: String,
    pub staging_dir: PathBuf,
    pub cancelled: std::sync::Arc<AtomicBool>,
}

pub type Upload = std::sync::Arc<
    dyn Fn(
            sealed::Sealed,
            std::sync::Arc<centraid_vault::backup::content::MemoryBudget>,
        ) -> Result<()>
        + Send
        + Sync,
>;

pub type NeedsUpload = std::sync::Arc<dyn Fn(&Name) -> Result<bool> + Send + Sync>;
pub type Boundary = std::sync::Arc<dyn Fn() -> Result<()> + Send + Sync>;
pub type SaveHashes = std::sync::Arc<dyn Fn(&[PlaintextHash]) -> Result<()> + Send + Sync>;
pub type LoadHashes =
    std::sync::Arc<dyn Fn() -> Result<(Vec<PlaintextHash>, MemoryBudget)> + Send + Sync>;
pub struct PauseStore {
    pub save: SaveHashes,
    pub load: LoadHashes,
    pub clear: std::sync::Arc<dyn Fn() + Send + Sync>,
}
impl Drop for PauseStore {
    fn drop(&mut self) {
        (self.clear)();
    }
}

#[derive(Clone)]
pub struct GatewayProof {
    pub gateway_id: String,
    pub incarnation: [u8; 16],
}

pub type GatewaySession = std::sync::Arc<Mutex<Option<GatewayProof>>>;

pub struct SealInto {
    pub keys: BackupKeys,
    pub gateway: Option<GatewaySession>,
    pub final_check: Option<Boundary>,
    pub upload: Option<Upload>,
    pub missing: Option<NeedsUpload>,
    pub boundary: Option<Boundary>,
    pub pause: Option<PauseStore>,
    pub planned: Option<Planned>,
    pub resume: Option<ResumeInto>,
}

pub type SavePartial =
    std::sync::Arc<dyn Fn(&PartialIngest, &[PlaintextHash]) -> Result<()> + Send + Sync>;
pub type VerifyPrefix = std::sync::Arc<dyn Fn(&[PlaintextHash]) -> Result<bool> + Send + Sync>;

pub struct ResumeInto {
    pub source_key: String,
    pub version_token: String,
    pub declared_size: u64,
    pub saved: Option<PartialIngest>,
    pub saved_memory: Option<MemoryBudget>,
    pub verify_prefix: Option<VerifyPrefix>,
    pub save: SavePartial,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub h: PlaintextHash,
    pub len: u64,
    pub owed: Option<BTreeSet<Name>>,
    pub unknown: bool,
    pub asked: bool,
}

pub struct OsChunks {
    pub chunk_hashes: Vec<PlaintextHash>,
    pub confirmed: bool,
    pub gateway: Option<GatewayProof>,
    memory: MemoryBudget,
}

struct StreamActivity(std::sync::Arc<AtomicUsize>);

impl StreamActivity {
    fn new(active: std::sync::Arc<AtomicUsize>) -> Self {
        active.fetch_add(1, Ordering::SeqCst);
        Self(active)
    }
}

impl Drop for StreamActivity {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct ChunkSealer {
    keys: BackupKeys,
    gateway: Option<GatewaySession>,
    final_check: Option<Boundary>,
    upload: Option<Upload>,
    missing: Option<NeedsUpload>,
    boundary: Option<Boundary>,
    plan: Option<Planned>,
    buffer: Vec<u8>,
    memory: Option<std::sync::Arc<centraid_vault::backup::content::MemoryBudget>>,
    chunk_hashes: Option<ChunkHashes>,
    hash_capacity: usize,
    pause_store: Option<PauseStore>,
    confirmed: bool,
    frontier: Frontier,
    only_chunk: Option<PlaintextHash>,
    resume: Option<ResumeInto>,
    first_64k_hash: Option<[u8; 32]>,
    _activity: Option<StreamActivity>,
}

fn reserve_hash_window(capacity: usize) -> Result<MemoryBudget> {
    let bytes = capacity * std::mem::size_of::<PlaintextHash>();
    if capacity <= 128 {
        MemoryBudget::acquire(bytes).map_err(crate::phone::plane_error)
    } else {
        MemoryBudget::try_acquire(bytes)
            .map_err(crate::phone::plane_error)?
            .ok_or_else(|| invalid("the backup stream could not reserve its hash window"))
    }
}

impl ChunkSealer {
    fn new(mut into: SealInto, begin: &wire::StageBegin) -> Result<(Self, u64)> {
        let confirmed = into.upload.is_some();
        let mut accepted = into
            .resume
            .as_mut()
            .and_then(|resume| resume.saved.take())
            .filter(|saved| {
                begin.resume_offset > 0
                    && saved.confirmed_chunks.checked_mul(CHUNK_BYTES as u64)
                        == Some(begin.resume_offset)
                    && begin.resume_offset <= begin.byte_size
                    && begin.byte_size == saved.declared_size
                    && begin.version_token == saved.version_token
                    && saved.chunk_hashes.len() as u64 == saved.confirmed_chunks
                    && begin.resume_prefix.len() == 64 * 1024
                    && begin.resume_boundary.len() == 64 * 1024
                    && saved.first_64k_hash == Some(*blake3::hash(&begin.resume_prefix).as_bytes())
                    && saved.boundary_64k_hash
                        == Some(*blake3::hash(&begin.resume_boundary).as_bytes())
            })
            .and_then(|saved| {
                let frontier = Frontier::decode(&saved.blake3_frontier).ok()?;
                (frontier.len() == begin.resume_offset).then_some((saved, frontier))
            });
        if let Some((saved, _)) = &accepted {
            let verified = match into
                .resume
                .as_ref()
                .and_then(|resume| resume.verify_prefix.as_ref())
            {
                Some(verify) => verify(&saved.chunk_hashes)?,
                None => false,
            };
            if !verified {
                accepted = None;
            }
        }
        let (frontier, mut chunk_hashes, first_64k_hash, offset) = match accepted {
            Some((saved, frontier)) => (
                frontier,
                saved.chunk_hashes,
                saved.first_64k_hash,
                begin.resume_offset,
            ),
            None => (Frontier::new(), Vec::new(), None, 0),
        };
        let declared = into
            .planned
            .as_ref()
            .filter(|plan| !plan.unknown)
            .map_or(begin.byte_size, |plan| plan.len);
        let count = if declared == 0 {
            sealed::MAX_MANIFEST_CHUNKS
        } else {
            usize::try_from(declared.div_ceil(CHUNK_BYTES as u64).max(1))
                .map_err(|_| invalid("this file exceeds the backup manifest limit"))?
        };
        if count > sealed::MAX_MANIFEST_CHUNKS || chunk_hashes.len() > count {
            return Err(invalid("this file exceeds the backup manifest limit"));
        }
        let saved_memory = into
            .resume
            .as_mut()
            .and_then(|resume| resume.saved_memory.take());
        let saved_memory = if offset == 0 {
            drop(saved_memory);
            None
        } else {
            saved_memory
        };
        let capacity = chunk_hashes.len().max(128).min(count);
        let memory = reserve_hash_window(capacity)?;
        chunk_hashes.reserve_exact(capacity - chunk_hashes.len());
        let chunk_hashes =
            ChunkHashes::new(chunk_hashes, memory).map_err(crate::phone::plane_error)?;
        drop(saved_memory);
        Ok((
            Self {
                keys: into.keys,
                gateway: into.gateway,
                final_check: into.final_check,
                upload: into.upload,
                missing: into.missing,
                boundary: into.boundary,
                plan: into.planned,
                buffer: Vec::new(),
                memory: None,
                chunk_hashes: Some(chunk_hashes),
                hash_capacity: count,
                pause_store: into.pause,
                confirmed,
                frontier,
                only_chunk: None,
                resume: into.resume,
                first_64k_hash,
                _activity: None,
            },
            offset,
        ))
    }

    fn update(&mut self, mut payload: &[u8]) -> Result<()> {
        self.resume_hashes()?;
        while !payload.is_empty() {
            if self.memory.is_none() {
                match centraid_vault::backup::content::MemoryBudget::acquire(
                    sealed::MAX_OBJECT_BYTES,
                ) {
                    Ok(memory) => {
                        self.memory = Some(std::sync::Arc::new(memory));
                        self.buffer = Vec::with_capacity(sealed::MAX_OBJECT_BYTES);
                    }
                    Err(_) => {
                        self.confirmed = false;
                        return Err(invalid("the backup stream could not reserve its buffer"));
                    }
                }
            }
            let take = (CHUNK_BYTES - self.buffer.len()).min(payload.len());
            self.buffer.extend_from_slice(&payload[..take]);
            payload = &payload[take..];
            if self.buffer.len() == CHUNK_BYTES {
                let chunk = std::mem::take(&mut self.buffer);
                self.seal(chunk)?;
                self.memory.take();
                if let Some(boundary) = &self.boundary
                    && boundary().is_err()
                {
                    self.confirmed = false;
                }
            }
        }
        Ok(())
    }

    fn seal(&mut self, chunk: Vec<u8>) -> Result<()> {
        let hash = PlaintextHash::of(&chunk);
        let only = chunk.len() < CHUNK_BYTES && self.frontier.is_empty();
        if only {
            self.only_chunk = Some(hash);
        } else {
            self.frontier
                .update(&chunk)
                .map_err(crate::phone::plane_error)?;
        }
        if self.first_64k_hash.is_none() && chunk.len() >= 64 * 1024 {
            self.first_64k_hash = Some(*blake3::hash(&chunk[..64 * 1024]).as_bytes());
        }
        let hashes = self
            .chunk_hashes
            .as_mut()
            .expect("an active stream has its hashes");
        if hashes.len() * std::mem::size_of::<PlaintextHash>() == hashes.bytes() {
            hashes
                .grow_to((hashes.len().max(64) * 2).min(self.hash_capacity))
                .map_err(crate::phone::plane_error)?;
        }
        hashes
            .push(hash)
            .map_err(|_| invalid("this file exceeds its declared backup chunk count"))?;
        let sealed_chunks = hashes.len();
        let boundary = (chunk.len() == CHUNK_BYTES
            && sealed_chunks.is_multiple_of(SAVE_EVERY_CHUNKS))
        .then(|| *blake3::hash(&chunk[CHUNK_BYTES - 64 * 1024..]).as_bytes());
        self.send_chunk(chunk, &hash);
        self.memory.take();
        if self.confirmed
            && boundary.is_some()
            && let Some(resume) = self.resume.as_ref()
            && resume.declared_size > 0
            && let Ok(encoded) = self.frontier.encode()
        {
            let partial = PartialIngest {
                source_key: resume.source_key.clone(),
                version_token: resume.version_token.clone(),
                declared_size: resume.declared_size,
                confirmed_chunks: self.chunk_hashes.as_ref().expect("active hashes").len() as u64,
                chunk_hashes: Vec::new(),
                first_64k_hash: self.first_64k_hash,
                boundary_64k_hash: boundary,
                blake3_frontier: encoded,
                updated_at_ms: 0,
            };
            if (resume.save)(
                &partial,
                self.chunk_hashes.as_ref().expect("active hashes").values(),
            )
            .is_err()
            {
                self.confirmed = false;
            }
        }
        Ok(())
    }

    fn send_chunk(&mut self, chunk: Vec<u8>, hash: &PlaintextHash) {
        let name = sealed::chunk_name(&self.keys, hash);
        let wanted = self
            .plan
            .as_ref()
            .and_then(|plan| plan.owed.as_ref())
            .is_none_or(|owed| owed.contains(&name));
        if !wanted {
            return;
        }
        if let Some(missing) = self.missing.as_ref() {
            match missing(&name) {
                Ok(false) => return,
                Ok(true) => {}
                Err(_) => {
                    self.confirmed = false;
                    return;
                }
            }
        }
        let Some(upload) = self.upload.as_ref() else {
            return;
        };
        let Some(memory) = self.memory.as_ref().cloned() else {
            self.confirmed = false;
            return;
        };
        match sealed::seal_blob_chunk_owned(&self.keys, chunk) {
            Ok(sealed) => self.confirmed &= upload(sealed, memory).is_ok(),
            Err(_) => self.confirmed = false,
        }
    }

    fn finish(mut self, len: u64) -> Result<(PlaintextHash, OsChunks)> {
        self.resume_hashes()?;
        if !self.buffer.is_empty() || len == 0 {
            if self.memory.is_none() {
                self.memory = Some(std::sync::Arc::new(
                    centraid_vault::backup::content::MemoryBudget::acquire(
                        sealed::MAX_OBJECT_BYTES,
                    )
                    .map_err(crate::phone::plane_error)?,
                ));
                self.buffer = Vec::with_capacity(sealed::MAX_OBJECT_BYTES);
            }
            let rest = std::mem::take(&mut self.buffer);
            self.seal(rest)?;
        }
        let hash = self
            .only_chunk
            .unwrap_or_else(|| PlaintextHash::from_bytes(self.frontier.finalize()));
        if self
            .plan
            .as_ref()
            .is_some_and(|plan| !plan.unknown && (hash != plan.h || len != plan.len))
        {
            return Err(invalid("the library file changed while it was being read"));
        }
        drop(std::mem::take(&mut self.buffer));
        self.memory.take();
        let (chunk_hashes, metadata_memory) = self
            .chunk_hashes
            .take()
            .expect("resumed hashes")
            .into_parts();
        let mut chunk_hashes = chunk_hashes;
        if len > CHUNK_BYTES as u64 {
            let manifest = sealed::BlobManifest {
                blob_hash: hash,
                total_size: len,
                chunk_hashes,
            };
            if let Some(upload) = self.upload.as_ref() {
                let body_bytes = sealed::MANIFEST_HEADER_BYTES
                    + manifest.chunk_hashes.len() * std::mem::size_of::<PlaintextHash>();
                let memory = std::sync::Arc::new(
                    centraid_vault::backup::content::MemoryBudget::acquire(
                        centraid_vault::backup::content::sealed_capacity(body_bytes),
                    )
                    .map_err(crate::phone::plane_error)?,
                );
                match sealed::seal_blob_manifest(&self.keys, &manifest) {
                    Ok(sealed) => {
                        self.confirmed &= upload(sealed, memory).is_ok();
                    }
                    Err(_) => self.confirmed = false,
                }
            }
            chunk_hashes = manifest.chunk_hashes;
        }
        if self.confirmed
            && let Some(check) = &self.final_check
        {
            self.confirmed = check().is_ok();
        }
        Ok((
            hash,
            OsChunks {
                chunk_hashes,
                confirmed: self.confirmed,
                gateway: self.gateway.as_ref().and_then(|gateway| {
                    gateway
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone()
                }),
                memory: metadata_memory,
            },
        ))
    }

    fn pause(&mut self) -> Result<()> {
        if !self.buffer.is_empty() || !self.frontier.len().is_multiple_of(CHUNK_BYTES as u64) {
            return Err(invalid(
                "a library stream pauses at a complete backup chunk",
            ));
        }
        let store = self
            .pause_store
            .as_ref()
            .ok_or_else(|| invalid("this stream cannot retain its provider cursor"))?;
        if let Some(hashes) = self.chunk_hashes.take() {
            if let Err(error) = (store.save)(hashes.values()) {
                self.chunk_hashes = Some(hashes);
                return Err(error);
            }
            drop(hashes);
        }
        self.memory.take();
        Ok(())
    }

    fn resume_hashes(&mut self) -> Result<()> {
        if self.chunk_hashes.is_some() {
            return Ok(());
        }
        let store = self
            .pause_store
            .as_ref()
            .ok_or_else(|| invalid("the paused stream has no metadata source"))?;
        let (mut hashes, old_memory) = (store.load)()?;
        let capacity = hashes.len().max(128).min(self.hash_capacity);
        let memory = reserve_hash_window(capacity)?;
        hashes.reserve_exact(capacity - hashes.len());
        self.chunk_hashes =
            Some(ChunkHashes::new(hashes, memory).map_err(crate::phone::plane_error)?);
        drop(old_memory);
        Ok(())
    }
}

enum Reading {
    Hashed(Box<blake3::Hasher>),
    Sealed(Box<ChunkSealer>),
}

enum Holding {
    Owned {
        // BOXED, as the library's state is: a write hashes as it goes.
        writer: Box<centraid_blobs::Writer>,
        /// `(for_hash hex, tier)` for a derivative.
        derivative: Option<(String, String)>,
    },
    Library {
        os_ref: String,
        edited: bool,
        source_key: String,
        version_token: String,
        paired_role: String,
        capture_offset_min: Option<i32>,
        capture_latitude: Option<f64>,
        capture_longitude: Option<f64>,
        // BOXED: a hasher and a sealer are kilobytes of state, and a session
        // table of owned writers should not be sized for them.
        reading: Reading,
    },
    HashOnly(Box<blake3::Hasher>),
    ExportArchive {
        file: ExportTemp,
        job_id: String,
        photo_id: String,
        expected: [u8; 32],
        expected_len: u64,
        hasher: Box<blake3::Hasher>,
        cancelled: std::sync::Arc<AtomicBool>,
    },
}

struct ExportTemp {
    file: Option<File>,
    path: PathBuf,
    keep: bool,
}

impl Drop for ExportTemp {
    fn drop(&mut self) {
        self.file.take();
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

struct Session {
    media_type: String,
    declared: Option<u64>,
    next_seq: u64,
    received: u64,
    holding: Holding,
    /// When the last frame for this session arrived.
    touched: Instant,
}

/// Every open staging session on one core.
#[derive(Default)]
pub struct Staging {
    active_backup: std::sync::Arc<AtomicUsize>,
    sessions: Mutex<BTreeMap<String, Session>>,
    minted: Mutex<u64>,
}

impl std::fmt::Debug for Staging {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Staging")
            .field("open", &self.open())
            .finish()
    }
}

/// What a completed session produced, for the core to record.
pub enum Staged {
    /// Owned bytes, in the content store.
    Owned {
        stored: centraid_blobs::Stored,
        media_type: String,
        /// `(for_hash hex, tier)` for a derivative.
        derivative: Option<(String, String)>,
    },
    /// A library item, hashed while its admitted chunks stream to the gateway.
    Library(Box<crate::phone::import::Original>),
    /// One original supplied to a ZIP job, held only in a temporary stage file until verified.
    ExportArchive {
        path: PathBuf,
        staging_id: String,
        job_id: String,
        photo_id: String,
        hash: PlaintextHash,
        len: u64,
        media_type: String,
        expected: PlaintextHash,
        expected_len: u64,
    },
    /// A read-only hash result; no bytes or ledger state were persisted.
    HashOnly { hash: PlaintextHash, len: u64 },
}

fn invalid(detail: impl Into<String>) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.into(),
    }
}

struct ParsedStageSource {
    library: bool,
    hash_only: bool,
    archive: Option<ArchiveStageSource>,
    derivative: Option<(String, String)>,
}

/// The immutable export descriptor carried by one archive-original stage.
struct ArchiveStageSource {
    job_id: String,
    photo_id: String,
    expected_hash: [u8; 32],
    byte_size: u64,
    media_type: String,
}

/// Read a `begin`'s fields, refusing the ones that contradict each other.
fn source_of(begin: &wire::StageBegin) -> Result<ParsedStageSource> {
    let (library, is_archive, hash_only) = match wire::StageSource::try_from(begin.source) {
        Ok(wire::StageSource::Unspecified | wire::StageSource::Owned) => (false, false, false),
        Ok(wire::StageSource::OsLibrary) => (true, false, false),
        Ok(wire::StageSource::ExportArchive) => (false, true, false),
        Ok(wire::StageSource::HashOnly) => (false, false, true),
        Err(_) => return Err(invalid(format!("{} is not a stage source", begin.source))),
    };
    if (!hash_only && library == begin.os_ref.is_empty())
        || ((is_archive || hash_only) && !begin.os_ref.is_empty())
    {
        return Err(invalid(if library {
            "an item from the library names its identifier (`os_ref`)"
        } else {
            "owned bytes carry no library identifier"
        }));
    }
    if begin.os_edited && !library {
        return Err(invalid(
            "only a library item can have been edited in the library",
        ));
    }
    let export_fields = !begin.export_job_id.is_empty()
        || !begin.export_photo_id.is_empty()
        || !begin.export_hash.is_empty();
    let archive = if is_archive {
        if begin.export_job_id.is_empty()
            || begin.export_photo_id.is_empty()
            || begin.export_hash.len() != 32
            || begin.byte_size == 0
            || !begin.for_hash.is_empty()
            || !begin.tier.is_empty()
        {
            return Err(invalid(
                "an export original carries its snapshot job, photo, hash and size",
            ));
        }
        Some(ArchiveStageSource {
            job_id: begin.export_job_id.clone(),
            photo_id: begin.export_photo_id.clone(),
            expected_hash: <[u8; 32]>::try_from(begin.export_hash.as_slice())
                .map_err(|_| invalid("an export original names a 32-byte snapshot hash"))?,
            byte_size: begin.byte_size,
            media_type: begin.media_type.clone(),
        })
    } else if export_fields {
        return Err(invalid(
            "only an export archive stage carries export snapshot fields",
        ));
    } else {
        None
    };
    if hash_only && (export_fields || begin.os_edited) {
        return Err(invalid(
            "a hash-only stream carries no persistence metadata",
        ));
    }
    let derivative = match (begin.for_hash.is_empty(), begin.tier.is_empty()) {
        (true, true) => None,
        (false, false) => {
            let parent = <[u8; 32]>::try_from(begin.for_hash.as_slice())
                .map_err(|_| invalid("`for_hash` is a 32-byte content hash"))?;
            if !TIERS.contains(&begin.tier.as_str()) {
                return Err(invalid(format!(
                    "`{}` is not a tier: thumb, preview or poster",
                    begin.tier
                )));
            }
            if library || hash_only {
                return Err(invalid(
                    "a derivative is the app's own bytes, never a hash-only stream",
                ));
            }
            Some((hex::encode(parent), begin.tier.clone()))
        }
        _ => return Err(invalid("a derivative names both its parent and its tier")),
    };
    Ok(ParsedStageSource {
        library,
        hash_only,
        archive,
        derivative,
    })
}

impl Staging {
    pub fn backup_stream_open(&self) -> bool {
        self.active_backup.load(Ordering::SeqCst) > 0
    }

    /// Open a session.
    ///
    /// # Errors
    /// [`CoreError::InvalidRequest`] for an inconsistent request or too many sessions.
    /// [`CoreError::Unavailable`] for owned bytes without a content store.
    /// [`CoreError::Vault`] if opening the staging file fails, including a full disk.
    pub fn begin(&self, begin: &wire::StageBegin, doors: Doors) -> Result<wire::StageBegun> {
        self.begin_at(begin, doors, Instant::now())
    }

    /// [`Self::begin`] at a given instant, so a test names the idle time
    /// instead of waiting for it.
    fn begin_at(
        &self,
        begin: &wire::StageBegin,
        doors: Doors,
        now: Instant,
    ) -> Result<wire::StageBegun> {
        let source = source_of(begin)?;
        if doors
            .export
            .as_ref()
            .is_some_and(|into| into.cancelled.load(Ordering::SeqCst))
        {
            return Err(invalid("the whole-vault export was cancelled"));
        }
        let mut sessions = self.lock_sessions()?;
        if sessions.len() >= MAX_OPEN_SESSIONS {
            // A FULL TABLE REAPS THE SESSIONS NOBODY IS FEEDING: dropping one
            // closes its writer and removes its partial bytes.
            sessions
                .retain(|_, session| now.saturating_duration_since(session.touched) < IDLE_LIMIT);
        }
        if sessions.len() >= MAX_OPEN_SESSIONS {
            return Err(invalid(format!(
                "{MAX_OPEN_SESSIONS} staging sessions are already open"
            )));
        }
        let staging_id = {
            let mut minted = self.minted.lock().map_err(|_| poisoned())?;
            *minted += 1;
            format!("stage-{minted}")
        };
        let declared = (begin.byte_size > 0).then_some(begin.byte_size);
        if source.library
            && doors
                .seal
                .as_ref()
                .is_some_and(|into| into.planned.is_some() || !begin.source_key.is_empty())
            && (sessions.values().filter(|session|matches!(&session.holding,Holding::Library{reading:Reading::Sealed(_),..})).count()>=3
                || sessions.values().any(|session|matches!(&session.holding,Holding::Library{reading:Reading::Sealed(seal),..} if seal.chunk_hashes.is_some())))
        {
            return Err(invalid("another library file is already streaming"));
        }
        let mut resume_offset = 0;
        let holding = if source.hash_only {
            Holding::HashOnly(Box::new(blake3::Hasher::new()))
        } else if source.library {
            Holding::Library {
                os_ref: begin.os_ref.clone(),
                edited: begin.os_edited,
                source_key: begin.source_key.clone(),
                version_token: begin.version_token.clone(),
                paired_role: begin.paired_role.clone(),
                capture_offset_min: begin.capture_offset_min,
                capture_latitude: begin.capture_latitude,
                capture_longitude: begin.capture_longitude,
                reading: doors
                    .seal
                    .map(|into| -> Result<Option<Box<ChunkSealer>>> {
                        if into.planned.as_ref().is_some_and(|planned| {
                            !planned.unknown && declared.is_some_and(|size| size != planned.len)
                        }) || (into.planned.is_none() && begin.source_key.is_empty())
                        {
                            return Ok(None);
                        }
                        let (mut sealer, offset) = ChunkSealer::new(into, begin)?;
                        sealer._activity = Some(StreamActivity::new(std::sync::Arc::clone(
                            &self.active_backup,
                        )));
                        resume_offset = offset;
                        Ok(Some(Box::new(sealer)))
                    })
                    .transpose()?
                    .flatten()
                    .map_or_else(
                        || Reading::Hashed(Box::new(blake3::Hasher::new())),
                        Reading::Sealed,
                    ),
            }
        } else if let Some(snapshot) = source.archive {
            let into = doors.export.ok_or_else(|| {
                invalid("there is no active export job waiting for these original bytes")
            })?;
            if snapshot.job_id != into.job_id
                || snapshot.photo_id != into.photo_id
                || snapshot.expected_hash != into.hash
                || snapshot.byte_size != into.byte_size
                || snapshot.media_type != into.media_type
            {
                return Err(invalid(
                    "the export original does not match the active snapshot descriptor",
                ));
            }
            let path = into.staging_dir.join(format!("{staging_id}.original"));
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(stage_io_error)?;
            Holding::ExportArchive {
                file: ExportTemp {
                    file: Some(file),
                    path,
                    keep: false,
                },
                job_id: snapshot.job_id,
                photo_id: snapshot.photo_id,
                expected: snapshot.expected_hash,
                expected_len: snapshot.byte_size,
                hasher: Box::new(blake3::Hasher::new()),
                cancelled: std::sync::Arc::clone(&into.cancelled),
            }
        } else {
            let store = doors.store.ok_or_else(|| CoreError::Unavailable {
                reason: "this core has no content store, so it cannot keep staged bytes".to_owned(),
            })?;
            Holding::Owned {
                writer: Box::new(store.writer().map_err(stage_store_error)?),
                derivative: source.derivative,
            }
        };
        sessions.insert(
            staging_id.clone(),
            Session {
                media_type: begin.media_type.clone(),
                declared,
                next_seq: 0,
                received: resume_offset,
                holding,
                touched: now,
            },
        );
        if sessions.get(&staging_id).is_some_and(|session| {
            matches!(
                &session.holding,
                Holding::ExportArchive { cancelled, .. }
                    if cancelled.load(Ordering::SeqCst)
            )
        }) {
            sessions.remove(&staging_id);
            return Err(invalid("the whole-vault export was cancelled"));
        }
        Ok(wire::StageBegun {
            staging_id,
            chunk_bytes: MAX_CHUNK_BYTES as u64,
            resume_offset,
        })
    }

    /// Take one chunk.
    ///
    /// # Errors
    /// [`CoreError::InvalidRequest`] for an unknown session, an out-of-order or
    /// oversized chunk, or bytes past the declared size. A local write failure
    /// returns [`CoreError::Vault`] and preserves the disk-full error.
    /// A refused write closes the session.
    pub fn chunk(&self, staging_id: &str, seq: u64, payload: &[u8]) -> Result<wire::StageChunked> {
        let mut sessions = self.lock_sessions()?;
        let answer = {
            let session = sessions
                .get_mut(staging_id)
                .ok_or_else(|| unknown_session(staging_id))?;
            Self::take(session, seq, payload)
        };
        if answer.is_err() {
            // ANY REFUSAL CLOSES THE SESSION (#1202): the shell ends a stage
            // where it was refused and there is no resume, so keeping it would
            // only hold one of four places and a partial file.
            sessions.remove(staging_id);
        }
        answer
    }

    pub fn pause(&self, staging_id: &str) -> Result<wire::StageChunked> {
        let mut sessions = self.lock_sessions()?;
        let session = sessions
            .get_mut(staging_id)
            .ok_or_else(|| unknown_session(staging_id))?;
        let Holding::Library {
            reading: Reading::Sealed(seal),
            ..
        } = &mut session.holding
        else {
            return Err(invalid(
                "only a library stream can retain a provider cursor",
            ));
        };
        seal.pause()?;
        session.touched = Instant::now();
        Ok(wire::StageChunked {
            received: session.received,
        })
    }

    fn take(session: &mut Session, seq: u64, payload: &[u8]) -> Result<wire::StageChunked> {
        if seq != session.next_seq {
            return Err(invalid(format!(
                "chunk {seq} arrived where {} was expected",
                session.next_seq
            )));
        }
        if payload.len() > MAX_CHUNK_BYTES {
            return Err(invalid(format!(
                "a chunk of {} bytes is over the {MAX_CHUNK_BYTES}-byte ceiling",
                payload.len()
            )));
        }
        let after = session.received.saturating_add(payload.len() as u64);
        if let Some(declared) = session.declared
            && after > declared
        {
            return Err(invalid(format!(
                "the chunks carry more bytes than the {declared} declared"
            )));
        }
        let written = match &mut session.holding {
            Holding::Owned { writer, .. } => writer.write(payload).map_err(stage_store_error),
            Holding::Library { reading, .. } => match reading {
                Reading::Hashed(hasher) => {
                    hasher.update(payload);
                    Ok(())
                }
                Reading::Sealed(sealer) => sealer.update(payload),
            },
            Holding::HashOnly(hasher) => {
                hasher.update(payload);
                Ok(())
            }
            Holding::ExportArchive {
                file,
                hasher,
                cancelled,
                ..
            } => {
                if cancelled.load(Ordering::SeqCst) {
                    return Err(invalid("the whole-vault export was cancelled"));
                }
                let output = file.file.as_mut().ok_or_else(|| CoreError::Unavailable {
                    reason: "the staged export original is already closed".to_owned(),
                })?;
                output.write_all(payload).map_err(stage_io_error)?;
                hasher.update(payload);
                Ok(())
            }
        };
        written?;
        session.touched = Instant::now();
        session.received = after;
        session.next_seq += 1;
        Ok(wire::StageChunked { received: after })
    }

    /// Drop a session and its partial bytes: the shell's read broke, or its
    /// task was cancelled, after `begin`. An unknown id is not an error, since
    /// the core may already have closed the session on a refused chunk.
    pub fn abort(&self, staging_id: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(staging_id);
        }
    }

    pub(crate) fn cancel_library_source(&self, source_key: Option<&str>) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.retain(|_, session| {
                !matches!(&session.holding, Holding::Library { source_key: current, .. }
                    if source_key.is_none_or(|source| source == current))
            });
        }
    }

    /// Close every partial export-original stream after its job is cancelled.
    /// A frame holds this table lock for at most its fixed 512 KiB write.
    pub fn cancel_export(&self, job_id: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.retain(|_, session| {
                !matches!(
                    &session.holding,
                    Holding::ExportArchive { job_id: owner, .. } if owner == job_id
                )
            });
        }
    }

    /// Close the session and hand back what it produced.
    ///
    /// The session is **removed before the length is checked**: a close that
    /// failed must not leave bytes behind for a second attempt to append to.
    ///
    /// # Errors
    /// [`CoreError::InvalidRequest`] for an unknown session or a short one.
    /// [`CoreError::Vault`] if finishing the file fails, including a full disk.
    pub fn end(&self, staging_id: &str) -> Result<Staged> {
        let session = self
            .lock_sessions()?
            .remove(staging_id)
            .ok_or_else(|| unknown_session(staging_id))?;
        if matches!(
            &session.holding,
            Holding::ExportArchive { cancelled, .. } if cancelled.load(Ordering::SeqCst)
        ) {
            return Err(invalid("the whole-vault export was cancelled"));
        }
        if let Some(declared) = session.declared
            && session.received != declared
        {
            return Err(invalid(format!(
                "the session declared {declared} bytes and {} arrived",
                session.received
            )));
        }
        Ok(match session.holding {
            Holding::Owned { writer, derivative } => Staged::Owned {
                stored: (*writer).finish().map_err(stage_store_error)?,
                media_type: session.media_type,
                derivative,
            },
            Holding::Library {
                os_ref,
                edited,
                source_key,
                version_token,
                paired_role,
                capture_offset_min,
                capture_latitude,
                capture_longitude,
                reading,
            } => {
                let len = session.received;
                let (hash, sealed) = match reading {
                    Reading::Sealed(sealer) => {
                        let (hash, chunks) = (*sealer).finish(len)?;
                        (hash, Some(chunks))
                    }
                    Reading::Hashed(hasher) => (
                        PlaintextHash::from_bytes(*hasher.finalize().as_bytes()),
                        None,
                    ),
                };
                let (manifest, proof, memory) = sealed.map_or((None, None, None), |sealed| {
                    (
                        (len > CHUNK_BYTES as u64).then_some(sealed::BlobManifest {
                            blob_hash: hash,
                            total_size: len,
                            chunk_hashes: sealed.chunk_hashes,
                        }),
                        sealed.gateway.filter(|_| sealed.confirmed),
                        Some(sealed.memory),
                    )
                });
                Staged::Library(Box::new(crate::phone::import::Original {
                    hash,
                    len,
                    os_ref,
                    edited,
                    source_key,
                    version_token,
                    role: paired_role,
                    offset_min: capture_offset_min,
                    latitude: capture_latitude,
                    longitude: capture_longitude,
                    manifest,
                    proof,
                    memory,
                }))
            }
            Holding::HashOnly(hasher) => Staged::HashOnly {
                hash: PlaintextHash::from_bytes(*hasher.finalize().as_bytes()),
                len: session.received,
            },
            Holding::ExportArchive {
                mut file,
                job_id,
                photo_id,
                expected,
                expected_len,
                hasher,
                ..
            } => {
                if let Some(output) = file.file.as_mut() {
                    output.flush().map_err(stage_io_error)?;
                    output.sync_all().map_err(stage_io_error)?;
                }
                file.file.take();
                file.keep = true;
                Staged::ExportArchive {
                    path: file.path.clone(),
                    staging_id: staging_id.to_owned(),
                    job_id,
                    photo_id,
                    hash: PlaintextHash::from_bytes(*hasher.finalize().as_bytes()),
                    len: session.received,
                    media_type: session.media_type,
                    expected: PlaintextHash::from_bytes(expected),
                    expected_len,
                }
            }
        })
    }

    /// How many sessions are open. For a shell's own refusals and for tests.
    pub fn open(&self) -> usize {
        self.sessions.lock().map(|held| held.len()).unwrap_or(0)
    }

    fn lock_sessions(&self) -> Result<std::sync::MutexGuard<'_, BTreeMap<String, Session>>> {
        self.sessions.lock().map_err(|_| poisoned())
    }
}

fn stage_store_error(error: centraid_blobs::StoreError) -> CoreError {
    match error {
        centraid_blobs::StoreError::Io { source, .. } => stage_io_error(source),
        other => CoreError::Invariant {
            context: format!("staging content: {other}"),
        },
    }
}

fn stage_io_error(error: std::io::Error) -> CoreError {
    centraid_vault::VaultError::from(error).into()
}

fn unknown_session(staging_id: &str) -> CoreError {
    invalid(format!("`{staging_id}` is not an open staging session"))
}

fn poisoned() -> CoreError {
    CoreError::Unavailable {
        reason: "the staging table is poisoned by an earlier panic".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_full_content_store_and_export_volume_ask_for_space() {
        let full = || std::io::Error::from(std::io::ErrorKind::StorageFull);
        let owned = stage_store_error(centraid_blobs::StoreError::Io {
            path: PathBuf::from("vault.bytes"),
            source: full(),
        });
        for error in [owned, stage_io_error(full())] {
            assert_eq!(error.code(), wire::ErrorCode::DiskFull);
        }
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_ne!(stage_io_error(denied).code(), wire::ErrorCode::DiskFull);
    }

    fn payload(size: usize) -> Vec<u8> {
        // Not zeroes: a digest over a run of zeroes would pass an assembler
        // that dropped a chunk of them.
        (0..size).map(|at| (at % 251) as u8).collect()
    }

    fn send(staging: &Staging, id: &str, bytes: &[u8]) -> Result<()> {
        for (seq, window) in bytes.chunks(MAX_CHUNK_BYTES).enumerate() {
            staging.chunk(id, seq as u64, window)?;
        }
        Ok(())
    }

    struct Rig {
        _dir: tempfile::TempDir,
        store: centraid_blobs::ByteStore,
        area: Arc<UploadLog>,
    }

    #[derive(Default)]
    struct UploadLog {
        objects: Mutex<BTreeMap<Name, Vec<u8>>>,
    }

    impl UploadLog {
        fn names(&self) -> Result<Vec<Name>> {
            Ok(self
                .objects
                .lock()
                .map_err(|_| poisoned())?
                .keys()
                .copied()
                .collect())
        }

        fn sink(self: &Arc<Self>) -> Upload {
            let log = Arc::clone(self);
            Arc::new(move |sealed, _memory| {
                log.objects
                    .lock()
                    .map_err(|_| poisoned())?
                    .insert(sealed.name, sealed.object);
                Ok(())
            })
        }
    }

    fn rig() -> Rig {
        let dir = tempfile::tempdir().expect("a directory");
        let store = centraid_blobs::ByteStore::open(dir.path().join("v.bytes")).expect("a store");
        Rig {
            _dir: dir,
            store,
            area: Arc::new(UploadLog::default()),
        }
    }

    impl Rig {
        /// The doors a stream no pass asked for opens with: sealed nothing.
        fn doors(&self) -> Doors {
            Doors {
                store: Some(self.store.clone()),
                export: None,
                seal: Some(SealInto {
                    keys: keys(),
                    gateway: None,
                    final_check: None,
                    upload: Some(self.area.sink()),
                    missing: None,
                    boundary: None,
                    pause: None,
                    planned: None,
                    resume: None,
                }),
            }
        }

        /// The doors a stream the last pass asked for opens with.
        fn planned(&self, planned: Planned) -> Doors {
            self.planned_in(Arc::clone(&self.area), planned)
        }

        fn planned_in(&self, area: Arc<UploadLog>, planned: Planned) -> Doors {
            Doors {
                store: Some(self.store.clone()),
                export: None,
                seal: Some(SealInto {
                    keys: keys(),
                    gateway: Some(proof()),
                    final_check: None,
                    upload: Some(area.sink()),
                    missing: None,
                    boundary: None,
                    pause: None,
                    planned: Some(planned),
                    resume: None,
                }),
            }
        }
    }

    fn keys() -> BackupKeys {
        BackupKeys::from_root(&[7; 32], &[8; 32])
    }

    /// Stream `bytes` as a library item through `doors`, and close it.
    fn stream(staging: &Staging, begin: &wire::StageBegin, doors: Doors, bytes: &[u8]) -> Staged {
        let begun = staging.begin(begin, doors).expect("begun");
        send(staging, &begun.staging_id, bytes).expect("chunked");
        staging.end(&begun.staging_id).expect("ended")
    }

    fn original_of(staged: Staged) -> crate::phone::import::Original {
        let Staged::Library(original) = staged else {
            panic!("a library item stages as one");
        };
        *original
    }

    fn proof() -> GatewaySession {
        Arc::new(Mutex::new(Some(GatewayProof {
            gateway_id: "gateway".to_owned(),
            incarnation: [3; 16],
        })))
    }

    fn owned(media_type: &str, size: u64) -> wire::StageBegin {
        wire::StageBegin {
            media_type: media_type.to_owned(),
            byte_size: size,
            ..wire::StageBegin::default()
        }
    }

    fn archive_begin(bytes: &[u8]) -> wire::StageBegin {
        wire::StageBegin {
            source: wire::StageSource::ExportArchive as i32,
            byte_size: bytes.len() as u64,
            media_type: "image/jpeg".to_owned(),
            export_job_id: "vault-export-test".to_owned(),
            export_photo_id: "photo-1".to_owned(),
            export_hash: blake3::hash(bytes).as_bytes().to_vec(),
            ..wire::StageBegin::default()
        }
    }

    fn archive_doors(dir: PathBuf, bytes: &[u8], cancelled: Arc<AtomicBool>) -> Doors {
        Doors {
            store: None,
            seal: None,
            export: Some(ExportArchiveInto {
                job_id: "vault-export-test".to_owned(),
                photo_id: "photo-1".to_owned(),
                hash: *blake3::hash(bytes).as_bytes(),
                byte_size: bytes.len() as u64,
                media_type: "image/jpeg".to_owned(),
                staging_dir: dir,
                cancelled,
            }),
        }
    }

    /// THE HANDLE IS THE VAULT'S OWN NAME FOR THE BYTES, and owned bytes land
    /// in the store, streamed.
    #[test]
    fn a_streamed_original_is_named_by_the_vaults_own_digest() {
        let rig = rig();
        let bytes = payload(3 * 1024 * 1024);
        let staging = Staging::default();
        let begun = staging
            .begin(&owned("image/heic", bytes.len() as u64), rig.doors())
            .expect("begun");
        assert_eq!(begun.chunk_bytes, MAX_CHUNK_BYTES as u64);
        send(&staging, &begun.staging_id, &bytes).expect("chunked");
        let Staged::Owned {
            stored, media_type, ..
        } = staging.end(&begun.staging_id).expect("ended")
        else {
            panic!("owned bytes stage as owned");
        };
        assert_eq!(
            stored.hash.to_hex(),
            centraid_vault::blob::content_digest(&bytes),
            "the handle is what the vault deduplicates on"
        );
        assert_eq!(std::fs::read(&stored.path).expect("reads"), bytes);
        assert_eq!(media_type, "image/heic");
        assert_eq!(staging.open(), 0, "a closed session is gone");
    }

    #[test]
    fn cancelling_an_export_original_midstream_removes_its_partial_file() {
        let rig = rig();
        let bytes = payload(1024);
        let staging_dir = rig._dir.path().join("export-job");
        std::fs::create_dir_all(&staging_dir).expect("an export staging folder");
        let cancelled = Arc::new(AtomicBool::new(false));
        let staging = Staging::default();
        let begun = staging
            .begin(
                &archive_begin(&bytes),
                archive_doors(staging_dir.clone(), &bytes, Arc::clone(&cancelled)),
            )
            .expect("the snapshot original begins");
        staging
            .chunk(&begun.staging_id, 0, &bytes[..512])
            .expect("one bounded frame is staged");
        assert_eq!(
            std::fs::read_dir(&staging_dir).expect("lists").count(),
            1,
            "the active stream owns one temp file"
        );
        cancelled.store(true, Ordering::SeqCst);
        assert!(staging.chunk(&begun.staging_id, 1, &bytes[512..]).is_err());
        assert_eq!(staging.open(), 0, "the cancelled session is gone");
        assert_eq!(
            std::fs::read_dir(&staging_dir).expect("lists").count(),
            0,
            "cancellation removes the partial plaintext original"
        );
    }

    #[test]
    fn an_export_stage_returns_only_a_verified_temp_receipt() {
        let rig = rig();
        let bytes = payload(1024);
        let staging_dir = rig._dir.path().join("export-job");
        std::fs::create_dir_all(&staging_dir).expect("an export staging folder");
        let staging = Staging::default();
        let begun = staging
            .begin(
                &archive_begin(&bytes),
                archive_doors(
                    staging_dir.clone(),
                    &bytes,
                    Arc::new(AtomicBool::new(false)),
                ),
            )
            .expect("the snapshot original begins");
        send(&staging, &begun.staging_id, &bytes).expect("frames are staged");
        let Staged::ExportArchive {
            path,
            staging_id,
            hash,
            len,
            expected,
            expected_len,
            ..
        } = staging.end(&begun.staging_id).expect("the receipt closes")
        else {
            panic!("an archive stream returns a temporary receipt");
        };
        assert_eq!(staging_id, begun.staging_id);
        assert_eq!(hash, expected);
        assert_eq!(len, expected_len);
        assert_eq!(std::fs::read(&path).expect("temp bytes"), bytes);
        std::fs::remove_file(path).expect("the async commit removes its input");
        assert_eq!(std::fs::read_dir(staging_dir).expect("lists").count(), 0);
    }

    /// A SENDER DOES NOT CHOOSE THIS PROCESS'S MEMORY, when it declared a size.
    #[test]
    fn more_bytes_than_declared_is_refused_at_the_chunk() {
        let rig = rig();
        let staging = Staging::default();
        let begun = staging
            .begin(&owned("image/png", 50), rig.doors())
            .expect("begun");
        assert!(staging.chunk(&begun.staging_id, 0, &payload(100)).is_err());
    }

    /// A SESSION THAT FAILED IS CLOSED (#1202): a full table of stages that each broke
    /// (a chunk out of order, one over the ceiling, one past the declared size)
    /// must leave the next its place.
    #[test]
    fn a_full_table_of_failed_stages_does_not_block_the_next() {
        let rig = rig();
        let staging = Staging::default();
        for round in 0..MAX_OPEN_SESSIONS {
            let begun = staging
                .begin(&owned("image/png", 100), rig.doors())
                .expect("begun");
            let refused = match round % 3 {
                0 => staging.chunk(&begun.staging_id, 5, &payload(10)),
                1 => staging.chunk(&begun.staging_id, 0, &payload(MAX_CHUNK_BYTES + 1)),
                _ => staging.chunk(&begun.staging_id, 0, &payload(101)),
            };
            assert!(refused.is_err());
        }
        assert_eq!(staging.open(), 0, "a refused chunk closes its session");
        let begun = staging
            .begin(&owned("image/png", 4), rig.doors())
            .expect("the next stage is taken");
        staging
            .chunk(&begun.staging_id, 0, &payload(4))
            .expect("chunked");
        staging.end(&begun.staging_id).expect("ended");
    }

    /// A SHELL THAT BROKE BETWEEN FRAMES SENDS `abort`, and the place is free.
    #[test]
    fn an_aborted_session_frees_its_place_and_an_unknown_one_is_no_error() {
        let rig = rig();
        let staging = Staging::default();
        let ids: Vec<String> = (0..MAX_OPEN_SESSIONS)
            .map(|_| {
                staging
                    .begin(&owned("image/png", 100), rig.doors())
                    .expect("begun")
                    .staging_id
            })
            .collect();
        assert!(staging.begin(&owned("image/png", 1), rig.doors()).is_err());
        for id in &ids {
            staging.abort(id);
        }
        staging.abort("stage-999");
        assert_eq!(staging.open(), 0);
        staging
            .begin(&owned("image/png", 1), rig.doors())
            .expect("the place is free");
    }

    /// A SENDER THAT DIED WITHOUT AN ABORT LOSES ITS PLACE, but only once the
    /// table is full and the session has sat idle past the limit.
    #[test]
    fn an_idle_session_is_reaped_when_the_table_is_full() {
        let rig = rig();
        let staging = Staging::default();
        let start = Instant::now();
        for _ in 0..MAX_OPEN_SESSIONS {
            staging
                .begin_at(&owned("image/png", 100), rig.doors(), start)
                .expect("begun");
        }
        let soon = start + IDLE_LIMIT - Duration::from_secs(1);
        assert!(
            staging
                .begin_at(&owned("image/png", 1), rig.doors(), soon)
                .is_err(),
            "a session still inside the limit keeps its place"
        );
        let later = start + IDLE_LIMIT;
        staging
            .begin_at(&owned("image/png", 1), rig.doors(), later)
            .expect("the idle sessions are reaped");
        assert_eq!(staging.open(), 1);
    }

    /// A TRANSPOSED FRAME NAMES THE FRAME.
    #[test]
    fn a_chunk_out_of_order_is_refused_by_number() {
        let rig = rig();
        let staging = Staging::default();
        let begun = staging
            .begin(&owned("image/png", 4096), rig.doors())
            .expect("begun");
        let refused = staging
            .chunk(&begun.staging_id, 1, &payload(1024))
            .expect_err("out of order");
        assert!(
            format!("{refused}").contains("where 0 was expected"),
            "{refused}"
        );
    }

    /// A SHORT SESSION IS NOT A SMALLER PHOTOGRAPH, and it consumes the session.
    #[test]
    fn closing_early_is_refused_rather_than_truncating() {
        let rig = rig();
        let staging = Staging::default();
        let begun = staging
            .begin(&owned("image/png", 4096), rig.doors())
            .expect("begun");
        send(&staging, &begun.staging_id, &payload(1024)).expect("chunked");
        assert!(staging.end(&begun.staging_id).is_err());
        // CONSUMED: a replayed close cannot hand out a handle for bytes that
        // are gone.
        assert!(staging.end(&begun.staging_id).is_err());
        assert_eq!(staging.open(), 0);
        assert!(
            rig.store.hashes().expect("lists").is_empty(),
            "nothing was kept"
        );
    }

    /// AN UNDECLARED SIZE IS TAKEN AS IT ARRIVES (#1080): the library does not
    /// always know a length before the read.
    #[test]
    fn an_undeclared_size_takes_what_arrives() {
        let rig = rig();
        let staging = Staging::default();
        let begun = staging
            .begin(&owned("video/quicktime", 0), rig.doors())
            .expect("begun");
        let bytes = payload(MAX_CHUNK_BYTES * 2 + 17);
        send(&staging, &begun.staging_id, &bytes).expect("chunked");
        let Staged::Owned { stored, .. } = staging.end(&begun.staging_id).expect("ended") else {
            panic!("owned");
        };
        assert_eq!(stored.bytes, bytes.len() as u64);
    }

    /// A SENDER DOES NOT OPEN UNBOUNDED SESSIONS EITHER.
    #[test]
    fn a_fifth_open_session_is_refused() {
        let rig = rig();
        let staging = Staging::default();
        for _ in 0..MAX_OPEN_SESSIONS {
            staging
                .begin(&owned("image/png", 1), rig.doors())
                .expect("begun");
        }
        assert!(staging.begin(&owned("image/png", 1), rig.doors()).is_err());
        assert_eq!(staging.open(), MAX_OPEN_SESSIONS);
    }

    /// A BEGIN THAT CONTRADICTS ITSELF is refused before a byte is taken.
    #[test]
    fn a_begin_that_contradicts_itself_is_refused() {
        let rig = rig();
        let staging = Staging::default();
        let library = |os_ref: &str| wire::StageBegin {
            media_type: "image/heic".to_owned(),
            byte_size: 10,
            source: wire::StageSource::OsLibrary as i32,
            os_ref: os_ref.to_owned(),
            ..wire::StageBegin::default()
        };
        for begin in [
            library(""),
            wire::StageBegin {
                os_ref: "item-1".to_owned(),
                ..owned("image/jpeg", 10)
            },
            wire::StageBegin {
                os_edited: true,
                ..owned("image/jpeg", 10)
            },
            wire::StageBegin {
                for_hash: vec![1; 32],
                ..owned("image/jpeg", 10)
            },
            wire::StageBegin {
                for_hash: vec![1; 31],
                tier: "thumb".to_owned(),
                ..owned("image/jpeg", 10)
            },
            wire::StageBegin {
                for_hash: vec![1; 32],
                tier: "huge".to_owned(),
                ..owned("image/jpeg", 10)
            },
            wire::StageBegin {
                for_hash: vec![1; 32],
                tier: "thumb".to_owned(),
                ..library("item-1")
            },
            wire::StageBegin {
                source: 99,
                ..owned("image/jpeg", 10)
            },
        ] {
            assert!(
                matches!(
                    staging.begin(&begin, rig.doors()),
                    Err(CoreError::InvalidRequest { .. })
                ),
                "{begin:?}"
            );
        }
        assert_eq!(staging.open(), 0);
    }

    fn library(size: u64) -> wire::StageBegin {
        wire::StageBegin {
            media_type: "image/heic".to_owned(),
            byte_size: size,
            source: wire::StageSource::OsLibrary as i32,
            os_ref: "library-item-9".to_owned(),
            os_edited: true,
            ..wire::StageBegin::default()
        }
    }

    /// **NOTHING IS SEALED AT IMPORT** (#1209): a library item no pass asked for is only hashed,
    /// no plaintext copy is kept, and staging stays empty.
    #[test]
    fn a_library_item_nobody_asked_for_is_only_hashed() {
        let rig = rig();
        let staging = Staging::default();
        let bytes = payload(1_500_000);
        let begun = staging
            .begin(&library(bytes.len() as u64), rig.doors())
            .expect("begun");
        send(&staging, &begun.staging_id, &bytes).expect("chunked");
        let original = original_of(staging.end(&begun.staging_id).expect("ended"));
        assert_eq!(original.hash, PlaintextHash::of(&bytes));
        assert_eq!(original.len, bytes.len() as u64);
        assert_eq!(
            (original.os_ref.as_str(), original.edited),
            ("library-item-9", true)
        );
        assert!(
            original.proof.is_none() && original.memory.is_none(),
            "nothing is sealed at import"
        );
        assert!(rig.area.names().expect("lists").is_empty());
        assert!(
            rig.store.hashes().expect("lists").is_empty(),
            "the library's bytes are not copied into the app"
        );
    }

    #[test]
    fn hash_only_stream_returns_digest_without_a_store_or_backup_area() {
        let staging = Staging::default();
        let bytes = payload(1_234);
        let begin = wire::StageBegin {
            media_type: "image/jpeg".to_owned(),
            byte_size: bytes.len() as u64,
            source: wire::StageSource::HashOnly as i32,
            ..wire::StageBegin::default()
        };
        let begun = staging
            .begin(
                &begin,
                Doors {
                    store: None,
                    seal: None,
                    export: None,
                },
            )
            .expect("hash-only needs no persistence door");
        send(&staging, &begun.staging_id, &bytes).expect("all bytes are hashed");
        let Staged::HashOnly { hash, len } = staging.end(&begun.staging_id).expect("ended") else {
            panic!("hash-only returns a read-only result");
        };
        assert_eq!(hash, PlaintextHash::of(&bytes));
        assert_eq!(len, bytes.len() as u64);
    }

    fn planned_of(bytes: &[u8], owed: Option<BTreeSet<Name>>) -> Planned {
        Planned {
            h: PlaintextHash::of(bytes),
            len: bytes.len() as u64,
            owed,
            unknown: false,
            asked: false,
        }
    }

    fn chunk_name(bytes: &[u8]) -> Name {
        sealed::chunk_name(&keys(), &PlaintextHash::of(bytes))
    }

    #[test]
    fn planned_library_chunks_stream_directly_and_manifest_opens() {
        let rig = rig();
        let staging = Staging::default();
        let bytes = payload(CHUNK_BYTES + 700_000);
        let original = original_of(stream(
            &staging,
            &library(0),
            rig.planned(planned_of(&bytes, None)),
            &bytes,
        ));
        let hash = original.hash;
        assert!(original.proof.is_some());
        let sealed = original.manifest.expect("stream result");
        assert_eq!(sealed.chunk_hashes.len(), 2);
        let objects = rig.area.objects.lock().expect("upload log");
        for (chunk, hash) in bytes.chunks(CHUNK_BYTES).zip(&sealed.chunk_hashes) {
            let name = sealed::chunk_name(&keys(), hash);
            assert_eq!(
                sealed::open_blob_chunk(&keys(), hash, &objects[&name]).expect("authenticated"),
                chunk
            );
        }
        let manifest_name = sealed::manifest_name(&keys(), &hash);
        let manifest = sealed::open_blob_manifest(
            &keys(),
            &hash,
            bytes.len() as u64,
            &objects[&manifest_name],
        )
        .expect("manifest");
        assert_eq!(manifest.chunk_hashes, sealed.chunk_hashes);
        assert!(!rig._dir.path().join("v.staging").exists());
    }

    #[test]
    fn a_stream_only_sends_the_chunks_the_gateway_lacks() {
        let rig = rig();
        let staging = Staging::default();
        let bytes = payload(2 * CHUNK_BYTES + 5);
        let second = chunk_name(&bytes[CHUNK_BYTES..2 * CHUNK_BYTES]);
        let result = original_of(stream(
            &staging,
            &library(0),
            rig.planned(planned_of(&bytes, Some([second].into()))),
            &bytes,
        ));
        let result = result.manifest.expect("stream result");
        assert_eq!(result.chunk_hashes.len(), 3);
        let names = rig.area.names().expect("uploaded names");
        assert!(names.contains(&second));
        assert_eq!(names.len(), 2, "one missing chunk and its manifest");
    }

    #[test]
    fn a_failed_upload_never_confirms_the_blob() {
        let rig = rig();
        let staging = Staging::default();
        let bytes = payload(CHUNK_BYTES + 7);
        let mut doors = rig.planned(planned_of(&bytes, None));
        doors.seal.as_mut().expect("sealer").upload = Some(Arc::new(|_, _| {
            Err(CoreError::Unavailable {
                reason: "offline".to_owned(),
            })
        }));
        let result = original_of(stream(&staging, &library(0), doors, &bytes));
        assert!(result.proof.is_none());
        let result = result
            .manifest
            .expect("hash metadata survives offline upload");
        assert_eq!(result.chunk_hashes.len(), 2);
    }

    #[test]
    fn changed_source_never_confirms_the_planned_blob() {
        let rig = rig();
        let staging = Staging::default();
        let bytes = payload(700_000);
        let plan = planned_of(&bytes, None);
        let mut changed = bytes.clone();
        changed[350_000] ^= 1;
        let begun = staging
            .begin(&library(0), rig.planned(plan.clone()))
            .expect("begin");
        send(&staging, &begun.staging_id, &changed).expect("frames");
        assert!(staging.end(&begun.staging_id).is_err());
        let shorter = &bytes[..bytes.len() - 1];
        let result = original_of(stream(
            &staging,
            &library(shorter.len() as u64),
            rig.planned(plan),
            shorter,
        ));
        assert!(result.proof.is_none() && result.memory.is_none());
    }
    #[test]
    fn a_verified_native_restart_seeks_without_hashing_the_prefix_again() {
        const PREFIX: usize = SAVE_EVERY_CHUNKS * CHUNK_BYTES;
        let rig = rig();
        let staging = Staging::default();
        let bytes = payload(PREFIX + CHUNK_BYTES + 123);
        let saved = Arc::new(Mutex::new(None));
        let make_resume = |saved_value: Option<PartialIngest>| {
            let captured = Arc::clone(&saved);
            let area = Arc::clone(&rig.area);
            ResumeInto {
                source_key: "source#original".to_owned(),
                version_token: "v1".to_owned(),
                declared_size: bytes.len() as u64,
                saved: saved_value,
                saved_memory: None,
                verify_prefix: Some(Arc::new(move |hashes| {
                    let names = area.names()?;
                    Ok(hashes
                        .iter()
                        .all(|hash| names.contains(&sealed::chunk_name(&keys(), hash))))
                })),
                save: Arc::new(move |partial, hashes| {
                    let mut partial = partial.clone();
                    partial.chunk_hashes = hashes.to_vec();
                    *captured.lock().expect("saved checkpoint") = Some(partial);
                    Ok(())
                }),
            }
        };
        let mut doors = rig.planned(planned_of(&bytes, None));
        doors.seal.as_mut().expect("sealer").resume = Some(make_resume(None));
        let begin = wire::StageBegin {
            version_token: "v1".to_owned(),
            ..library(bytes.len() as u64)
        };
        let begun = staging.begin(&begin, doors).expect("first read");
        send(&staging, &begun.staging_id, &bytes[..PREFIX]).expect("acknowledged prefix");
        staging.abort(&begun.staging_id);
        let partial = saved
            .lock()
            .expect("checkpoint")
            .clone()
            .expect("durable prefix");
        assert_eq!(partial.confirmed_chunks, SAVE_EVERY_CHUNKS as u64);
        let mut doors = rig.planned(planned_of(&bytes, None));
        doors.seal.as_mut().expect("sealer").resume = Some(make_resume(Some(partial)));
        let resume = wire::StageBegin {
            resume_offset: PREFIX as u64,
            resume_prefix: bytes[..64 * 1024].to_vec(),
            resume_boundary: bytes[PREFIX - 64 * 1024..PREFIX].to_vec(),
            ..begin
        };
        let begun = staging.begin(&resume, doors).expect("verified restart");
        assert_eq!(begun.resume_offset, PREFIX as u64);
        send(&staging, &begun.staging_id, &bytes[PREFIX..]).expect("suffix only");
        let original = original_of(staging.end(&begun.staging_id).expect("complete original"));
        assert_eq!(original.hash, PlaintextHash::of(&bytes));
        assert!(original.proof.is_some());
        assert_eq!(
            rig.area.names().expect("objects").len(),
            SAVE_EVERY_CHUNKS + 3,
            "every chunk once and one manifest"
        );
    }

    #[test]
    fn a_changed_or_missing_restart_prefix_replays_from_zero() {
        for changed_boundary in [true, false] {
            let rig = rig();
            let staging = Staging::default();
            let bytes = payload(CHUNK_BYTES + 123);
            let mut frontier = Frontier::new();
            frontier.update(&bytes[..CHUNK_BYTES]).expect("prefix");
            let partial = PartialIngest {
                source_key: "source#original".to_owned(),
                version_token: "v1".to_owned(),
                declared_size: bytes.len() as u64,
                confirmed_chunks: 1,
                chunk_hashes: vec![PlaintextHash::of(&bytes[..CHUNK_BYTES])],
                first_64k_hash: Some(*blake3::hash(&bytes[..64 * 1024]).as_bytes()),
                boundary_64k_hash: Some(
                    *blake3::hash(&bytes[CHUNK_BYTES - 64 * 1024..CHUNK_BYTES]).as_bytes(),
                ),
                blake3_frontier: frontier.encode().expect("frontier"),
                updated_at_ms: 0,
            };
            let mut doors = rig.planned(planned_of(&bytes, None));
            doors.seal.as_mut().expect("sealer").resume = Some(ResumeInto {
                source_key: partial.source_key.clone(),
                version_token: partial.version_token.clone(),
                declared_size: partial.declared_size,
                saved: Some(partial),
                saved_memory: None,
                verify_prefix: Some(Arc::new({
                    let area = Arc::clone(&rig.area);
                    move |hashes| {
                        let names = area.names()?;
                        Ok(hashes
                            .iter()
                            .all(|hash| names.contains(&sealed::chunk_name(&keys(), hash))))
                    }
                })),
                save: Arc::new(|_, _| Ok(())),
            });
            let begin = wire::StageBegin {
                version_token: "v1".to_owned(),
                resume_offset: CHUNK_BYTES as u64,
                resume_prefix: bytes[..64 * 1024].to_vec(),
                resume_boundary: if changed_boundary {
                    vec![0; 64 * 1024]
                } else {
                    bytes[CHUNK_BYTES - 64 * 1024..CHUNK_BYTES].to_vec()
                },
                ..library(bytes.len() as u64)
            };
            let begun = staging.begin(&begin, doors).expect("safe replay");
            assert_eq!(begun.resume_offset, 0);
            send(&staging, &begun.staging_id, &bytes).expect("full replay");
            let original = original_of(staging.end(&begun.staging_id).expect("complete original"));
            assert_eq!(original.hash, PlaintextHash::of(&bytes));
            assert!(original.proof.is_some());
        }
    }
}
