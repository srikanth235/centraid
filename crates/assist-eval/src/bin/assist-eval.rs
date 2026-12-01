use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use centraid_assist_eval::{
    DEFAULT_MIN_Z, EvalReport, compare_reports, load_eval_cases_jsonl, load_predictions_jsonl,
    score_predictions,
};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "assist-eval",
    about = "Centraid Assist v0 frozen S1-S12 evaluator"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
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
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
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
        Command::Compare { base, cand, min_z } => {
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
    }
}
