//! llama.cpp backend implementing Wave 0's [`Model`] and [`ModelLoader`] traits.
//!
//! Supports:
//! - Unified `(base, mmproj, adapter)` bundle loading via [`BundlePaths`].
//! - One warm prefix-pinned [`LlamaContext`] with dual in-RAM snapshots (`prefix_lora_on` and
//!   `prefix_lora_off`) to prevent Gated DeltaNet recurrent-state contamination across LoRA modes.
//! - Disk-backed static-prefix KV-Cartridge via [`CartridgeStore`] on cold load only.
//! - Single-encode LRU [`ImageCache`] keyed by blake3 hash of `VisionInput.bytes`.
//! - GBNF grammar + mid-stream low-margin decision-point checkpointing (`prob < 0.85`) so
//!   `alternate()` branches with zero second prompt prefill.

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock, PoisonError, Weak};

use centraid_assist::model::{
    BundlePaths, CancelFlag, EngineHandle, GenerateOutput, GenerateRequest, KvCartridgeKey,
    LoraMode, Model, ModelError, ModelLoader, VisionInput,
};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::{KvCacheType, LlamaContextParams};
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaLoraAdapter;
use llama_cpp_2::model::LlamaModel as Weights;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::mtmd::{
    MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputChunks, MtmdInputText,
};
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::token::data::LlamaTokenData;
use llama_cpp_2::token::data_array::LlamaTokenDataArray;
use llama_cpp_2::{LlamaStateSeqFlags, LogOptions, SeqState, send_logs_to_tracing};

use crate::adapter;
use crate::cache::{
    DECISION_PROB_THRESHOLD, DecisionCheckpoint, EngineCounters, EngineStats, ImageCache, Pin,
    PinClaim, PrefixCache, claim_pin, request_fingerprint,
};
use crate::cartridge::CartridgeStore;
use crate::forced::{self, Next};
use crate::generate::{Backend, MEDIA_MARKER, SampleResult, run_from_checkpoint, run_observed};
use crate::sampling;
use crate::{Config, SEQUENCES};

const PIN_SEQUENCE: i32 = 1;

fn backend(config: &Config) -> Result<&'static LlamaBackend, ModelError> {
    static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();
    BACKEND
        .get_or_init(|| {
            if !config.logs {
                send_logs_to_tracing(LogOptions::default().with_logs_enabled(false));
            }
            LlamaBackend::init().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|error| ModelError::Engine(format!("llama.cpp would not start: {error}")))
}

static LIVE: Mutex<Vec<Weak<LlamaModel>>> = Mutex::new(Vec::new());

fn free_every_model_at_exit() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        extern "C" fn free_models() {
            let live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
            for model in live.iter().filter_map(Weak::upgrade) {
                model
                    .image_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clear();
                *model.loaded.lock().unwrap_or_else(PoisonError::into_inner) = None;
            }
        }
        unsafe extern "C" {
            fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
        }
        // SAFETY: `atexit` is standard C; `free_models` is `extern "C"` and never unwinds.
        unsafe { atexit(free_models) };
    });
}

/// Opens unified `(base, mmproj, adapter)` GGUF bundles with llama.cpp.
#[derive(Debug, Clone, Default)]
pub struct LlamaLoader {
    config: Config,
    evaluation: bool,
}

