//! The vault's content bytes, read as chunks (spec §3: a file is cut into
//! chunks of at most 4 MiB, each sealed on its own).
//!
//! The bytes are the local content store's ([`crate::bytes::BlobStore`]).
//! Nothing here keeps a sealed chunk: it is rebuilt from the file whenever it
//! is owed.

pub mod frontier;
pub mod pipeline;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use centraid_media::sealed::{self, BackupKeys, CHUNK_BYTES, Class, PlaintextHash, Sealed};

use super::Result;
use crate::bytes::BlobStore;

#[must_use]
pub const fn chunk_count(len: u64) -> u64 {
    len.div_ceil(CHUNK_BYTES as u64)
}

enum Source {
    File(File),
    Memory(Vec<u8>),
}

fn open(store: Option<&dyn BlobStore>, h: &PlaintextHash) -> Result<Option<Source>> {
    let Some(store) = store else {
        return Ok(None);
    };
    let id = h.to_hex();
    match store.path_of(&id) {
        Ok(Some(path)) => {
            return Ok(File::open(path).ok().map(Source::File));
        }
        Ok(None) => {}
        Err(_) => return Ok(None),
    }
    match store.size(&id) {
        Ok(size) if size <= CHUNK_BYTES as u64 => Ok(store.get(&id).ok().map(Source::Memory)),
        _ => Ok(None),
    }
}

/// Chunk `index` of the content `h` from `store`, when the store holds it whole.
///
/// # Errors
/// Only an unreadable source; absent bytes are `None`.
pub fn read_chunk_from(
    store: Option<&dyn BlobStore>,
    h: &PlaintextHash,
    index: u64,
) -> Result<Option<Vec<u8>>> {
    let Some(source) = open(store, h)? else {
        return Ok(None);
    };
    let at = index * CHUNK_BYTES as u64;
    Ok(match source {
        Source::File(mut file) => {
            let size = file.metadata()?.len();
            if at > size {
                return Ok(None);
            }
            let length = (size - at).min(CHUNK_BYTES as u64) as usize;
            let mut bytes = vec![0; length];
            if file.seek(SeekFrom::Start(at)).is_err() || file.read_exact(&mut bytes).is_err() {
                return Ok(None);
            }
            Some(bytes)
        }
        Source::Memory(all) => {
            let start = usize::try_from(at).unwrap_or(usize::MAX);
            (start <= all.len()).then(|| all[start..all.len().min(start + CHUNK_BYTES)].to_vec())
        }
    })
}

/// Seal chunk `index` of `h` as `class` from `store`, when the bytes are there.
///
/// # Errors
/// An unreadable source, or a chunk that does not seal.
pub fn seal_chunk_from(
    store: Option<&dyn BlobStore>,
    keys: &BackupKeys,
    h: &PlaintextHash,
    index: u64,
    class: Class,
) -> Result<Option<Sealed>> {
    read_chunk_from(store, h, index)?
        .map(|bytes| sealed::seal(keys, class, &bytes).map_err(Into::into))
        .transpose()
}

pub const MEMORY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
pub const RUST_PIPELINE_BYTES: usize = 13 * 1024 * 1024;
pub const SEAL_RESERVATION_BYTES: usize = 2 * CHUNK_BYTES + sealed::OVERHEAD_BYTES;

struct MemoryUse {
    held: usize,
    peak: usize,
    records_waiters: usize,
}
static MEMORY_USE: std::sync::Mutex<MemoryUse> = std::sync::Mutex::new(MemoryUse {
    held: 0,
    peak: 0,
    records_waiters: 0,
});
static MEMORY_AVAILABLE: std::sync::Condvar = std::sync::Condvar::new();

