//! `assist-step` — one GGUF loaded once, serving v0 JSON lines over stdin/stdout.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use centraid_assist::model::{BundlePaths, Model, ModelLoader};
use centraid_assist_llama::wire::{self, Request};
use centraid_assist_llama::{Config, DEFAULT_CONTEXT, LlamaLoader};

fn serve(model: &dyn Model, request: &Request, alternates: bool) -> String {
    let req = match request.to_generate_request() {
        Ok(r) => r,
        Err(e) => return wire::error_line(&e),
    };
    let prompt_tokens = model.token_count(&req.dynamic_prompt);
    if request.count_only {
        return serde_json::json!({"prompt_tokens":prompt_tokens}).to_string();
    }
    let mut ttft_ms = None;
    let start = Instant::now();
    let outcome = if request.return_ids {
        model.generate_with_ids(&req).map(|(o, ids)| (o, Some(ids)))
    } else {
        model
            .generate(&req, &mut |_| {
                if ttft_ms.is_none() {
                    ttft_ms = Some(u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX));
                }
            })
            .map(|o| (o, None))
    };
    let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    match outcome {
        Ok((output, ids)) => {
            let mut reply = wire::Reply::of(output, ms);
            reply.ttft_ms = ttft_ms;
            reply.prompt_tokens = prompt_tokens;
            reply.generated_ids = ids;
            if alternates
                && request.gbnf_grammar.is_some()
                && reply.decision_prob.is_some_and(|p| p < 0.85)
            {
                let mut value = serde_json::to_value(&reply).expect("reply serializes");
                let alternate_start = Instant::now();
                match model.alternate(&req) {
                    Ok(Some(alternate)) => {
                        let alternate_ms = u64::try_from(alternate_start.elapsed().as_millis())
                            .unwrap_or(u64::MAX);
                        value["alternate"] =
                            serde_json::to_value(wire::Reply::of(alternate, alternate_ms))
                                .expect("alternate reply serializes");
                    }
                    Ok(None) => {}
                    Err(error) => value["alternate_error"] = error.to_string().into(),
                }
                value.to_string()
            } else {
                reply.line()
            }
        }
        Err(error) => wire::error_line(&error.to_string()),
    }
}

struct Args {
    model: PathBuf,
    adapter: Option<PathBuf>,
    mmproj: Option<PathBuf>,
    threads: i32,
}

fn args() -> Result<Args, String> {
    let mut model = std::env::var_os("ASSIST_STEP_MODEL").map(PathBuf::from);
    let mut adapter = std::env::var_os("ASSIST_STEP_ADAPTER").map(PathBuf::from);
    let mut mmproj = std::env::var_os("ASSIST_STEP_MMPROJ").map(PathBuf::from);
    let mut threads = std::env::var("ASSIST_STEP_THREADS").ok();
    let mut argv = std::env::args().skip(1);
    while let Some(flag) = argv.next() {
        match flag.as_str() {
            "--model" => model = argv.next().map(PathBuf::from),
            "--adapter" => adapter = argv.next().map(PathBuf::from),
            "--mmproj" => mmproj = argv.next().map(PathBuf::from),
            "--threads" => threads = argv.next(),
            other => {
                return Err(format!(
                    "unknown argument {other} (--model PATH, --adapter PATH, --mmproj PATH, --threads N)"
                ));
            }
        }
    }
    let model = model.ok_or("give the GGUF as --model PATH or ASSIST_STEP_MODEL")?;
    let threads = match threads {
        Some(text) => text
            .parse::<i32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("threads must be a positive number, not {text:?}"))?,
        None => std::thread::available_parallelism()
            .ok()
            .and_then(|n| i32::try_from(n.get()).ok())
            .unwrap_or(4),
    };
    Ok(Args {
        model,
        adapter,
        mmproj,
        threads,
    })
}