impl LlamaLoader {
    #[must_use]
    pub const fn new(config: Config) -> Self {
        Self {
            config,
            evaluation: false,
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl LlamaLoader {
    #[must_use]
    pub const fn for_evaluation(config: Config) -> Self {
        Self {
            config,
            evaluation: true,
        }
    }
}

fn address(path: &Path) -> Option<&str> {
    path.file_stem()?
        .to_str()
        .filter(|s| centraid_assist::bundle::is_sha256_hex(s))
}

impl ModelLoader for LlamaLoader {
    // The simulator has no Metal path for the projector (its 205 MB buffer aborts the process) and
    // the CPU path answers the bundle health check's colour test wrongly, so it loads text-only.
    fn runs_vision(&self) -> bool {
        !crate::ON_SIMULATOR
    }

    fn load(&self, paths: &BundlePaths) -> Result<EngineHandle, ModelError> {
        if !paths.base_path.is_file() {
            return Err(ModelError::Engine(format!(
                "there is no base model at {}",
                paths.base_path.display()
            )));
        }
        let backend = backend(&self.config)?;
        let params = LlamaModelParams::default().with_n_gpu_layers(self.config.gpu_layers);
        let params = if self.config.gpu_layers == 0 {
            params
                .with_devices(&[])
                .map_err(|e| failed("select CPU backend", e))?
        } else {
            params
        };
        let mut weights = Box::new(
            Weights::load_from_file(backend, &paths.base_path, &params).map_err(|error| {
                ModelError::Engine(format!("llama.cpp could not read base: {error}"))
            })?,
        );

        let vision = match &paths.mmproj_path {
            Some(mmproj) => Some(open_vision(&weights, mmproj, &self.config)?),
            None => None,
        };
        let adapter = match &paths.adapter_path {
            Some(file) => {
                if !self.evaluation {
                    let manifest = centraid_assist::bundle::manifest();
                    let expected = std::iter::once(&manifest.current)
                        .chain(&manifest.compatible)
                        .filter(|b| Some(b.base.sha256.as_str()) == address(&paths.base_path))
                        .filter_map(|b| b.adapter.as_ref())
                        .find(|a| Some(a.asset.sha256.as_str()) == address(file))
                        .ok_or_else(|| {
                            ModelError::Engine(
                                "adapter is not part of the active pinned bundle".into(),
                            )
                        })?;
                    adapter::verify_gguf_lineage(file, expected)
                        .map_err(|e| failed("adapter lineage", e))?;
                }
                Some(attach(&mut weights, file)?)
            }
            None => None,
        };
        let cartridge = paths.kv_cache_dir.clone().map(CartridgeStore::new);

        let has_vision = AtomicBool::new(vision.is_some());
        let has_adapter = AtomicBool::new(adapter.is_some());
        let model = Arc::new(LlamaModel {
            backend,
            loaded: Mutex::new(Some(LoadedModel {
                warm: None,
                vision,
                adapter,
                weights,
            })),
            image_cache: Mutex::new(ImageCache::default()),
            stats: EngineCounters::new(),
            cartridge,
            probes: OnceLock::new(),
            base_digest: address(&paths.base_path).map(str::to_owned),
            adapter_digest: paths
                .adapter_path
                .as_deref()
                .and_then(address)
                .map(str::to_owned),
            has_adapter,
            has_vision,
            waiters: AtomicUsize::new(0),
            config: self.config.clone(),
        });
        {
            let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
            live.retain(|held| held.strong_count() > 0);
            live.push(Arc::downgrade(&model));
        }
        free_every_model_at_exit();
        Ok(model)
    }
}

fn open_vision(
    weights: &Weights,
    projector: &Path,
    config: &Config,
) -> Result<MtmdContext, ModelError> {
    let params = MtmdContextParams {
        use_gpu: config.gpu_layers > 0,
        print_timings: false,
        n_threads: config.threads(),
        ..MtmdContextParams::default()
    };
    let path = projector
        .to_str()
        .ok_or_else(|| ModelError::Engine("projector path is not valid UTF-8".to_owned()))?;
    let ctx = MtmdContext::init_from_file(path, weights, &params).map_err(|error| {
        ModelError::Engine(format!("llama.cpp could not read projector: {error}"))
    })?;
    if !ctx.support_vision() {
        return Err(ModelError::Engine(
            "that projector does not support vision".to_owned(),
        ));
    }
    Ok(ctx)
}

fn attach(weights: &mut Weights, file: &Path) -> Result<Attached, ModelError> {
    let architecture = weights
        .meta_val_str("general.architecture")
        .map_err(|error| ModelError::Engine(format!("model names no architecture: {error}")))?;
    adapter::check(file, &architecture)
        .map_err(|error| ModelError::Engine(format!("adapter check failed: {error}")))?;
    let handle = weights
        .lora_adapter_init(file)
        .map_err(|error| ModelError::Engine(format!("llama.cpp refused adapter: {error}")))?;
    Ok(Attached { handle })
}

struct Attached {
    handle: LlamaLoraAdapter,
}

// SAFETY: `LlamaLoraAdapter` is owned by `LoadedModel::weights` and only accessed while
// `LlamaModel::loaded` is locked.
unsafe impl Send for Attached {}

struct CachedImage {
    chunks: MtmdInputChunks,
    tokens: u32,
}

// `llama-cpp-2` does not re-export `llama_cpp_sys_2::LLAMA_FLASH_ATTN_TYPE_ENABLED` (`1`).
const LLAMA_FLASH_ATTN_ENABLED: std::os::raw::c_int = 1;

struct WarmContext {
    context: LlamaContext<'static>,
    batch: LlamaBatch<'static>,
    active_lora: Option<LoraMode>,
    prefix_cache: PrefixCache<SeqState>,
    cached_prefix_tokens: Option<([u8; 32], Vec<LlamaToken>)>,
    pin: Option<Pin<LlamaToken>>,
    decision_checkpoint: Option<DecisionCheckpoint<SeqState, LlamaToken>>,
}

struct LoadedModel {
    // Declared before `weights` so `LlamaContext`, `MtmdContext`, and `LlamaLoraAdapter`
    // always drop before the `llama_model` they point to.
    warm: Option<WarmContext>,
    vision: Option<MtmdContext>,
    adapter: Option<Attached>,
    weights: Box<Weights>,
}

impl LoadedModel {
    fn ensure_warm(
        &mut self,
        backend: &'static LlamaBackend,
        config: &Config,
    ) -> Result<(), ModelError> {
        if self.warm.is_some() {
            return Ok(());
        }
        // SAFETY: `self.weights` is heap-allocated in `Box<Weights>` and declared after
        // `self.warm`, so `self.warm` (and its `LlamaContext`) always drops before `self.weights`.
        let weights_ref: &'static Weights = unsafe { &*std::ptr::from_ref(self.weights.as_ref()) };
        let context = weights_ref
            .new_context(
                backend,
                LlamaContextParams::default()
                    .with_n_ctx(NonZeroU32::new(config.context))
                    .with_n_batch(config.chunk)
                    .with_n_ubatch(config.chunk)
                    .with_n_seq_max(SEQUENCES)
                    .with_kv_unified(true)
                    .with_flash_attention_policy(LLAMA_FLASH_ATTN_ENABLED)
                    .with_type_k(KvCacheType::Q8_0)
                    .with_type_v(KvCacheType::Q8_0)
                    .with_n_threads(config.threads())
                    .with_n_threads_batch(config.batch_threads())
                    .with_offload_kqv(config.gpu_layers > 0)
                    .with_op_offload(config.gpu_layers > 0),
            )
            .map_err(|error| failed("context would not open", error))?;
        let chunk = (config.chunk as usize).max(1);
        self.warm = Some(WarmContext {
            context,
            batch: LlamaBatch::new(chunk, 1),
            active_lora: None,
            prefix_cache: PrefixCache::new(),
            cached_prefix_tokens: None,
            pin: None,
            decision_checkpoint: None,
        });
        Ok(())
    }
}

impl WarmContext {
    fn release_pinned_prefix(&mut self) -> Result<(), ModelError> {
        self.pin = None;
        self.clear_sequence(PIN_SEQUENCE.unsigned_abs())
    }

    /// Clears the way for a prefix this request will pin; one that pins nothing runs beside the pin.
    fn make_room(&mut self, pins: bool) -> Result<(), ModelError> {
        if pins {
            self.release_pinned_prefix()
        } else {
            Ok(())
        }
    }

    fn pin_prefix(&mut self, pins: bool, pin: Pin<LlamaToken>) {
        if pins
            && self.release_pinned_prefix().is_ok()
            && self
                .context
                .copy_kv_cache_seq(0, PIN_SEQUENCE, None, None)
                .is_ok()
        {
            self.pin = Some(pin);
        }
    }

    fn clear_sequence(&mut self, seq: u32) -> Result<(), ModelError> {
        if self
            .context
            .clear_kv_cache_seq(Some(seq), None, None)
            .map_err(|error| failed("clear sequence", error))?
        {
            Ok(())
        } else {
            Err(ModelError::Engine("could not clear sequence".into()))
        }
    }
}

fn apply_lora_mode(
    warm: &mut WarmContext,
    adapter: Option<&mut Attached>,
    requested: LoraMode,
) -> Result<LoraMode, ModelError> {
    let effective = if adapter.is_some() && requested == LoraMode::On {
        LoraMode::On
    } else {
        LoraMode::Off
    };
    if warm.active_lora != Some(effective) {
        if let Some(attached) = adapter {
            match effective {
                LoraMode::On => warm
                    .context
                    .lora_adapter_set(&mut attached.handle, 1.0)
                    .map_err(|error| failed("adapter would not activate", error))?,
                LoraMode::Off => warm
                    .context
                    .lora_adapter_remove(&mut attached.handle)
                    .map_err(|error| failed("adapter would not deactivate", error))?,
            }
        }
        warm.active_lora = Some(effective);
    }
    Ok(effective)
}

/// A loaded on-device llama.cpp model with a warm context, dual RAM prefix snapshots,
/// single-encode LRU vision cache, and optional disk KV-Cartridge store.
pub struct LlamaModel {
    backend: &'static LlamaBackend,
    loaded: Mutex<Option<LoadedModel>>,
    image_cache: Mutex<ImageCache<CachedImage>>,
    stats: EngineCounters,
    cartridge: Option<CartridgeStore>,
    probes: OnceLock<Option<Probes>>,
    base_digest: Option<String>,
    adapter_digest: Option<String>,
    has_adapter: AtomicBool,
    has_vision: AtomicBool,
    waiters: AtomicUsize,
    config: Config,
}

struct WaiterGuard<'a>(&'a AtomicUsize);

impl<'a> WaiterGuard<'a> {
    fn new(waiters: &'a AtomicUsize) -> Self {
        waiters.fetch_add(1, Ordering::AcqRel);
        Self(waiters)
    }
}

impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl LlamaModel {
    #[must_use]
    pub fn parameters(&self) -> u64 {
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |m| m.weights.n_params())
    }

    #[must_use]
    pub fn stats(&self) -> EngineStats {
        self.stats.snapshot()
    }

    pub fn reset_stats(&self) {
        self.stats.reset();
    }

    /// Drops in-RAM prefix snapshots, decision checkpoints, and cached vision chunks
    /// (called on memory pressure or unload).
    pub fn clear_memory_caches(&self) {
        self.image_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        if let Some(loaded) = self
            .loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            && let Some(warm) = loaded.warm.as_mut()
        {
            let _ = warm.release_pinned_prefix();
            warm.prefix_cache.clear();
            warm.decision_checkpoint = None;
        }
    }
}

impl std::fmt::Debug for LlamaModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlamaModel")
            .field("parameters", &self.parameters())
            .field("config", &self.config)
            .field("stats", &self.stats())
            .finish()
    }
}

