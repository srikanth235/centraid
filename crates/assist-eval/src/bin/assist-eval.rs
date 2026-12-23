use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use centraid_assist_eval::{
    DEFAULT_MIN_Z, EvalReport, VaultEvalReport, compare_reports, compare_vault_reports,
    evaluate_replay_predictions, load_eval_cases_jsonl, load_predictions_jsonl,
    load_vault_gold_jsonl, load_vault_inputs_jsonl, load_vault_predictions_jsonl,
    score_predictions, verify_inputs_match_gold,
};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "assist-eval",
    about = "Centraid Assist frozen S1-S12 evaluator and execution-scored vault benchmark"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Generate blind predictions using the phone's constrained decoder.
    #[cfg(feature = "engine")]
    Predict {
        #[arg(long)]
        inputs: PathBuf,
        #[arg(long)]
        model: PathBuf,
        #[arg(long)]
        mmproj: Option<PathBuf>,
        #[arg(long)]
        adapter: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Score predictions JSONL against gold cases JSONL.
    Score {
        #[arg(long)]
        pred: PathBuf,
        #[arg(long)]
        gold: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Run paired z >= 2.0 and sensitive-action regression checks between two EvalReport JSON files.
    Compare {
        #[arg(long)]
        base: PathBuf,
        #[arg(long)]
        cand: PathBuf,
        #[arg(long, default_value_t = DEFAULT_MIN_Z)]
        min_z: f64,
        /// Enforce the full held-out release coverage and minimum promotion threshold.
        #[arg(long)]
        promotion: bool,
    },
    /// Execute replay predictions against a seeded demo vault and score outcomes.
    VaultScore {
        #[arg(long)]
        pred: PathBuf,
        #[arg(long)]
        gold: PathBuf,
        #[arg(long)]
        inputs: Option<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Run a live GGUF model end-to-end against a seeded demo vault and score outcomes.
    #[cfg(feature = "engine")]
    VaultRun {
        #[arg(long)]
        inputs: PathBuf,
        #[arg(long)]
        gold: PathBuf,
        #[arg(long)]
        model: PathBuf,
        #[arg(long)]
        mmproj: Option<PathBuf>,
        #[arg(long)]
        adapter: Option<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Compare two execution-scored VaultEvalReport JSON files across protocol/adapter changes.
    VaultCompare {
        #[arg(long)]
        base: PathBuf,
        #[arg(long)]
        cand: PathBuf,
        #[arg(long, default_value_t = DEFAULT_MIN_Z)]
        min_z: f64,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        #[cfg(feature = "engine")]
        Command::Predict {
            inputs,
            model,
            mmproj,
            adapter,
            out,
        } => {
            if let Err(e) = predict(&inputs, model, mmproj, adapter, &out) {
                eprintln!("{e:#}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Command::Score { pred, gold, out } => {
            let gold_cases = match load_eval_cases_jsonl(&gold) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let pred_records = match load_predictions_jsonl(&pred) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let ids = gold_cases
                .iter()
                .map(|case| case.id.as_str())
                .collect::<std::collections::BTreeSet<_>>();
            if let Some(extra) = pred_records
                .iter()
                .find(|prediction| !ids.contains(prediction.id.as_str()))
            {
                eprintln!("prediction has no matching gold case: {}", extra.id);
                return ExitCode::FAILURE;
            }
            let report = score_predictions(&gold_cases, &pred_records);
            let json = match serde_json::to_string_pretty(&report) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("error: serialize report: {e}");
                    return ExitCode::FAILURE;
                }
            };
            if let Some(out_path) = out
                && let Err(e) = fs::write(&out_path, &json)
            {
                eprintln!("error: write {}: {e}", out_path.display());
                return ExitCode::FAILURE;
            }
            println!("{json}");
            ExitCode::SUCCESS
        }
        Command::Compare {
            base,
            cand,
            min_z,
            promotion,
        } => {
            let base_report: EvalReport = match fs::read_to_string(&base)
                .map_err(|e| format!("read {}: {e}", base.display()))
                .and_then(|s| serde_json::from_str(&s).map_err(|e| format!("parse base: {e}")))
            {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let cand_report: EvalReport = match fs::read_to_string(&cand)
                .map_err(|e| format!("read {}: {e}", cand.display()))
                .and_then(|s| serde_json::from_str(&s).map_err(|e| format!("parse cand: {e}")))
            {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            if promotion {
                for report in [&base_report, &cand_report] {
                    if let Err(e) =
                        centraid_assist_eval::compare::require_promotion_coverage(report)
                    {
                        eprintln!("{e}");
                        return ExitCode::FAILURE;
                    }
                }
                if min_z < DEFAULT_MIN_Z {
                    eprintln!("promotion requires z >= {DEFAULT_MIN_Z}");
                    return ExitCode::FAILURE;
                }
            }
            let comparison = match compare_reports(&base_report, &cand_report, min_z) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            match serde_json::to_string_pretty(&comparison) {
                Ok(j) => println!("{j}"),
                Err(e) => {
                    eprintln!("error: serialize comparison: {e}");
                    return ExitCode::FAILURE;
                }
            }
            if comparison.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::VaultScore {
            pred,
            gold,
            inputs,
            out,
        } => {
            let gold_cases = match load_vault_gold_jsonl(&gold) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            if let Some(inputs_path) = inputs {
                match load_vault_inputs_jsonl(&inputs_path)
                    .and_then(|ins| verify_inputs_match_gold(&ins, &gold_cases))
                {
                    Ok(()) => {}
                    Err(e) => {
                        eprintln!("error: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let pred_records = match load_vault_predictions_jsonl(&pred) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let report = match evaluate_replay_predictions(&gold_cases, &pred_records) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let json = match serde_json::to_string_pretty(&report) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("error: serialize vault report: {e}");
                    return ExitCode::FAILURE;
                }
            };
            if let Some(out_path) = out
                && let Err(e) = fs::write(&out_path, &json)
            {
                eprintln!("error: write {}: {e}", out_path.display());
                return ExitCode::FAILURE;
            }
            println!("{json}");
            ExitCode::SUCCESS
        }
        #[cfg(feature = "engine")]
        Command::VaultRun {
            inputs,
            gold,
            model,
            mmproj,
            adapter,
            out,
        } => match vault_run(&inputs, &gold, model, mmproj, adapter, out.as_deref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e:#}");
                ExitCode::FAILURE
            }
        },
        Command::VaultCompare { base, cand, min_z } => {
            let base_report: VaultEvalReport = match fs::read_to_string(&base)
                .map_err(|e| format!("read {}: {e}", base.display()))
                .and_then(|s| serde_json::from_str(&s).map_err(|e| format!("parse base: {e}")))
            {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let cand_report: VaultEvalReport = match fs::read_to_string(&cand)
                .map_err(|e| format!("read {}: {e}", cand.display()))
                .and_then(|s| serde_json::from_str(&s).map_err(|e| format!("parse cand: {e}")))
            {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let comparison = match compare_vault_reports(&base_report, &cand_report, min_z) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            match serde_json::to_string_pretty(&comparison) {
                Ok(j) => println!("{j}"),
                Err(e) => {
                    eprintln!("error: serialize comparison: {e}");
                    return ExitCode::FAILURE;
                }
            }
            if comparison.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(feature = "engine")]
fn predict(
    inputs: &std::path::Path,
    base_path: PathBuf,
    mmproj_path: Option<PathBuf>,
    adapter_path: Option<PathBuf>,
    out: &std::path::Path,
) -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use centraid_assist::model::{BundlePaths, ModelLoader};
    use centraid_assist_eval::{PredictionInput, PredictionRecord};
    use centraid_assist_llama::{Config, LlamaLoader, wire::Request};
    use std::collections::BTreeSet;
    use std::io::{BufRead, BufReader};

    let paths = BundlePaths {
        base_path,
        mmproj_path,
        adapter_path,
        kv_cache_dir: None,
    };
    let model = LlamaLoader::for_evaluation(Config::default()).load(&paths)?;
    let reader = BufReader::new(
        fs::File::open(inputs).with_context(|| format!("open {}", inputs.display()))?,
    );
    let mut ids = BTreeSet::new();
    let mut predictions = Vec::new();
    for (idx, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let input: PredictionInput =
            serde_json::from_str(&line).with_context(|| format!("blind input line {}", idx + 1))?;
        ensure!(
            !input.id.is_empty() && ids.insert(input.id.clone()),
            "missing or duplicate case ID on line {}",
            idx + 1
        );
        ensure!(
            !input.grammar.trim().is_empty(),
            "missing per-turn grammar for {}",
            input.id
        );
        let prefix = centraid_assist::state::static_system_prefix();
        let dynamic = input
            .prompt
            .strip_prefix(prefix)
            .context("input uses a different system protocol")?;
        let dynamic_prompt = if input.image_png.is_some() {
            let body = dynamic
                .strip_prefix("<|im_start|>user\n<|vision_start|><|image_pad|><|vision_end|>")
                .context("missing image slot at start of user turn")?;
            format!("<|im_start|>user\n<__media__>{body}")
        } else {
            dynamic.to_owned()
        };
        let request = Request {
            static_prefix: prefix.to_owned(),
            dynamic_prompt,
            prompt_head: 0,
            gbnf_grammar: Some(input.grammar),
            lora_on: paths.adapter_path.is_some(),
            max_tokens: 96,
            stop: vec!["<|im_end|>".into()],
            image_png: input.image_png,
            return_ids: false,
            count_only: false,
        }
        .to_generate_request()
        .map_err(anyhow::Error::msg)?;
        let generated = model.generate(&request, &mut |_| {})?;
        serde_json::to_writer(
            &mut predictions,
            &PredictionRecord {
                id: input.id,
                pred_ir: generated.text,
            },
        )?;
        predictions.push(b'\n');
    }
    ensure!(!predictions.is_empty(), "no blind inputs");
    fs::write(out, predictions)?;
    Ok(())
}

#[cfg(feature = "engine")]
fn vault_run(
    inputs_path: &std::path::Path,
    gold_path: &std::path::Path,
    base_path: PathBuf,
    mmproj_path: Option<PathBuf>,
    adapter_path: Option<PathBuf>,
    out_path: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    use centraid_assist::model::{BundlePaths, ModelLoader};
    use centraid_assist_eval::evaluate_with_model;
    use centraid_assist_llama::{Config, LlamaLoader};

    let inputs = load_vault_inputs_jsonl(inputs_path).map_err(anyhow::Error::msg)?;
    let gold = load_vault_gold_jsonl(gold_path).map_err(anyhow::Error::msg)?;
    let paths = BundlePaths {
        base_path,
        mmproj_path,
        adapter_path,
        kv_cache_dir: None,
    };
    let model = LlamaLoader::for_evaluation(Config::default()).load(&paths)?;
    let report = evaluate_with_model(&inputs, &gold, model.as_ref()).map_err(anyhow::Error::msg)?;
    let json = serde_json::to_string_pretty(&report)?;
    if let Some(out) = out_path {
        fs::write(out, &json)?;
    }
    println!("{json}");
    Ok(())
}
