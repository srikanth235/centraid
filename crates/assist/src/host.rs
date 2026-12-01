//! Model lifecycle host: unified bundle load/unload/reload, KV-Cartridge dir, and self-test hook.

use std::path::PathBuf;
use std::sync::Mutex;

use crate::model::{
    BundlePaths, CancelFlag, EngineHandle, GenerateRequest, LoraMode, ModelError, ModelLoader,
};

/// Result of a bundle self-test before atomic pointer activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfTestReport {
    pub text_ok: bool,
    pub vision_ok: bool,
}

/// Owns the active on-device [`EngineHandle`] and coordinates load, unload, reload, and self-test.
pub struct ModelHost {
    loader: Option<Box<dyn ModelLoader>>,
    state: Mutex<HostState>,
}

#[derive(Default)]
struct HostState {
    loaded: Option<EngineHandle>,
    active_paths: Option<BundlePaths>,
    kv_cache_dir: Option<PathBuf>,
}

impl Default for ModelHost {
    fn default() -> Self {
        Self::without_engine()
    }
}

impl ModelHost {
    /// Creates a host backed by a real or stub [`ModelLoader`].
    #[must_use]
    pub fn new(loader: Box<dyn ModelLoader>) -> Self {
        Self {
            loader: Some(loader),
            state: Mutex::new(HostState::default()),
        }
    }

    /// Creates a host for builds that link no inference engine.
    #[must_use]
    pub fn without_engine() -> Self {
        Self {
            loader: None,
            state: Mutex::new(HostState::default()),
        }
    }

    /// Whether this build links an inference engine.
    #[must_use]
    pub fn has_engine(&self) -> bool {
        self.loader.is_some()
    }

    /// Configures the disk directory for KV-Cartridge static-prefix snapshots.
    pub fn set_kv_cache_dir(&self, dir: PathBuf) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.kv_cache_dir = Some(dir);
    }

    /// Loads or replaces the active unified `(base, mmproj, adapter)` bundle.
    ///
    /// # Errors
    /// Returns [`ModelError::NoEngine`] when no loader is linked, or the loader's error.
    pub fn load(&self, mut paths: BundlePaths) -> Result<EngineHandle, ModelError> {
        let loader = self.loader.as_ref().ok_or(ModelError::NoEngine)?;
        if paths.kv_cache_dir.is_none() {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            paths.kv_cache_dir.clone_from(&guard.kv_cache_dir);
        }
        let handle = loader.load(&paths)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.loaded = Some(handle.clone());
        guard.active_paths = Some(paths);
        Ok(handle)
    }

    /// Reloads the currently active bundle (e.g. after an adapter update completes).
    ///
    /// # Errors
    /// Returns [`ModelError::NotLoaded`] when no bundle has been loaded yet.
    pub fn reload(&self) -> Result<EngineHandle, ModelError> {
        let paths = {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.active_paths.clone().ok_or(ModelError::NotLoaded)?
        };
        self.load(paths)
    }

    /// Releases loaded weights (e.g. on background OS memory warning).
    pub fn unload(&self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.loaded = None;
    }

    /// Returns the currently loaded engine handle, if any.
    #[must_use]
    pub fn engine(&self) -> Option<EngineHandle> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.loaded.clone()
    }

    /// Runs a bounded smoke check against a candidate bundle before atomic activation.
    ///
    /// # Errors
    /// Returns [`ModelError`] if the candidate bundle fails to load or generate.
    pub fn self_test(&self, paths: &BundlePaths) -> Result<SelfTestReport, ModelError> {
        let loader = self.loader.as_ref().ok_or(ModelError::NoEngine)?;
        let candidate = loader.load(paths)?;
        let req = GenerateRequest {
            static_prefix: String::new(),
            dynamic_prompt: "ping".to_owned(),
            gbnf_grammar: None,
            lora_mode: if candidate.has_adapter() {
                LoraMode::On
            } else {
                LoraMode::Off
            },
            kv_cartridge: None,
            vision: None,
            max_tokens: 4,
            stop: Vec::new(),
            cancel: CancelFlag::new(),
        };
        let out = candidate.generate(&req, &mut |_| {})?;
        Ok(SelfTestReport {
            text_ok: !out.text.is_empty(),
            vision_ok: paths.mmproj_path.is_none() || candidate.has_vision(),
        })
    }
}