impl Model for LlamaModel {
    fn has_vision(&self) -> bool {
        self.has_vision.load(Ordering::Acquire)
    }

    fn has_adapter(&self) -> bool {
        self.has_adapter.load(Ordering::Acquire)
    }

    fn generate(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        self.generate_branch(request, on_token, false, &mut |_| {})
            .map(|(output, _)| output)
    }

    fn alternate(&self, request: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let fingerprint = request_fingerprint(request);
        {
            let _waiter = WaiterGuard::new(&self.waiters);
            let mut guard = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
            if request.cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            let loaded = guard
                .as_mut()
                .ok_or_else(|| ModelError::Engine("model was freed at process exit".to_owned()))?;
            if let Some(warm) = loaded.warm.as_mut()
                && warm
                    .decision_checkpoint
                    .as_ref()
                    .is_some_and(|cp| cp.request_fingerprint == fingerprint)
            {
                let cp = warm
                    .decision_checkpoint
                    .clone()
                    .expect("checked is_some above");
                let effective_lora =
                    apply_lora_mode(warm, loaded.adapter.as_mut(), request.lora_mode)?;
                warm.release_pinned_prefix()?;
                let _ = warm.context.clear_kv_cache_seq(Some(0), None, None);
                warm.context
                    .state_seq_set(&cp.state, 0)
                    .map_err(|error| failed("checkpoint restore", error))?;

                let mut grammar = request
                    .gbnf_grammar
                    .as_deref()
                    .map(|g| LlamaSampler::grammar(&loaded.weights, g, "root"))
                    .transpose()
                    .map_err(|error| failed("grammar was refused", error))?;
                if let Some(g) = grammar.as_mut() {
                    for &tok in &cp.prefix_tokens {
                        if !loaded.weights.vocab().is_eog(tok) {
                            g.accept(tok);
                        }
                    }
                    if !loaded.weights.vocab().is_eog(cp.second_token) {
                        g.accept(cp.second_token);
                    }
                }

                let mut image_cache = self
                    .image_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let context_size = warm.context.n_ctx();
                let mut session = Session {
                    weights: &loaded.weights,
                    vision: loaded.vision.as_mut(),
                    warm,
                    image_cache: &mut image_cache,
                    stats: &self.stats,
                    cartridge: None,
                    probes: &self.probes,
                    effective_lora,
                    pins: true,
                    keeps_head: false,
                    request_fingerprint: fingerprint,
                    force_branch_on_first_choice: false,
                    branched: true,
                    active_image_key: None,
                    grammar,
                    clarify_token: None,
                    sampled_step: 1,
                    chunk: self.config.chunk as usize,
                    context_size,
                    position: cp.position,
                    recent_tokens: Vec::new(),
                };
                let output = run_from_checkpoint(
                    &mut session,
                    request,
                    &cp.prefix_text,
                    cp.second_token,
                    cp.second_prob,
                    cp.step,
                    cp.prompt_tokens,
                    &mut |_| {},
                )?;
                return Ok(Some(output));
            }
        }

        let (output, branched) = self.generate_branch(request, &mut |_| {}, true, &mut |_| {})?;
        Ok(branched.then_some(output))
    }

