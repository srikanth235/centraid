use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};

use centraid_media::sealed::{CHUNK_BYTES, PlaintextHash};

use super::MemoryBudget;
use super::frontier::Frontier;
use crate::backup::{Result, invariant};

pub struct PreparedChunk {
    pub index: u64,
    pub hash: PlaintextHash,
    pub bytes: Vec<u8>,
    pub frontier: Option<Frontier>,
    pub first_64k_hash: Option<[u8; 32]>,
    pub boundary_64k_hash: Option<[u8; 32]>,
    pub memory: MemoryBudget,
}

pub struct ReadPlan {
    pub path: PathBuf,
    pub size: u64,
    pub start_index: u64,
    pub end_index: Option<u64>,
    pub known_hashes: Option<Arc<super::ChunkHashes>>,
    pub held: Arc<super::HeldChunks>,
    pub memory: Option<Arc<super::MemoryPool>>,
    pub frontier: Frontier,
    pub first_64k_hash: Option<[u8; 32]>,
    pub read_calls: Arc<std::sync::atomic::AtomicU64>,
    pub read_bytes: Arc<std::sync::atomic::AtomicU64>,
}

pub struct ChunkPipeline {
    receiver: Option<Receiver<Result<PreparedChunk>>>,
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    memory: Option<Arc<super::MemoryPool>>,
}

impl ChunkPipeline {
    pub fn start(plan: ReadPlan) -> Result<Self> {
        let mut file = File::open(&plan.path)?;
        file.seek(SeekFrom::Start(plan.start_index * CHUNK_BYTES as u64))?;
        let (cancel, worker_cancel) = {
            let cancel = Arc::new(AtomicBool::new(false));
            (Arc::clone(&cancel), cancel)
        };
        let (sender, receiver) = sync_channel(0);
        let memory = plan.memory.clone();
        let worker = std::thread::Builder::new()
            .name("backup-bytes".into())
            .spawn(move || {
                let mut frontier = plan.frontier;
                let mut first = plan.first_64k_hash;
                let count = plan
                    .end_index
                    .unwrap_or_else(|| super::chunk_count(plan.size).max(1));
                for index in plan.start_index..count {
                    if plan.known_hashes.is_some() && plan.held.contains(index) {
                        if file
                            .seek(SeekFrom::Start((index + 1) * CHUNK_BYTES as u64))
                            .is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    if worker_cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let prepared = (|| -> Result<PreparedChunk> {
                        let length = plan
                            .size
                            .saturating_sub(index * CHUNK_BYTES as u64)
                            .min(CHUNK_BYTES as u64) as usize;
                        let capacity = super::sealed_capacity(length);
                        let memory = if let Some(pool) = &plan.memory {
                            pool.acquire_cancellable(capacity, &worker_cancel)?
                        } else {
                            MemoryBudget::acquire_cancellable(capacity, &worker_cancel)?
                        };
                        let mut bytes = Vec::with_capacity(capacity);
                        bytes.resize(length, 0);
                        file.read_exact(&mut bytes)?;
                        plan.read_calls.fetch_add(1, Ordering::Relaxed);
                        plan.read_bytes.fetch_add(length as u64, Ordering::Relaxed);
                        let hash = if plan.known_hashes.is_some() {
                            PlaintextHash::of(&bytes)
                        } else {
                            frontier.push_chunk(&bytes)?
                        };
                        if let Some(known) = &plan.known_hashes
                            && known.values().get(index as usize) != Some(&hash)
                        {
                            return Err(invariant("the blob changed while it was read"));
                        }
                        if index == 0 && bytes.len() >= 64 * 1024 {
                            first = Some(*blake3::hash(&bytes[..64 * 1024]).as_bytes());
                        }
                        let boundary = (bytes.len() >= 64 * 1024)
                            .then(|| *blake3::hash(&bytes[bytes.len() - 64 * 1024..]).as_bytes());
                        Ok(PreparedChunk {
                            index,
                            hash,
                            bytes,
                            frontier: plan.known_hashes.is_none().then(|| frontier.clone()),
                            first_64k_hash: first,
                            boundary_64k_hash: boundary,
                            memory,
                        })
                    })();
                    let failed = prepared.is_err();
                    if sender.send(prepared).is_err() || failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            receiver: Some(receiver),
            cancel,
            worker: Some(worker),
            memory,
        })
    }

    pub fn drain(mut self) -> Option<PreparedChunk> {
        self.cancel.store(true, Ordering::Release);
        MemoryBudget::wake_waiters();
        if let Some(memory) = &self.memory {
            memory.wake_waiters();
        }
        self.receiver
            .take()
            .and_then(|receiver| receiver.recv().ok())
            .and_then(std::result::Result::ok)
    }

    pub fn next_chunk(&self) -> Result<PreparedChunk> {
        self.receiver
            .as_ref()
            .ok_or_else(|| invariant("the stream producer stopped"))?
            .recv()
            .map_err(|_| invariant("the stream ended before its declared size"))?
    }
}

impl Drop for ChunkPipeline {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.receiver.take();
        MemoryBudget::wake_waiters();
        if let Some(memory) = &self.memory {
            memory.wake_waiters();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn version_token(path: &std::path::Path) -> Result<String> {
    let metadata = path.metadata()?;
    let mut hash = blake3::Hasher::new();
    hash.update(&metadata.len().to_be_bytes());
    if let Ok(modified) = metadata.modified()
        && let Ok(modified) = modified.duration_since(std::time::UNIX_EPOCH)
    {
        hash.update(&modified.as_nanos().to_be_bytes());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.update(&metadata.dev().to_be_bytes());
        hash.update(&metadata.ino().to_be_bytes());
        hash.update(&metadata.ctime().to_be_bytes());
        hash.update(&metadata.ctime_nsec().to_be_bytes());
    }
    Ok(hash.finalize().to_hex().to_string())
}

pub(crate) fn verify_resume(
    path: &std::path::Path,
    size: u64,
    offset: u64,
    first: Option<&[u8; 32]>,
    boundary: Option<&[u8; 32]>,
    read_calls: &std::sync::atomic::AtomicU64,
    read_bytes: &std::sync::atomic::AtomicU64,
) -> Result<bool> {
    if offset == 0 {
        return Ok(true);
    }
    if offset > size || !offset.is_multiple_of(CHUNK_BYTES as u64) {
        return Ok(false);
    }
    let (Some(first), Some(boundary)) = (first, boundary) else {
        return Ok(false);
    };
    let mut file = File::open(path)?;
    let mut bytes = vec![0; 64 * 1024];
    file.read_exact(&mut bytes)?;
    read_calls.fetch_add(1, Ordering::Relaxed);
    read_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    if blake3::hash(&bytes).as_bytes() != first {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(offset - 64 * 1024))?;
    file.read_exact(&mut bytes)?;
    read_calls.fetch_add(1, Ordering::Relaxed);
    read_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    Ok(blake3::hash(&bytes).as_bytes() == boundary)
}
