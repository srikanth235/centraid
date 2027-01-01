//! THE ON-DEVICE CHAT ENGINE: llama.cpp behind `centraid-assist`'s traits.

pub mod adapter;
pub mod cache;
pub mod cartridge;
#[cfg(feature = "engine")]
pub mod engine;
#[cfg(any(feature = "engine", test))]
mod forced;
pub mod generate;
pub mod sampling;
pub mod wire;

pub use cache::{
    DECISION_PROB_THRESHOLD, DEFAULT_IMAGE_CACHE_CAPACITY, DecisionCheckpoint, EngineCounters,
    EngineStats, ImageCache, PrefixCache, PrefixSnapshot,
};

#[cfg(feature = "engine")]
use std::sync::{Arc, OnceLock};

#[cfg(feature = "engine")]
use centraid_assist::host::ModelHost;

#[cfg(feature = "engine")]
pub use engine::{LlamaLoader, LlamaModel};

/// Built for the iOS Simulator (`aarch64-apple-ios-sim` or `x86_64-apple-ios`).
pub const ON_SIMULATOR: bool = cfg!(all(
    target_os = "ios",
    any(target_abi = "sim", target_arch = "x86_64")
));

/// The working sequence and the pinned prefix; recurrent state is allocated for each.
pub const SEQUENCES: u32 = 2;

/// Default context window (8192 tokens).
pub const DEFAULT_CONTEXT: u32 = 8192;

/// Engine configuration for the target device.
#[derive(Debug, Clone)]
pub struct Config {
    pub context: u32,
    pub chunk: u32,
    pub gpu_layers: u32,
    pub threads: Option<i32>,
    pub logs: bool,
    pub top_p: f32,
    pub seed: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            context: DEFAULT_CONTEXT,
            chunk: if cfg!(target_vendor = "apple") && !ON_SIMULATOR {
                1024
            } else {
                512
            },
            gpu_layers: if cfg!(target_vendor = "apple") && !ON_SIMULATOR {
                999
            } else {
                0
            },
            threads: None,
            logs: false,
            top_p: 1.0,
            seed: 0,
        }
    }
}

impl Config {
    #[must_use]
    pub fn threads(&self) -> i32 {
        self.threads.unwrap_or_else(|| {
            let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
            i32::try_from(cores.min(4)).unwrap_or(4)
        })
    }

    #[must_use]
    pub fn batch_threads(&self) -> i32 {
        self.threads.unwrap_or_else(|| {
            let cores = std::thread::available_parallelism().map_or(6, std::num::NonZero::get);
            i32::try_from(cores.min(6)).unwrap_or(6)
        })
    }
}

#[cfg(all(feature = "engine", debug_assertions))]
struct DevScriptLoader {
    entries: Vec<(String, String)>,
}

#[cfg(all(feature = "engine", debug_assertions))]
struct DevScriptModel {
    entries: Vec<(String, String)>,
}