    fn warm_prefix(&self, static_prefix: &str, lora_mode: LoraMode, cancel: &CancelFlag) {
        let stop = || cancel.is_cancelled() || self.waiters.load(Ordering::Acquire) > 0;
        if static_prefix.is_empty() || stop() {
            return;
        }
        let mut guard = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if stop() {
            return;
        }
        let Some(loaded) = guard.as_mut() else {
            return;
        };
        if loaded.ensure_warm(self.backend, &self.config).is_err() {
            return;
        }
        if stop() {
            return;
        }
        let warm = loaded.warm.as_mut().expect("warm context initialized");
        let Ok(effective_lora) = apply_lora_mode(warm, loaded.adapter.as_mut(), lora_mode) else {
            return;
        };
        let has_adapter = self.has_adapter.load(Ordering::Acquire);
        let pins = pins_prefix(loaded.adapter.as_ref(), effective_lora);
        let key = self.cartridge_key_for(static_prefix, effective_lora, has_adapter);
        let cartridge = self.cartridge.as_ref().map(|s| {
            CartridgeStore::new(s.dir().join(match lora_mode {
                LoraMode::On => "router",
                LoraMode::Off => "chat",
            }))
        });
        let _ = warm.context.clear_kv_cache_seq(Some(0), None, None);
        let context_size = warm.context.n_ctx();
        let mut image_cache = self
            .image_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut session = Session {
            weights: &loaded.weights,
            vision: loaded.vision.as_mut(),
            warm,
            image_cache: &mut image_cache,
            stats: &self.stats,
            cartridge,
            probes: &self.probes,
            effective_lora,
            pins,
            keeps_head: false,
            request_fingerprint: [0; 32],
            force_branch_on_first_choice: false,
            branched: false,
            active_image_key: None,
            grammar: None,
            clarify_token: None,
            sampled_step: 0,
            chunk: self.config.chunk as usize,
            context_size,
            position: 0,
            recent_tokens: Vec::new(),
        };
        let hash = crate::cache::prefix_hash(static_prefix);
        let Ok(tokens) = session.tokenize_prefix(hash, static_prefix) else {
            return;
        };
        if tokens.is_empty()
            || u32::try_from(tokens.len()).unwrap_or(u32::MAX) >= context_size
            || stop()
        {
            return;
        }
        let cells = u32::try_from(tokens.len()).unwrap_or(u32::MAX);
        session.claim_pin(effective_lora, Some(hash), &[], cells);
        let Ok(restored) = session.restore_prefix(effective_lora, hash, key.as_ref(), &tokens)
        else {
            return;
        };
        if restored == tokens.len() {
            return;
        }
        let chunk = session.chunk.clamp(1, 256);
        for slice in tokens[restored..].chunks(chunk) {
            if stop() {
                if let Ok(done) = u32::try_from(session.position)
                    && done > 0
                {
                    session.warm.pin_prefix(
                        pins,
                        Pin {
                            mode: effective_lora,
                            hash,
                            head: Vec::new(),
                            tokens: done,
                        },
                    );
                }
                return;
            }
            if session.prefill(slice, false).is_err() {
                return;
            }
        }
        let _ = session.save_prefix(effective_lora, hash, key.as_ref(), &tokens);
    }

    fn cartridge_key(&self, prefix: &str, mode: LoraMode) -> Option<KvCartridgeKey> {
        self.cartridge_key_for(prefix, mode, self.has_adapter())
    }

    fn generate_with_ids(
        &self,
        request: &GenerateRequest,
    ) -> Result<(GenerateOutput, Vec<i32>), ModelError> {
        let mut ids = Vec::new();
        let (output, _) =
            self.generate_branch(request, &mut |_| {}, false, &mut |t| ids.push(t.0))?;
        Ok((output, ids))
    }

    fn context_capacity(&self) -> Option<usize> {
        Some(self.config.context as usize)
    }

    fn token_count(&self, text: &str) -> Option<usize> {
        let _waiter = WaiterGuard::new(&self.waiters);
        let held = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        Some(
            held.as_ref()?
                .weights
                .vocab()
                .tokenize(text.as_bytes(), false, true)
                .len(),
        )
    }
}

impl LlamaModel {
    fn cartridge_key_for(
        &self,
        prefix: &str,
        mode: LoraMode,
        has_adapter: bool,
    ) -> Option<KvCartridgeKey> {
        self.cartridge.as_ref()?;
        let adapter_sha256 = if mode == LoraMode::On && has_adapter {
            Some(self.adapter_digest.clone()?)
        } else {
            None
        };
        Some(KvCartridgeKey {
            base_sha256: self.base_digest.clone()?,
            adapter_sha256,
            protocol_hash: centraid_assist::manifest::PROTOCOL_HASH.to_owned(),
            prefix_hash: blake3::hash(prefix.as_bytes()).to_hex().to_string(),
        })
    }

    fn generate_branch(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
        force_branch: bool,
        observer: &mut dyn FnMut(LlamaToken),
    ) -> Result<(GenerateOutput, bool), ModelError> {
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let _waiter = WaiterGuard::new(&self.waiters);
        let mut guard = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let loaded = guard
            .as_mut()
            .ok_or_else(|| ModelError::Engine("model was freed at process exit".to_owned()))?;
        if request.vision.is_some() && loaded.vision.is_none() {
            return Err(ModelError::VisionAbsent);
        }
        loaded.ensure_warm(self.backend, &self.config)?;
        let warm = loaded.warm.as_mut().expect("warm context initialized");
        let effective_lora = apply_lora_mode(warm, loaded.adapter.as_mut(), request.lora_mode)?;
        let _ = warm.context.clear_kv_cache_seq(Some(0), None, None);
        let pins = pins_prefix(loaded.adapter.as_ref(), effective_lora);
        if !force_branch {
            warm.decision_checkpoint = None;
        }

        let grammar = request
            .gbnf_grammar
            .as_deref()
            .map(|g| LlamaSampler::grammar(&loaded.weights, g, "root"))
            .transpose()
            .map_err(|error| failed("grammar was refused", error))?;

        let cartridge = self.cartridge.as_ref().map(|s| {
            CartridgeStore::new(
                s.dir()
                    .join(if grammar.is_some() { "router" } else { "chat" }),
            )
        });
        let context_size = warm.context.n_ctx();
        let mut image_cache = self
            .image_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let clarify_token = loaded
            .weights
            .vocab()
            .tokenize(b"CLARIFY", false, false)
            .into_iter()
            .next();
        let mut session = Session {
            weights: &loaded.weights,
            vision: loaded.vision.as_mut(),
            warm,
            image_cache: &mut image_cache,
            stats: &self.stats,
            cartridge,
            probes: &self.probes,
            effective_lora,
            pins,
            keeps_head: pins && self.config.gpu_layers == 0,
            request_fingerprint: request_fingerprint(request),
            force_branch_on_first_choice: force_branch,
            branched: false,
            active_image_key: None,
            grammar,
            clarify_token,
            sampled_step: 0,
            chunk: self.config.chunk as usize,
            context_size,
            position: 0,
            recent_tokens: Vec::new(),
        };
        let output = run_observed(&mut session, request, on_token, observer)?;
        Ok((output, session.branched))
    }
}

