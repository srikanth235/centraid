//! THE OBJECTS, AS APPEND-ONLY PACKFILES (`CGW5`, #1212, spec §4).
//!
//! `packs/<vault hex>/<pack hex>.pack`: sealed objects appended sequentially
//! into per-vault packfiles, addressed by `(pack_id, pack_offset, size)` in
//! `state.db`. **There is no path a client chooses**: `vault` is 32 verified
//! bytes and `pack_id` is 16 random bytes drawn by the gateway.
//!
//! # STAGED, HASHED, SYNCED ONCE, RENAMED, COMMITTED IN ONE TRANSACTION
//!
//! A bundle streams frames sequentially into `staging/<pack hex>.pack`,
//! hashing each frame incrementally as its bytes arrive. A frame over
//! `MAX_OBJECT_BYTES` is read past without touching the packfile; a frame whose
//! bytes fail `DIGEST_MISMATCH` truncates the staged packfile back to
//! `frame_start_offset` and continues with the rest of the bundle. When the
//! stream ends — whether on clean EOF or mid-frame disconnect — any trailing
//! partial bytes are truncated back to the end of the last complete valid
//! frame, the packfile is `fsync`ed once, atomically renamed into
//! `packs/<vault hex>/<pack hex>.pack`, and all completed frames commit in one
//! `BEGIN IMMEDIATE … COMMIT` SQLite transaction.
//!
//! # A FULL DISK IS A CODE
//!
//! `ENOSPC` while staging or moving is `DISK_FULL`, a refusal the phone shows
//! as "the gateway's disk is full" and retries later; any other I/O error is a
//! store fault, `INTERNAL`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
#[cfg(feature = "test-harness")]
use std::sync::Arc;

use tokio::io::{AsyncSeekExt as _, AsyncWriteExt as _};

use crate::rules::code::Refusal;
use crate::rules::ids::{Digest, Name, VaultId};
use crate::rules::state::{Fault, StoreFault};

/// Where bundle packfiles and compacted packfiles are staged before promotion.
pub const STAGING_DIR: &str = "staging";
/// Where promoted per-vault packfiles live: `packs/<vault hex>/<pack hex>.pack`.
pub const PACKS_DIR: &str = "packs";
/// Extension of every packfile on disk.
const PACK_EXT: &str = ".pack";
/// Buffer size for sequential packfile I/O (256 KiB).
const IO_BUF_BYTES: usize = 256 * 1024;
/// Self-describing packfile header magic and format version (8 bytes).
pub const PACK_MAGIC: &[u8; 8] = b"CGP1\x00\x00\x00\x01";
/// Per-entry header size in bytes: `name (32) || digest (32) || u32be(len) (4)`.
pub const PACK_ENTRY_HEADER_BYTES: u64 = 68;

/// Encode a 68-byte packfile entry header: `name[32] || digest[32] || u32be(len)`.
#[must_use]
pub fn encode_pack_entry_header(name: &Name, digest: &Digest, len: u64) -> [u8; 68] {
    let mut header = [0_u8; 68];
    header[..32].copy_from_slice(name.as_bytes());
    header[32..64].copy_from_slice(digest.as_bytes());
    let len_u32 = u32::try_from(len).unwrap_or(u32::MAX);
    header[64..68].copy_from_slice(&len_u32.to_be_bytes());
    header
}

/// Scan every entry in a self-describing packfile, returning
/// `(name, digest, payload_offset, payload_len)` in file order.
///
/// # Errors
///
/// `InvalidData` on bad magic or length overflow, `UnexpectedEof` on a
/// truncated header or payload, or any I/O error.
pub fn scan_pack_entries(file: &std::fs::File) -> std::io::Result<Vec<(Name, Digest, u64, u64)>> {
    let file_len = file.metadata()?.len();
    let magic_len = PACK_MAGIC.len() as u64;
    if file_len < magic_len {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "packfile shorter than magic header",
        ));
    }
    let mut magic = [0_u8; 8];
    ObjectStore::read_at(file, 0, &mut magic)?;
    if &magic != PACK_MAGIC {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "invalid packfile magic header",
        ));
    }
    let mut offset = magic_len;
    let mut entries = Vec::new();
    let mut header = [0_u8; 68];
    while offset < file_len {
        if offset.saturating_add(PACK_ENTRY_HEADER_BYTES) > file_len {
            return Err(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "truncated packfile entry header",
            ));
        }
        ObjectStore::read_at(file, offset, &mut header)?;
        let mut name_bytes = [0_u8; 32];
        name_bytes.copy_from_slice(&header[..32]);
        let mut digest_bytes = [0_u8; 32];
        digest_bytes.copy_from_slice(&header[32..64]);
        let len = u64::from(u32::from_be_bytes([
            header[64], header[65], header[66], header[67],
        ]));
        let payload_offset = offset + PACK_ENTRY_HEADER_BYTES;
        let Some(next) = payload_offset.checked_add(len) else {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "packfile entry length overflow",
            ));
        };
        if next > file_len {
            return Err(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "truncated packfile entry payload",
            ));
        }
        entries.push((
            Name::from_bytes(name_bytes),
            Digest::from_bytes(digest_bytes),
            payload_offset,
            len,
        ));
        offset = next;
    }
    Ok(entries)
}

