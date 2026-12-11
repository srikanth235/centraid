//! `assist-step` — one GGUF loaded once, serving v0 JSON lines over stdin/stdout.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use centraid_assist::model::{BundlePaths, Model, ModelLoader};
use centraid_assist_llama::wire::{self, Request};
use centraid_assist_llama::{Config, DEFAULT_CONTEXT, LlamaLoader};

fn serve(model: &dyn Model, request: &Request) -> String {
    let req = match request.to_generate_request() {
        Ok(r) => r,
        Err(e) => return wire::error_line(&e),
    };
    let prompt_tokens = model.token_count(&req.dynamic_prompt);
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
            reply.line()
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
    let mut config = Config {
        context: DEFAULT_CONTEXT,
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
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|error| format!("stdin: {error}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match wire::parse_request(&line) {
            Ok(request) => serve(model.as_ref(), &request),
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