fn failed(what: &str, error: impl std::fmt::Display) -> ModelError {
    ModelError::Engine(format!("{what}: {error}"))
}

/// With an adapter the pin is the router's: the chat pass restores from its snapshot instead.
fn pins_prefix(adapter: Option<&Attached>, mode: LoraMode) -> bool {
    adapter.is_none() || mode == LoraMode::On
}

struct Session<'m> {
    weights: &'m Weights,
    vision: Option<&'m mut MtmdContext>,
    warm: &'m mut WarmContext,
    image_cache: &'m mut ImageCache<CachedImage>,
    stats: &'m EngineCounters,
    cartridge: Option<CartridgeStore>,
    probes: &'m OnceLock<Option<Probes>>,
    effective_lora: LoraMode,
    pins: bool,
    keeps_head: bool,
    request_fingerprint: [u8; 32],
    force_branch_on_first_choice: bool,
    branched: bool,
    active_image_key: Option<[u8; 32]>,
    grammar: Option<LlamaSampler>,
    clarify_token: Option<LlamaToken>,
    sampled_step: u32,
    chunk: usize,
    context_size: u32,
    position: i32,
    recent_tokens: Vec<i32>,
}

impl Backend for Session<'_> {
    type Token = LlamaToken;

    fn tokenize(&self, text: &str) -> Result<Vec<LlamaToken>, ModelError> {
        Ok(self.weights.vocab().tokenize(text.as_bytes(), false, true))
    }

    fn tokenize_prefix(
        &mut self,
        hash: [u8; 32],
        text: &str,
    ) -> Result<Vec<LlamaToken>, ModelError> {
        if let Some((cached_hash, tokens)) = &self.warm.cached_prefix_tokens
            && *cached_hash == hash
        {
            return Ok(tokens.clone());
        }
        let tokens = self.tokenize(text)?;
        self.warm.cached_prefix_tokens = Some((hash, tokens.clone()));
        Ok(tokens)
    }

    fn context_size(&self) -> u32 {
        self.context_size
    }

    fn chunk(&self) -> usize {
        self.chunk
    }

    fn restore_prefix(
        &mut self,
        _mode: LoraMode,
        hash: [u8; 32],
        key: Option<&KvCartridgeKey>,
        prefix_tokens: &[LlamaToken],
    ) -> Result<usize, ModelError> {
        let count = u32::try_from(prefix_tokens.len()).unwrap_or(u32::MAX);
        if let Some(pinned) = self
            .warm
            .pin
            .as_ref()
            .filter(|p| p.mode == self.effective_lora && p.hash == hash && p.head.is_empty())
            .map(|p| p.tokens)
            .filter(|&tokens| tokens <= count)
        {
            self.warm.clear_sequence(0)?;
            if let Err(error) = self
                .warm
                .context
                .copy_kv_cache_seq(PIN_SEQUENCE, 0, None, None)
            {
                self.warm.release_pinned_prefix()?;
                return Err(failed("prefix slot copy", error));
            }
            self.position = i32::try_from(pinned).map_err(|e| failed("prefix position", e))?;
            if pinned == count {
                self.stats.record_prefix_cache_hit();
            }
            return Ok(pinned as usize);
        }

        let ram_state = self
            .warm
            .prefix_cache
            .get(self.effective_lora, hash, count)
            .cloned();
        let ram_hit = if let Some(state) = ram_state {
            self.warm.make_room(self.pins)?;
            self.warm.clear_sequence(0)?;
            self.warm
                .context
                .state_seq_set(&state, 0)
                .map_err(|error| failed("prefix snapshot restore", error))?;
            true
        } else {
            false
        };
        if ram_hit {
            self.warm.pin_prefix(
                self.pins,
                Pin {
                    mode: self.effective_lora,
                    hash,
                    head: Vec::new(),
                    tokens: count,
                },
            );
            self.position = i32::try_from(prefix_tokens.len()).unwrap_or(i32::MAX);
            self.stats.record_prefix_cache_hit();
            return Ok(prefix_tokens.len());
        }

        if let (Some(store), Some(key)) = (&self.cartridge, key)
            && let Some(path) = store.lookup(key)
        {
            self.warm.make_room(self.pins)?;
            self.warm.clear_sequence(0)?;
            match self
                .warm
                .context
                .state_seq_load_file(&path, 0, prefix_tokens.len())
            {
                Ok((loaded, _)) if loaded == prefix_tokens => {
                    if let Ok(state) = self
                        .warm
                        .context
                        .state_seq_get(0, LlamaStateSeqFlags::empty())
                    {
                        self.warm
                            .prefix_cache
                            .insert(self.effective_lora, hash, count, state);
                    }
                    self.warm.pin_prefix(
                        self.pins,
                        Pin {
                            mode: self.effective_lora,
                            hash,
                            head: Vec::new(),
                            tokens: count,
                        },
                    );
                    self.position = i32::try_from(prefix_tokens.len()).unwrap_or(i32::MAX);
                    self.stats.record_prefix_cache_hit();
                    return Ok(prefix_tokens.len());
                }
                _ => {
                    store.invalidate(key);
                }
            }
        }

        self.warm.clear_sequence(0)?;
        self.position = 0;
        Ok(0)
    }

    fn save_prefix(
        &mut self,
        _mode: LoraMode,
        hash: [u8; 32],
        key: Option<&KvCartridgeKey>,
        prefix_tokens: &[LlamaToken],
    ) -> Result<(), ModelError> {
        let count = u32::try_from(prefix_tokens.len()).unwrap_or(u32::MAX);
        self.warm.pin_prefix(
            self.pins,
            Pin {
                mode: self.effective_lora,
                hash,
                head: Vec::new(),
                tokens: count,
            },
        );
        if let Ok(state) = self
            .warm
            .context
            .state_seq_get(0, LlamaStateSeqFlags::empty())
        {
            self.warm
                .prefix_cache
                .insert(self.effective_lora, hash, count, state);
        }
        if let (Some(store), Some(key)) = (&self.cartridge, key)
            && let Ok(path) = store.prepare_write(key)
            && self
                .warm
                .context
                .state_seq_save_file(&path, 0, prefix_tokens)
                .is_ok()
        {
            let _ = store.record_saved(key, count);
        }
        Ok(())
    }

    fn keeps_head(&self) -> bool {
        self.keeps_head
    }

    fn claim_pin(
        &mut self,
        _mode: LoraMode,
        hash: Option<[u8; 32]>,
        head: &[LlamaToken],
        cells: u32,
    ) -> bool {
        let Some(pin) = &self.warm.pin else {
            return false;
        };
        let claim = claim_pin(
            self.context_size,
            cells,
            self.pins && hash.is_some(),
            self.effective_lora,
            hash,
            head,
            pin,
        );
        let (tokens, with_head) = (pin.tokens, !pin.head.is_empty());
        match claim {
            PinClaim::Use if with_head => {
                if self.warm.clear_sequence(0).is_ok()
                    && self
                        .warm
                        .context
                        .copy_kv_cache_seq(PIN_SEQUENCE, 0, None, None)
                        .is_ok()
                    && let Ok(position) = i32::try_from(tokens)
                {
                    self.position = position;
                    self.stats.record_prefix_cache_hit();
                    return true;
                }
                let _ = self.warm.release_pinned_prefix();
            }
            PinClaim::Use | PinClaim::Keep => {}
            PinClaim::Release => {
                let _ = self.warm.release_pinned_prefix();
            }
        }
        false
    }

    fn pin_head(&mut self, _mode: LoraMode, hash: [u8; 32], head: &[LlamaToken]) {
        if let Ok(tokens) = u32::try_from(self.position) {
            self.warm.pin_prefix(
                self.pins,
                Pin {
                    mode: self.effective_lora,
                    hash,
                    head: head.to_vec(),
                    tokens,
                },
            );
        }
    }

    fn checkpoint_decision(
        &mut self,
        step: u32,
        prompt_tokens: u32,
        prefix_tokens: &[LlamaToken],
        prefix_text: &str,
        second_token: LlamaToken,
        second_prob: f32,
        decision_prob: f32,
    ) -> Result<(), ModelError> {
        let state = self
            .warm
            .context
            .state_seq_get(0, LlamaStateSeqFlags::empty())
            .map_err(|error| failed("decision checkpoint snapshot", error))?;
        self.warm.decision_checkpoint = Some(DecisionCheckpoint {
            request_fingerprint: self.request_fingerprint,
            step,
            position: self.position,
            prompt_tokens,
            prefix_tokens: prefix_tokens.to_vec(),
            prefix_text: prefix_text.to_owned(),
            second_token,
            second_prob,
            decision_prob,
            state,
        });
        Ok(())
    }

    fn image_tokens(&mut self, vision: &VisionInput) -> Result<u32, ModelError> {
        let ctx = self.vision.as_deref().ok_or(ModelError::VisionAbsent)?;
        let key = ImageCache::<CachedImage>::key_for(&vision.bytes);
        let (cached, hit) = self.image_cache.get_or_try_insert_with(key, || {
            let bitmap = MtmdBitmap::from_buffer(ctx, &vision.bytes, false)
                .map_err(|error| failed("image would not decode", error))?;
            let chunks = ctx
                .tokenize(
                    MtmdInputText {
                        text: MEDIA_MARKER.to_owned(),
                        add_special: false,
                        parse_special: true,
                    },
                    &[&bitmap],
                )
                .map_err(|error| failed("image would not preprocess", error))?;
            let tokens = u32::try_from(chunks.total_tokens()).unwrap_or(u32::MAX);
            Ok(CachedImage { chunks, tokens })
        })?;
        if hit {
            self.stats.record_vision_cache_hit();
        } else {
            self.stats.record_vision_encode();
        }
        self.active_image_key = Some(key);
        Ok(cached.tokens)
    }

    fn prefill_image(&mut self, vision: &VisionInput) -> Result<(), ModelError> {
        let ctx = self.vision.as_deref_mut().ok_or(ModelError::VisionAbsent)?;
        let key = self
            .active_image_key
            .unwrap_or_else(|| ImageCache::<CachedImage>::key_for(&vision.bytes));
        let cached = self
            .image_cache
            .get(&key)
            .ok_or_else(|| ModelError::Engine("image was not prepared".to_owned()))?;
        let batch = i32::try_from(self.chunk).unwrap_or(i32::MAX);
        self.position = cached
            .chunks
            .eval_chunks(ctx, &mut self.warm.context, self.position, 0, batch, false)
            .map_err(|error| failed("image would not encode", error))?;
        Ok(())
    }

    fn prefill(&mut self, tokens: &[LlamaToken], last: bool) -> Result<(), ModelError> {
        self.stats.record_text_prefill(tokens.len());
        self.warm.batch.clear();
        for (index, token) in tokens.iter().enumerate() {
            let wants_logits = last && index + 1 == tokens.len();
            self.warm
                .batch
                .add(*token, self.position, &[0], wants_logits)
                .map_err(|error| failed("prompt would not batch", error))?;
            self.position += 1;
        }
        self.warm
            .context
            .decode(&mut self.warm.batch)
            .map_err(|error| failed("prompt would not decode", error))
    }

    fn sample(&mut self, need_probs: bool) -> Result<SampleResult<LlamaToken>, ModelError> {
        let is_step0 = self.sampled_step == 0;
        self.sampled_step = self.sampled_step.saturating_add(1);
        let logits = self.warm.context.get_logits();
        let Some(grammar) = self.grammar.as_mut() else {
            let (tok, raw_score) =
                sampling::best_without_ngram_repeat(logits, &self.recent_tokens, 4)
                    .map(|(id, score)| {
                        (
                            LlamaToken::new(i32::try_from(id).unwrap_or(i32::MAX)),
                            score,
                        )
                    })
                    .unwrap_or_else(|| best_of(logits));
            if self.recent_tokens.len() >= 512 {
                self.recent_tokens.remove(0);
            }
            self.recent_tokens.push(tok.0);
            let prob = need_probs.then(|| token_prob_and_denom(logits, raw_score).0);
            return Ok(SampleResult {
                token: tok,
                prob,
                clarify_prob: None,
                runner_up: None,
            });
        };
        let (best, score) = best_of(logits);

        let mut one = LlamaTokenDataArray::new(vec![LlamaTokenData::new(best, score, 0.0)], false);
        grammar.apply(&mut one);
        let allowed = |logit: f32| !(logit.is_infinite() && logit < 0.0);
        let best_allowed = one.data.first().is_some_and(|data| allowed(data.logit()));
        let need_fallback_branch = self.force_branch_on_first_choice && !self.branched;
        let step0_clarify = if is_step0 && need_probs {
            self.clarify_token
        } else {
            None
        };

        // Removing grammar-disallowed tokens from the softmax denominator can only increase
        // `best`'s probability, so `full_prob >= 0.85` guarantees `P(best | grammar) >= 0.85`.
        let result = if !need_probs && !need_fallback_branch {
            if best_allowed {
                SampleResult {
                    token: best,
                    prob: None,
                    clarify_prob: None,
                    runner_up: None,
                }
            } else {
                let top64 = sampling::top_k_logits(logits, 64);
                let mut probe = token_data_array_from_top(&top64);
                grammar.apply(&mut probe);
                if let Some(tok) = best_allowed_token(&probe.data, allowed) {
                    SampleResult {
                        token: tok,
                        prob: None,
                        clarify_prob: None,
                        runner_up: None,
                    }
                } else {
                    let mut all = self.warm.context.token_data_array();
                    grammar.apply(&mut all);
                    let tok = best_allowed_token(&all.data, allowed).ok_or_else(|| {
                        ModelError::Engine("grammar allows no token here".to_owned())
                    })?;
                    SampleResult {
                        token: tok,
                        prob: None,
                        clarify_prob: None,
                        runner_up: None,
                    }
                }
            }
        } else {
            let (full_prob, z_all) = token_prob_and_denom(logits, score);
            if best_allowed && full_prob >= DECISION_PROB_THRESHOLD && !need_fallback_branch {
                let clarify_prob = step0_clarify.and_then(|ctok| {
                    if best == ctok {
                        Some(full_prob)
                    } else {
                        let c_logit = allowed_clarify_logit(logits, grammar, ctok, allowed)?;
                        (z_all > 0.0 && z_all.is_finite())
                            .then_some((f64::from(c_logit - score).exp() / z_all) as f32)
                    }
                });
                SampleResult {
                    token: best,
                    prob: Some(full_prob),
                    clarify_prob,
                    runner_up: None,
                }
            } else {
                let top64 = sampling::top_k_logits(logits, 64);
                let mut probe = token_data_array_from_top(&top64);
                grammar.apply(&mut probe);
                let fast_candidates = collect_allowed_candidates(&probe.data, allowed);
                let z_top64_all: f64 = top64
                    .iter()
                    .map(|&(_, logit)| f64::from(logit - score).exp())
                    .sum();
                let z_top64_allowed: f64 = fast_candidates
                    .iter()
                    .map(|&(_, logit)| f64::from(logit - score).exp())
                    .sum();
                let z_outside = (z_all - z_top64_all).max(0.0);

                if z_top64_allowed > 0.0
                    && z_outside <= 0.05 * z_top64_allowed
                    && (fast_candidates.len() >= 2
                        || (!need_fallback_branch && fast_candidates.len() == 1))
                {
                    let (mut chosen, did_branch) = select_from_candidates(
                        &fast_candidates,
                        need_fallback_branch,
                        step0_clarify,
                    )?;
                    if chosen.clarify_prob.is_none()
                        && let Some(ctok) = step0_clarify
                        && let Some(c_logit) = allowed_clarify_logit(logits, grammar, ctok, allowed)
                    {
                        let c_mass = f64::from(c_logit - score).exp();
                        let denom = z_top64_allowed + c_mass;
                        if denom > 0.0 && denom.is_finite() {
                            chosen.clarify_prob = Some(((c_mass / denom) as f32).clamp(0.0, 1.0));
                        }
                    }
                    self.branched |= did_branch;
                    chosen
                } else {
                    let mut all = self.warm.context.token_data_array();
                    grammar.apply(&mut all);
                    let candidates = collect_allowed_candidates(&all.data, allowed);
                    let (chosen, did_branch) =
                        select_from_candidates(&candidates, need_fallback_branch, step0_clarify)?;
                    self.branched |= did_branch;
                    chosen
                }
            }
        };

        if !self.weights.vocab().is_eog(result.token) {
            grammar.accept(result.token);
        }
        Ok(result)
    }

    fn forced_after(&mut self) -> Result<Vec<LlamaToken>, ModelError> {
        let Some(grammar) = self.grammar.as_mut() else {
            return Ok(Vec::new());
        };
        let Some(probes) = self.probes.get_or_init(|| Probes::of(self.weights)) else {
            return Ok(Vec::new());
        };
        let first = probes.next(grammar);
        if !matches!(first, Next::Only(_)) {
            return Ok(Vec::new());
        }
        let mut ahead = grammar.clone();
        let (text, ends) = forced::follow(first, |byte| {
            if let Some(token) = probes.token(byte) {
                ahead.accept(token);
            }
            probes.next(&mut ahead)
        });
        let mut tokens = self.weights.vocab().tokenize(text.as_bytes(), false, false);
        forced::drop_boundary(&mut tokens, ends);
        tokens.truncate(self.chunk.saturating_sub(1));
        for &token in &tokens {
            grammar.accept(token);
        }
        Ok(tokens)
    }

    fn advance(&mut self, tokens: &[LlamaToken]) -> Result<(), ModelError> {
        self.warm.batch.clear();
        for (index, token) in tokens.iter().enumerate() {
            self.warm
                .batch
                .add(*token, self.position, &[0], index + 1 == tokens.len())
                .map_err(|error| failed("token would not batch", error))?;
            self.position += 1;
        }
        self.warm
            .context
            .decode(&mut self.warm.batch)
            .map_err(|error| failed("token would not decode", error))
    }

    fn is_end(&self, token: LlamaToken) -> bool {
        self.weights.vocab().is_eog(token)
    }

    fn piece(&self, token: LlamaToken, into: &mut Vec<u8>) {
        self.weights
            .vocab()
            .token_to_piece_into(token, into, false, None);
    }
}

