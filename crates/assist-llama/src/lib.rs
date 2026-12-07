//! THE ON-DEVICE CHAT ENGINE: llama.cpp behind `centraid-assist`'s traits.

pub mod adapter;
pub mod cache;
pub mod cartridge;
#[cfg(feature = "engine")]
pub mod engine;
pub mod generate;
pub mod sampling;
#[cfg(any(feature = "engine", test))]
mod token_embeddings;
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
            chunk: 128,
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
    fn the_default_context_costs_a_hundred_and_twenty_mebibytes_of_cache() {
        const FULL_ATTENTION_LAYERS: u64 = 6;
        const KV_HEADS: u64 = 2;
        const HEAD_DIM: u64 = 256;
        const F16: u64 = 2;
        const LINEAR_LAYERS: u64 = 18;
        const RECURRENT: u64 = 16 * 128 * 128 * 4;
        const CONVOLUTION: u64 = 3 * 6144 * 4;
        const MIB: u64 = 1 << 20;

        let per_token = FULL_ATTENTION_LAYERS * 2 * KV_HEADS * HEAD_DIM * F16;
        assert_eq!(per_token, 12 * 1024, "12 KiB a token");
        let grown = per_token * u64::from(Config::default().context);
        let fixed = LINEAR_LAYERS * (RECURRENT + CONVOLUTION);
        assert_eq!(grown, 96 * MIB, "at 8192 tokens");
        assert!(fixed < 20 * MIB, "{fixed} bytes");
        assert!((grown + fixed) / MIB < 120, "{} MiB", (grown + fixed) / MIB);
    }

    #[test]
    fn the_defaults_match_the_platform() {
        let config = Config::default();
        assert_eq!(config.context, DEFAULT_CONTEXT);
        assert!(config.chunk > 0 && config.chunk <= config.context);
        assert!((1..=4).contains(&config.threads()));
        assert_eq!(
            config.gpu_layers > 0,
            cfg!(target_vendor = "apple") && !ON_SIMULATOR
        );
    }
}
