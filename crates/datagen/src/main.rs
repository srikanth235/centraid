use std::path::PathBuf;
use std::process::ExitCode;

use centraid_datagen::{BuildConfig, build_dataset, catalog_summary, verify_dataset};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "datagen",
    about = "Centraid Assist v0 deterministic offline dataset compiler"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Build a deterministic seeded v0 dataset into DIR.
    Build {
        #[arg(long)]
        version: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 42)]
        seed: u64,
    },
    /// Print compiled protocol_hash, catalog_hash, and catalog counts.
    Catalog,
    /// Verify manifest.json, BLAKE3 digests, split disjointness, zero Locker leaks, and IR validity.
    Verify {
        #[arg(long = "in")]
        input: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Build { version, out, seed } => {
            let cfg = BuildConfig {
                version,
                master_seed: seed,
                git_commit: None,
            };
            match build_dataset(&out, &cfg) {
                Ok(manifest) => match serde_json::to_string_pretty(&manifest) {
                    Ok(json) => {
                        println!("{json}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("error: serialize manifest: {e}");
                        ExitCode::FAILURE
                    }
                },
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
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