struct Probes {
    tokens: Vec<(LlamaToken, Option<u8>)>,
}

impl Probes {
    fn of(weights: &Weights) -> Option<Self> {
        let vocab = weights.vocab();
        let mut bytes: [Option<LlamaToken>; 256] = [None; 256];
        let mut end = None;
        let mut piece = Vec::new();
        for id in 0..vocab.n_tokens() {
            let token = LlamaToken::new(id);
            if vocab.is_eog(token) {
                end = end.or(Some(token));
                continue;
            }
            piece.clear();
            vocab.token_to_piece_into(token, &mut piece, false, None);
            if let [byte] = piece[..] {
                bytes[usize::from(byte)].get_or_insert(token);
            }
        }
        let mut tokens = forced::probe_bytes()
            .map(|byte| Some((bytes[usize::from(byte)]?, Some(byte))))
            .collect::<Option<Vec<_>>>()?;
        tokens.push((end?, None));
        Some(Self { tokens })
    }

    fn token(&self, byte: u8) -> Option<LlamaToken> {
        self.tokens
            .iter()
            .find(|(_, probe)| *probe == Some(byte))
            .map(|&(token, _)| token)
    }

    fn next(&self, grammar: &mut LlamaSampler) -> Next {
        let mut data = LlamaTokenDataArray::new(
            self.tokens
                .iter()
                .map(|&(token, _)| LlamaTokenData::new(token, 0.0, 0.0))
                .collect(),
            false,
        );
        grammar.apply(&mut data);
        Next::of(
            data.data
                .iter()
                .zip(&self.tokens)
                .filter(|(data, _)| data.logit() == 0.0)
                .map(|(_, &(_, byte))| byte),
        )
    }
}