#[cfg(all(feature = "engine", debug_assertions))]
impl centraid_assist::model::Model for DevScriptModel {
    fn generate(
        &self,
        request: &centraid_assist::model::GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<centraid_assist::model::GenerateOutput, centraid_assist::model::ModelError> {
        let reply = self
            .entries
            .iter()
            .find(|(needle, _)| request.dynamic_prompt.contains(needle.as_str()))
            .map_or_else(|| "chat".to_owned(), |(_, reply)| reply.clone());
        on_token(&reply);
        Ok(centraid_assist::model::GenerateOutput {
            tokens_generated: u32::try_from(reply.split_whitespace().count().max(1)).unwrap_or(1),
            text: reply,
            decision_prob: Some(1.0),
            clarify_prob: None,
        })
    }

    fn has_vision(&self) -> bool {
        true
    }

    fn has_adapter(&self) -> bool {
        true
    }
}

#[cfg(all(feature = "engine", debug_assertions))]
impl centraid_assist::model::ModelLoader for DevScriptLoader {
    fn load(
        &self,
        _paths: &centraid_assist::model::BundlePaths,
    ) -> Result<centraid_assist::model::EngineHandle, centraid_assist::model::ModelError> {
        Ok(Arc::new(DevScriptModel {
            entries: self.entries.clone(),
        }))
    }
}

/// Simulator-only scripted chat model via `CENTRAID_DEV_CHAT_SCRIPT`.
/// Compiled only under `debug_assertions`; release builds always return `None`.
#[cfg(all(feature = "engine", debug_assertions))]
fn dev_chat_script() -> Option<Box<dyn centraid_assist::model::ModelLoader>> {
    let path = std::env::var_os("CENTRAID_DEV_CHAT_SCRIPT").or_else(android_dev_script)?;
    let text = std::fs::read_to_string(&path).ok()?;
    let map: std::collections::BTreeMap<String, String> = serde_json::from_str(&text).ok()?;
    Some(Box::new(DevScriptLoader {
        entries: map.into_iter().collect(),
    }))
}

#[cfg(all(feature = "engine", debug_assertions))]
fn android_dev_script() -> Option<std::ffi::OsString> {
    let path = "/data/local/tmp/centraid-dev-chat-script.json";
    (cfg!(target_os = "android") && std::path::Path::new(path).is_file()).then(|| path.into())
}

#[cfg(all(feature = "engine", not(debug_assertions)))]
fn dev_chat_script() -> Option<Box<dyn centraid_assist::model::ModelLoader>> {
    None
}

/// Process-wide [`ModelHost`] registered with [`LlamaLoader`] (or the debug script loader).
#[cfg(feature = "engine")]
#[must_use]
pub fn process_host() -> Arc<ModelHost> {
    static HOST: OnceLock<Arc<ModelHost>> = OnceLock::new();
    Arc::clone(HOST.get_or_init(|| {
        // The arm64 ggml is built for dotprod; without it the first kernel is a SIGILL.
        #[cfg(all(target_os = "android", target_arch = "aarch64"))]
        if !std::arch::is_aarch64_feature_detected!("dotprod") {
            return Arc::new(ModelHost::unsupported_phone());
        }
        let loader: Box<dyn centraid_assist::model::ModelLoader> =
            dev_chat_script().unwrap_or_else(|| Box::new(LlamaLoader::default()));
        Arc::new(ModelHost::new(loader))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "engine", not(debug_assertions)))]
    #[test]
    fn the_dev_script_is_not_in_a_release_build() {
        assert!(super::dev_chat_script().is_none());
    }

    #[test]
    fn the_default_context_keeps_its_cache_under_ninety_mebibytes() {
        const FULL_ATTENTION_LAYERS: u64 = 6;
        const KV_HEADS: u64 = 2;
        const HEAD_DIM: u64 = 256;
        const Q8_0_ELEMS: u64 = 32;
        const Q8_0_BYTES: u64 = 34;
        const LINEAR_LAYERS: u64 = 18;
        const RECURRENT: u64 = 16 * 128 * 128 * 4;
        const CONVOLUTION: u64 = 3 * 6144 * 4;
        const MIB: u64 = 1 << 20;

        let f16_kv_bytes = FULL_ATTENTION_LAYERS
            * 2
            * KV_HEADS
            * HEAD_DIM
            * 2
            * u64::from(Config::default().context);
        let q8_kv_bytes = f16_kv_bytes * Q8_0_BYTES / (2 * Q8_0_ELEMS);
        let recurrent_bytes = u64::from(SEQUENCES) * LINEAR_LAYERS * (RECURRENT + CONVOLUTION);
        assert!(q8_kv_bytes <= 51 * MIB, "Q8_0 KV {q8_kv_bytes} bytes");
        assert!(
            recurrent_bytes < 40 * MIB,
            "recurrent {recurrent_bytes} bytes"
        );
        assert!(
            (q8_kv_bytes + recurrent_bytes) / MIB < 90,
            "{} MiB",
            (q8_kv_bytes + recurrent_bytes) / MIB
        );
    }

    #[test]
    fn the_defaults_match_the_platform() {
        let config = Config::default();
        assert_eq!(config.context, DEFAULT_CONTEXT);
        assert!(config.chunk > 0 && config.chunk <= config.context);
        assert!((1..=4).contains(&config.threads()));
        assert!((1..=6).contains(&config.batch_threads()));
        assert_eq!(
            config.gpu_layers > 0,
            cfg!(target_vendor = "apple") && !ON_SIMULATOR
        );
    }
}
