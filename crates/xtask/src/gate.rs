//! `cargo xtask gate --profile <local|pr|nightly|release>`.
//!
//! One step list per profile, each step named, timed, and buffered — output is
//! printed only when the step fails, and every step prints exactly one line
//! whatever it does: **a silent gate is not a gate.** Every step runs even when
//! an earlier one failed, so one pass tells you everything that is wrong.
//!
//! There are exactly three verdicts per step and no fourth: `ok`, `FAIL`, and a
//! loud `SKIP` that names the command which turns it into a real run. A guarded
//! skip that could be mistaken for a pass is the failure mode this runner is
//! written to avoid: an external tool (`deny`, `buf`…) is required
//! in CI and loud-skipped locally.
//!
//! Failure artifacts land under `target/xtask/<profile>/<step>/` — the command,
//! its stdout and its stderr — and the step's one line names the directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};

use crate::Profile;
use crate::ci;
use crate::doc_links;
use crate::rules;
use crate::select;

/// Everything a step needs to know about the run it is part of.
pub struct Ctx {
    pub root: PathBuf,
    /// `--lane <name>`: run only this step, or one device cell (D-1020-G4).
    pub lane: Option<String>,
    /// True under `CI`. A tool that is merely absent is a skip locally and an
    /// infrastructure failure in CI, because the workflow installs it.
    pub ci: bool,
    pub artifacts: PathBuf,
    /// The profile this run is.
    ///
    /// Read by [`run_tests`], which narrows to the crates a change touches on
    /// the `local` profile and on no other (hand-off 6.5). It was once the same
    /// step's `crates/sim` exclusion, and a `Ctx` that cannot say which profile
    /// it is would make the next step that needs to do less locally a second
    /// step with a second name, which is the shape D-1020-CL9 chose against.
    pub profile: Profile,
}

pub enum Outcome {
    /// Passed. Carries the one line that says what ran.
    Ok(String),
    /// Deliberately not run. Carries why, and the command that unblocks it.
    Skipped(String),
    /// Failed. Carries why, in one line.
    Failed(String),
}

type Runner = fn(&Ctx) -> Result<Outcome>;

#[derive(Debug)]
pub struct Step {
    pub name: &'static str,
    pub run: Runner,
}

const fn step(name: &'static str, run: Runner) -> Step {
    Step { name, run }
}

pub fn steps(profile: Profile) -> Vec<Step> {
    if profile == Profile::MobileJvm {
        return vec![step("mobile-jvm", run_mobile_jvm)];
    }
    let mut selected = vec![
        step("fmt", |ctx| {
            process(ctx, "fmt", "cargo", &["fmt", "--all", "--check"])
        }),
        step("clippy", |ctx| {
            process(
                ctx,
                "clippy",
                "cargo",
                &[
                    "clippy",
                    "--workspace",
                    "--all-targets",
                    "--",
                    "-D",
                    "warnings",
                ],
            )
        }),
        step("test", run_tests),
        step("rules", run_rules),
        step("doc-links", run_doc_links),
    ];
    if profile == Profile::Local {
        selected.extend([
            step("restore-drill", run_restore_drill),
            step("registry", run_registry),
            step("prompt-injection", run_prompt_injection),
            step("model-record", run_model_record),
        ]);
        return selected;
    }
    selected.extend([
        step("buf", run_buf),
        step("deny", run_deny),
        step("ci-policy", run_ci_policy),
        step("sites", run_sites),
        step("design", run_design),
        step("design-render", run_design_render),
        step("fault-door", run_fault_door),
    ]);
    if profile == Profile::Nightly {
        selected.push(step("release-build", run_release_build));
        selected.push(step("backup-volume", run_backup_volume));
        selected.push(step("backup-sim", run_backup_sim));
    }
    selected
}

/// `mobile-jvm` — the JVM-provable half of `mobile/` (#1020 wave 3 lane E).
///
/// Three things, in one step because they share a Gradle invocation and a
/// Gradle daemon is expensive to start twice:
///
///   1. `cargo build -p centraid-core-ffi` and the fixture vault, because
///      `:core:jvmTest` runs a REAL ABI round trip against the real cdylib.
///      It is not a skip when they are missing — a binding test that skipped
///      would read green on a machine where the ABI does not work at all.
///      **Without `--features llama`:** no Kotlin spec loads a model, and
///      llama.cpp's cold `cmake` build is too slow for this profile
///      (R-CHAT-10). The cdylib reports a model file as `NO_ENGINE`, which
///      `AssistRoundTripSpec` accepts; the engine-wired answer is asserted in
///      Rust by the `engine` job in `gate.yml`.
///   2. `./gradlew mobileJvm` = `:core:jvmTest`, the JVM binding's specs.
///      Screen behaviour is pinned by Rust's `Driver` tests, `cargo xtask
///      rules` and `crates/xtask/src/design_checks.rs`.
///   3. The generated-artifact drift check. The token table, the catalogue,
///      the kit's words are all emitted and committed;
///      one emitter, N committed artifacts, one lint that fails on drift.
///
/// WHAT THIS STEP DOES NOT DO, and says so rather than skipping quietly: it
/// does not compile Compose, does not link Kotlin/Native, does not run a
/// simulator and does not touch a device. See `mobile/README.md` for native verification.
fn run_mobile_jvm(ctx: &Ctx) -> Result<Outcome> {
    let gradlew = ctx.root.join("mobile/gradlew");
    if !gradlew.is_file() {
        return Ok(Outcome::Failed(
            "mobile/gradlew is missing; the mobile tree brings its own wrapper (#1020)".to_owned(),
        ));
    }
    // The cdylib the ABI round trip loads. Gradle's `:core:abiFixture` task
    // founds the fixture vault itself; the build is here so a missing library
    // fails with a cargo command rather than with a JNA `UnsatisfiedLinkError`
    // three frames into a Kotlin test.
    let built = process(
        ctx,
        "mobile-jvm",
        "cargo",
        &["build", "-p", "centraid-core-ffi"],
    )?;
    if !matches!(built, Outcome::Ok(_)) {
        return Ok(built);
    }
    // ABSOLUTE PATHS, and `-p`. `process` sets the child's directory to the
    // repository root, which does not change how a relative PROGRAM path is
    // resolved — and `gradlew` run from the root would take the root as the
    // project directory. Both are spelled out rather than relied on.
    let wrapper = gradlew.display().to_string();
    let project = ctx.root.join("mobile").display().to_string();
    let gradle = process(
        ctx,
        "mobile-jvm",
        &wrapper,
        &["-p", &project, "mobileJvm", "--no-daemon"],
    )?;
    if !matches!(gradle, Outcome::Ok(_)) {
        return Ok(gradle);
    }
    // THE DRIFT CHECK: the same in-process regeneration as the `design` step.
    run_design(ctx)
}

/// `design` — every generated design artifact (the shells' tables, the sites'
/// sheet, the dark mockups), regenerated in memory and compared with the
/// committed one, plus the lint over what the sites author (#1173).
///
/// `cargo xtask design --check` run in this process: no `bun`, no formatter
/// (the generator writes the committed form), no working-tree mutation. It
/// names every file that differs, changed, missing or stray in a directory the
/// generator owns. `mobile-jvm` runs the same check after its Gradle suite; the
/// overlap is on purpose, since a drift check that only exists in a nightly
/// profile reports a day late.
fn run_design(ctx: &Ctx) -> Result<Outcome> {
    let emitted = crate::design_emit::emit(&ctx.root)?;
    let drift = crate::design_emit::compare(&emitted, &ctx.root);
    if drift.is_empty() {
        // THE UNTRACKED HALF of the old clean-tree assertion: `git diff` reads
        // only files git already knows, and so does a byte comparison, so a
        // generated file that was never `git add`ed would pass here and be
        // missing from the commit. Every emitted file must be tracked.
        let untracked: Vec<String> = untracked_files(&ctx.root, &["design", "mobile", "scripts"])?
            .into_iter()
            .filter(|file| emitted.files.contains_key(file))
            .collect();
        if !untracked.is_empty() {
            return Ok(Outcome::Failed(untracked_message(
                &untracked,
                &["design", "mobile", "scripts"],
            )));
        }
        return Ok(Outcome::Ok(
            "design/tokens.toml regenerates every committed design file unchanged".to_owned(),
        ));
    }
    let block = format!("{}\n", drift.join("\n"));
    let dir = ctx.artifacts.join("design");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("findings.txt"), &block)?;
    print!("{}", indent(&block));
    Ok(Outcome::Failed(format!(
        "{} generated design file(s) are stale — run `cargo xtask design` · artifact: {}",
        drift.len(),
        display_relative(&ctx.root, &dir)
    )))
}

/// `design-render` — `cargo xtask design --check --render`: every light board loaded in headless
/// Chrome at its own size, failing on overlapping header or band controls, a sheet or menu leaving
/// the frame, clipped or overflowing text, and a band off the foot (#1214).
fn run_design_render(ctx: &Ctx) -> Result<Outcome> {
    let failing = crate::design_render::check(&ctx.root)?;
    if failing.is_empty() {
        return Ok(Outcome::Ok("every light board renders whole".to_owned()));
    }
    let block = format!("{}\n", crate::design_render::report(&failing));
    let dir = ctx.artifacts.join("design-render");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("findings.txt"), &block)?;
    print!("{}", indent(&block));
    Ok(Outcome::Failed(format!(
        "{} board(s) render broken · artifact: {}",
        failing.len(),
        display_relative(&ctx.root, &dir)
    )))
}