fn token_data_array_from_top(top: &[(usize, f32)]) -> LlamaTokenDataArray {
    LlamaTokenDataArray::new(
        top.iter()
            .map(|&(id, logit)| {
                LlamaTokenData::new(
                    LlamaToken::new(i32::try_from(id).unwrap_or(i32::MAX)),
                    logit,
                    0.0,
                )
            })
            .collect(),
        false,
    )
}

fn best_allowed_token(data: &[LlamaTokenData], allowed: fn(f32) -> bool) -> Option<LlamaToken> {
    data.iter()
        .filter(|d| allowed(d.logit()))
        .max_by(|a, b| {
            a.logit()
                .total_cmp(&b.logit())
                .then_with(|| b.id().0.cmp(&a.id().0))
        })
        .map(LlamaTokenData::id)
}

fn allowed_clarify_logit(
    logits: &[f32],
    grammar: &mut LlamaSampler,
    ctok: LlamaToken,
    allowed: fn(f32) -> bool,
) -> Option<f32> {
    let c_logit = usize::try_from(ctok.0)
        .ok()
        .and_then(|i| logits.get(i).copied())?;
    let mut one = LlamaTokenDataArray::new(vec![LlamaTokenData::new(ctok, c_logit, 0.0)], false);
    grammar.apply(&mut one);
    one.data
        .first()
        .is_some_and(|d| allowed(d.logit()))
        .then_some(c_logit)
}

