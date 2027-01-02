use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;

use centraid_datagen::{
    BuildConfig, Split, build_dataset, build_single_split, catalog_summary, eval_prep,
    package_dataset, verify_dataset,
};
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
        #[arg(long)]
        only_split: Option<String>,
    },
    /// Verify a local build and stage two isolated repositories without uploading.
    Package {
        #[arg(long = "in")]
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long)]
        seed: u64,
        #[arg(long)]
        git_commit: String,
        #[arg(long)]
        forbidden_file: PathBuf,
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
        #[arg(long)]
        forbidden_file: Option<PathBuf>,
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
                let stem = centraid_datagen::synth::canonical_prompt_stem(&norm);
                forbidden.insert(norm);
                if !stem.is_empty() {
                    forbidden.insert(stem);
                }
            }
        }
        if forbidden.is_empty() {
            return Err("empty forbidden file".to_owned());
        }
    }
    Ok(forbidden)
}

fn main() -> ExitCode {
    // SAFETY: Called once while single-threaded at process start before any SQLite initialization.
    unsafe {
        centraid_vault::rusqlite::ffi::sqlite3_config(
            centraid_vault::rusqlite::ffi::SQLITE_CONFIG_MEMSTATUS,
            0 as std::ffi::c_int,
        );
    }
    let cli = Cli::parse();
    match cli.cmd {
        Command::Build {
            out,
            seed,
            forbidden_file,
            only_split,
        } => {
            let forbidden = match load_forbidden_set(forbidden_file) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let result = match only_split.as_deref() {
                None => build_dataset(&out, seed, &forbidden),
                Some(name) => {
                    let split = match name {
                        "train" => Split::Train,
                        "val" => Split::Val,
                        "test" => Split::Test,
                        other => {
                            eprintln!("error: unknown split {other:?}");
                            return ExitCode::FAILURE;
                        }
                    };
                    build_single_split(&out, split, seed, &forbidden).map(|n| {
                        let mut m = std::collections::BTreeMap::new();
                        m.insert(split.as_str().to_owned(), n);
                        m
                    })
                }
            };
            match result {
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
        Command::Package {
            input,
            out,
            version,
            seed,
            git_commit,
            forbidden_file,
        } => {
            let config = BuildConfig {
                version,
                master_seed: seed,
                git_commit,
            };
            match load_forbidden_set(Some(forbidden_file)).and_then(|forbidden| {
                package_dataset(&input, &out, &config, &forbidden).map_err(|e| e.to_string())
            }) {
                Ok(report) => {
                    println!(
                        "{}",
                        serde_json::json!({"split_counts": report.split_counts, "split_blake3": report.split_blake3})
                    );
                    ExitCode::SUCCESS
                }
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
        Command::Verify {
            input,
            forbidden_file,
        } => match load_forbidden_set(forbidden_file)
            .and_then(|prompts| verify_dataset(&input, &prompts))
        {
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