fn run() -> Result<(), String> {
    let Args {
        model: base_path,
        adapter: adapter_path,
        mmproj: mmproj_path,
        threads,
    } = args()?;
    let context = match std::env::var("ASSIST_STEP_CONTEXT") {
        Ok(value) => match value.parse::<u32>() {
            Ok(n @ (4096 | 8192 | 16384 | 32768)) => n,
            _ => return Err("ASSIST_STEP_CONTEXT must be 4096, 8192, 16384 or 32768".into()),
        },
        Err(_) => DEFAULT_CONTEXT,
    };
    let mut config = Config {
        context,
        threads: Some(threads),
        logs: true,
        ..Config::default()
    };
    if let Some(layers) = std::env::var("ASSIST_STEP_GPU_LAYERS")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        config.gpu_layers = layers;
    }
    let context = config.context;
    let paths = BundlePaths {
        base_path: base_path.clone(),
        mmproj_path,
        adapter_path,
        kv_cache_dir: None,
    };
    let model = LlamaLoader::for_evaluation(config)
        .load(&paths)
        .map_err(|error| error.to_string())?;

    let mut out = std::io::stdout().lock();
    let mut say = |line: &str| -> Result<(), String> {
        writeln!(out, "{line}")
            .and_then(|()| out.flush())
            .map_err(|error| format!("stdout closed: {error}"))
    };
    say(&wire::ready_line(
        &base_path.display().to_string(),
        threads,
        context,
    ))?;
    let alternates = std::env::var("ASSIST_STEP_ALTERNATES").as_deref() == Ok("1");
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|error| format!("stdin: {error}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match wire::parse_request(&line) {
            Ok(request) => serve(model.as_ref(), &request, alternates),
            Err(error) => wire::error_line(&error),
        };
        say(&reply)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("{}", wire::error_line(&error));
            eprintln!("assist-step: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use centraid_assist::model::{GenerateOutput, GenerateRequest, ModelError};
    use serde_json::{Value, json};

    use super::*;

    struct Stub {
        probability: Option<f32>,
        alternate_error: bool,
        alternate_calls: AtomicUsize,
    }

    impl Model for Stub {
        fn generate(
            &self,
            _: &GenerateRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            Ok(GenerateOutput {
                text: "chat()".into(),
                decision_prob: self.probability,
                clarify_prob: None,
                tokens_generated: 3,
            })
        }

        fn alternate(&self, _: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
            self.alternate_calls.fetch_add(1, Ordering::Relaxed);
            if self.alternate_error {
                return Err(ModelError::Engine("checkpoint failed".into()));
            }
            Ok(Some(GenerateOutput {
                text: "find(note)".into(),
                decision_prob: Some(0.3),
                clarify_prob: None,
                tokens_generated: 4,
            }))
        }

        fn has_vision(&self) -> bool {
            false
        }
        fn has_adapter(&self) -> bool {
            true
        }
    }

    #[test]
    fn alternates_are_opt_in_and_only_for_low_confidence_structured_requests() {
        for (enabled, grammar, probability, count) in [
            (false, true, Some(0.4), 0),
            (true, false, Some(0.4), 0),
            (true, true, Some(0.85), 0),
            (true, true, None, 0),
            (true, true, Some(0.4), 1),
        ] {
            let model = Stub {
                probability,
                alternate_error: false,
                alternate_calls: AtomicUsize::new(0),
            };
            let mut request = wire::parse_request(r#"{"dynamic_prompt":"Hi"}"#).expect("request");
            request.gbnf_grammar = grammar.then(|| "root ::= \"chat()\"".into());
            let reply: Value =
                serde_json::from_str(&serve(&model, &request, enabled)).expect("reply");
            assert_eq!(reply["text"], "chat()");
            assert_eq!(reply["tokens_generated"], 3);
            assert_eq!(model.alternate_calls.load(Ordering::Relaxed), count);
            assert_eq!(reply.get("alternate").is_some(), count == 1);
            if count == 1 {
                assert_eq!(reply["alternate"]["text"], "find(note)");
            }
        }
    }

    #[test]
    fn alternate_errors_keep_primary_evidence_and_an_explicit_error() {
        let model = Stub {
            probability: Some(0.4),
            alternate_error: true,
            alternate_calls: AtomicUsize::new(0),
        };
        let request =
            wire::parse_request(r#"{"dynamic_prompt":"Hi","gbnf_grammar":"root ::= [a-z]"}"#)
                .expect("request");
        let reply: Value = serde_json::from_str(&serve(&model, &request, true)).expect("reply");
        assert_eq!(reply["text"], "chat()");
        assert_eq!(
            reply["alternate_error"],
            json!("engine failed: checkpoint failed")
        );
        assert!(reply.get("alternate").is_none());
    }
}