fn collect_allowed_candidates(
    data: &[LlamaTokenData],
    allowed: fn(f32) -> bool,
) -> Vec<(usize, f32)> {
    data.iter()
        .filter(|d| allowed(d.logit()))
        .map(|d| (usize::try_from(d.id().0).unwrap_or(0), d.logit()))
        .collect()
}

fn select_from_candidates(
    candidates: &[(usize, f32)],
    need_fallback_branch: bool,
    clarify_token: Option<LlamaToken>,
) -> Result<(SampleResult<LlamaToken>, bool), ModelError> {
    let top = sampling::top_k_probs(candidates, 2);
    let rank = usize::from(need_fallback_branch && top.len() > 1);
    let chosen = top
        .get(rank)
        .ok_or_else(|| ModelError::Engine("grammar allows no token here".to_owned()))?;
    let clarify_prob = clarify_token.and_then(|ctok| {
        let cid = usize::try_from(ctok.0).ok()?;
        let (_, c_logit) = candidates.iter().copied().find(|&(id, _)| id == cid)?;
        let max_logit = candidates
            .iter()
            .map(|&(_, l)| l)
            .fold(f32::NEG_INFINITY, f32::max);
        let denom: f64 = candidates
            .iter()
            .filter(|&&(_, l)| l.is_finite())
            .map(|&(_, l)| f64::from(l - max_logit).exp())
            .sum();
        if denom > 0.0 && denom.is_finite() {
            Some((f64::from(c_logit - max_logit).exp() / denom) as f32)
        } else {
            None
        }
    });
    let runner_up = if rank == 0 {
        top.get(1).map(|alt| {
            (
                LlamaToken::new(i32::try_from(alt.id).unwrap_or(i32::MAX)),
                alt.prob,
            )
        })
    } else {
        None
    };
    Ok((
        SampleResult {
            token: LlamaToken::new(i32::try_from(chosen.id).unwrap_or(i32::MAX)),
            prob: Some(chosen.prob),
            clarify_prob,
            runner_up,
        },
        rank > 0,
    ))
}

fn best_of(logits: &[f32]) -> (LlamaToken, f32) {
    let mut best = (0usize, f32::NEG_INFINITY);
    for (index, logit) in logits.iter().enumerate() {
        if *logit > best.1 {
            best = (index, *logit);
        }
    }
    (
        LlamaToken::new(i32::try_from(best.0).unwrap_or(i32::MAX)),
        best.1,
    )
}

fn token_prob_and_denom(logits: &[f32], best_logit: f32) -> (f32, f64) {
    let mut denom = 0.0f64;
    for &logit in logits {
        if logit.is_finite() {
            denom += f64::from(logit - best_logit).exp();
        }
    }
    let prob = if denom > 0.0 && denom.is_finite() {
        (1.0 / denom) as f32
    } else {
        1.0
    };
    (prob, denom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiter_guard_tracks_active_waiters_and_decrements_on_drop() {
        let waiters = AtomicUsize::new(0);
        assert_eq!(waiters.load(Ordering::Acquire), 0);
        {
            let _g1 = WaiterGuard::new(&waiters);
            assert_eq!(waiters.load(Ordering::Acquire), 1);
            {
                let _g2 = WaiterGuard::new(&waiters);
                assert_eq!(waiters.load(Ordering::Acquire), 2);
            }
            assert_eq!(waiters.load(Ordering::Acquire), 1);
        }
        assert_eq!(waiters.load(Ordering::Acquire), 0);
    }
}
