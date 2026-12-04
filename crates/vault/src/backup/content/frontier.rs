use blake3::hazmat::{HasherExt, Mode, merge_subtrees_non_root, merge_subtrees_root};
use centraid_media::sealed::{CHUNK_BYTES, PlaintextHash};

use crate::backup::{Result, invariant};

const BLOCK_BYTES: u64 = CHUNK_BYTES as u64;
const MAX_STACK: usize = 42;
const HEADER_BYTES: usize = 4 + 8 + 32 + 32 + 1;
const CHECKSUM_BYTES: usize = 32;
const STACK_ENTRY_BYTES: usize = 1 + 32;
const MAX_ENCODED_BYTES: usize = HEADER_BYTES + MAX_STACK * STACK_ENTRY_BYTES + CHECKSUM_BYTES;

#[derive(Clone, Debug, Default)]
pub struct Frontier {
    len: u64,
    stack: Vec<Subtree>,
    pending: Option<Pending>,
}

#[derive(Clone, Copy, Debug)]
struct Subtree {
    height: u8,
    cv: [u8; 32],
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    cv: [u8; 32],
    chunk_hash: [u8; 32],
}

impl Frontier {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn update(&mut self, chunk: &[u8]) -> Result<()> {
        self.push_chunk(chunk).map(|_| ())
    }

