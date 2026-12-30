//! Engine integration tests against a real GGUF model (`CENTRAID_ASSIST_MODEL`).

use std::path::PathBuf;
use std::sync::Arc;

use centraid_assist::model::{
    BundlePaths, CancelFlag, GenerateRequest, LoraMode, Model, ModelError, ModelLoader,
};
use centraid_assist_llama::{Config, LlamaLoader};

// Not held for the whole run: freeing a model at exit segfaults once a CPU-only one has been loaded
// in the same process.
fn model() -> Arc<dyn Model> {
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
}

#[test]
#[ignore = "needs a model file: set CENTRAID_ASSIST_MODEL"]
fn greedy_decode_is_repeatable_and_honors_grammar() {
    let model = model();
    let req = GenerateRequest {
        static_prefix: String::new(),
        dynamic_prompt: "<|im_start|>user\nSay yes<|im_end|>\n<|im_start|>assistant\n".to_owned(),
        prompt_head: 0,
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
        prompt_head: 0,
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
        prompt_head: 0,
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
            prompt_head: 0,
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

fn engine(config: &Config) -> Arc<dyn Model> {
    let base_path = PathBuf::from(
        std::env::var_os("CENTRAID_ASSIST_MODEL")
            .expect("set the model path for this ignored test"),
    );
    let paths = BundlePaths {
        base_path,
        mmproj_path: None,
        adapter_path: std::env::var_os("CENTRAID_ASSIST_ADAPTER").map(PathBuf::from),
        kv_cache_dir: None,
    };
    LlamaLoader::for_evaluation(config.clone())
        .load(&paths)
        .expect("model loads")
}

fn routed(model: &dyn Model, today: &str, question: &str) -> GenerateRequest {
    let (dynamic_prompt, prompt_head) = centraid_assist::prompt::render_dynamic_prompt_with_head(
        &centraid_assist::prompt::PromptContext {
            today_line: today,
            user_text: question,
            ..Default::default()
        },
    );
    GenerateRequest {
        static_prefix: centraid_assist::prompt::render_static_prefix().to_owned(),
        dynamic_prompt,
        prompt_head,
        gbnf_grammar: Some(
            r#"root ::= ("find" | "add" | "chat") "(" ("task" | "event" | "note") ")""#.to_owned(),
        ),
        lora_mode: if model.has_adapter() {
            LoraMode::On
        } else {
            LoraMode::Off
        },
        kv_cartridge: None,
        vision: None,
        max_tokens: 144,
        stop: vec!["<|im_end|>".to_owned()],
        cancel: CancelFlag::new(),
    }
}

fn chatted(question: &str) -> GenerateRequest {
    GenerateRequest {
        static_prefix: centraid_assist::prompt::OPEN_CHAT_PREFIX.to_owned(),
        dynamic_prompt: format!(
            "<|im_start|>user\n{question}{}",
            centraid_assist::state::ASSISTANT_START
        ),
        prompt_head: 0,
        gbnf_grammar: None,
        lora_mode: LoraMode::Off,
        kv_cartridge: None,
        vision: None,
        max_tokens: 24,
        stop: vec!["<|im_end|>".to_owned()],
        cancel: CancelFlag::new(),
    }
}

fn same_as_a_fresh_engine(
    config: &Config,
    held: &dyn Model,
    request: &GenerateRequest,
    branch: bool,
) {
    let fresh = engine(config);
    let mut whole = request.clone();
    whole.prompt_head = 0;
    let mut got = vec![held.generate(request, &mut |_| {}).expect("held")];
    let mut want = vec![fresh.generate(&whole, &mut |_| {}).expect("fresh")];
    if branch {
        got.extend(held.alternate(request).expect("held branch"));
        want.extend(fresh.alternate(&whole).expect("fresh branch"));
    }
    assert_eq!(got.len(), want.len());
    for (got, want) in got.iter().zip(&want) {
        assert_eq!(got.text, want.text, "{}", request.dynamic_prompt.len());
        assert_eq!(got.tokens_generated, want.tokens_generated);
    }
}

#[test]
#[ignore = "needs a model file: set CENTRAID_ASSIST_MODEL"]
fn a_pinned_head_answers_as_a_fresh_engine_does() {
    for gpu_layers in [0, Config::default().gpu_layers] {
        answers_as_a_fresh_engine_does(&Config {
            gpu_layers,
            ..Config::default()
        });
    }
}

fn answers_as_a_fresh_engine_does(config: &Config) {
    const DAY: &str = "2026-12-21 (Monday)";
    let held = engine(config);
    let model = held.as_ref();
    let tokens = |text: &str| model.token_count(text).expect("counts");
    let long_to = |question: usize| "note ".repeat(question);
    let near = {
        let room = usize::try_from(centraid_assist_llama::DEFAULT_CONTEXT).unwrap()
            - tokens(centraid_assist::prompt::render_static_prefix())
            - 8;
        let base = tokens(&routed(model, DAY, "").dynamic_prompt);
        long_to(room - base - 1)
    };

    let router = |question: &str| routed(model, DAY, question);
    same_as_a_fresh_engine(config, model, &router("what are my tasks"), false);
    same_as_a_fresh_engine(config, model, &router("show events tomorrow"), false);
    same_as_a_fresh_engine(config, model, &chatted("Say hello"), false);
    same_as_a_fresh_engine(config, model, &router("add milk to my list"), true);
    same_as_a_fresh_engine(config, model, &router("my latest note"), false);
    same_as_a_fresh_engine(config, model, &chatted(&long_to(2000)), false);
    same_as_a_fresh_engine(config, model, &router("what are my tasks"), false);
    same_as_a_fresh_engine(config, model, &router(&near), false);
    same_as_a_fresh_engine(config, model, &router("show events today"), false);
    model.warm_prefix(
        centraid_assist::prompt::OPEN_CHAT_PREFIX,
        LoraMode::Off,
        &CancelFlag::new(),
    );
    let warm = router("");
    model.warm_prefix(&warm.static_prefix, warm.lora_mode, &CancelFlag::new());
    same_as_a_fresh_engine(config, model, &router("my latest note"), false);
    same_as_a_fresh_engine(
        config,
        model,
        &routed(model, "2026-12-22 (Tuesday)", "my latest note"),
        true,
    );
}