pub struct MemoryBudget {
    bytes: usize,
    pool: Option<std::sync::Arc<MemoryPool>>,
}
impl MemoryBudget {
    pub fn acquire(bytes: usize) -> Result<Self> {
        Self::acquire_for(bytes, false, None)
    }
    pub fn acquire_records(bytes: usize) -> Result<Self> {
        Self::acquire_for(bytes, true, None)
    }
    pub(crate) fn acquire_cancellable(
        bytes: usize,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Self> {
        Self::acquire_for(bytes, false, Some(cancel))
    }
    pub(crate) fn wake_waiters() {
        MEMORY_AVAILABLE.notify_all();
    }
    fn acquire_for(
        bytes: usize,
        records: bool,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<Self> {
        if bytes > RUST_PIPELINE_BYTES {
            return Err(super::invariant(
                "a stream buffer exceeds the phone memory bound",
            ));
        }
        let mut held = MEMORY_USE
            .lock()
            .map_err(|_| super::invariant("the stream memory budget was poisoned"))?;
        if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
            return Err(super::invariant("the stream producer stopped"));
        }
        if records {
            held.records_waiters += 1;
        }
        while held.held + bytes > RUST_PIPELINE_BYTES || (!records && held.records_waiters > 0) {
            held = MEMORY_AVAILABLE
                .wait(held)
                .map_err(|_| super::invariant("the stream memory budget was poisoned"))?;
            if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
                return Err(super::invariant("the stream producer stopped"));
            }
        }
        if records {
            held.records_waiters -= 1;
        }
        held.held += bytes;
        held.peak = held.peak.max(held.held);
        Ok(Self { bytes, pool: None })
    }

    pub fn try_acquire(bytes: usize) -> Result<Option<Self>> {
        if bytes > RUST_PIPELINE_BYTES {
            return Err(super::invariant(
                "a stream buffer exceeds the phone memory bound",
            ));
        }
        let mut held = MEMORY_USE
            .lock()
            .map_err(|_| super::invariant("the stream memory budget was poisoned"))?;
        if held.held + bytes > RUST_PIPELINE_BYTES || held.records_waiters > 0 {
            return Ok(None);
        }
        held.held += bytes;
        held.peak = held.peak.max(held.held);
        Ok(Some(Self { bytes, pool: None }))
    }

    pub fn resize(&mut self, bytes: usize) -> Result<()> {
        if bytes > self.bytes {
            return Err(super::invariant("a stream reservation cannot grow"));
        }
        if let Some(pool) = &self.pool {
            pool.release(self.bytes - bytes)?;
        } else {
            let mut held = MEMORY_USE
                .lock()
                .map_err(|_| super::invariant("the stream memory budget was poisoned"))?;
            held.held -= self.bytes - bytes;
            MEMORY_AVAILABLE.notify_all();
        }
        self.bytes = bytes;
        Ok(())
    }

    pub fn peak_bytes() -> Result<usize> {
        Ok(MEMORY_USE
            .lock()
            .map_err(|_| super::invariant("the stream memory budget was poisoned"))?
            .peak)
    }
}
impl Drop for MemoryBudget {
    fn drop(&mut self) {
        if let Some(pool) = &self.pool {
            let _ = pool.release(self.bytes);
        } else if let Ok(mut held) = MEMORY_USE.lock() {
            held.held = held.held.saturating_sub(self.bytes);
            MEMORY_AVAILABLE.notify_all();
        }
    }
}