/// A 16-byte random packfile identifier, rendered as 32 lowercase hex chars.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackId([u8; 16]);

impl PackId {
    /// Wrap 16 raw bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// Read a 16-byte slice.
    #[must_use]
    pub fn from_slice(slice: &[u8]) -> Option<Self> {
        <[u8; 16]>::try_from(slice).ok().map(Self)
    }

    /// Draw a fresh random 16-byte pack identifier.
    #[must_use]
    pub fn random() -> Self {
        Self(rand::random::<[u8; 16]>())
    }

    /// Raw 16 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// 32 lowercase hex characters.
    #[must_use]
    pub fn hex(&self) -> String {
        hex::encode(self.0)
    }

    /// Parse strictly 32 lowercase hex characters.
    #[must_use]
    pub fn parse_hex(text: &str) -> Option<Self> {
        if text.len() != 32
            || !text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
        let mut bytes = [0_u8; 16];
        hex::decode_to_slice(text, &mut bytes).ok()?;
        Some(Self(bytes))
    }
}

impl core::fmt::Debug for PackId {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(&self.hex())
    }
}

impl core::fmt::Display for PackId {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(&self.hex())
    }
}

impl core::str::FromStr for PackId {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse_hex(text).ok_or("a pack id is 32 lowercase hex characters")
    }
}

/// Physical location of an object's bytes inside a vault's packfile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackLocation {
    pub pack_id: PackId,
    pub pack_offset: u64,
}

/// One `.pack` file under `packs/<vault>/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredPack {
    pub vault: VaultId,
    pub pack_id: PackId,
    pub len: u64,
    /// When it was last modified, in milliseconds since the Unix epoch.
    pub modified_ms: i64,
}

/// One file currently in `staging/`, for the orphan sweep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedEntry {
    pub path: PathBuf,
    pub modified_ms: i64,
}

/// Why staging stopped.
#[derive(Debug, thiserror::Error)]
pub enum StageError {
    #[error("frame exceeds its {limit}-byte limit")]
    TooLarge { limit: u64 },
    #[error("gateway disk full")]
    DiskFull,
    #[error("staging a gateway pack: {0}")]
    Io(#[source] std::io::Error),
}

impl From<std::io::Error> for StageError {
    fn from(error: std::io::Error) -> Self {
        if is_disk_full(&error) {
            Self::DiskFull
        } else {
            Self::Io(error)
        }
    }
}

impl From<StageError> for Fault {
    fn from(error: StageError) -> Self {
        match error {
            StageError::TooLarge { limit } => Refusal::TooLarge { limit }.into(),
            StageError::DiskFull => Refusal::DiskFull.into(),
            StageError::Io(error) => StoreFault::new(error.to_string()).into(),
        }
    }
}

/// `ENOSPC` and its quota cousin.
#[must_use]
pub fn is_disk_full(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded
    )
}

/// The packfile object store of one gateway.
#[derive(Debug, Clone)]
pub struct ObjectStore {
    packs: PathBuf,
    staging: PathBuf,
    /// What only a test may do to this store.
    #[cfg(feature = "test-harness")]
    knobs: Arc<crate::server::knobs::Knobs>,
}

impl ObjectStore {
    /// Open or create the packfile store under `data_dir`.
    ///
    /// # Errors
    ///
    /// If either directory cannot be created.
    pub fn open(data_dir: &Path) -> std::io::Result<Self> {
        let packs = data_dir.join(PACKS_DIR);
        let staging = data_dir.join(STAGING_DIR);
        std::fs::create_dir_all(&packs)?;
        std::fs::create_dir_all(&staging)?;
        Ok(Self {
            packs,
            staging,
            #[cfg(feature = "test-harness")]
            knobs: Arc::default(),
        })
    }

    /// The test knobs of this store.
    #[cfg(feature = "test-harness")]
    #[must_use]
    pub fn knobs(&self) -> &crate::server::knobs::Knobs {
        &self.knobs
    }

    /// Remove every upload a crash left staged. **Only the process that
    /// serves calls this, before it serves**: `pair`, `scrub` and `pairings`
    /// open the same directory beside a running `serve`, and clearing the
    /// staging area under it would unlink uploads in flight.
    ///
    /// # Errors
    ///
    /// If the staging area cannot be read.
    pub fn clear_staged(&self) -> std::io::Result<usize> {
        let mut cleared = 0;
        for entry in std::fs::read_dir(&self.staging)? {
            let entry = entry?;
            match std::fs::remove_file(entry.path()) {
                Ok(()) => cleared += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(cleared)
    }

    /// Every file currently inside `staging/`, with its modification timestamp.
    ///
    /// # Errors
    ///
    /// If `staging/` cannot be read.
    pub fn staged_entries(&self) -> std::io::Result<Vec<StagedEntry>> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.staging)? {
            let entry = entry?;
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if !meta.is_file() {
                continue;
            }
            out.push(StagedEntry {
                path: entry.path(),
                modified_ms: modified_ms(&meta)?,
            });
        }
        Ok(out)
    }

