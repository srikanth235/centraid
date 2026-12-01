//! llama.cpp backend implementing Wave 0's [`Model`] and [`ModelLoader`] traits.
//!
//! Supports:
//! - Unified `(base, mmproj, adapter)` bundle loading via [`BundlePaths`].
//! - Dynamic per-pass [`LoraMode::On`] (`lora_scale = 1.0`) vs [`LoraMode::Off`]
//!   (`lora_scale = 0.0`) without reloading base weights.
//! - Disk-backed static-prefix KV-Cartridge snapshot/restore via [`CartridgeStore`].
//! - GBNF grammar + greedy/conditional-`beam=2` decision probability sampling.
//! - Cooperative cancellation across `mtmd` vision encoding, prefill chunks, and token decode.

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, Mutex, Once, OnceLock, PoisonError, Weak};

use centraid_assist::model::{
    BundlePaths, EngineHandle, GenerateOutput, GenerateRequest, KvCartridgeKey, LoraMode, Model,
    ModelError, ModelLoader, VisionInput,
};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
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
use llama_cpp_2::{LogOptions, send_logs_to_tracing};

use crate::Config;
use crate::adapter;
use crate::cartridge::CartridgeStore;
use crate::generate::{Backend, MEDIA_MARKER, run_observed};
use crate::sampling;
use crate::token_embeddings::TokenEmbeddings;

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
                let mut weights = model.weights.lock().unwrap_or_else(PoisonError::into_inner);
                *model.vision.lock().unwrap_or_else(PoisonError::into_inner) = None;
                *model.adapter.lock().unwrap_or_else(PoisonError::into_inner) = None;
                *weights = None;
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
        let weights =
            Weights::load_from_file(backend, &paths.base_path, &params).map_err(|error| {
                ModelError::Engine(format!("llama.cpp could not read base: {error}"))
            })?;

        let vision = match &paths.mmproj_path {
            Some(mmproj) => Some(open_vision(weights_ref(&weights), mmproj, &self.config)?),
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
                Some(attach(&weights, file)?)
            }
            None => None,
        };
        let cartridge = paths.kv_cache_dir.clone().map(CartridgeStore::new);

        let model = Arc::new(LlamaModel {
            backend,
            vision: Mutex::new(vision),
            adapter: Mutex::new(adapter),
            weights: Mutex::new(Some(weights)),
            cartridge,
            base_digest: address(&paths.base_path).map(str::to_owned),
            adapter_digest: paths
                .adapter_path
                .as_deref()
                .and_then(address)
                .map(str::to_owned),
            embeddings: TokenEmbeddings::open(&paths.base_path).ok(),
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

const fn weights_ref(w: &Weights) -> &Weights {
    w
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

fn attach(weights: &Weights, file: &Path) -> Result<Attached, ModelError> {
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

// SAFETY: `LlamaLoraAdapter` is owned by `Weights` and only accessed while `LlamaModel::weights` is locked.
unsafe impl Send for Attached {}

/// A loaded on-device llama.cpp model with optional vision projector, LoRA adapter, and KV-Cartridge store.
pub struct LlamaModel {
    backend: &'static LlamaBackend,
    // Declared before `weights` so projector and adapter drop before base weights.
    vision: Mutex<Option<MtmdContext>>,
    adapter: Mutex<Option<Attached>>,
    weights: Mutex<Option<Weights>>,
    cartridge: Option<CartridgeStore>,
    base_digest: Option<String>,
    adapter_digest: Option<String>,
    embeddings: Option<TokenEmbeddings>,
    config: Config,
}

impl LlamaModel {
    #[must_use]
    pub fn parameters(&self) -> u64 {
        self.weights
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, Weights::n_params)
    }
}

impl std::fmt::Debug for LlamaModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlamaModel")
            .field("parameters", &self.parameters())
            .field("config", &self.config)
            .finish()
    }
}

impl Model for LlamaModel {
    fn has_vision(&self) -> bool {
        self.vision
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    fn has_adapter(&self) -> bool {
        self.adapter
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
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
        let (output, branched) = self.generate_branch(request, &mut |_| {}, true, &mut |_| {})?;
        Ok(branched.then_some(output))
    }

    fn cartridge_key(&self, prefix: &str, mode: LoraMode) -> Option<KvCartridgeKey> {
        self.cartridge.as_ref()?;
        let adapter_sha256 = if mode == LoraMode::On && self.has_adapter() {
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
        let held = self.weights.lock().unwrap_or_else(PoisonError::into_inner);
        Some(
            held.as_ref()?
                .vocab()
                .tokenize(text.as_bytes(), false, true)
                .len(),
        )
    }

    fn token_embedding(&self, word: &str) -> Option<Vec<f32>> {
        let held = self.weights.lock().unwrap_or_else(PoisonError::into_inner);
        let ids = held
            .as_ref()?
            .vocab()
            .tokenize(word.as_bytes(), false, false);
        self.embeddings
            .as_ref()?
            .mean(ids.into_iter().map(|token| token.0))
    }
}

impl LlamaModel {
    fn generate_branch(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
        alternate: bool,
        observer: &mut dyn FnMut(LlamaToken),
    ) -> Result<(GenerateOutput, bool), ModelError> {
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let held = self.weights.lock().unwrap_or_else(PoisonError::into_inner);
        let weights = held
            .as_ref()
            .ok_or_else(|| ModelError::Engine("model was freed at process exit".to_owned()))?;
        let vision = self.vision.lock().unwrap_or_else(PoisonError::into_inner);
        let mut attached = self.adapter.lock().unwrap_or_else(PoisonError::into_inner);
        let adapter_handle = attached.as_mut().map(|a| &mut a.handle);
        let mut session = Session::open(self, weights, vision.as_ref(), adapter_handle, request)?;
        session.alternate = alternate;
        let output = run_observed(&mut session, request, on_token, observer)?;
        Ok((output, session.branched))
    }
}

fn failed(what: &str, error: impl std::fmt::Display) -> ModelError {
    ModelError::Engine(format!("{what}: {error}"))
}

struct Session<'m> {
    weights: &'m Weights,
    vision: Option<&'m MtmdContext>,
    cartridge: Option<CartridgeStore>,
    alternate: bool,
    branched: bool,
    prepared_image: Option<MtmdInputChunks>,
    context: LlamaContext<'m>,
    batch: LlamaBatch<'m>,
    grammar: Option<LlamaSampler>,
    chunk: usize,
    context_size: u32,
    position: i32,
    step: u32,
}

impl<'m> Session<'m> {
    fn open(
        model: &'m LlamaModel,
        weights: &'m Weights,
        vision: Option<&'m MtmdContext>,
        adapter: Option<&mut LlamaLoraAdapter>,
        request: &GenerateRequest,
    ) -> Result<Self, ModelError> {
        if request.vision.is_some() && vision.is_none() {
            return Err(ModelError::VisionAbsent);
        }
        let config = &model.config;
        let context = weights
            .new_context(
                model.backend,
                LlamaContextParams::default()
                    .with_n_ctx(NonZeroU32::new(config.context))
                    .with_n_batch(config.chunk)
                    .with_n_ubatch(config.chunk)
                    .with_n_threads(config.threads())
                    .with_n_threads_batch(config.threads())
                    .with_offload_kqv(config.gpu_layers > 0)
                    .with_op_offload(config.gpu_layers > 0),
            )
            .map_err(|error| failed("context would not open", error))?;

        // Dynamic per-pass LoRA switching without reloading base weights: 1.0 when On, 0.0 when Off.
        if let Some(adapter) = adapter {
            let scale = match request.lora_mode {
                LoraMode::On => 1.0,
                LoraMode::Off => 0.0,
            };
            if scale > 0.0 {
                context
                    .lora_adapter_set(adapter, scale)
                    .map_err(|error| failed("adapter would not activate", error))?;
            }
        }

        let grammar = request
            .gbnf_grammar
            .as_deref()
            .map(|grammar| LlamaSampler::grammar(weights, grammar, "root"))
            .transpose()
            .map_err(|error| failed("grammar was refused", error))?;

        let chunk = config.chunk as usize;
        Ok(Self {
            weights,
            vision,
            cartridge: model.cartridge.as_ref().map(|s| {
                CartridgeStore::new(
                    s.dir()
                        .join(if grammar.is_some() { "router" } else { "chat" }),
                )
            }),
            alternate: false,
            branched: false,
            prepared_image: None,
            context_size: context.n_ctx(),
            context,
            batch: LlamaBatch::new(chunk.max(1), 1),
            grammar,
            chunk,
            position: 0,
            step: 0,
        })
    }
}

impl Backend for Session<'_> {
    type Token = LlamaToken;

    fn tokenize(&self, text: &str) -> Result<Vec<LlamaToken>, ModelError> {
        Ok(self.weights.vocab().tokenize(text.as_bytes(), false, true))
    }

    fn context_size(&self) -> u32 {
        self.context_size
    }

    fn chunk(&self) -> usize {
        self.chunk
    }

    fn restore_prefix(
        &mut self,
        key: &KvCartridgeKey,
        prefix_tokens: &[LlamaToken],
    ) -> Result<bool, ModelError> {
        let Some(store) = &self.cartridge else {
            return Ok(false);
        };
        let Some(path) = store.lookup(key) else {
            return Ok(false);
        };
        match self.context.state_load_file(&path, prefix_tokens.len()) {
            Ok(loaded) if loaded == prefix_tokens => {
                self.position = i32::try_from(prefix_tokens.len()).unwrap_or(i32::MAX);
                Ok(true)
            }
            _ => {
                store.invalidate(key);
                Ok(false)
            }
        }
    }

    fn save_prefix(
        &mut self,
        key: &KvCartridgeKey,
        prefix_tokens: &[LlamaToken],
    ) -> Result<(), ModelError> {
        let Some(store) = &self.cartridge else {
            return Ok(());
        };
        let Ok(path) = store.prepare_write(key) else {
            return Ok(());
        };
        if self.context.state_save_file(&path, prefix_tokens).is_ok() {
            let count = u32::try_from(prefix_tokens.len()).unwrap_or(u32::MAX);
            let _ = store.record_saved(key, count);
        }
        Ok(())
    }

    fn image_tokens(&mut self, vision: &VisionInput) -> Result<u32, ModelError> {
        let ctx = self.vision.ok_or(ModelError::VisionAbsent)?;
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
        self.prepared_image = Some(chunks);
        Ok(tokens)
    }

    fn prefill_image(&mut self, _vision: &VisionInput) -> Result<(), ModelError> {
        let ctx = self.vision.ok_or(ModelError::VisionAbsent)?;
        let chunks = self
            .prepared_image
            .take()
            .ok_or_else(|| ModelError::Engine("image was not prepared".to_owned()))?;
        let batch = i32::try_from(self.chunk).unwrap_or(i32::MAX);
        self.position = chunks
            .eval_chunks(ctx, &self.context, self.position, 0, batch, false)
            .map_err(|error| failed("image would not encode", error))?;
        Ok(())
    }

    fn prefill(&mut self, tokens: &[LlamaToken], last: bool) -> Result<(), ModelError> {
        self.batch.clear();
        for (index, token) in tokens.iter().enumerate() {
            let wants_logits = last && index + 1 == tokens.len();
            self.batch
                .add(*token, self.position, &[0], wants_logits)
                .map_err(|error| failed("prompt would not batch", error))?;
            self.position += 1;
        }
        self.context
            .decode(&mut self.batch)
            .map_err(|error| failed("prompt would not decode", error))
    }

    fn sample(&mut self) -> Result<(LlamaToken, Option<f32>), ModelError> {
        let logits = self.context.get_logits();
        let (best, score) = best_of(logits);
        let compute_prob = self.step == 0;
        self.step = self.step.saturating_add(1);

        let Some(grammar) = self.grammar.as_mut() else {
            let prob = compute_prob.then(|| token_prob(logits, score));
            return Ok((best, prob));
        };

        let mut one = LlamaTokenDataArray::new(vec![LlamaTokenData::new(best, score, 0.0)], false);
        grammar.apply(&mut one);
        let allowed = |logit: f32| !(logit.is_infinite() && logit < 0.0);
        let (token, prob) =
            if !compute_prob && one.data.first().is_some_and(|data| allowed(data.logit())) {
                let prob = compute_prob.then(|| token_prob(logits, score));
                (best, prob)
            } else {
                let mut all = self.context.token_data_array();
                grammar.apply(&mut all);
                let candidates: Vec<(usize, f32)> = all
                    .data
                    .iter()
                    .filter(|data| allowed(data.logit()))
                    .map(|data| (usize::try_from(data.id().0).unwrap_or(0), data.logit()))
                    .collect();
                let top = sampling::top_k_probs(&candidates, 2);
                let rank = usize::from(self.alternate && compute_prob && top.len() > 1);
                self.branched |= rank > 0;
                let chosen = top
                    .get(rank)
                    .ok_or_else(|| ModelError::Engine("grammar allows no token here".to_owned()))?;
                (
                    LlamaToken::new(i32::try_from(chosen.id).unwrap_or(i32::MAX)),
                    compute_prob.then_some(chosen.prob),
                )
            };
        if !self.weights.vocab().is_eog(token) {
            grammar.accept(token);
        }
        Ok((token, prob))
    }

    fn advance(&mut self, token: LlamaToken) -> Result<(), ModelError> {
        self.batch.clear();
        self.batch
            .add(token, self.position, &[0], true)
            .map_err(|error| failed("token would not batch", error))?;
        self.position += 1;
        self.context
            .decode(&mut self.batch)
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

fn token_prob(logits: &[f32], best_logit: f32) -> f32 {
    let mut denom = 0.0f64;
    for &logit in logits {
        if logit.is_finite() {
            denom += f64::from(logit - best_logit).exp();
        }
    }
    if denom > 0.0 && denom.is_finite() {
        (1.0 / denom) as f32
    } else {
        1.0
    }
}