/// Every file under `paths` that git neither tracks nor ignores.
fn untracked_files(root: &Path, paths: &[&str]) -> Result<Vec<String>> {
    let output = Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard", "--"])
        .args(paths)
        .current_dir(root)
        .output()
        .context("spawn `git ls-files --others`")?;
    anyhow::ensure!(
        output.status.success(),
        "`git ls-files --others --exclude-standard -- {}` failed: {}",
        paths.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect())
}

/// The failure line for [`assert_clean_tree`]: the files, by name, because "the
/// tree is dirty" without them sends a reader to run `git status` themselves.
fn untracked_message(files: &[String], paths: &[&str]) -> String {
    const SHOWN: usize = 8;
    let mut named = files
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if files.len() > SHOWN {
        named.push_str(&format!(" (+{} more)", files.len() - SHOWN));
    }
    format!(
        "{} untracked file(s) under {}: {named} — an emitter wrote a file the repository \
         does not carry; `git add` it if it is meant to be committed, or stop the emitter",
        files.len(),
        paths.join(" ")
    )
}

/// Run a profile. Returns `true` when every step passed.
///
/// The per-step timing table is printed as information. No profile is failed
/// for taking long: wall-clock budgets were removed by the owner's ruling of
/// 2026-11-04, because they flake on a shared or loaded machine and block
/// unrelated changes. CI's `timeout-minutes` is the backstop against a hang.
pub fn run(profile: Profile, root: &Path, lane: Option<String>) -> Result<bool> {
    let ctx = Ctx {
        root: root.to_path_buf(),
        lane: lane.clone(),
        ci: std::env::var_os("CI").is_some(),
        artifacts: root.join("target/xtask").join(profile.name()),
        profile,
    };

    println!("xtask gate — profile {}", profile.name());

    // `--lane <name>` narrows the run to ONE step. A device cell is one job per
    // lane over one profile, and a job that ran the whole nightly profile to
    // reach its own four lines would pay for the other fifteen steps four
    // times. A name that matches no step is an error rather than an empty run:
    // a lane filter that silently selected nothing would report PASS over zero
    // steps.
    let selected = select(profile, ctx.lane.as_deref())?;

    let mut results: Vec<(&'static str, Duration, Outcome)> = Vec::new();
    for entry in selected {
        let started = Instant::now();
        let outcome =
            (entry.run)(&ctx).unwrap_or_else(|error| Outcome::Failed(format!("{error:#}")));
        let elapsed = started.elapsed();
        println!("  {}", line(entry.name, elapsed, &outcome));
        results.push((entry.name, elapsed, outcome));
    }

    let total: Duration = results.iter().map(|(_, elapsed, _)| *elapsed).sum();
    println!("\n  {:<16} {:>8}", "step", "seconds");
    for (name, elapsed, _) in &results {
        println!("  {name:<16} {:>8.1}", elapsed.as_secs_f64());
    }
    println!("  {:<16} {:>8.1}", "TOTAL", total.as_secs_f64());

    let failed: Vec<&str> = results
        .iter()
        .filter(|(_, _, outcome)| matches!(outcome, Outcome::Failed(_)))
        .map(|(name, _, _)| *name)
        .collect();

    if failed.is_empty() {
        println!("\ngate {}: PASS", profile.name());
        return Ok(true);
    }
    println!("\ngate {}: FAIL — {}", profile.name(), failed.join(", "));
    for (name, _, outcome) in &results {
        if let Outcome::Failed(detail) = outcome {
            println!("  {name}: {detail}");
        }
    }
    Ok(false)
}

/// The steps a run executes: the whole profile, or the one `--lane` names.
///
/// A name that matches no step is an ERROR rather than an empty selection: a
/// lane filter that silently selected nothing would report PASS over zero
/// steps, which is the one verdict this file exists to make impossible.
fn select(profile: Profile, lane: Option<&str>) -> Result<Vec<Step>> {
    let mut selected = steps(profile);
    let Some(wanted) = lane else {
        return Ok(selected);
    };
    let keep = wanted;
    if !selected.iter().any(|entry| entry.name == keep) {
        anyhow::bail!(
            "--lane {wanted} names no step of the `{}` profile. Steps: {}",
            profile.name(),
            selected
                .iter()
                .map(|entry| entry.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    selected.retain(|entry| entry.name == keep);
    println!("  --lane {wanted}: running only `{keep}`");
    Ok(selected)
}

fn line(name: &str, elapsed: Duration, outcome: &Outcome) -> String {
    let seconds = elapsed.as_secs_f64();
    match outcome {
        Outcome::Ok(detail) => format!("ok    {name:<16} {seconds:>6.1}s  {detail}"),
        Outcome::Skipped(detail) => format!("SKIP  {name:<16} {seconds:>6.1}s  {detail}"),
        Outcome::Failed(detail) => format!("FAIL  {name:<16} {seconds:>6.1}s  {detail}"),
    }
}

// ---------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------

/// THE RESTORE DRILL (#1020, wave 2 lane R, D-1020-R7; rebuilt for
/// [#1080](https://github.com/srikanth235/centraid/issues/1080)).
///
/// The acceptance box is *"the restore drill runs in CI"*, and this is the step
/// that makes it true. It runs every integration test named `restore_drill` in
/// the workspace, and there are two, because the promise has two halves and
/// each is meaningless alone.
///
/// ### 1. The plane — `centraid-vault`'s `restore_drill`
///
/// `backup::drill` against the in-memory store:
///
/// - founds a vault with rows and content, takes a page-identical snapshot,
///   seals its 64 KiB ranges and every content file, and uploads them;
/// - takes 50 more commits and a second snapshot, and proves only the changed
///   ranges were sealed;
/// - **destroys the vault, its device state and its staging**;
/// - restores from the store, and proves `integrity_check`, the manifest's
///   census and `db_hash`, the ladder, a full row dump equal to the lost
///   vault's, and that every content hash's names are confirmed.
///
/// ### 2. The product — `centraid`'s `restore_drill`
///
/// The phone's core, through its own doors, against the gateway a member runs
/// (`centraid_gateway::server::harness`, TLS and SQLite and object files on
/// `127.0.0.1:0`):
///
/// - pairs, and backs up a real JPEG the core derives its tiers from, the
///   shell's own derivatives, a library photograph and a film above 64 MiB;
///   every name is confirmed in the ledger and held by the gateway, and the
///   gateway's directory holds no plaintext, plaintext hash or key;
/// - takes 50 more commits and a second snapshot;
/// - a phone holding nothing restores from the 24 words and the pairing
///   payload, claiming writer epoch 2; every row equals the lost vault's,
///   every derivative is back, and the film fetched by name verifies;
/// - the lost phone's next pass is refused `VAULT_MOVED`.
///
/// It is a `cargo test` invocation rather than logic in this file on purpose:
/// the drill needs the vault crate, and this runner is on the edit-run loop
/// with three dependencies. `--nocapture` is passed so the drill's own report
/// reaches the artifact log, and the step records its own elapsed time beside
/// it.
///
/// **It must FAIL, never skip.** A release profile that could pass without the
/// drill would report "release is green" for a release nobody proved
/// restorable.
fn run_restore_drill(ctx: &Ctx) -> Result<Outcome> {
    // **`--workspace --test`, NOT `-p` runs, and the difference is 100 seconds
    // of the local loop.** `cargo test -p <one>` resolves features for
    // that package alone, which is a DIFFERENT feature set from the
    // `--workspace` build the `test` step above has just done — so two `-p`
    // invocations rebuilt a large part of the dependency graph on every run
    // (measured: 105.7 s against 1.5 s). Naming the TARGET across the workspace
    // runs every drill under the same resolution the step before it warmed.
    let outcome = process(
        ctx,
        "restore-drill",
        "cargo",
        &[
            "test",
            "--workspace",
            "--test",
            "restore_drill",
            "--",
            "--nocapture",
        ],
    )?;
    if !matches!(outcome, Outcome::Ok(_)) {
        return Ok(outcome);
    }
    Ok(Outcome::Ok(
        "back a vault up, lose it with its device state, and restore it \
         row for row; then lose the PHONE, restore from 24 words across the \
         real gateway, and freeze the old one"
            .to_owned(),
    ))
}

fn run_backup_volume(ctx: &Ctx) -> Result<Outcome> {
    process(
        ctx,
        "backup-volume",
        "cargo",
        &[
            "test",
            "-p",
            "centraid-core",
            "--test",
            "backup_volume",
            "--",
            "--ignored",
            "--test-threads=1",
        ],
    )
}

fn run_backup_sim(ctx: &Ctx) -> Result<Outcome> {
    process(
        ctx,
        "backup-sim",
        "cargo",
        &[
            "test",
            "-p",
            "centraid-vault",
            "--test",
            "backup_sim",
            "--",
            "--ignored",
        ],
    )
}

/// Run a command, buffered. On failure the whole output is written under
/// `target/xtask/<profile>/<step>/` and the returned line names it.
fn process(ctx: &Ctx, step: &str, program: &str, args: &[&str]) -> Result<Outcome> {
    let label = format!("{program} {}", args.join(" "));
    let output = Command::new(program)
        .args(args)
        .current_dir(&ctx.root)
        .output()
        .with_context(|| format!("spawn `{label}`"))?;
    if output.status.success() {
        return Ok(Outcome::Ok(label));
    }
    let dir = ctx.artifacts.join(step);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    fs::write(dir.join("command.txt"), format!("{label}\n"))?;
    fs::write(dir.join("stdout.log"), &output.stdout)?;
    fs::write(dir.join("stderr.log"), &output.stderr)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let why = stderr
        .lines()
        .rev()
        .find(|candidate| !candidate.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            let mut lines = stdout.lines().filter(|line| !line.trim().is_empty());
            let first = lines.next()?;
            let more = lines.count();
            Some(if more == 0 {
                first.to_owned()
            } else {
                format!("[{} lines in stdout.log] {first}", more + 1)
            })
        })
        .unwrap_or_else(|| "(no output)".to_owned());
    let why: String = why.chars().take(160).collect();
    Ok(Outcome::Failed(format!(
        "`{label}` exited {} — {why} · artifact: {}",
        output.status.code().unwrap_or(-1),
        display_relative(&ctx.root, &dir)
    )))
}

/// `process`, with environment variables set for the child.
///
/// A sibling rather than an extra parameter on [`process`]: every step calls
/// that one, and widening its signature would touch each of them. The failure
/// path is shared through [`report_failure`], so an artifact written by either
/// looks the same to somebody reading `target/xtask/`.
fn process_with_env(
    ctx: &Ctx,
    step: &str,
    program: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<Outcome> {
    let label = format!(
        "{}{program} {}",
        env.iter()
            .map(|(key, value)| format!("{key}={value} "))
            .collect::<String>(),
        args.join(" ")
    );
    let mut command = Command::new(program);
    command.args(args).current_dir(&ctx.root);
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command
        .output()
        .with_context(|| format!("spawn `{label}`"))?;
    if output.status.success() {
        return Ok(Outcome::Ok(label));
    }
    report_failure(ctx, step, &label, &output)
}

/// Write a failed step's artifact and name it in one line.
fn report_failure(
    ctx: &Ctx,
    step: &str,
    label: &str,
    output: &std::process::Output,
) -> Result<Outcome> {
    let dir = ctx.artifacts.join(step);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    fs::write(dir.join("command.txt"), format!("{label}\n"))?;
    fs::write(dir.join("stdout.log"), &output.stdout)?;
    fs::write(dir.join("stderr.log"), &output.stderr)?;
    // THE SIMULATION PRINTS ITS DIAGNOSIS ON STDOUT, not stderr: a failing seed
    // and its schedule go through `println!`. So the reason is looked for in
    // both, newest-last, rather than in stderr alone.
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let why = stderr
        .lines()
        .rev()
        .find(|candidate| !candidate.trim().is_empty())
        .or_else(|| {
            stdout
                .lines()
                .rev()
                .find(|candidate| candidate.contains("SIM_SEED=") || candidate.contains("failed"))
        })
        .unwrap_or("(no output)");
    let why: String = why.chars().take(160).collect();
    Ok(Outcome::Failed(format!(
        "`{label}` exited {} — {why} · artifact: {}",
        output.status.code().unwrap_or(-1),
        display_relative(&ctx.root, &dir)
    )))
}

/// Is `cargo <subcommand>` on PATH? Classified from the text, not the exit code
/// alone, exactly as `rust-supply-chain.mjs` does: cargo reports a missing
/// subcommand differently across versions.
fn cargo_subcommand_available(root: &Path, subcommand: &str) -> bool {
    let Ok(output) = Command::new("cargo")
        .args([subcommand, "--version"])
        .current_dir(root)
        .output()
    else {
        return false;
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if text.to_lowercase().contains("no such command") {
        return false;
    }
    output.status.success()
}

/// The workspace's own tests.
///
/// `cargo nextest run` when it is installed, `cargo test` otherwise. Which one
/// ran is in the step's line, because "the tests passed" means something
/// different under a runner that reports per-test timings and one that does
/// not.
///
/// **`local` runs the crates the change touches, plus their dependents; every
/// other profile runs the whole workspace** (hand-off 6.5, the owner's ruling
/// of 2026-10-15). `cargo xtask gate --profile local` took 290 to 500 s and
/// this step was nearly all of it. [`select`] decides which
/// crates, and the step says so loudly: a banner before its line naming every
/// crate that ran and why, a `NARROWED` prefix on the line itself (which is the
/// evidence row), and `selection.txt` beside the failure artifacts. What
/// narrowing cannot see — a read it did not derive — is caught by `pr`, which CI
/// runs on every pull request over the whole workspace.
///
/// **The narrowing is a nextest filter, not `-p`.** `cargo nextest run
/// --workspace -E 'package(=a) | package(=b)'` builds the same units the
/// `restore-drill` step and the whole-workspace run build; `-p a -p b` resolves
/// features for those packages alone, which is a different feature set, and
/// alternating the two measured 162 to 186 s of rebuild each way. Without
/// nextest there is no way to narrow without that cost, so the step runs the
/// whole workspace and says why.
///
/// **A narrowed run leaves the `restore_drill` binaries to the `restore-drill`
/// step**, which runs them by name later in the same gate run: they are
/// integration tests of `centraid-vault` and `centraid`, so a selection that
/// reaches either would otherwise run both drills twice (about a minute and a
/// half of CPU each time). `--lane test` keeps them, and `pr` and the
/// whole-workspace fallback are unchanged.
///
/// **It used to EXCLUDE `crates/sim` in the `local` profile** (D-1020-CL9) and
/// run it twice everywhere else — once here and once as a `sim` step — because
/// the deterministic simulation was #1020's primary sync proof and cost ~29 s
/// of the `local` loop. The simulation simulated SEATS, and there are none
/// (#1029 §1, §6): the crate, the step and the exclusion all go.
///
/// **nextest does not run doctests, so the doctests run after it** (#1047).
/// `cargo test --workspace` runs every lib's doctests after its test binaries;
/// `cargo nextest run` never does. There are none today (23 libraries, 0
/// doctests), and that is exactly when a runner swap drops coverage without
/// anybody seeing it: the first doctest written would be compiled by nobody. So
/// the nextest branch is followed by `cargo test --workspace --doc`, which
/// reuses the libraries nextest just built and runs what `cargo test` would
/// have. Both runners therefore run the same set of tests; what nextest changes
/// is that the ~150 test binaries run concurrently instead of one after another
/// (measured over one build on an 8-core Mac: 1763 passed and 7 ignored under
/// both; 240 s of test time back to back under `cargo test`, a 69 s run under
/// nextest).
fn run_tests(ctx: &Ctx) -> Result<Outcome> {
    if ctx.profile != Profile::Local {
        crate::model_pin::verify_recorded_adapters()?;
        return run_whole_workspace_tests(ctx);
    }
    if ctx.lane.as_deref() == Some("test") {
        crate::model_pin::verify_recorded_adapters()?;
    }
    let plan = select::for_local(&ctx.root);
    let banner = plan.describe();
    print!("{}", indent(&banner));
    let dir = ctx.artifacts.join("test");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("selection.txt"), &banner)?;
    if !plan.narrowed() {
        return run_whole_workspace_tests(ctx);
    }
    let Some(filter) = plan.filterset() else {
        return Ok(Outcome::Skipped(format!(
            "NARROWED to 0 of {} crates — nothing changed since {} is inside a crate, read by \
             one, or an input every crate shares. `cargo xtask gate --profile pr` runs the \
             whole workspace · selection: {}",
            plan.total,
            plan.base,
            display_relative(&ctx.root, &dir.join("selection.txt"))
        )));
    };
    if !cargo_subcommand_available(&ctx.root, "nextest") {
        println!(
            "        cargo-nextest is not installed, and narrowing without it would rebuild \
             the graph under a different feature set — running the WHOLE workspace instead. \
             `cargo install cargo-nextest --locked` turns the narrowing on"
        );
        return run_whole_workspace_tests(ctx);
    }
    let selected = plan.selected();
    // THE DRILLS RUN ONCE PER LOOP, NOT TWICE. `restore_drill` is an ordinary
    // integration test of `centraid-vault` and `centraid`, so a narrowed run
    // that selects either one would run both drills here and then again as the
    // `restore-drill` step that follows — about a minute and a half of CPU, and
    // the cost recorded as "the drills run twice per loop". The step
    // still runs them, by name, in this same gate run, so the promise is proved
    // on every loop exactly as before; only the duplicate goes. Asked for
    // alone (`--lane test`) the step keeps them, because nothing else will run
    // them then. `pr` and the whole-workspace fallback are untouched.
    let drills_elsewhere = ctx.lane.is_none();
    let expression = narrowed_expression(&filter, drills_elsewhere);
    let said = format!(
        "NARROWED to {} of {} crates ({}) since {} — pr runs all {}{}",
        selected.len(),
        plan.total,
        crate_list(&selected),
        plan.base,
        plan.total,
        if drills_elsewhere {
            "; the restore_drill binaries run once, in the restore-drill step"
        } else {
            ""
        }
    );
    let nextest = process(
        ctx,
        "test",
        "cargo",
        &[
            "nextest",
            "run",
            "--workspace",
            "-E",
            &expression,
            "--no-tests=warn",
        ],
    )?;
    let Outcome::Ok(nextest) = nextest else {
        return Ok(nextest);
    };
    match process(ctx, "test", "cargo", &["test", "--workspace", "--doc"])? {
        Outcome::Ok(doc) => Ok(Outcome::Ok(format!("{said} · {nextest}, then {doc}"))),
        other => Ok(other),
    }
}

/// The nextest filter a narrowed run passes: the selected crates, less the
/// drill binaries when the `restore-drill` step runs them.
fn narrowed_expression(filter: &str, drills_elsewhere: bool) -> String {
    if drills_elsewhere {
        format!("({filter}) & not binary(=restore_drill)")
    } else {
        filter.to_owned()
    }
}

/// The first few names, then a count: the full list is in the banner and in
/// `selection.txt`, and the evidence line has to stay one line.
fn crate_list(names: &[&str]) -> String {
    const SHOWN: usize = 6;
    let shown = names
        .iter()
        .take(SHOWN)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > SHOWN {
        format!("{shown}, … +{}", names.len() - SHOWN)
    } else {
        shown
    }
}

fn run_whole_workspace_tests(ctx: &Ctx) -> Result<Outcome> {
    if !cargo_subcommand_available(&ctx.root, "nextest") {
        return process(ctx, "test", "cargo", &["test", "--workspace"]);
    }
    // `--no-fail-fast` (#1191): a red run names every failing test, not only the
    // first. The step fails exactly as before; a fix round is then one round.
    let nextest = process(
        ctx,
        "test",
        "cargo",
        &["nextest", "run", "--workspace", "--no-fail-fast"],
    )?;
    let Outcome::Ok(nextest) = nextest else {
        return Ok(nextest);
    };
    match process(ctx, "test", "cargo", &["test", "--workspace", "--doc"])? {
        Outcome::Ok(doc) => Ok(Outcome::Ok(format!("{nextest}, then {doc}"))),
        other => Ok(other),
    }
}

/// `fault-door` — clause 9 over a REAL panic inside `call`.
///
/// One test, one extra compilation of `centraid-core` and `centraid-core-ffi`
/// under `debug-fault`. Narrowed to the one test name on purpose: the point is
/// the fault door, and re-running the other contract tests under a feature
/// they do not use would buy nothing and cost a link.
///
/// **`--workspace --features centraid-core-ffi/debug-fault`, NOT `-p`.** The
/// feature is the only thing that should differ from the `test` step's build,
/// and `-p centraid-core-ffi` also re-resolved every dependency's features for
/// that one package: 164 units rebuilt, 112-133 s on `ci-linux-x64-4c`. Under
/// the workspace's resolution the same command rebuilds four: `centraid-core`,
/// `centraid-core-ffi`, their build scripts and the `contract` binary. Only
/// `crates/core-ffi` has a `contract` target, and the feature is still off in
/// every other step, because it is named here and nowhere else.
fn run_fault_door(ctx: &Ctx) -> Result<Outcome> {
    process(
        ctx,
        "fault-door",
        "cargo",
        &[
            "test",
            "--workspace",
            "--features",
            "centraid-core-ffi/debug-fault",
            "--test",
            "contract",
            "a_real_panic_inside_call_poisons_the_handle_through_the_abi",
        ],
    )
}

fn run_prompt_injection(ctx: &Ctx) -> Result<Outcome> {
    process(
        ctx,
        "prompt-injection",
        "cargo",
        &["test", "-p", "centraid-assist", "--test", "injection"],
    )
}

fn run_model_record(ctx: &Ctx) -> Result<Outcome> {
    crate::model_pin::verify_recorded_adapters()?;
    process_with_env(
        ctx,
        "model-record",
        "cargo",
        &["test", "-p", "centraid-assist", "--test", "model_record"],
        &[("CENTRAID_RELEASE_RECORD", "0")],
    )
}

fn run_rules(ctx: &Ctx) -> Result<Outcome> {
    let reports = rules::all(&ctx.root);
    let findings: usize = reports.iter().map(|report| report.findings.len()).sum();
    let applied = reports
        .iter()
        .filter(|report| matches!(report.state, rules::RuleState::Applied(_)))
        .count();
    let pending = reports.len() - applied;
    let block = rules::findings_block(&reports);
    if findings == 0 {
        print!("{}", indent(&block));
        return Ok(Outcome::Ok(format!(
            "{applied} rule(s) applied, {pending} pending their subject"
        )));
    }
    let dir = ctx.artifacts.join("rules");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("findings.txt"), &block)?;
    print!("{}", indent(&block));
    Ok(Outcome::Failed(format!(
        "{findings} structural finding(s) · artifact: {}",
        display_relative(&ctx.root, &dir)
    )))
}

/// `registry` — every kind declares every promise of app-plane §8; every action has an inverse or
/// asks first and is reached from chat; every read passes its authorizer and its plan gate. The
/// two test binaries of `crates/domain`, named across the workspace for the reason `restore-drill`
/// names its own: the same feature resolution the `test` step warmed.
fn run_registry(ctx: &Ctx) -> Result<Outcome> {
    let outcome = process(
        ctx,
        "registry",
        "cargo",
        &[
            "test",
            "--workspace",
            "--test",
            "kind_action_registry",
            "--test",
            "read_registry",
        ],
    )?;
    if !matches!(outcome, Outcome::Ok(_)) {
        return Ok(outcome);
    }
    Ok(Outcome::Ok(
        "every kind keeps its promises, every action has an inverse or asks first and chat \
         reaches it, every read passes its plan"
            .to_owned(),
    ))
}

/// `doc-links` — every relative markdown link and in-repo anchor resolves.
/// What it checks, skips and why is the module doc of [`doc_links`].
fn run_doc_links(ctx: &Ctx) -> Result<Outcome> {
    let report = doc_links::check(&ctx.root)?;
    if report.findings.is_empty() {
        return Ok(Outcome::Ok(format!(
            "every link resolves — {}",
            report.summary()
        )));
    }
    let block = report.block();
    let dir = ctx.artifacts.join("doc-links");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("findings.txt"), &block)?;
    print!("{}", indent(&block));
    Ok(Outcome::Failed(format!(
        "{} broken link(s) · artifact: {}",
        report.findings.len(),
        display_relative(&ctx.root, &dir)
    )))
}

/// The schema's compatibility promise (#1020 Compatibility, D-1020-C5).
///
/// Two commands, and the second one runs more than once. `buf lint` over both
/// modules, then `buf breaking` against the PR base **and against every
/// released tag inside the version window** — `N = 3` minors, open question 4 —
/// because the promise #1020 makes is to installs that update on their own
/// schedule — a phone and the laptop's gateway — and one in the field is
/// running a TAG, not the PR base. Checking
/// only the previous commit would let a field be renamed in two commits and
/// pass both.
///
/// Required in CI, loud-skipped locally, same posture as `deny`.
///
/// One case needs naming or it looks like a hole: when the BASE carries no
/// `.proto` files at all, buf exits non-zero with `had no .proto files`. That is
/// this step's answer on the commit that introduces the schema, and there is
/// nothing there to break — so it is reported as a pass whose line SAYS the base
/// was empty. It stops happening the moment `main` carries the tree, and the
/// alternative (failing) would make the schema's first commit unmergeable.
fn run_buf(ctx: &Ctx) -> Result<Outcome> {
    const INSTALL: &str = "install the pinned buf release (gate.yml does): curl -sSL https://github.com/bufbuild/buf/releases/download/v1.61.0/buf-Linux-x86_64 -o ~/.local/bin/buf && chmod +x ~/.local/bin/buf";
    const SUBDIR: &str = "subdir=crates/api-proto/proto";

    if !ctx.root.join("buf.yaml").is_file() {
        return Ok(Outcome::Skipped(
            "no buf.yaml — the schema workspace lands in wave 2 lane C (#1020)".to_owned(),
        ));
    }
    if !binary_available("buf") {
        if ctx.ci {
            return Ok(Outcome::Failed(format!(
                "`buf` is not on PATH and this is CI, where the workflow installs it — a missing binary here is an infrastructure failure, not a skip. {INSTALL}"
            )));
        }
        return Ok(Outcome::Skipped(format!(
            "`buf` is not on PATH — the lint rules and the COMPATIBILITY PROMISE of centraid.core.v1 were NOT checked. {INSTALL}"
        )));
    }

    if let Outcome::Failed(detail) = process(ctx, "buf", "buf", &["lint"])? {
        return Ok(Outcome::Failed(detail));
    }

    if let Err(detail) = verify_buf_compatibility_scope(ctx) {
        return Ok(Outcome::Failed(format!(
            "Buf compatibility-scope regression: {detail}"
        )));
    }

    let mut against: Vec<String> = vec![format!(".git#branch=main,{SUBDIR}")];
    let tags = window_tags(&ctx.root);
    for tag in &tags {
        against.push(format!(".git#tag={tag},{SUBDIR}"));
    }

    let mut empty_bases = 0usize;
    for base in &against {
        // THE BASE IS READ UNDER TODAY'S MODULE LAYOUT (`--against-config`): a
        // base whose `buf.yaml` split the tree into a different number of
        // modules cannot be paired image for image, and buf refuses the
        // comparison outright. The rules are the same WIRE_JSON either way;
        // only the module boundaries are taken from this commit (#1135, when
        // `centraid.screen.v1` and its second module were deleted).
        let outcome = process(
            ctx,
            "buf",
            "buf",
            &[
                "breaking",
                "--against",
                base,
                "--against-config",
                "buf.yaml",
            ],
        )?;
        if let Outcome::Failed(detail) = outcome {
            if base_carries_no_schema(ctx, "buf") {
                empty_bases += 1;
                continue;
            }
            return Ok(Outcome::Failed(format!(
                "buf breaking against {base}: {detail}"
            )));
        }
    }

    let window = if tags.is_empty() {
        "0 tags in window (no `v*` tag exists yet for v1)".to_owned()
    } else {
        format!("{} tag(s) in window: {}", tags.len(), tags.join(", "))
    };
    let empty = if empty_bases == 0 {
        String::new()
    } else {
        format!(
            " — {empty_bases} base(s) carry no .proto files yet, so there was nothing there to break"
        )
    };
    Ok(Outcome::Ok(format!(
        "buf lint + breaking against {} base(s): main, {window}{empty}",
        against.len()
    )))
}

/// Exercise the checked-in Buf configuration against synthetic module trees. Process-lifetime fields may be removed without reservations, while
/// the persisted notification cache must reserve both name and number. Other
/// WIRE_JSON protections must still reject changing a retained field's meaning.
fn verify_buf_compatibility_scope(ctx: &Ctx) -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("centraid-buf-scope-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&root).map_err(|error| format!("create fixture root: {error}"))?;
    let result = (|| {
        let base = root.join("base");
        write_buf_fixture(&ctx.root, &base)?;

        let process_delete = root.join("process-delete");
        write_buf_fixture(&ctx.root, &process_delete)?;
        replace_once(
            &process_delete.join("crates/api-proto/proto/centraid/core/v1/room.proto"),
            "  string value = 1;",
            "",
        )?;
        let output = buf_breaking(&process_delete, &base)?;
        if !output.status.success() {
            return Err(format!(
                "unreserved process-only ProcessFixture.value removal was rejected: {}",
                output_text(&output)
            ));
        }

        let persisted_delete = root.join("persisted-delete");
        write_buf_fixture(&ctx.root, &persisted_delete)?;
        replace_once(
            &persisted_delete.join("crates/api-proto/proto/centraid/core/v1/notify_screens.proto"),
            "  bool value = 1;",
            "",
        )?;
        let output = buf_breaking(&persisted_delete, &base)?;
        let text = output_text(&output);
        if output.status.success()
            || !text.contains("notify_screens.proto")
            || !text.contains("without reserving the name \"value\"")
            || !text.contains("without reserving the number \"1\"")
        {
            return Err(format!(
                "persisted PersistedFixture.value deletion did not fail with both reservation findings: {text}"
            ));
        }

        let process_reuse = root.join("process-reuse");
        write_buf_fixture(&ctx.root, &process_reuse)?;
        replace_once(
            &process_reuse.join("crates/api-proto/proto/centraid/core/v1/room.proto"),
            "  string value = 1;",
            "  int32 replacement = 1;",
        )?;
        let output = buf_breaking(&process_reuse, &base)?;
        let text = output_text(&output);
        if output.status.success()
            || !text.contains("changed name from \"value\" to \"replacement\"")
            || !text.contains("changed type from \"string\" to \"int32\"")
            || !text.contains("changed option \"json_name\"")
        {
            return Err(format!(
                "process-only deletion scope failed to retain field meaning checks: {text}"
            ));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&root);
    result
}

fn write_buf_fixture(repository: &Path, destination: &Path) -> Result<(), String> {
    let proto = destination.join("crates/api-proto/proto/centraid/core/v1");
    fs::create_dir_all(&proto).map_err(|error| error.to_string())?;
    fs::copy(repository.join("buf.yaml"), destination.join("buf.yaml"))
        .map_err(|error| format!("copy buf.yaml: {error}"))?;
    for (file, message) in [
        (
            "room.proto",
            "message ProcessFixture {\n  string value = 1;\n}\n",
        ),
        (
            "notify_screens.proto",
            "message PersistedFixture {\n  bool value = 1;\n}\n",
        ),
    ] {
        fs::write(
            proto.join(file),
            format!("syntax = \"proto3\";\npackage centraid.core.v1;\n{message}"),
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn replace_once(path: &Path, before: &str, after: &str) -> Result<(), String> {
    let source =
        fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    if source.matches(before).count() != 1 {
        return Err(format!(
            "expected one fixture occurrence of {before:?} in {}",
            path.display()
        ));
    }
    fs::write(path, source.replacen(before, after, 1))
        .map_err(|error| format!("write {}: {error}", path.display()))
}

fn buf_breaking(candidate: &Path, base: &Path) -> Result<std::process::Output, String> {
    Command::new("buf")
        .args([
            "breaking",
            "--against",
            base.to_str()
                .ok_or_else(|| "non-UTF8 fixture path".to_owned())?,
            "--against-config",
            base.join("buf.yaml")
                .to_str()
                .ok_or_else(|| "non-UTF8 config path".to_owned())?,
        ])
        .current_dir(candidate)
        .output()
        .map_err(|error| format!("run buf breaking: {error}"))
}

fn output_text(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The last `N = 3` minor releases, newest first — the version window from
/// #1020's Compatibility section (open question 4). Tags are `v<major>.<minor>.
/// <patch>`; one tag per minor, the highest patch, because an install in the
/// field runs the newest patch of its minor.
fn window_tags(root: &Path) -> Vec<String> {
    const WINDOW: usize = 3;
    let Ok(output) = Command::new("git")
        .args(["tag", "--list", "v*"])
        .current_dir(root)
        .output()
    else {
        return Vec::new();
    };
    let mut minors: Vec<((u32, u32), (u32, String))> = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let tag = line.trim();
        let Some(rest) = tag.strip_prefix('v') else {
            continue;
        };
        // A prerelease or build suffix is not a released tag.
        if rest.contains('-') || rest.contains('+') {
            continue;
        }
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() != 3 {
            continue;
        }
        let Ok(major) = parts[0].parse::<u32>() else {
            continue;
        };
        let Ok(minor) = parts[1].parse::<u32>() else {
            continue;
        };
        let Ok(patch) = parts[2].parse::<u32>() else {
            continue;
        };
        match minors
            .iter_mut()
            .find(|(series, _)| *series == (major, minor))
        {
            Some((_, held)) if held.0 < patch => *held = (patch, tag.to_owned()),
            Some(_) => {}
            None => minors.push(((major, minor), (patch, tag.to_owned()))),
        }
    }
    minors.sort_by(|left, right| right.0.cmp(&left.0));
    minors
        .into_iter()
        .take(WINDOW)
        .map(|(_, (_, tag))| tag)
        .collect()
}

/// Did the LAST `buf` failure say the base had no `.proto` files? Read off the
/// artifact the step just wrote, so the classification is over what buf actually
/// printed and not over a guess about the tree.
fn base_carries_no_schema(ctx: &Ctx, step: &str) -> bool {
    let dir = ctx.artifacts.join(step);
    for name in ["stderr.log", "stdout.log"] {
        if let Ok(text) = fs::read_to_string(dir.join(name))
            && text.contains("had no .proto files")
        {
            return true;
        }
    }
    false
}

/// The Rust supply chain. Required in CI (the workflow installs the binary, so
/// a missing one there is infrastructure failure), loud-skipped locally.
fn run_deny(ctx: &Ctx) -> Result<Outcome> {
    const INSTALL: &str = "cargo install cargo-deny --locked";
    if cargo_subcommand_available(&ctx.root, "deny") {
        return process(
            ctx,
            "deny",
            "cargo",
            &["deny", "--all-features", "--config", "deny.toml", "check"],
        );
    }
    if ctx.ci {
        return Ok(Outcome::Failed(format!(
            "cargo-deny is not on PATH and this is CI, where the workflow installs it — a missing binary here is an infrastructure failure, not a skip. `{INSTALL}`"
        )));
    }
    Ok(Outcome::Skipped(format!(
        "cargo-deny is not on PATH — licences, banned crates and unknown registries were NOT checked. `{INSTALL}`"
    )))
}

/// Is `program` on PATH? Spawn success is the signal, not exit status: some of
/// these tools spell their version flag differently and one of them exits
/// non-zero for it, but only a missing binary fails to spawn at all.
fn binary_available(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

/// An external binary the repo pins but does not vendor. Required in CI, where
/// the workflow installs it; loud-skipped locally with the install command.
/// Same three-outcomes-and-no-fourth contract as `deny`.
fn external(
    ctx: &Ctx,
    step: &str,
    program: &str,
    args: &[&str],
    covers: &str,
    install: &str,
) -> Result<Outcome> {
    if binary_available(program) {
        return process(ctx, step, program, args);
    }
    Ok(missing_binary(ctx, program, covers, install))
}

/// The verdict for an external binary that is not installed: an infrastructure
/// failure in CI (the workflow installs it) and a loud skip locally. Shared with
/// the steps that cannot go through `external` because they classify their own
/// report rather than their exit code.
fn missing_binary(ctx: &Ctx, program: &str, covers: &str, install: &str) -> Outcome {
    if ctx.ci {
        return Outcome::Failed(format!(
            "`{program}` is not on PATH and this is CI, where the workflow installs it — a missing binary here is an infrastructure failure, not a skip. {install}"
        ));
    }
    Outcome::Skipped(format!(
        "`{program}` is not on PATH — {covers} was NOT checked. {install}"
    ))
}

/// The shape of CI itself: every third-party action SHA-pinned
/// ([`ci::action_pins`]), and actionlint over workflow syntax and expressions.
fn run_ci_policy(ctx: &Ctx) -> Result<Outcome> {
    let pins = verdict(ctx, "ci-policy", ci::action_pins(&ctx.root)?)?;
    if !matches!(pins, Outcome::Ok(_)) {
        return Ok(pins);
    }
    let linted = external(
        ctx,
        "ci-policy",
        "actionlint",
        &["-color"],
        "workflow syntax and expressions",
        "install the pinned release from github.com/rhysd/actionlint (gate.yml does)",
    )?;
    Ok(match (pins, linted) {
        (Outcome::Ok(pinned), Outcome::Ok(_)) => Outcome::Ok(format!("{pinned} + actionlint")),
        (_, other) => other,
    })
}

fn run_release_build(ctx: &Ctx) -> Result<Outcome> {
    let built = process(
        ctx,
        "release-build",
        "cargo",
        &["build", "-p", "centraid-core-ffi", "--release"],
    )?;
    if !matches!(built, Outcome::Ok(_)) {
        return Ok(built);
    }
    // THE DEBUG-ONLY LOADERS CANNOT SHIP (#1188): a test that runs only under a release profile
    // proves nothing here, so the release build's own outputs are searched for their names.
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| ctx.root.join("target"), PathBuf::from);
    let gaps = crate::dev_paths::source_gaps(&ctx.root);
    if !gaps.is_empty() {
        return Ok(Outcome::Failed(gaps.join("; ")));
    }
    Ok(
        match crate::dev_paths::release_verdict(&target.join("release")) {
            Ok(said) => Outcome::Ok(said),
            Err(why) => Outcome::Failed(why),
        },
    )
}

fn is_site_path(path: &str) -> bool {
    if path.starts_with("docs/")
        || path.starts_with("contracts/schema/")
        || path.starts_with(".github/actions/")
        || path.starts_with(".githooks/")
    {
        return true;
    }
    if matches!(path, "package.json" | "wrangler.json" | "wrangler.jsonc") {
        return true;
    }
    if let Some(rest) = path.strip_prefix("scripts/") {
        let first = rest.split('/').next().unwrap_or("");
        if first.ends_with("-site") {
            return true;
        }
    }
    false
}

fn changed_paths_from_name_status_z(output: &[u8]) -> Vec<String> {
    let mut records = output.split(|byte| *byte == 0);
    let mut paths = Vec::new();
    while let Some(status) = records.next() {
        if status.is_empty() {
            continue;
        }
        let status = String::from_utf8_lossy(status);
        let count = if status.starts_with('R') || status.starts_with('C') {
            2
        } else {
            1
        };
        for _ in 0..count {
            if let Some(path) = records.next() {
                paths.push(String::from_utf8_lossy(path).into_owned());
            }
        }
    }
    paths
}

fn changed_paths_from_status_z(output: &[u8]) -> Vec<String> {
    let mut records = output.split(|byte| *byte == 0);
    let mut paths = Vec::new();
    while let Some(record) = records.next() {
        let record = String::from_utf8_lossy(record);
        if record.len() < 4 {
            continue;
        }
        let status = &record[..2];
        paths.push(record[3..].to_owned());
        if (status.contains('R') || status.contains('C'))
            && let Some(previous) = records.next()
        {
            paths.push(String::from_utf8_lossy(previous).into_owned());
        }
    }
    paths
}

fn sites_changed(root: &Path) -> Option<bool> {
    let base = ["origin/main", "main", "origin/master", "master"]
        .iter()
        .find_map(|candidate| {
            let out = Command::new("git")
                .args(["merge-base", "HEAD", candidate])
                .current_dir(root)
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            (!sha.is_empty()).then_some(sha)
        })?;
    let diff = Command::new("git")
        .args([
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            &format!("{base}...HEAD"),
        ])
        .current_dir(root)
        .output()
        .ok()?;
    if !diff.status.success() {
        return None;
    }
    if changed_paths_from_name_status_z(&diff.stdout)
        .iter()
        .any(|path| is_site_path(path))
    {
        return Some(true);
    }
    let status = Command::new("git")
        .args(["status", "--porcelain=v1", "-z"])
        .current_dir(root)
        .output()
        .ok()?;
    if status.status.success()
        && changed_paths_from_status_z(&status.stdout)
            .iter()
            .any(|path| is_site_path(path))
    {
        return Some(true);
    }
    Some(false)
}

fn run_sites(ctx: &Ctx) -> Result<Outcome> {
    if ctx.profile == Profile::Pr
        && ctx.lane.as_deref() != Some("sites")
        && sites_changed(&ctx.root) == Some(false)
    {
        return Ok(Outcome::Skipped(
            "no site source, schema, package or build-action changes; run `cargo xtask gate --profile pr --lane sites` to force".to_owned(),
        ));
    }
    process(
        ctx,
        "sites",
        "sh",
        &["-c", "bun run docs:build && bun run docs:smoke"],
    )
}

/// A `ci::Verdict` as a step outcome, with the findings written to the step's
/// artifact directory and printed — the same shape `run_rules` uses, so a
/// finding is never only in an exit code.
fn verdict(ctx: &Ctx, step: &str, result: ci::Verdict) -> Result<Outcome> {
    if result.ok {
        return Ok(Outcome::Ok(result.line));
    }
    let dir = ctx.artifacts.join(step);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("findings.txt"), result.findings.join("\n"))?;
    for finding in &result.findings {
        println!("        {finding}");
    }
    Ok(Outcome::Failed(format!(
        "{} · artifact: {}",
        result.line,
        display_relative(&ctx.root, &dir)
    )))
}

// ---------------------------------------------------------------------------
// Small shared helpers
// ---------------------------------------------------------------------------

fn display_relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn indent(block: &str) -> String {
    block
        .lines()
        .map(|entry| format!("        {entry}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn names(profile: Profile) -> Vec<&'static str> {
        steps(profile).into_iter().map(|entry| entry.name).collect()
    }

    #[test]
    fn pre_commit_reports_a_scanner_failure_instead_of_treating_it_as_no_match() {
        let fixture = tempfile::tempdir().expect("fixture");
        let root = fixture.path().join("repo");
        let bin = fixture.path().join("bin");
        std::fs::create_dir_all(root.join(".githooks")).expect("hook dir");
        std::fs::create_dir_all(&bin).expect("fake bin");
        std::fs::write(root.join("content.txt"), "ordinary text\n").expect("staged file");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.githooks/pre-commit"),
            root.join(".githooks/pre-commit"),
        )
        .expect("copy hook");
        std::fs::write(
            bin.join("git"),
            "#!/bin/sh\ncase \"$1 $2\" in\n  'rev-parse --show-toplevel') printf '%s\\n' \"$HOOK_ROOT\" ;;\n  'diff --cached') printf 'content.txt\\n' ;;\n  *) exit 2 ;;\nesac\n",
        )
        .expect("fake git");
        std::fs::write(bin.join("grep"), "#!/bin/sh\nexit 2\n").expect("failing grep");
        for command in [bin.join("git"), bin.join("grep")] {
            let mut permissions = std::fs::metadata(&command).expect("metadata").permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(command, permissions).expect("executable");
        }

        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = Command::new("sh")
            .arg(root.join(".githooks/pre-commit"))
            .env("HOOK_ROOT", &root)
            .env("PATH", path)
            .output()
            .expect("run the hook with a failing scanner");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "scanner failure was swallowed");
        assert!(stderr.contains("grep could not compile"), "{stderr}");
        assert!(
            stderr.contains("grep could not scan content.txt"),
            "{stderr}"
        );
    }

    #[test]
    fn site_gate_tracks_every_build_input_and_both_rename_paths() {
        for path in [
            "docs/start/index.mdx",
            "contracts/schema/vault-ddl.sql",
            "scripts/docs-site/build.mjs",
            "package.json",
            "wrangler.jsonc",
            ".github/actions/setup/action.yml",
            ".githooks/pre-commit",
        ] {
            assert!(is_site_path(path), "missed site build input {path}");
        }
        for path in ["crates/domain/src/lib.rs", "scripts/install-gateway.sh"] {
            assert!(!is_site_path(path), "unexpected site input {path}");
        }

        let paths = changed_paths_from_name_status_z(
            b"R100\0old name.txt\0scripts/docs-site/na\xc3\xafve page.mjs\0M\0package.json\0",
        );
        assert_eq!(
            paths,
            [
                "old name.txt",
                "scripts/docs-site/naïve page.mjs",
                "package.json"
            ]
        );
        assert!(paths.iter().any(|path| is_site_path(path)));
    }

    #[test]
    fn porcelain_rename_detection_keeps_both_paths_with_unicode_and_spaces() {
        let paths = changed_paths_from_status_z(
            b"R  scripts/docs-site/new page.mjs\0old source.mjs\0 M package.json\0",
        );
        assert_eq!(
            paths,
            [
                "scripts/docs-site/new page.mjs",
                "old source.mjs",
                "package.json"
            ]
        );
        assert!(paths.iter().any(|path| is_site_path(path)));
    }

    #[test]
    fn remote_gateway_bootstrap_requires_a_commit_and_fetches_only_that_commit() {
        let root = tempfile::tempdir().expect("fixture");
        let script = root.path().join("install-gateway.sh");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install-gateway.sh"),
            &script,
        )
        .expect("copy installer");
        let bin = root.path().join("bin");
        fs::create_dir_all(&bin).expect("bin");
        let curl = bin.join("curl");
        fs::write(
            &curl,
            r##"#!/bin/sh
out=
url=
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    *) url="$1"; shift ;;
  esac
done
printf '%s\n' "$url" > "$CURL_URL_LOG"
cat > "$out" <<'INSTALL'
#!/bin/sh
printf 'pinned-installer:%s\n' "$*"
INSTALL
"##,
        )
        .expect("write curl fixture");
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755))
            .expect("make curl executable");
        let log = root.path().join("url.txt");
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );

        for reference in ["", "main", "v1.2.3", "0123456789abcdef"] {
            let mut command = Command::new("bash");
            command
                .arg(&script)
                .env("PATH", &path)
                .env("CURL_URL_LOG", &log);
            if !reference.is_empty() {
                command.env("CENTRAID_REF", reference);
            }
            let output = command.output().expect("run remote bootstrap");
            assert!(
                !output.status.success(),
                "reference {reference:?} must be refused"
            );
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains("immutable 40-character commit SHA"),
                "reference {reference:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        assert!(!log.exists(), "invalid refs must not invoke curl");

        let sha = "0123456789abcdef0123456789abcdef01234567";
        let output = Command::new("bash")
            .arg(&script)
            .arg("--version")
            .arg("v1.2.3")
            .env("PATH", &path)
            .env("CURL_URL_LOG", &log)
            .env("CENTRAID_REF", sha)
            .output()
            .expect("run pinned bootstrap");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read_to_string(&log).expect("curl URL"),
            format!(
                "https://raw.githubusercontent.com/srikanth235/centraid/{sha}/deploy/vps/install.sh\n"
            )
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("pinned-installer:--version v1.2.3"),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }

    #[test]
    fn demo_vault_refuses_unmarked_data_and_symlink_targets_without_deleting_them() {
        let fixture = tempfile::tempdir().expect("fixture");
        let staging = fixture.path().join("stage");
        let demo = staging.join("demo-vault");
        fs::create_dir_all(&demo).expect("demo directory");
        let sentinel = demo.join("member-data.txt");
        fs::write(&sentinel, "keep me").expect("sentinel");
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mobile/scripts/demo-vault.sh");

        let output = Command::new("bash")
            .arg(&script)
            .arg("both")
            .env("CENTRAID_DEMO_DIR", &staging)
            .output()
            .expect("run against unmarked data");
        assert!(!output.status.success(), "unmarked data must be refused");
        assert_eq!(
            fs::read_to_string(&sentinel).expect("data remains"),
            "keep me"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("unmarked data"));

        let outside = fixture.path().join("outside");
        fs::create_dir_all(&outside).expect("outside");
        let outside_file = outside.join("member-data.txt");
        fs::write(&outside_file, "also keep me").expect("outside sentinel");
        fs::remove_dir_all(&demo).expect("remove test dir");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &demo).expect("symlink demo target");
        let output = Command::new("bash")
            .arg(&script)
            .arg("ios")
            .env("CENTRAID_DEMO_DIR", &staging)
            .output()
            .expect("run against symlink data");
        assert!(!output.status.success(), "symlink data must be refused");
        assert_eq!(
            fs::read_to_string(&outside_file).expect("outside data remains"),
            "also keep me"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("symlink"));
    }

    /// Run `git` in a throwaway tree; the untracked-file rule is asserted over
    /// a repository built for the purpose, not over whatever this one holds.
    fn git(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .expect("spawn git");
        assert!(status.success(), "git {args:?} failed");
    }

    /// THE HOLE THIS CLOSES: an emitter's NEW file is invisible to `git diff`.
    /// It is found while untracked, named, and not found once the author has
    /// staged it — and a file `.gitignore` names is never drift.
    #[test]
    fn a_new_untracked_file_under_an_emitted_path_is_drift() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        git(root, &["init", "--quiet"]);
        fs::create_dir_all(root.join("design")).unwrap();
        fs::create_dir_all(root.join("other")).unwrap();
        fs::write(root.join(".gitignore"), "design/build/\n").unwrap();
        fs::write(root.join("design/known.json"), "{}").unwrap();
        git(root, &["add", "-A"]);

        assert_eq!(
            untracked_files(root, &["design"]).unwrap(),
            Vec::<String>::new()
        );

        fs::write(root.join("design/emitted-new.json"), "{}").unwrap();
        fs::create_dir_all(root.join("design/build")).unwrap();
        fs::write(root.join("design/build/out.json"), "{}").unwrap();
        fs::write(root.join("other/elsewhere.json"), "{}").unwrap();
        let found = untracked_files(root, &["design"]).unwrap();
        assert_eq!(
            found,
            ["design/emitted-new.json"],
            "ignored and out-of-scope files are not drift"
        );

        git(root, &["add", "design/emitted-new.json"]);
        assert!(untracked_files(root, &["design"]).unwrap().is_empty());
    }

    #[test]
    fn the_untracked_failure_names_the_files() {
        let few = untracked_message(&["design/a.json".to_owned()], &["copy", "design"]);
        assert!(few.contains("design/a.json"), "{few}");
        assert!(few.contains("copy design"), "{few}");
        let many: Vec<String> = (0..11).map(|n| format!("mobile/f{n}.swift")).collect();
        let long = untracked_message(&many, &["mobile"]);
        assert!(long.contains("mobile/f0.swift"), "{long}");
        assert!(long.contains("(+3 more)"), "{long}");
        assert!(!long.contains("mobile/f10.swift"), "{long}");
    }

    /// The `pr` profile carries no simulation step.
    ///
    /// It used to assert `sim` as well — #1020's primary sync proof, 25 seeds
    /// on every PR. The simulation simulated SEATS and is deleted with them
    /// (#1029 §1). `call-budget` and `search-budget` stood here too and are
    /// removed by the owner's ruling of 2026-11-04: no gate step is a
    /// wall-clock verdict, so the test asserts that none came back.
    #[test]
    fn no_profile_carries_a_simulation_or_a_timing_budget_step() {
        for profile in [Profile::Local, Profile::Pr, Profile::Nightly] {
            let listed = names(profile);
            for banned in ["sim", "sim-nightly", "call-budget", "search-budget"] {
                assert!(
                    !listed.contains(&banned),
                    "`{banned}` came back into the `{}` profile",
                    profile.name()
                );
            }
        }
    }

    #[test]
    fn backup_sim_selects_only_the_nightly_step() {
        let selected = select(Profile::Nightly, Some("backup-sim")).expect("sim lane");
        assert_eq!(
            selected.iter().map(|step| step.name).collect::<Vec<_>>(),
            ["backup-sim"]
        );
        for profile in [Profile::Local, Profile::Pr, Profile::MobileJvm] {
            assert!(select(profile, Some("backup-sim")).is_err());
        }
    }

    #[test]
    fn backup_volume_selects_only_the_nightly_step() {
        let selected = select(Profile::Nightly, Some("backup-volume")).expect("volume lane");
        assert_eq!(
            selected.iter().map(|step| step.name).collect::<Vec<_>>(),
            ["backup-volume"]
        );
        for profile in [Profile::Local, Profile::Pr, Profile::MobileJvm] {
            assert!(select(profile, Some("backup-volume")).is_err());
        }
    }

    /// The CI-policy and contract steps run on every pull request.
    #[test]
    fn pr_carries_the_ci_policy_and_buf_steps() {
        let pr = names(Profile::Pr);
        for required in ["ci-policy", "buf"] {
            assert!(
                pr.contains(&required),
                "`{required}` missing from pr: {pr:?}"
            );
        }
    }

    /// A narrowed run does not run the drills twice, and `--lane test` still
    /// runs them because then nothing else will.
    #[test]
    fn a_narrowed_run_leaves_the_drills_to_their_own_step() {
        assert_eq!(
            narrowed_expression("package(=a) | package(=b)", true),
            "(package(=a) | package(=b)) & not binary(=restore_drill)"
        );
        assert_eq!(
            narrowed_expression("package(=a)", false),
            "package(=a)",
            "asked for alone, the test step keeps the drills"
        );
    }

    /// The cheap steps, and the ORDER, which is load-bearing for one of them.
    ///
    /// `restore-drill` joined them in #1029 W5-4 and sits AFTER `test`
    /// deliberately: `test` builds every test target in the workspace, so the
    /// drill's own binaries are warm by the time this step runs and it costs
    /// about a second and a half instead of the three minutes a cold build of
    /// its two targets would. A drill placed before `test` would put a compile
    /// on the loop's critical path and read as a slow drill.
    #[test]
    fn focused_suites_run_only_in_the_narrowed_local_profile() {
        assert_eq!(
            names(Profile::Local),
            [
                "fmt",
                "clippy",
                "test",
                "rules",
                "doc-links",
                "restore-drill",
                "registry",
                "prompt-injection",
                "model-record"
            ]
        );
        for profile in [Profile::Pr, Profile::Nightly] {
            let listed = names(profile);
            for duplicate in [
                "restore-drill",
                "registry",
                "prompt-injection",
                "model-record",
            ] {
                assert!(!listed.contains(&duplicate));
            }
        }
    }

    /// The version window is the last three MINORS, one tag each (the highest
    /// patch), newest first — and a prerelease is not a released tag. The
    /// arithmetic is pinned with a table because #1020's promise is to installs
    /// running a tag, and a window that silently picked three patches of one
    /// minor would check one release three times.
    #[test]
    fn the_window_is_three_minors_at_their_highest_patch() {
        let root = crate::testing::fixture_dir("buf-window");
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git runs")
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "--quiet"]);
        git(&[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "base",
        ]);
        for tag in [
            "v1.0.0",
            "v1.1.0",
            "v1.1.4",
            "v1.2.0",
            "v1.3.0",
            "v1.3.1",
            "v2.0.0-rc.1",
            "vnope",
        ] {
            git(&["tag", tag]);
        }
        assert_eq!(window_tags(&root), ["v1.3.1", "v1.2.0", "v1.1.4"]);
    }

    /// A `--lane` name that matches nothing is an ERROR. A lane filter that
    /// silently selected zero steps would report PASS over an empty run, which
    /// is the one verdict `gate.rs` exists to make impossible.
    #[test]
    fn an_unknown_lane_name_is_refused_rather_than_running_nothing() {
        let root = crate::testing::fixture_dir("buf-absent");
        let _ = root;
        let error = select(Profile::Nightly, Some("no-such-lane")).expect_err("must refuse");
        let text = format!("{error:#}");
        assert!(text.contains("--lane no-such-lane names no step"), "{text}");
        assert!(text.contains("backup-volume"), "{text}");
        assert_eq!(select(Profile::Local, Some("fmt")).unwrap().len(), 1);
        assert!(select(Profile::Pr, Some("backup-volume")).is_err());
    }

    /// A REAL step of ANOTHER profile selects where it exists and is refused
    /// with THAT PROFILE'S step list where it does not.
    ///
    /// A refusal must be ACTIONABLE: one that does not name the profile's own
    /// steps lets a stale binary scanning another worktree look like a filter
    /// bug (#1020 wave 3 lane F finding 1; the stale binary is `repo_root`'s,
    /// `tests/repo_root.rs`).
    #[test]
    fn a_step_of_another_profile_is_refused_with_this_profiles_own_step_names() {
        // The backup volume sweep runs only in nightly.
        assert_eq!(
            select(Profile::Nightly, Some("backup-volume"))
                .expect("a nightly step")
                .iter()
                .map(|step| step.name)
                .collect::<Vec<_>>(),
            ["backup-volume"]
        );
        // …and the refusal from `local` names `local` and lists every step
        // `local` really has, so the next person does not read this file to
        // find out what to type.
        let error = select(Profile::Local, Some("backup-volume")).expect_err("must refuse");
        let text = format!("{error:#}");
        assert!(text.contains("the `local` profile"), "{text}");
        for real in steps(Profile::Local) {
            assert!(
                text.contains(real.name),
                "the refusal must name `{}`: {text}",
                real.name
            );
        }
    }

    #[test]
    fn the_buf_step_skips_loudly_before_the_schema_lands() {
        let root = crate::testing::fixture_dir("buf-absent");
        let ctx = Ctx {
            root: root.clone(),
            lane: None,
            ci: false,
            artifacts: root.join("target"),
            profile: Profile::Local,
        };
        match run_buf(&ctx).expect("the step runs") {
            Outcome::Skipped(detail) => assert!(detail.contains("no buf.yaml"), "{detail}"),
            _ => panic!("without buf.yaml the step must skip loudly"),
        }
    }

    #[test]
    fn buf_compatibility_scope_has_process_persisted_and_reuse_controls() {
        if !binary_available("buf") {
            // `run_buf` fails loudly in CI when the workflow's pinned binary is
            // absent; local unit tests may run without that optional tool.
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        verify_buf_compatibility_scope(&Ctx {
            root,
            lane: None,
            ci: false,
            artifacts: PathBuf::new(),
            profile: Profile::Pr,
        })
        .expect("the checked-in Buf policy must distinguish process and persisted fields");
    }

    /// `mobile-jvm` IS A REAL PROFILE NOW, with one step (#1020 wave 3 lane E,
    /// applied by lane X3).
    ///
    /// It replaces `the_mobile_jvm_profile_has_no_steps_and_refuses_to_run`,
    /// which asserted an empty step list and a refusal. That rule was never
    /// about emptiness: it was that the profile cannot pass VACUOUSLY, and a
    /// profile with a step keeps the same rule differently — the step is real,
    /// it FAILS rather than skips when the mobile tree is not there.
    ///
    /// The step is not CALLED here: it starts a Gradle daemon-less build and a
    /// `cargo build`, so invoking it from a unit test would be running the
    /// profile inside `cargo test -p xtask`.
    #[test]
    fn the_mobile_jvm_profile_has_one_real_step_and_fails_without_the_mobile_tree() {
        assert_eq!(
            steps(Profile::MobileJvm)
                .iter()
                .map(|step| step.name)
                .collect::<Vec<_>>(),
            ["mobile-jvm"],
            "one step, and the profile is not a superset of any other"
        );
        // A tree with no `mobile/gradlew`: FAILED, never Skipped. A skip would
        // read green on a machine where the Kotlin side does not build at all,
        // which is the whole thing the old refusal existed to prevent.
        let root = crate::testing::fixture_dir("mobile-jvm");
        let ctx = Ctx {
            root: root.clone(),
            lane: None,
            ci: false,
            artifacts: root.join("target"),
            profile: Profile::Local,
        };
        match run_mobile_jvm(&ctx).expect("the step runs") {
            Outcome::Failed(detail) => {
                assert!(detail.contains("mobile/gradlew is missing"), "{detail}");
            }
            _ => panic!("a missing mobile tree must FAIL loudly, not skip or pass"),
        }
    }

    /// THE DESIGN DRIFT CHECK IS A RUST STEP OF `pr` (#1173). It replaced the
    /// `emitters` step, which ran two bun scripts and `bun run format` and
    /// then diffed the tree; this one regenerates in memory, in this process.
    #[test]
    fn the_pr_profile_checks_design_drift_in_rust_and_no_longer_runs_emitters() {
        let names = |profile| {
            steps(profile)
                .iter()
                .map(|step| step.name)
                .collect::<Vec<_>>()
        };
        let pr = names(Profile::Pr);
        assert!(pr.contains(&"design"), "{pr:?}");
        assert!(!pr.contains(&"emitters"), "{pr:?}");
        assert!(names(Profile::Nightly).contains(&"design"));
    }

    #[test]
    fn release_build_is_a_nightly_step_and_not_a_pull_request_one() {
        assert!(!names(Profile::Pr).contains(&"release-build"));
        assert!(!names(Profile::Local).contains(&"release-build"));
        let selected = select(Profile::Nightly, Some("release-build")).expect("nightly lane");
        assert_eq!(
            selected.iter().map(|step| step.name).collect::<Vec<_>>(),
            ["release-build"]
        );
    }

    #[test]
    fn the_step_line_states_the_verdict_first() {
        let elapsed = Duration::from_millis(1500);
        assert!(line("fmt", elapsed, &Outcome::Ok("cargo fmt".to_owned())).starts_with("ok "));
        assert!(line("deny", elapsed, &Outcome::Skipped("x".to_owned())).starts_with("SKIP "));
        assert!(line("test", elapsed, &Outcome::Failed("x".to_owned())).starts_with("FAIL "));
    }
}
