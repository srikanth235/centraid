//! demo seed <world.json> <vault path> [--today YYYY-MM-DD] [--locker-seed <128 hex>]
//! demo seed-hex
//! demo home
//!
//! `seed` founds a vault from a demo world; `seed-hex` prints the 64-byte seed the public demo
//! recovery words derive, as hex; `home` prints the directory the app keeps that vault in.

use std::path::Path;
use std::process::ExitCode;

use centraid_demo::{Options, demo_home, demo_seed, seed_with};

fn options(rest: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--today" => options.today = Some(value.clone()),
            "--locker-seed" => {
                options.locker_seed = Some(
                    hex::decode(value)
                        .ok()
                        .and_then(|bytes| <[u8; 64]>::try_from(bytes).ok())
                        .ok_or("--locker-seed is 128 hex digits (64 bytes)")?,
                );
            }
            other => return Err(format!("seed has no flag {other}")),
        }
    }
    Ok(options)
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("seed") if args.len() >= 3 => {
            let world = std::fs::read_to_string(&args[1])
                .map_err(|error| format!("reading {}: {error}", args[1]))?;
            let world = serde_json::from_str(&world)
                .map_err(|error| format!("{} is not JSON: {error}", args[1]))?;
            seed_with(&world, Path::new(&args[2]), &options(&args[3..])?)
        }
        Some("seed-hex") if args.len() == 1 => {
            println!("{}", hex::encode(demo_seed()?));
            Ok(())
        }
        Some("home") if args.len() == 1 => {
            println!("{}", demo_home()?);
            Ok(())
        }
        _ => Err(
            "usage:\n  demo seed <world.json> <vault path> [--today YYYY-MM-DD] [--locker-seed <128 hex>]\n  demo seed-hex\n  demo home"
                .to_owned(),
        ),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
