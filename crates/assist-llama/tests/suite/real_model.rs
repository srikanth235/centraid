//! Engine integration tests against a real GGUF model (`CENTRAID_ASSIST_MODEL`).

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use centraid_assist::model::{
    BundlePaths, CancelFlag, GenerateRequest, LoraMode, Model, ModelError, ModelLoader,
};
use centraid_assist_llama::{Config, LlamaLoader};

fn model() -> Arc<dyn Model> {
    static MODEL: OnceLock<Arc<dyn Model>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let base_path = PathBuf::from(
                std::env::var_os("CENTRAID_ASSIST_MODEL")
                    .expect("set the model path for this ignored test"),
            );
            let paths = BundlePaths {
                base_path,
                mmproj_path: None,
                adapter_path: None,
                kv_cache_dir: None,
            };
            LlamaLoader::new(Config {
                logs: true,
                ..Config::default()
            })
            .load(&paths)
            .expect("model loads")
        })
        .clone()
}

#[test]
#[ignore = "needs a model file: set CENTRAID_ASSIST_MODEL"]
fn greedy_decode_is_repeatable_and_honors_grammar() {
    let model = model();
    let req = GenerateRequest {
        static_prefix: String::new(),
        dynamic_prompt: "<|im_start|>user\nSay yes<|im_end|>\n<|im_start|>assistant\n".to_owned(),
        gbnf_grammar: Some("root ::= \"yes\" | \"no\"".to_owned()),
        lora_mode: LoraMode::Off,
        kv_cartridge: None,
        vision: None,
        max_tokens: 8,
        stop: vec!["<|im_end|>".to_owned()],
        cancel: CancelFlag::new(),
    };
    let a = model.generate(&req, &mut |_| {}).expect("first");
    let b = model.generate(&req, &mut |_| {}).expect("second");
    assert_eq!(a.text, b.text);
    let (observed, ids) = model.generate_with_ids(&req).expect("native token output");
    assert_eq!(observed.text, a.text);
    assert!(!ids.is_empty());
    let alternate = model
        .alternate(&req)
        .expect("second branch")
        .expect("two legal answers");
    assert_ne!(alternate.text, a.text);
    assert!(a.text == "yes" || a.text == "no", "got {:?}", a.text);
}

#[test]
#[ignore = "needs a model file: set CENTRAID_ASSIST_MODEL"]
fn cancelled_flag_returns_cancelled() {
    let model = model();
    let cancel = CancelFlag::new();
    cancel.cancel();
    let req = GenerateRequest {
        static_prefix: String::new(),
        dynamic_prompt: "hello".to_owned(),
        gbnf_grammar: None,
        lora_mode: LoraMode::Off,
        kv_cartridge: None,
        vision: None,
        max_tokens: 8,
        stop: Vec::new(),
        cancel,
    };
    assert!(matches!(
        model.generate(&req, &mut |_| {}),
        Err(ModelError::Cancelled)
    ));
}