    /// Every `.pack` file under `packs/`, across all vaults.
    ///
    /// # Errors
    ///
    /// If `packs/` cannot be read.
    pub fn pack_files(&self) -> std::io::Result<Vec<StoredPack>> {
        let mut found = Vec::new();
        for vault_dir in std::fs::read_dir(&self.packs)? {
            let vault_dir = vault_dir?;
            let Some(vault) = vault_dir
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<VaultId>().ok())
            else {
                continue;
            };
            if !vault_dir.file_type()?.is_dir() {
                continue;
            }
            found.extend(read_vault_packs(&vault_dir.path(), vault)?);
        }
        Ok(found)
    }

    /// Every `.pack` file under `packs/<vault hex>/`.
    ///
    /// # Errors
    ///
    /// If the directory exists and cannot be read.
    pub fn vault_pack_files(&self, vault: &VaultId) -> std::io::Result<Vec<StoredPack>> {
        let dir = self.vault_packs_dir(vault);
        if !dir.try_exists()? {
            return Ok(Vec::new());
        }
        read_vault_packs(&dir, *vault)
    }

    /// Directory holding `vault`'s packfiles: `packs/<vault hex>`.
    #[must_use]
    pub fn vault_packs_dir(&self, vault: &VaultId) -> PathBuf {
        self.packs.join(vault.hex())
    }

    /// Path to one packfile: `packs/<vault hex>/<pack hex>.pack`.
    #[must_use]
    pub fn pack_path(&self, vault: &VaultId, pack_id: &PackId) -> PathBuf {
        self.vault_packs_dir(vault)
            .join(format!("{}{PACK_EXT}", pack_id.hex()))
    }

    /// Path to a staged packfile: `staging/<pack hex>.pack`.
    #[must_use]
    pub fn staging_pack_path(&self, pack_id: &PackId) -> PathBuf {
        self.staging.join(format!("{}{PACK_EXT}", pack_id.hex()))
    }

    /// Byte length of `packs/<vault>/<pack_id>.pack`, or `None` if missing.
    #[must_use]
    pub fn pack_len(&self, vault: &VaultId, pack_id: &PackId) -> Option<u64> {
        std::fs::metadata(self.pack_path(vault, pack_id))
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map(|meta| meta.len())
    }

    /// Whether `packs/<vault>/<loc.pack_id>.pack` exists and covers
    /// `[loc.pack_offset .. loc.pack_offset + size]`.
    #[must_use]
    pub fn has_slice(&self, vault: &VaultId, loc: PackLocation, size: u64) -> bool {
        loc.pack_offset.checked_add(size).is_some_and(|end| {
            self.pack_len(vault, &loc.pack_id)
                .is_some_and(|len| len >= end)
        })
    }

    /// Begin a new bundle's packfile staging session. The file on disk is
    /// created lazily on the first non-refused frame.
    #[must_use]
    pub fn stage_pack(&self) -> PackStaging {
        PackStaging {
            staging_dir: self.staging.clone(),
            pack: PackState::Empty,
            active: None,
            #[cfg(feature = "test-harness")]
            knobs: Arc::clone(&self.knobs),
        }
    }

    /// Atomically move a synced staged packfile into `packs/<vault>/<pack>.pack`
    /// and sync the parent directory.
    ///
    /// # Errors
    ///
    /// `DISK_FULL`, or a store fault.
    pub fn promote_pack(&self, mut staged: StagedPack, vault: &VaultId) -> Result<PackId, Fault> {
        let vault_dir = self.vault_packs_dir(vault);
        std::fs::create_dir_all(&vault_dir).map_err(StageError::from)?;
        let target = self.pack_path(vault, &staged.pack_id);
        std::fs::rename(&staged.staged_path, &target).map_err(StageError::from)?;
        staged.promoted = true;
        sync_dir(&vault_dir).map_err(StageError::from)?;
        sync_dir(&self.packs).map_err(StageError::from)?;
        #[cfg(feature = "test-harness")]
        self.knobs.renamed();
        Ok(staged.pack_id)
    }

    /// Atomically promote a staged compaction packfile without triggering
    /// bundle-upload test hooks.
    ///
    /// # Errors
    ///
    /// `DISK_FULL`, or a store fault.
    pub fn promote_compacted_pack(
        &self,
        mut staged: StagedPack,
        vault: &VaultId,
    ) -> Result<PackId, Fault> {
        let vault_dir = self.vault_packs_dir(vault);
        std::fs::create_dir_all(&vault_dir).map_err(StageError::from)?;
        let target = self.pack_path(vault, &staged.pack_id);
        std::fs::rename(&staged.staged_path, &target).map_err(StageError::from)?;
        staged.promoted = true;
        sync_dir(&vault_dir).map_err(StageError::from)?;
        sync_dir(&self.packs).map_err(StageError::from)?;
        Ok(staged.pack_id)
    }

    /// Unlink one `.pack` file. Already gone is not an error.
    ///
    /// # Errors
    ///
    /// A store fault.
    pub fn remove_pack(&self, vault: &VaultId, pack_id: &PackId) -> Result<(), Fault> {
        match std::fs::remove_file(self.pack_path(vault, pack_id)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(StoreFault::new(error.to_string()).into()),
        }
    }

    /// Unlink an arbitrary staged file (for `orphans_once`). Already gone is not an error.
    ///
    /// # Errors
    ///
    /// A store fault.
    pub fn remove_staged_file(&self, path: &Path) -> Result<(), Fault> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(StoreFault::new(error.to_string()).into()),
        }
    }

    /// Remove `packs/<vault hex>/` completely (`delete-vault`).
    ///
    /// # Errors
    ///
    /// A store fault.
    pub fn remove_vault_packs(&self, vault: &VaultId) -> Result<(), Fault> {
        let dir = self.vault_packs_dir(vault);
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {
                sync_dir(&self.packs).map_err(|error| StoreFault::new(error.to_string()))?;
                Ok(())
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(StoreFault::new(error.to_string()).into()),
        }
    }

    /// Positioned exact read from `file` at `offset` without loading the rest
    /// of the packfile into memory.
    ///
    /// # Errors
    ///
    /// `UnexpectedEof` if the file ends before `offset + buf.len()`, or any I/O error.
    pub fn read_at(file: &std::fs::File, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        if buf.is_empty() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt as _;
            file.read_exact_at(buf, offset)
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt as _;
            let mut done = 0_usize;
            while done < buf.len() {
                let Some(pos) = offset.checked_add(done as u64) else {
                    return Err(std::io::Error::new(
                        ErrorKind::InvalidInput,
                        "read offset overflow",
                    ));
                };
                match file.seek_read(&mut buf[done..], pos) {
                    Ok(0) => {
                        return Err(std::io::Error::new(
                            ErrorKind::UnexpectedEof,
                            "failed to fill whole buffer",
                        ));
                    }
                    Ok(n) => done += n,
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            use std::io::{Read as _, Seek as _, SeekFrom};
            let mut reader = file.try_clone()?;
            reader.seek(SeekFrom::Start(offset))?;
            reader.read_exact(buf)
        }
    }

    /// Read an entire object slice `[loc.pack_offset .. loc.pack_offset + size]`.
    ///
    /// # Errors
    ///
    /// If the packfile is missing, truncated, or unreadable.
    pub fn read_slice(
        &self,
        vault: &VaultId,
        loc: PackLocation,
        size: u64,
    ) -> std::io::Result<Vec<u8>> {
        let len = usize::try_from(size)
            .map_err(|_| std::io::Error::new(ErrorKind::InvalidInput, "slice exceeds usize"))?;
        let file = std::fs::File::open(self.pack_path(vault, &loc.pack_id))?;
        let mut buf = vec![0_u8; len];
        Self::read_at(&file, loc.pack_offset, &mut buf)?;
        Ok(buf)
    }

    /// Hash `[offset .. offset + size]` of an already-open packfile using a
    /// caller-supplied scratch buffer (`scrub_once` opens each packfile once).
    ///
    /// # Errors
    ///
    /// `UnexpectedEof` if the packfile is shorter than `offset + size`, or I/O error.
    pub fn hash_slice_in_file(
        file: &std::fs::File,
        offset: u64,
        size: u64,
        scratch: &mut [u8],
    ) -> std::io::Result<Digest> {
        let mut hasher = blake3::Hasher::new();
        let mut pos = offset;
        let mut remaining = size;
        while remaining > 0 {
            let chunk =
                usize::try_from(remaining.min(scratch.len() as u64)).unwrap_or(scratch.len());
            Self::read_at(file, pos, &mut scratch[..chunk])?;
            hasher.update(&scratch[..chunk]);
            pos = pos.saturating_add(chunk as u64);
            remaining -= chunk as u64;
        }
        Ok(Digest::from_hash(&hasher.finalize()))
    }

    /// Compute BLAKE3 of one object's slice on disk (`POST /check`).
    /// Returns `Ok(None)` when the packfile is missing or truncated before the slice;
    /// returns `Ok(Some(wrong_digest))` if truncated mid-slice so `examine`
    /// classifies it as `Corrupt`.
    ///
    /// # Errors
    ///
    /// Any read error other than `NotFound` or `UnexpectedEof`.
    pub fn read_slice_digest(
        &self,
        vault: &VaultId,
        loc: PackLocation,
        size: u64,
    ) -> std::io::Result<Option<Digest>> {
        let file = match std::fs::File::open(self.pack_path(vault, &loc.pack_id)) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let file_len = file.metadata()?.len();
        if loc.pack_offset > file_len || (size > 0 && loc.pack_offset == file_len) {
            return Ok(None);
        }
        let available = file_len.saturating_sub(loc.pack_offset).min(size);
        let mut scratch = vec![0_u8; IO_BUF_BYTES];
        let digest = Self::hash_slice_in_file(&file, loc.pack_offset, available, &mut scratch)?;
        if available < size {
            // Short slice: guaranteed not to match a full slice's digest; if by
            // astronomical coincidence it did, perturb so it marks damaged.
            let mut bytes = *digest.as_bytes();
            bytes[0] ^= 0xff;
            return Ok(Some(Digest::from_bytes(bytes)));
        }
        Ok(Some(digest))
    }

    /// Flip the first bit of a stored object's slice inside its `.pack` file
    /// behind every rule's back: what a test does to prove `scrub` and `check`
    /// detect bit rot without disturbing neighbouring objects in the packfile.
    ///
    /// # Errors
    ///
    /// If the packfile cannot be opened or the slice is empty/out-of-bounds.
    pub fn flip_bit(&self, vault: &VaultId, loc: PackLocation, size: u64) -> std::io::Result<()> {
        if size == 0 {
            return Err(std::io::Error::new(
                ErrorKind::InvalidInput,
                "cannot flip a bit in a zero-length object",
            ));
        }
        let path = self.pack_path(vault, &loc.pack_id);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        let mut byte = [0_u8; 1];
        Self::read_at(&file, loc.pack_offset, &mut byte)?;
        byte[0] ^= 1;
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt as _;
            file.write_all_at(&byte, loc.pack_offset)
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt as _;
            let mut done = 0_usize;
            while done < byte.len() {
                match file.seek_write(&byte[done..], loc.pack_offset + done as u64) {
                    Ok(0) => {
                        return Err(std::io::Error::new(
                            ErrorKind::WriteZero,
                            "failed to write whole buffer",
                        ));
                    }
                    Ok(n) => done += n,
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            use std::io::{Seek as _, SeekFrom, Write as _};
            let mut writer = file;
            writer.seek(SeekFrom::Start(loc.pack_offset))?;
            writer.write_all(&byte)
        }
    }
}

/// Active frame inside a [`PackStaging`] stream.
#[derive(Debug)]
struct ActiveFrame {
    hasher: blake3::Hasher,
    written: u64,
    limit: u64,
}

type PackWriter = tokio::io::BufWriter<tokio::fs::File>;

#[derive(Debug)]
enum PackState {
    Empty,
    Writing(Box<PackWriter>, StagedPack),
    // Earlier frames refer to this pack's offsets. Never open a replacement
    // if rollback fails or the future is cancelled partway through it.
    Discarded,
}

impl PackState {
    fn writing(&mut self) -> Result<(&mut PackWriter, &mut StagedPack), StageError> {
        match self {
            Self::Writing(writer, staged) => Ok((writer, staged)),
            Self::Empty | Self::Discarded => Err(Self::unavailable()),
        }
    }

    fn unavailable() -> StageError {
        StageError::Io(std::io::Error::other("no usable staged pack"))
    }
}

/// Incremental async packfile writer for one bundle stream.
#[derive(Debug)]
pub struct PackStaging {
    staging_dir: PathBuf,
    pack: PackState,
    active: Option<ActiveFrame>,
    #[cfg(feature = "test-harness")]
    knobs: Arc<crate::server::knobs::Knobs>,
}

impl PackStaging {
    /// Start appending a new frame of at most `limit` bytes.
    ///
    /// # Errors
    ///
    /// `DiskFull`, `TooLarge`, or an I/O error creating the staged packfile.
    pub async fn begin_frame(
        &mut self,
        name: &Name,
        declared: &Digest,
        limit: u64,
    ) -> Result<u64, StageError> {
        #[cfg(feature = "test-harness")]
        if let Some(refusal) = self.knobs.refusing(limit) {
            return Err(refusal);
        }
        if self.active.is_some() {
            self.abort_frame().await?;
        }
        if matches!(self.pack, PackState::Empty) {
            let pack_id = PackId::random();
            let path = self
                .staging_dir
                .join(format!("{}{PACK_EXT}", pack_id.hex()));
            // An already-running filesystem operation can outlive a cancelled await.
            // The task itself must own cleanup as soon as it creates the file.
            let (file, staged) =
                tokio::task::spawn_blocking(move || StagedPack::create(pack_id, path))
                    .await
                    .map_err(std::io::Error::other)??;
            self.pack = PackState::Writing(
                Box::new(PackWriter::with_capacity(
                    IO_BUF_BYTES,
                    tokio::fs::File::from_std(file),
                )),
                staged,
            );
        }
        let (writer, staged) = self.pack.writing()?;
        let entry_header = encode_pack_entry_header(name, declared, limit);
        if let Err(error) = writer.write_all(&entry_header).await {
            self.truncate_to_committed().await?;
            return Err(StageError::from(error));
        }
        self.active = Some(ActiveFrame {
            hasher: blake3::Hasher::new(),
            written: 0,
            limit,
        });
        Ok(staged.len + PACK_ENTRY_HEADER_BYTES)
    }

    /// Append bytes of the current frame to the staged packfile.
    ///
    /// # Errors
    ///
    /// `TooLarge` past the frame's cap, `DiskFull`, or an I/O error. A failed
    /// rollback discards the whole staged pack.
    pub async fn write_frame(&mut self, bytes: &[u8]) -> Result<(), StageError> {
        let Some(active) = self.active.as_mut() else {
            return Ok(());
        };
        let next = active.written.saturating_add(bytes.len() as u64);
        if next > active.limit {
            let limit = active.limit;
            self.abort_frame().await?;
            return Err(StageError::TooLarge { limit });
        }
        active.written = next;
        active.hasher.update(bytes);
        let (writer, _) = self.pack.writing()?;
        if let Err(error) = writer.write_all(bytes).await {
            self.abort_frame().await?;
            return Err(StageError::from(error));
        }
        Ok(())
    }

    /// Complete the current frame and verify its BLAKE3 against `declared`.
    /// On `DIGEST_MISMATCH` (`Ok(None)`), the staged packfile is truncated back
    /// to `frame_start_offset` so subsequent frames continue cleanly.
    ///
    /// # Errors
    ///
    /// `DiskFull` or an I/O error flushing/truncating the staged packfile.
    pub async fn finish_frame(
        &mut self,
        declared: &Digest,
    ) -> Result<Option<(Digest, u64, u64)>, StageError> {
        let Some(active) = self.active.as_ref() else {
            return Ok(None);
        };
        let computed = Digest::from_hash(&active.hasher.finalize());
        if computed != *declared {
            self.abort_frame().await?;
            return Ok(None);
        }
        let (writer, staged) = self.pack.writing()?;
        if let Err(error) = writer.flush().await {
            self.abort_frame().await?;
            return Err(StageError::from(error));
        }
        let payload_offset = staged.len + PACK_ENTRY_HEADER_BYTES;
        if active.written != active.limit {
            let len_bytes = u32::try_from(active.written)
                .unwrap_or(u32::MAX)
                .to_be_bytes();
            let len_offset = staged.len + 64;
            let end_offset = payload_offset.saturating_add(active.written);
            let patch = async {
                writer
                    .get_mut()
                    .seek(std::io::SeekFrom::Start(len_offset))
                    .await?;
                writer.get_mut().write_all(&len_bytes).await?;
                writer
                    .get_mut()
                    .seek(std::io::SeekFrom::Start(end_offset))
                    .await?;
                Ok::<(), std::io::Error>(())
            }
            .await;
            if let Err(error) = patch {
                self.abort_frame().await?;
                return Err(StageError::from(error));
            }
        }
        let written = active.written;
        staged.len = payload_offset.saturating_add(written);
        self.active = None;
        #[cfg(feature = "test-harness")]
        self.knobs.staged(written).await;
        Ok(Some((computed, written, payload_offset)))
    }

    /// Roll back to the end of the last verified frame.
    ///
    /// # Errors
    ///
    /// An I/O error truncating or seeking the staged packfile.
    pub async fn abort_frame(&mut self) -> Result<(), StageError> {
        self.active = None;
        self.truncate_to_committed().await
    }

    async fn truncate_to_committed(&mut self) -> Result<(), StageError> {
        if matches!(self.pack, PackState::Empty) {
            return Ok(());
        }
        let PackState::Writing(writer, staged) =
            std::mem::replace(&mut self.pack, PackState::Discarded)
        else {
            return Err(PackState::unavailable());
        };
        // Discard bytes still buffered above the last verified frame.
        let mut file = writer.into_inner();
        file.set_len(staged.len).await?;
        file.seek(std::io::SeekFrom::Start(staged.len)).await?;
        self.pack = PackState::Writing(
            Box::new(PackWriter::with_capacity(IO_BUF_BYTES, file)),
            staged,
        );
        Ok(())
    }

    /// Sync the verified frames, discarding any partial trailing frame.
    ///
    /// # Errors
    ///
    /// A rollback or sync failure leaves no pack to promote.
    pub async fn finish_pack(self) -> Result<Option<StagedPack>, StageError> {
        let (writer, staged) = match self.pack {
            PackState::Empty => return Ok(None),
            PackState::Discarded => return Err(PackState::unavailable()),
            PackState::Writing(writer, staged) => (writer, staged),
        };
        let file = writer.into_inner();
        file.set_len(staged.len).await?;
        file.sync_all().await?;
        Ok(Some(staged))
    }
}

/// Owns the staged file from creation through promotion. Only synced packs
/// leave the writer or the compaction pass.
#[derive(Debug)]
pub struct StagedPack {
    pack_id: PackId,
    staged_path: PathBuf,
    pub len: u64,
    promoted: bool,
}

impl StagedPack {
    pub(super) fn create(
        pack_id: PackId,
        staged_path: PathBuf,
    ) -> std::io::Result<(std::fs::File, Self)> {
        use std::io::Write as _;
        let file = std::fs::File::create_new(&staged_path)?;
        let staged = Self {
            pack_id,
            staged_path,
            len: PACK_MAGIC.len() as u64,
            promoted: false,
        };
        let mut file = file;
        file.write_all(PACK_MAGIC)?;
        Ok((file, staged))
    }
}

impl Drop for StagedPack {
    fn drop(&mut self) {
        if !self.promoted {
            // Best effort during cancellation or unwinding. Startup clears leftovers.
            let _ = std::fs::remove_file(&self.staged_path);
        }
    }
}

fn modified_ms(meta: &std::fs::Metadata) -> std::io::Result<i64> {
    let elapsed = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    Ok(i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

fn read_vault_packs(dir: &Path, vault: VaultId) -> std::io::Result<Vec<StoredPack>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(stem) = file_name.strip_suffix(PACK_EXT) else {
            continue;
        };
        let Some(pack_id) = PackId::parse_hex(stem) else {
            continue;
        };
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !meta.is_file() {
            continue;
        }
        out.push(StoredPack {
            vault,
            pack_id,
            len: meta.len(),
            modified_ms: modified_ms(&meta)?,
        });
    }
    Ok(out)
}

/// Make a rename or directory removal in `dir` durable.
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> VaultId {
        VaultId::from_bytes([0x11; 32])
    }

    fn name(byte: u8) -> Name {
        Name::from_bytes([byte; 32])
    }

    #[test]
    fn cancelled_staging_io_leaves_no_unowned_pack() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .expect("test runtime");
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = ObjectStore::open(dir.path()).expect("store opens");
        runtime.block_on(async {
            let digest = Digest::of(b"x");
            let object = name(1);
            let mut rollback = store.stage_pack();
            let mut finish = store.stage_pack();
            for pack in [&mut rollback, &mut finish] {
                pack.begin_frame(&object, &digest, 1).await.expect("frame");
                pack.write_frame(b"x").await.expect("write");
            }
            finish
                .finish_frame(&digest)
                .await
                .expect("finish")
                .expect("valid");

            // Hold the one blocking worker so each filesystem operation
            // is definitely pending at cancellation, irrespective of speed.
            let (release, wait) = std::sync::mpsc::channel::<()>();
            let (started, ready) = tokio::sync::oneshot::channel();
            let worker = tokio::task::spawn_blocking(move || {
                let _ = started.send(());
                let _ = wait.recv();
            });
            ready.await.expect("worker occupied");

            let mut create = store.stage_pack();
            let mut start = Box::pin(create.begin_frame(&object, &digest, 1));
            assert!(futures::poll!(&mut start).is_pending());
            drop(start);
            let mut abort = Box::pin(rollback.abort_frame());
            assert!(futures::poll!(&mut abort).is_pending());
            drop(abort);
            let mut finalize = Box::pin(finish.finish_pack());
            assert!(futures::poll!(&mut finalize).is_pending());
            drop(finalize);

            drop(release);
            worker.await.expect("release worker");
            assert!(rollback.begin_frame(&object, &digest, 1).await.is_err());
            assert!(rollback.finish_pack().await.is_err());
        });
        drop(runtime);
        assert!(store.staged_entries().expect("staging").is_empty());
    }

    #[tokio::test]
    async fn failed_finalization_or_rollback_removes_the_staged_pack() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = ObjectStore::open(dir.path()).expect("store opens");
        for rollback in [false, true] {
            let mut staging = store.stage_pack();
            staging
                .begin_frame(&name(1), &Digest::of(b"x"), 1)
                .await
                .expect("frame");
            let (writer, staged) = staging.pack.writing().expect("file");
            let read_only = tokio::fs::File::open(&staged.staged_path)
                .await
                .expect("read only");
            *writer = PackWriter::new(read_only);
            if rollback {
                assert!(staging.abort_frame().await.is_err());
            }
            assert!(staging.finish_pack().await.is_err());
            assert!(store.staged_entries().expect("staging").is_empty());
        }
    }

    #[test]
    fn staging_collision_preserves_the_other_owners_file() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("existing.pack");
        std::fs::write(&path, b"other owner").expect("existing pack");
        let error = StagedPack::create(PackId::from_bytes([1; 16]), path.clone())
            .expect_err("creation must be exclusive");
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(path).expect("still present"), b"other owner");
    }

    #[tokio::test]
    async fn a_staged_pack_appends_frames_truncates_mismatches_and_promotes() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = ObjectStore::open(dir.path()).expect("opens");
        let mut staging = store.stage_pack();

        let magic_len = PACK_MAGIC.len() as u64;
        let expected_pos0 = magic_len + PACK_ENTRY_HEADER_BYTES;
        let d0 = Digest::of(b"first object");
        let off0 = staging
            .begin_frame(&name(1), &d0, 100)
            .await
            .expect("frame 0");
        assert_eq!(off0, expected_pos0);
        staging.write_frame(b"first ").await.expect("writes");
        staging.write_frame(b"object").await.expect("writes");
        let (_, len0, pos0) = staging
            .finish_frame(&d0)
            .await
            .expect("finishes")
            .expect("digest matches");
        assert_eq!((pos0, len0), (expected_pos0, 12));

        let expected_pos1 = expected_pos0 + 12 + PACK_ENTRY_HEADER_BYTES;
        let d_bad = Digest::of(b"expected something else");
        let off_bad = staging
            .begin_frame(&name(2), &d_bad, 100)
            .await
            .expect("bad frame");
        assert_eq!(off_bad, expected_pos1);
        staging
            .write_frame(b"corrupted frame")
            .await
            .expect("writes");
        assert!(
            staging
                .finish_frame(&d_bad)
                .await
                .expect("finishes")
                .is_none(),
            "mismatch rolls back"
        );

        let d1 = Digest::of(b"second");
        let off1 = staging
            .begin_frame(&name(3), &d1, 100)
            .await
            .expect("frame 1");
        assert_eq!(off1, expected_pos1);
        staging.write_frame(b"second").await.expect("writes");
        let (_, len1, pos1) = staging
            .finish_frame(&d1)
            .await
            .expect("finishes")
            .expect("digest matches");
        assert_eq!((pos1, len1), (expected_pos1, 6));

        let d_cut = Digest::of(b"half");
        staging
            .begin_frame(&name(4), &d_cut, 100)
            .await
            .expect("cut frame");
        staging.write_frame(b"half").await.expect("partial");

        let expected_pack_len = magic_len + 2 * PACK_ENTRY_HEADER_BYTES + 18;
        let pack = staging
            .finish_pack()
            .await
            .expect("syncs")
            .expect("has valid bytes");
        assert_eq!(pack.len, expected_pack_len);
        let pack_id = store.promote_pack(pack, &vault()).expect("promotes");

        assert_eq!(
            store
                .read_slice(
                    &vault(),
                    PackLocation {
                        pack_id,
                        pack_offset: pos0
                    },
                    12
                )
                .expect("slice 0"),
            b"first object"
        );
        assert_eq!(
            store
                .read_slice(
                    &vault(),
                    PackLocation {
                        pack_id,
                        pack_offset: pos1
                    },
                    6
                )
                .expect("slice 1"),
            b"second"
        );
        assert_eq!(store.pack_len(&vault(), &pack_id), Some(expected_pack_len));
        assert!(store.staged_entries().expect("staging").is_empty());

        let file = std::fs::File::open(store.pack_path(&vault(), &pack_id)).expect("opens pack");
        let scanned = scan_pack_entries(&file).expect("scans");
        assert_eq!(
            scanned,
            vec![(name(1), d0, pos0, 12), (name(3), d1, pos1, 6)]
        );
    }

    #[tokio::test]
    async fn scan_pack_entries_reads_self_describing_headers_and_rejects_corrupt_packs() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = ObjectStore::open(dir.path()).expect("opens");
        let mut staging = store.stage_pack();

        let d0 = Digest::of(b"exact");
        let pos0 = staging.begin_frame(&name(10), &d0, 5).await.expect("f0");
        staging.write_frame(b"exact").await.expect("w0");
        assert_eq!(
            staging.finish_frame(&d0).await.expect("fin0"),
            Some((d0, 5, pos0))
        );

        // Limit exceeds written length: finish_frame must patch the 4-byte length in the header.
        let d1 = Digest::of(b"shorter");
        let pos1 = staging.begin_frame(&name(11), &d1, 1024).await.expect("f1");
        staging.write_frame(b"shorter").await.expect("w1");
        assert_eq!(
            staging.finish_frame(&d1).await.expect("fin1"),
            Some((d1, 7, pos1))
        );

        let pack = staging.finish_pack().await.expect("syncs").expect("pack");
        let pack_id = store.promote_pack(pack, &vault()).expect("promotes");
        let path = store.pack_path(&vault(), &pack_id);
        let file = std::fs::File::open(&path).expect("opens");
        let entries = scan_pack_entries(&file).expect("scans");
        assert_eq!(
            entries,
            vec![(name(10), d0, pos0, 5), (name(11), d1, pos1, 7)]
        );

        // Bad magic is rejected.
        let bad_magic = dir.path().join("bad.pack");
        std::fs::write(&bad_magic, b"NOPE0000").expect("writes");
        assert!(scan_pack_entries(&std::fs::File::open(&bad_magic).expect("opens")).is_err());

        // Truncated payload is rejected.
        let mut raw = std::fs::read(&path).expect("reads");
        raw.pop();
        let truncated = dir.path().join("trunc.pack");
        std::fs::write(&truncated, &raw).expect("writes");
        assert!(scan_pack_entries(&std::fs::File::open(&truncated).expect("opens")).is_err());
    }

    #[tokio::test]
    async fn an_abandoned_pack_leaves_nothing_in_staging() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = ObjectStore::open(dir.path()).expect("opens");
        let mut staging = store.stage_pack();
        staging
            .begin_frame(&name(1), &Digest::of(b"too long"), 4)
            .await
            .expect("begins");
        assert!(matches!(
            staging.write_frame(b"too long").await,
            Err(StageError::TooLarge { limit: 4 })
        ));
        drop(staging);
        assert!(store.staged_entries().expect("reads").is_empty());
    }

    #[tokio::test]
    async fn opening_the_store_never_touches_a_pack_in_flight() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let serving = ObjectStore::open(dir.path()).expect("opens");
        let mut staging = serving.stage_pack();
        let d = Digest::of(b"in flight");
        staging
            .begin_frame(&name(1), &d, 100)
            .await
            .expect("begins");
        staging.write_frame(b"in flight").await.expect("writes");
        let _second = ObjectStore::open(dir.path()).expect("second process opens");
        staging
            .finish_frame(&d)
            .await
            .expect("finishes")
            .expect("valid");
        let pack = staging.finish_pack().await.expect("syncs").expect("pack");
        serving.promote_pack(pack, &vault()).expect("promotes");

        let mut leftover = serving.stage_pack();
        leftover
            .begin_frame(&name(2), &Digest::of(b"left"), 100)
            .await
            .expect("begins");
        std::mem::forget(leftover);
        assert_eq!(serving.clear_staged().expect("clears"), 1);
    }

    #[test]
    fn a_full_disk_is_its_own_answer() {
        assert!(is_disk_full(&std::io::Error::from(ErrorKind::StorageFull)));
        assert!(!is_disk_full(&std::io::Error::from(
            ErrorKind::PermissionDenied
        )));
        assert!(matches!(
            Fault::from(StageError::from(std::io::Error::from(
                ErrorKind::StorageFull
            ))),
            Fault::Refused(Refusal::DiskFull)
        ));
    }
}