pub struct MemoryPool {
    _memory: MemoryBudget,
    limit: usize,
    held: std::sync::Mutex<usize>,
    available: std::sync::Condvar,
}
impl MemoryPool {
    pub fn try_new(bytes: usize) -> Result<Option<std::sync::Arc<Self>>> {
        Ok(MemoryBudget::try_acquire(bytes)?.map(|memory| {
            std::sync::Arc::new(Self {
                _memory: memory,
                limit: bytes,
                held: std::sync::Mutex::new(0),
                available: std::sync::Condvar::new(),
            })
        }))
    }
    pub fn acquire(self: &std::sync::Arc<Self>, bytes: usize) -> Result<MemoryBudget> {
        self.acquire_for(bytes, None)
    }
    pub(crate) fn acquire_cancellable(
        self: &std::sync::Arc<Self>,
        bytes: usize,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<MemoryBudget> {
        self.acquire_for(bytes, Some(cancel))
    }
    fn acquire_for(
        self: &std::sync::Arc<Self>,
        bytes: usize,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<MemoryBudget> {
        if bytes > self.limit {
            return Err(super::invariant(
                "a stream buffer exceeds its reserved pool",
            ));
        }
        let mut held = self
            .held
            .lock()
            .map_err(|_| super::invariant("the stream memory pool was poisoned"))?;
        loop {
            if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
                return Err(super::invariant("the stream producer stopped"));
            }
            if *held + bytes <= self.limit {
                break;
            }
            held = self
                .available
                .wait(held)
                .map_err(|_| super::invariant("the stream memory pool was poisoned"))?;
        }
        *held += bytes;
        Ok(MemoryBudget {
            bytes,
            pool: Some(std::sync::Arc::clone(self)),
        })
    }
    fn release(&self, bytes: usize) -> Result<()> {
        let mut held = self
            .held
            .lock()
            .map_err(|_| super::invariant("the stream memory pool was poisoned"))?;
        *held = held.saturating_sub(bytes);
        self.available.notify_all();
        Ok(())
    }
    pub(crate) fn wake_waiters(&self) {
        self.available.notify_all();
    }
}

pub fn sealed_capacity(plaintext_len: usize) -> usize {
    sealed::padme_len(sealed::INNER_HEADER_BYTES + plaintext_len)
        + sealed::OUTER_HEADER_BYTES
        + sealed::TAG_BYTES
}

pub struct ChunkHashes {
    values: Vec<PlaintextHash>,
    memory: MemoryBudget,
}
impl ChunkHashes {
    pub fn new(values: Vec<PlaintextHash>, mut memory: MemoryBudget) -> Result<Self> {
        memory.resize(values.capacity() * std::mem::size_of::<PlaintextHash>())?;
        Ok(Self { values, memory })
    }
    pub fn values(&self) -> &[PlaintextHash] {
        &self.values
    }
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn push(&mut self, hash: PlaintextHash) -> Result<()> {
        if self.values.len() == self.values.capacity() {
            return Err(super::invariant("a blob exceeds its declared chunk count"));
        }
        self.values.push(hash);
        Ok(())
    }
    pub fn grow_to(&mut self, capacity: usize) -> Result<()> {
        if capacity <= self.values.capacity() {
            return Ok(());
        }
        if capacity > sealed::MAX_MANIFEST_CHUNKS {
            return Err(super::invariant("a hash roster exceeds the manifest limit"));
        }
        let memory = MemoryBudget::try_acquire(capacity * std::mem::size_of::<PlaintextHash>())?
            .ok_or_else(|| super::invariant("a stream cannot reserve its next hash window"))?;
        let mut values = Vec::with_capacity(capacity);
        values.extend_from_slice(&self.values);
        self.values = values;
        self.memory = memory;
        Ok(())
    }

    pub fn truncate(&mut self, len: usize) {
        self.values.truncate(len);
    }
    pub fn bytes(&self) -> usize {
        self.values.capacity() * std::mem::size_of::<PlaintextHash>()
    }
    pub fn into_parts(self) -> (Vec<PlaintextHash>, MemoryBudget) {
        (self.values, self.memory)
    }
}

pub struct HeldChunks {
    bits: Vec<u64>,
    _memory: MemoryBudget,
}
impl HeldChunks {
    pub fn new(count: u64, memory: MemoryBudget) -> Result<Self> {
        let words = usize::try_from(count.div_ceil(64))
            .map_err(|_| super::invariant("a blob has too many chunks"))?;
        Ok(Self {
            bits: vec![0; words],
            _memory: memory,
        })
    }
    pub fn insert(&mut self, index: u64) -> Result<()> {
        let word = self
            .bits
            .get_mut((index / 64) as usize)
            .ok_or_else(|| super::invariant("a held chunk is outside its blob"))?;
        *word |= 1u64 << (index % 64);
        Ok(())
    }
    pub fn contains(&self, index: u64) -> bool {
        self.bits
            .get((index / 64) as usize)
            .is_some_and(|word| word & (1u64 << (index % 64)) != 0)
    }
}