    pub fn push_chunk(&mut self, chunk: &[u8]) -> Result<PlaintextHash> {
        if chunk.len() > CHUNK_BYTES || !self.len.is_multiple_of(BLOCK_BYTES) {
            return Err(invariant(
                "a resumable hash accepts complete chunks followed by one tail",
            ));
        }
        if chunk.is_empty() {
            return Ok(PlaintextHash::of(chunk));
        }
        let next_len = self
            .len
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| invariant("the resumable hash length overflows"))?;
        let mut hasher = blake3::Hasher::new();
        hasher.set_input_offset(self.len);
        hasher.update(chunk);
        let cv = hasher.finalize_non_root();
        let chunk_hash = if self.len == 0 {
            *hasher.finalize().as_bytes()
        } else {
            *blake3::hash(chunk).as_bytes()
        };
        if let Some(pending) = self.pending {
            let mut merged = Subtree {
                height: 0,
                cv: pending.cv,
            };
            while self
                .stack
                .last()
                .is_some_and(|left| left.height == merged.height)
            {
                if let Some(left) = self.stack.pop() {
                    merged.cv = merge_subtrees_non_root(&left.cv, &merged.cv, Mode::Hash);
                    merged.height += 1;
                }
            }
            self.stack.push(merged);
        }
        // The final block stays unmerged so EOF can set BLAKE3's ROOT flag (#1243).
        self.pending = Some(Pending { cv, chunk_hash });
        self.len = next_len;
        Ok(PlaintextHash::from_bytes(chunk_hash))
    }

    #[must_use]
    pub fn finalize(&self) -> [u8; 32] {
        let Some(pending) = self.pending else {
            return *blake3::hash(&[]).as_bytes();
        };
        let Some((first, remaining)) = self.stack.split_first() else {
            return pending.chunk_hash;
        };
        let mut right = pending.cv;
        for left in remaining.iter().rev() {
            right = merge_subtrees_non_root(&left.cv, &right, Mode::Hash);
        }
        *merge_subtrees_root(&first.cv, &right, Mode::Hash).as_bytes()
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if !self.len.is_multiple_of(BLOCK_BYTES) {
            return Err(invariant(
                "a resumable hash checkpoint must end at a chunk boundary",
            ));
        }
        let mut bytes = Vec::with_capacity(
            HEADER_BYTES + self.stack.len() * STACK_ENTRY_BYTES + CHECKSUM_BYTES,
        );
        bytes.extend_from_slice(b"CBF1");
        bytes.extend_from_slice(&self.len.to_be_bytes());
        bytes.extend_from_slice(&self.pending.map_or([0; 32], |p| p.cv));
        bytes.extend_from_slice(&self.pending.map_or([0; 32], |p| p.chunk_hash));
        bytes.push(self.stack.len() as u8);
        for subtree in &self.stack {
            bytes.push(subtree.height);
            bytes.extend_from_slice(&subtree.cv);
        }
        let digest = blake3::hash(&bytes);
        bytes.extend_from_slice(digest.as_bytes());
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_BYTES + CHECKSUM_BYTES || bytes.len() > MAX_ENCODED_BYTES {
            return Err(invariant(
                "the resumable hash checkpoint has an invalid length",
            ));
        }
        let (payload, checksum) = bytes.split_at(bytes.len() - CHECKSUM_BYTES);
        if &payload[..4] != b"CBF1" || blake3::hash(payload).as_bytes() != checksum {
            return Err(invariant("the resumable hash checkpoint is damaged"));
        }
        let len = u64::from_be_bytes(
            payload[4..12]
                .try_into()
                .map_err(|_| invariant("invalid hash offset"))?,
        );
        let count = usize::from(payload[76]);
        if !len.is_multiple_of(BLOCK_BYTES)
            || count > MAX_STACK
            || payload.len() != HEADER_BYTES + count * STACK_ENTRY_BYTES
        {
            return Err(invariant(
                "the resumable hash checkpoint has invalid boundaries",
            ));
        }
        let pending_cv: [u8; 32] = payload[12..44]
            .try_into()
            .map_err(|_| invariant("invalid pending hash"))?;
        let chunk_hash: [u8; 32] = payload[44..76]
            .try_into()
            .map_err(|_| invariant("invalid chunk hash"))?;
        if len == 0 {
            if count != 0 || pending_cv != [0; 32] || chunk_hash != [0; 32] {
                return Err(invariant("an empty resumable hash cannot have subtrees"));
            }
            return Ok(Self::new());
        }
        let merged_blocks = len / BLOCK_BYTES - 1;
        let expected_heights: Vec<u8> = (0..MAX_STACK as u8)
            .rev()
            .filter(|height| merged_blocks & (1_u64 << height) != 0)
            .collect();
        if expected_heights.len() != count {
            return Err(invariant(
                "the resumable hash stack does not cover its offset",
            ));
        }
        let mut stack = Vec::with_capacity(count);
        for (encoded, height) in payload[HEADER_BYTES..]
            .chunks_exact(STACK_ENTRY_BYTES)
            .zip(expected_heights)
        {
            if encoded[0] != height {
                return Err(invariant(
                    "the resumable hash stack has an invalid subtree height",
                ));
            }
            stack.push(Subtree {
                height,
                cv: encoded[1..]
                    .try_into()
                    .map_err(|_| invariant("invalid subtree hash"))?,
            });
        }
        Ok(Self {
            len,
            stack,
            pending: Some(Pending {
                cv: pending_cv,
                chunk_hash,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Vec<u8> {
        let mut bytes = vec![0; CHUNK_BYTES];
        blake3::Hasher::new()
            .update(b"resumable frontier differential input")
            .finalize_xof()
            .fill(&mut bytes);
        bytes
    }

    fn reseal(bytes: &mut [u8]) {
        let payload_len = bytes.len() - CHECKSUM_BYTES;
        let digest = blake3::hash(&bytes[..payload_len]);
        bytes[payload_len..].copy_from_slice(digest.as_bytes());
    }

    #[test]
    fn every_tail_and_root_shape_matches_the_ordinary_hasher() {
        let bytes = block();
        for size in [
            0,
            1,
            1023,
            1024,
            1025,
            CHUNK_BYTES - 1,
            CHUNK_BYTES,
            CHUNK_BYTES + 1,
            2 * CHUNK_BYTES,
            2 * CHUNK_BYTES + 17,
            3 * CHUNK_BYTES,
            4 * CHUNK_BYTES + 255,
            7 * CHUNK_BYTES + 1,
            8 * CHUNK_BYTES,
        ] {
            let mut frontier = Frontier::new();
            let mut ordinary = blake3::Hasher::new();
            let mut remaining = size;
            while remaining > 0 {
                let take = remaining.min(CHUNK_BYTES);
                frontier.update(&bytes[..take]).expect("updates");
                ordinary.update(&bytes[..take]);
                remaining -= take;
            }
            assert_eq!(frontier.len(), size as u64);
            assert_eq!(
                frontier.finalize(),
                *ordinary.finalize().as_bytes(),
                "{size}"
            );
            if size.is_multiple_of(CHUNK_BYTES) {
                let checkpoint = frontier.encode().expect("boundary checkpoint");
                assert_eq!(
                    Frontier::decode(&checkpoint).expect("decodes").finalize(),
                    frontier.finalize()
                );
            } else {
                assert!(frontier.encode().is_err());
                assert!(frontier.update(b"later bytes").is_err());
            }
        }
    }

    #[test]
    fn a_gibibyte_restarts_at_every_chunk_boundary_without_replaying_bytes() {
        let bytes = block();
        let mut frontier = Frontier::new();
        let mut ordinary = blake3::Hasher::new();
        let expected_chunk = PlaintextHash::of(&bytes);
        for index in 0..256 {
            assert_eq!(
                frontier.push_chunk(&bytes).expect("hashes chunk"),
                expected_chunk
            );
            ordinary.update(&bytes);
            let encoded = frontier.encode().expect("checkpoint");
            assert!(encoded.len() <= MAX_ENCODED_BYTES);
            frontier = Frontier::decode(&encoded).expect("restart from compact frontier");
            assert_eq!(frontier.len(), (index + 1) * BLOCK_BYTES);
            assert_eq!(frontier.finalize(), *ordinary.finalize().as_bytes());
        }
        assert_eq!(frontier.len(), 1 << 30);
        frontier.update(b"a final short tail").expect("tail");
        ordinary.update(b"a final short tail");
        assert_eq!(frontier.finalize(), *ordinary.finalize().as_bytes());
    }

    #[test]
    fn malformed_checkpoints_never_reach_hazmat_with_invalid_offsets() {
        let mut frontier = Frontier::new();
        for _ in 0..4 {
            frontier.update(&block()).expect("updates");
        }
        let valid = frontier.encode().expect("encodes");
        for index in 0..valid.len() {
            let mut bad = valid.clone();
            bad[index] ^= 1;
            assert!(Frontier::decode(&bad).is_err());
        }
        for offset in [1, BLOCK_BYTES - 1, BLOCK_BYTES + 1, u64::MAX] {
            let mut bad = valid.clone();
            bad[4..12].copy_from_slice(&offset.to_be_bytes());
            reseal(&mut bad);
            assert!(Frontier::decode(&bad).is_err());
        }
        let mut bad = valid.clone();
        bad[HEADER_BYTES] = 42;
        reseal(&mut bad);
        assert!(Frontier::decode(&bad).is_err());
        let mut bad = valid;
        bad[76] = u8::MAX;
        reseal(&mut bad);
        assert!(Frontier::decode(&bad).is_err());
        for size in 0..MAX_ENCODED_BYTES + 2 {
            let bad = vec![size as u8; size];
            assert!(Frontier::decode(&bad).is_err());
        }
    }
}
