use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;

use centraid_datagen::{build_dataset, catalog_summary, eval_prep, verify_dataset};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "datagen",
    about = "Centraid Assist deterministic offline dataset compiler"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Build deterministic seeded train/val/test dataset into DIR.
    Build {
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 46)]
        seed: u64,
        #[arg(long)]
        forbidden_file: Option<PathBuf>,
    },
    /// Compile and validate benchmark inputs (prompt + GBNF) from JSONL specs.
    EvalPrep {
        #[arg(long = "in")]
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print compiled protocol_hash, catalog_hash, and catalog counts.
    Catalog,
    /// Verify split disjointness, zero Locker leaks, schema validation, and GBNF validity.
    Verify {
        #[arg(long = "in")]
        input: PathBuf,
    },
}

fn load_forbidden_set(path: Option<PathBuf>) -> Result<BTreeSet<String>, String> {
    let mut forbidden = BTreeSet::new();
    if let Some(p) = path {
        let text = std::fs::read_to_string(&p).map_err(|e| format!("read forbidden file: {e}"))?;
        for line in text.lines() {
            let norm = line
                .split_whitespace()
                .map(str::to_ascii_lowercase)
                .collect::<Vec<_>>()
                .join(" ");
            if !norm.is_empty() {
                forbidden.insert(norm);
            }
        }
    }
    Ok(forbidden)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Build {
            out,
            seed,
            forbidden_file,
        } => {
            let forbidden = match load_forbidden_set(forbidden_file) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            match build_dataset(&out, seed, &forbidden) {
                Ok(counts) => match serde_json::to_string_pretty(&counts) {
                    Ok(json) => {
                        println!("{json}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("error: serialize counts: {e}");
                        ExitCode::FAILURE
                    }
                },
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::EvalPrep { input, out } => match eval_prep(&input, &out) {
            Ok(n) => {
                println!("{{\"prepared\": {n}}}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Command::Catalog => {
            let summary = catalog_summary();
            match serde_json::to_string_pretty(&summary) {
                Ok(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: serialize catalog summary: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Verify { input } => match verify_dataset(&input) {
            Ok(report) => {
                match serde_json::to_string_pretty(&report) {
                    Ok(json) => println!("{json}"),
                    Err(e) => {
                        eprintln!("error: serialize verify report: {e}");
                        return ExitCode::FAILURE;
                    }
                }
                if report.passed {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
    }
}
