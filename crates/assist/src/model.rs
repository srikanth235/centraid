//! On-device LLM engine contract (`Model`, `ModelLoader`, `LoraMode`, `KvCartridgeKey`).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use thiserror::Error;

/// Cooperative cancellation flag polled across `mtmd` vision encoding, prefill, and decode.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Whether the loaded LoRA adapter is active (`lora_scale = 1.0`) or bypassed (`lora_scale = 0.0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoraMode {
    /// Structured IR routing & tool planning (`lora_scale = 1.0`).
    On,
    /// Open or grounded natural-language chat (`lora_scale = 0.0`).
    Off,
}

/// Content-addressed key for a disk-backed KV-Cartridge static-prefix snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KvCartridgeKey {
    pub base_sha256: String,
    pub adapter_sha256: Option<String>,
    pub protocol_hash: String,
    pub prefix_hash: String,
}

/// Image payload supplied to the multimodal vision projector (`mtmd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisionInput {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// One bounded generation request to the on-device model.
#[derive(Debug, Clone)]
pub struct GenerateRequest {
    pub static_prefix: String,
    pub dynamic_prompt: String,
    /// Leading bytes of `dynamic_prompt` that later turns repeat; 0 for none.
    pub prompt_head: usize,
    pub gbnf_grammar: Option<String>,
    pub lora_mode: LoraMode,
    pub kv_cartridge: Option<KvCartridgeKey>,
    pub vision: Option<VisionInput>,
    pub max_tokens: u32,
    pub stop: Vec<String>,
    pub cancel: CancelFlag,
}

/// Output of one model generation.
#[derive(Debug, Clone, PartialEq)]
pub struct GenerateOutput {
    pub text: String,
    /// Decision-token probability used for conditional `beam=2` fallback (`prob < 0.85`).
    pub decision_prob: Option<f32>,
    pub clarify_prob: Option<f32>,
    pub tokens_generated: u32,
}

/// Unified bundle paths handed to [`ModelLoader::load`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundlePaths {
    pub base_path: PathBuf,
    pub mmproj_path: Option<PathBuf>,
    pub adapter_path: Option<PathBuf>,
    pub kv_cache_dir: Option<PathBuf>,
}

/// Errors produced by an on-device model engine.
#[derive(Debug, Error)]
pub enum ModelError {
    #[error("no model engine is linked into this build")]
    NoEngine,
    #[error("model is not loaded")]
    NotLoaded,
    #[error("generation was cancelled")]
    Cancelled,
    #[error("prompt exceeds context window")]
    TooLong,
    #[error("vision projector is not loaded")]
    VisionAbsent,
    #[error("engine failed: {0}")]
    Engine(String),
}

/// A loaded on-device model engine (implemented by `centraid-assist-llama` or a test stub).
pub trait Model: Send + Sync {
    /// Generates a completion, optionally streaming raw tokens to `on_token`.
    ///
    /// # Errors
    /// Returns [`ModelError`] on cancellation, context overflow, missing vision, or engine failure.
    fn generate(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError>;

    /// Decodes a distinct second choice at the decision token, if the grammar allows one.
    ///
    /// # Errors
    /// Returns a generation error under the same conditions as [Self::generate].
    fn alternate(&self, _request: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        Ok(None)
    }

    fn warm_prefix(&self, _static_prefix: &str, _lora_mode: LoraMode, _cancel: &CancelFlag) {}

    /// Names the cached prefix for the actual loaded weights and adapter scale.
    fn cartridge_key(&self, _prefix: &str, _mode: LoraMode) -> Option<KvCartridgeKey> {
        None
    }

    /// Context length negotiated with the loaded backend.
    fn context_capacity(&self) -> Option<usize> {
        None
    }

    /// Counts the same tokens that prefill consumes, including control tokens.
    fn token_count(&self, _text: &str) -> Option<usize> {
        None
    }

    /// Captures native token IDs for export parity, including a sampled end token.
    ///
    /// # Errors
    /// Returns an error when this backend cannot expose its token stream.
    fn generate_with_ids(
        &self,
        _request: &GenerateRequest,
    ) -> Result<(GenerateOutput, Vec<i32>), ModelError> {
        Err(ModelError::Engine(
            "this engine does not expose generated token IDs".into(),
        ))
    }

    /// Whether the multimodal vision projector (`mmproj`) is currently attached.
    fn has_vision(&self) -> bool;

    /// Whether a LoRA adapter is currently attached.
    fn has_adapter(&self) -> bool;
}

/// Shared handle to a loaded [`Model`].
pub type EngineHandle = Arc<dyn Model>;

/// Factory that loads a unified `(base, mmproj, adapter)` bundle into memory.
pub trait ModelLoader: Send + Sync {
    /// Loads the bundle at `paths`.
    ///
    /// # Errors
    /// Returns [`ModelError`] if the weights or projector cannot be opened or initialized.
    fn load(&self, paths: &BundlePaths) -> Result<EngineHandle, ModelError>;

    /// Whether this engine can run the vision projector on the machine it is built for.
    fn runs_vision(&self) -> bool {
        true
    }
}
