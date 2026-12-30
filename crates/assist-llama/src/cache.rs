//! Warm engine caches, mid-stream decision checkpoints, and deterministic counters.

use std::sync::atomic::{AtomicU64, Ordering};

use centraid_assist::model::{GenerateRequest, LoraMode};

/// Top-1 probability threshold below which a mid-stream decision token is checkpointed for `beam=2`.
pub const DECISION_PROB_THRESHOLD: f32 = 0.85;

/// Default maximum number of encoded vision entries retained in [`ImageCache`].
pub const DEFAULT_IMAGE_CACHE_CAPACITY: usize = 4;

/// Deterministic counters for prefill, vision encoding, and cache hits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EngineStats {
    pub text_prefill_count: u64,
    pub text_prefill_tokens: u64,
    pub vision_encode_count: u64,
    pub prefix_cache_hits: u64,
    pub vision_cache_hits: u64,
}

/// Thread-safe counter store behind [`EngineStats`].
#[derive(Debug, Default)]
pub struct EngineCounters {
    text_prefill_count: AtomicU64,
    text_prefill_tokens: AtomicU64,
    vision_encode_count: AtomicU64,
    prefix_cache_hits: AtomicU64,
    vision_cache_hits: AtomicU64,
}

impl EngineCounters {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            text_prefill_count: AtomicU64::new(0),
            text_prefill_tokens: AtomicU64::new(0),
            vision_encode_count: AtomicU64::new(0),
            prefix_cache_hits: AtomicU64::new(0),
            vision_cache_hits: AtomicU64::new(0),
        }
    }

    pub fn record_text_prefill(&self, tokens: usize) {
        self.text_prefill_count.fetch_add(1, Ordering::Relaxed);
        self.text_prefill_tokens
            .fetch_add(u64::try_from(tokens).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    pub fn record_vision_encode(&self) {
        self.vision_encode_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_prefix_cache_hit(&self) {
        self.prefix_cache_hits.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_vision_cache_hit(&self) {
        self.vision_cache_hits.fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn snapshot(&self) -> EngineStats {
        EngineStats {
            text_prefill_count: self.text_prefill_count.load(Ordering::Relaxed),
            text_prefill_tokens: self.text_prefill_tokens.load(Ordering::Relaxed),
            vision_encode_count: self.vision_encode_count.load(Ordering::Relaxed),
            prefix_cache_hits: self.prefix_cache_hits.load(Ordering::Relaxed),
            vision_cache_hits: self.vision_cache_hits.load(Ordering::Relaxed),
        }
    }

    pub fn reset(&self) {
        self.text_prefill_count.store(0, Ordering::Relaxed);
        self.text_prefill_tokens.store(0, Ordering::Relaxed);
        self.vision_encode_count.store(0, Ordering::Relaxed);
        self.prefix_cache_hits.store(0, Ordering::Relaxed);
        self.vision_cache_hits.store(0, Ordering::Relaxed);
    }
}

/// Content hash of a static prompt prefix.
#[must_use]
pub fn prefix_hash(prefix: &str) -> [u8; 32] {
    *blake3::hash(prefix.as_bytes()).as_bytes()
}

/// Deterministic fingerprint tying a [`DecisionCheckpoint`] to its originating [`GenerateRequest`].
#[must_use]
pub fn request_fingerprint(request: &GenerateRequest) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let mix = |h: &mut blake3::Hasher, bytes: &[u8]| {
        h.update(&(bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    mix(&mut hasher, request.static_prefix.as_bytes());
    mix(&mut hasher, request.dynamic_prompt.as_bytes());
    match &request.gbnf_grammar {
        Some(g) => {
            hasher.update(&[1]);
            mix(&mut hasher, g.as_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
    hasher.update(&[match request.lora_mode {
        LoraMode::On => 1,
        LoraMode::Off => 0,
    }]);
    match &request.vision {
        Some(v) => {
            hasher.update(&[1]);
            mix(&mut hasher, v.bytes.as_slice());
        }
        None => {
            hasher.update(&[0]);
        }
    }
    *hasher.finalize().as_bytes()
}

/// One in-RAM static-prefix snapshot paired with its content hash and token length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixSnapshot<S> {
    pub prefix_hash: [u8; 32],
    pub token_count: u32,
    pub state: S,
}

/// Dual in-RAM static-prefix snapshot cache separating [`LoraMode::On`] and [`LoraMode::Off`].
///
/// Hybrid Gated DeltaNet layers bake LoRA deltas into recurrent states, so each LoRA mode
/// keeps an isolated snapshot slot to prevent cross-contamination.
#[derive(Debug)]
pub struct PrefixCache<S> {
    lora_on: Option<PrefixSnapshot<S>>,
    lora_off: Option<PrefixSnapshot<S>>,
}

impl<S> Default for PrefixCache<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> PrefixCache<S> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lora_on: None,
            lora_off: None,
        }
    }

    #[must_use]
    pub fn get(&self, mode: LoraMode, hash: [u8; 32], token_count: u32) -> Option<&S> {
        let slot = match mode {
            LoraMode::On => &self.lora_on,
            LoraMode::Off => &self.lora_off,
        };
        slot.as_ref()
            .filter(|snap| snap.prefix_hash == hash && snap.token_count == token_count)
            .map(|snap| &snap.state)
    }

    pub fn insert(&mut self, mode: LoraMode, hash: [u8; 32], token_count: u32, state: S) {
        let snap = PrefixSnapshot {
            prefix_hash: hash,
            token_count,
            state,
        };
        match mode {
            LoraMode::On => self.lora_on = Some(snap),
            LoraMode::Off => self.lora_off = Some(snap),
        }
    }

    #[must_use]
    pub const fn has(&self, mode: LoraMode) -> bool {
        match mode {
            LoraMode::On => self.lora_on.is_some(),
            LoraMode::Off => self.lora_off.is_some(),
        }
    }

    pub fn clear(&mut self) {
        self.lora_on = None;
        self.lora_off = None;
    }
}

/// Bounded LRU cache of encoded vision payloads keyed by blake3 hash of `VisionInput.bytes`.
///
/// Vision projection (`mmproj`) is LoRA-independent, so entries are shared across
/// `LoraMode::On` and `LoraMode::Off` turns.
#[derive(Debug)]
pub struct ImageCache<V> {
    capacity: usize,
    entries: Vec<([u8; 32], V)>,
}

impl<V> Default for ImageCache<V> {
    fn default() -> Self {
        Self::new(DEFAULT_IMAGE_CACHE_CAPACITY)
    }
}

impl<V> ImageCache<V> {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            entries: Vec::with_capacity(capacity),
        }
    }

    #[must_use]
    pub fn key_for(bytes: &[u8]) -> [u8; 32] {
        *blake3::hash(bytes).as_bytes()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn get(&mut self, key: &[u8; 32]) -> Option<&V> {
        let idx = self.entries.iter().position(|(k, _)| k == key)?;
        let last = self.entries.len() - 1;
        if idx != last {
            let entry = self.entries.remove(idx);
            self.entries.push(entry);
        }
        self.entries.last().map(|(_, v)| v)
    }

    pub fn insert(&mut self, key: [u8; 32], value: V) -> &V {
        if let Some(idx) = self.entries.iter().position(|(k, _)| *k == key) {
            self.entries.remove(idx);
        } else if self.entries.len() >= self.capacity {
            self.entries.remove(0);
        }
        self.entries.push((key, value));
        &self.entries.last().expect("just pushed").1
    }

    /// Returns `(value, was_cache_hit)`, invoking `encode` only on a cache miss.
    ///
    /// # Errors
    /// Propagates any error returned by `encode`.
    pub fn get_or_try_insert_with<E>(
        &mut self,
        key: [u8; 32],
        encode: impl FnOnce() -> Result<V, E>,
    ) -> Result<(&V, bool), E> {
        if let Some(idx) = self.entries.iter().position(|(k, _)| *k == key) {
            let last = self.entries.len() - 1;
            if idx != last {
                let entry = self.entries.remove(idx);
                self.entries.push(entry);
            }
            return Ok((&self.entries.last().expect("entry present").1, true));
        }
        let value = encode()?;
        Ok((self.insert(key, value), false))
    }
}

/// What the second sequence holds: a static prefix, then the dynamic prompt's repeated head unless
/// `head` is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin<T> {
    pub mode: LoraMode,
    pub hash: [u8; 32],
    pub head: Vec<T>,
    pub tokens: u32,
}

/// What a request does with the pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinClaim {
    /// Start from the pinned cells.
    Use,
    /// Run beside them.
    Keep,
    Release,
}

/// Recurrent state cannot be rolled back, so a pin serves only a request that continues from all of
/// it. A request that will not pin its own prefix (`pins`) leaves the pin in place while the context
/// holds both its `cells` and the pin's, which are not shared.
#[must_use]
pub fn claim_pin<T: PartialEq>(
    context: u32,
    cells: u32,
    pins: bool,
    mode: LoraMode,
    hash: Option<[u8; 32]>,
    head: &[T],
    pin: &Pin<T>,
) -> PinClaim {
    if pin.mode == mode && Some(pin.hash) == hash && (pin.head.is_empty() || pin.head == head) {
        PinClaim::Use
    } else if !pins && cells.saturating_add(pin.tokens) <= context {
        PinClaim::Keep
    } else {
        PinClaim::Release
    }
}

/// Sequence state checkpoint captured immediately before a low-margin mid-stream decision token.
#[derive(Debug, Clone)]
pub struct DecisionCheckpoint<S, T> {
    pub request_fingerprint: [u8; 32],
    pub step: u32,
    pub position: i32,
    pub prompt_tokens: u32,
    pub prefix_tokens: Vec<T>,
    pub prefix_text: String,
    pub second_token: T,
    pub second_prob: f32,
    pub decision_prob: f32,
    pub state: S,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_cache_isolates_lora_on_and_lora_off_without_contamination() {
        let mut cache: PrefixCache<&'static str> = PrefixCache::new();
        let hash = prefix_hash("static-system-prefix");

        assert!(cache.get(LoraMode::On, hash, 128).is_none());
        assert!(cache.get(LoraMode::Off, hash, 128).is_none());

        cache.insert(LoraMode::On, hash, 128, "state-lora-on");
        assert_eq!(cache.get(LoraMode::On, hash, 128), Some(&"state-lora-on"));
        assert!(
            cache.get(LoraMode::Off, hash, 128).is_none(),
            "LoRA ON snapshot must never satisfy LoRA OFF"
        );

        cache.insert(LoraMode::Off, hash, 128, "state-lora-off");
        assert_eq!(cache.get(LoraMode::On, hash, 128), Some(&"state-lora-on"));
        assert_eq!(cache.get(LoraMode::Off, hash, 128), Some(&"state-lora-off"));

        let other_hash = prefix_hash("changed-prefix");
        assert!(cache.get(LoraMode::On, other_hash, 128).is_none());
        assert!(cache.get(LoraMode::On, hash, 129).is_none());

        cache.clear();
        assert!(!cache.has(LoraMode::On));
        assert!(!cache.has(LoraMode::Off));
    }

    fn pin(head: &[u16]) -> Pin<u16> {
        Pin {
            mode: LoraMode::On,
            hash: [1; 32],
            head: head.to_vec(),
            tokens: 100,
        }
    }

    #[test]
    fn a_pin_is_used_only_by_a_request_that_continues_from_all_of_it() {
        let claim = |held: &[u16], mode, hash: u8, head: &[u16]| {
            claim_pin(1000, 2000, true, mode, Some([hash; 32]), head, &pin(held))
        };
        assert_eq!(claim(&[7, 8], LoraMode::On, 1, &[7, 8]), PinClaim::Use);
        assert_eq!(claim(&[], LoraMode::On, 1, &[7, 8]), PinClaim::Use);
        assert_eq!(claim(&[], LoraMode::On, 1, &[]), PinClaim::Use);
        assert_eq!(claim(&[7, 8], LoraMode::On, 1, &[7, 9]), PinClaim::Release);
        assert_eq!(claim(&[7, 8], LoraMode::On, 1, &[]), PinClaim::Release);
        assert_eq!(claim(&[], LoraMode::On, 2, &[]), PinClaim::Release);
        assert_eq!(claim(&[], LoraMode::Off, 1, &[]), PinClaim::Release);
    }

    #[test]
    fn a_request_that_pins_nothing_keeps_the_pin_up_to_the_last_cell() {
        let claim = |cells| {
            claim_pin::<u16>(
                1000,
                cells,
                false,
                LoraMode::Off,
                Some([2; 32]),
                &[],
                &pin(&[]),
            )
        };
        assert_eq!(claim(900), PinClaim::Keep);
        assert_eq!(claim(901), PinClaim::Release);
        assert_eq!(claim(u32::MAX), PinClaim::Release);
    }

    #[test]
    fn image_cache_deduplicates_hashes_and_evicts_lru() {
        let mut cache: ImageCache<u32> = ImageCache::new(2);
        let mut encodes = 0u32;

        let k1 = ImageCache::<u32>::key_for(b"photo-1");
        let k2 = ImageCache::<u32>::key_for(b"photo-2");
        let k3 = ImageCache::<u32>::key_for(b"photo-3");

        let (v, hit) = cache
            .get_or_try_insert_with(k1, || {
                encodes += 1;
                Ok::<_, ()>(10)
            })
            .unwrap();
        assert_eq!((*v, hit, encodes), (10, false, 1));

        let (v, hit) = cache
            .get_or_try_insert_with(k1, || {
                encodes += 1;
                Ok::<_, ()>(99)
            })
            .unwrap();
        assert_eq!((*v, hit, encodes), (10, true, 1));

        let (_, hit) = cache
            .get_or_try_insert_with(k2, || {
                encodes += 1;
                Ok::<_, ()>(20)
            })
            .unwrap();
        assert!(!hit);

        // Touch k1 so k2 becomes least-recently-used.
        assert_eq!(cache.get(&k1), Some(&10));

        let (_, hit) = cache
            .get_or_try_insert_with(k3, || {
                encodes += 1;
                Ok::<_, ()>(30)
            })
            .unwrap();
        assert!(!hit);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&k1), Some(&10));
        assert_eq!(cache.get(&k2), None, "LRU entry k2 should be evicted");
        assert_eq!(cache.get(&k3), Some(&30));
    }
}
