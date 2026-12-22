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
fn alternate_restores_a_checkpoint_with_a_large_pinned_prefix() {
    let model = model();
    let req = GenerateRequest {
        static_prefix: format!("<|im_start|>system\n{}<|im_end|>\n", "word ".repeat(2500)),
        dynamic_prompt: format!(
            "<|im_start|>user\nChoose any digit.{}",
            centraid_assist::state::ASSISTANT_START
        ),
        gbnf_grammar: Some("root ::= [0-9]".to_owned()),
        lora_mode: LoraMode::Off,
        kv_cartridge: None,
        vision: None,
        max_tokens: 8,
        stop: vec!["<|im_end|>".to_owned()],
        cancel: CancelFlag::new(),
    };
    let first = model.generate(&req, &mut |_| {}).expect("first candidate");
    assert!(first.decision_prob.is_some_and(|p| p < 0.85));
    let second = model
        .alternate(&req)
        .expect("checkpoint restores")
        .expect("another digit");
    assert_ne!(first.text, second.text);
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

#[test]
#[ignore = "needs a model file: set CENTRAID_ASSIST_MODEL"]
fn warm_prefix_with_adapter_and_cache_does_not_deadlock_concurrent_turns() {
    let base_path = PathBuf::from(
        std::env::var_os("CENTRAID_ASSIST_MODEL")
            .expect("set the model path for this ignored test"),
    );
    let adapter_path = std::env::var_os("CENTRAID_ASSIST_ADAPTER").map(PathBuf::from);
    let cache_dir = std::env::temp_dir().join(format!("centraid-warm-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache_dir);
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    let paths = BundlePaths {
        base_path,
        mmproj_path: None,
        adapter_path,
        kv_cache_dir: Some(cache_dir.clone()),
    };
    let model = LlamaLoader::for_evaluation(Config {
        threads: Some(2),
        logs: true,
        ..Config::default()
    })
    .load(&paths)
    .expect("model loads with adapter and cache dir");

    let prefix = "<|im_start|>system\nRespond concisely.<|im_end|>\n";
    let mode = if model.has_adapter() {
        LoraMode::On
    } else {
        LoraMode::Off
    };

    std::thread::scope(|scope| {
        let warm_model = Arc::clone(&model);
        scope.spawn(move || {
            warm_model.warm_prefix(prefix, mode, &CancelFlag::new());
        });
        let req = GenerateRequest {
            static_prefix: prefix.to_owned(),
            dynamic_prompt: format!(
                "<|im_start|>user\nSay hi{}",
                centraid_assist::state::ASSISTANT_START
            ),
            gbnf_grammar: Some("root ::= \"hi\"".to_owned()),
            lora_mode: mode,
            kv_cartridge: model.cartridge_key(prefix, mode),
            vision: None,
            max_tokens: 4,
            stop: vec!["<|im_end|>".to_owned()],
            cancel: CancelFlag::new(),
        };
        assert!(model.token_count(&req.dynamic_prompt).is_some());
        let out = model
            .generate(&req, &mut |_| {})
            .expect("generate succeeds");
        assert_eq!(out.text, "hi");
    });

    let _ = std::fs::remove_dir_all(&cache_dir);
}
