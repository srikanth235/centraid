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
    lifecycle: Mutex<()>,
}

#[derive(Default)]
struct HostState {
    loaded: Option<EngineHandle>,
    verified: bool,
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
            lifecycle: Mutex::new(()),
        }
    }

    /// Creates a host for builds that link no inference engine.
    #[must_use]
    pub fn without_engine() -> Self {
        Self {
            loader: None,
            state: Mutex::new(HostState::default()),
            lifecycle: Mutex::new(()),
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
    pub fn load(&self, paths: BundlePaths) -> Result<EngineHandle, ModelError> {
        let _operation = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.install(paths, false, false)
    }

    /// Installs the exact engine that passed the bundle health check. A failed
    /// candidate leaves the previous engine available to in-flight and future turns.
    ///
    /// # Errors
    /// Returns a loading or inference error if the candidate fails verification.
    pub fn load_verified(&self, paths: BundlePaths) -> Result<EngineHandle, ModelError> {
        let _operation = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.install(paths, true, false)
    }

    fn install(
        &self,
        mut paths: BundlePaths,
        verify: bool,
        force: bool,
    ) -> Result<EngineHandle, ModelError> {
        let loader = self.loader.as_ref().ok_or(ModelError::NoEngine)?;
        if !loader.runs_vision() {
            paths.mmproj_path = None;
        }
        let reusable = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if paths.kv_cache_dir.is_none() {
                paths.kv_cache_dir.clone_from(&state.kv_cache_dir);
            }
            let existing = (!force && state.active_paths.as_ref() == Some(&paths))
                .then(|| state.loaded.clone())
                .flatten();
            if let Some(ref handle) = existing
                && (!verify || state.verified)
            {
                return Ok(handle.clone());
            }
            existing
        };
        let candidate = match reusable {
            Some(handle) => handle,
            None => loader.load(&paths)?,
        };
        if verify {
            let report = Self::check_candidate(&candidate, &paths)?;
            if !report.text_ok || !report.vision_ok {
                return Err(ModelError::Engine(format!(
                    "bundle health check failed (text={}, vision={})",
                    report.text_ok, report.vision_ok
                )));
            }
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.loaded = Some(candidate.clone());
        state.active_paths = Some(paths);
        state.verified = verify;
        Ok(candidate)
    }

    /// Reloads the currently active bundle (e.g. after an adapter update completes).
    ///
    /// # Errors
    /// Returns [`ModelError::NotLoaded`] when no bundle has been loaded yet.
    pub fn reload(&self) -> Result<EngineHandle, ModelError> {
        let _operation = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (paths, verified) = {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                guard.active_paths.clone().ok_or(ModelError::NotLoaded)?,
                guard.verified,
            )
        };
        self.install(paths, verified, true)
    }

    /// Releases loaded weights (e.g. on background OS memory warning).
    pub fn unload(&self) {
        let _operation = self
            .lifecycle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
        let mut paths = paths.clone();
        if !loader.runs_vision() {
            paths.mmproj_path = None;
        }
        let candidate = loader.load(&paths)?;
        Self::check_candidate(&candidate, &paths)
    }

    fn check_candidate(
        candidate: &EngineHandle,
        paths: &BundlePaths,
    ) -> Result<SelfTestReport, ModelError> {
        let mut req = GenerateRequest {
            static_prefix: String::new(),
            dynamic_prompt: format!(
                "<|im_start|>user\nList tasks.{}",
                crate::state::ASSISTANT_START
            ),
            gbnf_grammar: Some(r#"root ::= "find(task)" "#.trim_end().to_owned()),
            lora_mode: if candidate.has_adapter() {
                LoraMode::On
            } else {
                LoraMode::Off
            },
            kv_cartridge: None,
            vision: None,
            max_tokens: 16,
            stop: vec!["<|im_end|>".into()],
            cancel: CancelFlag::new(),
        };
        let tool = candidate.generate(&req, &mut |_| {})?;
        let text_ok = tool.text.trim() == "find(task)";
        let mut vision_ok = paths.mmproj_path.is_none();
        if paths.mmproj_path.is_some() && candidate.has_vision() {
            req.gbnf_grammar = Some(r#"root ::= "red" | "blue""#.to_owned());
            req.dynamic_prompt = format!(
                "<|im_start|>user\n<__media__>What color fills this image? Answer red or blue.{}",
                crate::state::ASSISTANT_START
            );
            req.lora_mode = LoraMode::Off;
            vision_ok = true;
            for (expected, png) in [
                (
                    "red",
                    &include_bytes!("../../../assets/assist/bundle-health/red.png")[..],
                ),
                (
                    "blue",
                    &include_bytes!("../../../assets/assist/bundle-health/blue.png")[..],
                ),
            ] {
                req.vision = Some(crate::model::VisionInput {
                    bytes: png.to_vec(),
                    mime: "image/png".into(),
                });
                let answer = candidate.generate(&req, &mut |_| {})?;
                if answer.text.trim() != expected {
                    return Err(ModelError::Engine(format!(
                        "image check expected {expected}, received {:?}",
                        answer.text
                    )));
                }
            }
        }
        Ok(SelfTestReport { text_ok, vision_ok })
    }
}
