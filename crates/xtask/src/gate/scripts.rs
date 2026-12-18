use super::{Ctx, Outcome, Profile, binary_available, missing_binary, process};
use anyhow::{Result, ensure};
use std::{fs, process::Command};

pub(super) fn run(ctx: &Ctx) -> Result<Outcome> {
    let files = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--",
            "*.py",
            "*.js",
            "*.mjs",
            "*.sh",
            ".githooks/*",
            ":(exclude).agents/skills/stack/security/general/**",
        ])
        .current_dir(&ctx.root)
        .output()?;
    ensure!(
        files.status.success(),
        "git ls-files: {}",
        String::from_utf8_lossy(&files.stderr)
    );
    let names = String::from_utf8(files.stdout)?;
    let mut python = vec!["-I", "-B", "crates/xtask/src/gate/python.py"];
    let mut node = vec!["--test"];
    let mut checks = Vec::new();
    for file in names.split('\0').filter(|name| !name.is_empty()) {
        if file.ends_with(".py") {
            python.push(file);
        } else if file.ends_with(".mjs") || file.ends_with(".js") {
            checks.push(("node", vec!["--check", "--", file]));
            if file.ends_with(".test.mjs") || file.ends_with(".test.js") {
                node.push(file);
            }
        } else {
            let text = fs::read_to_string(ctx.root.join(file))?;
            let interpreter = match text.lines().next() {
                Some("#!/bin/sh" | "#!/usr/bin/env sh") => "sh",
                Some("#!/bin/bash" | "#!/usr/bin/env bash") => "bash",
                _ => anyhow::bail!("{file}: expected a sh or bash interpreter"),
            };
            checks.push((interpreter, vec!["-n", "--", file]));
        }
    }
    let sources = checks.len() + python.len() - 3;
    checks.push(("python3", python));
    if node.len() > 1 {
        checks.push(("node", node));
    }
    for dir in ["crates/assist-eval", "crates/assist-eval/kaggle"] {
        checks.push((
            "python3",
            vec![
                "-B",
                "-X",
                "warn_default_encoding",
                "-W",
                "error::EncodingWarning",
                "-m",
                "unittest",
                "discover",
                "-s",
                dir,
            ],
        ));
    }
    if ctx.profile != Profile::Local {
        checks.push(("sh", vec![".githooks/pre-commit", "--all"]));
    }
    for (program, install) in [
        ("python3", "Install Python 3.11 or newer."),
        ("node", "Install the Node version in package.json."),
    ] {
        if !binary_available(program) {
            return Ok(missing_binary(ctx, program, "script checks", install));
        }
    }
    for (program, args) in checks {
        let outcome = process(ctx, "scripts", program, &args)?;
        if !matches!(outcome, Outcome::Ok(_)) {
            return Ok(outcome);
        }
    }
    Ok(Outcome::Ok(format!(
        "{sources} scripts and offline evaluator and viewer tests"
    )))
}
