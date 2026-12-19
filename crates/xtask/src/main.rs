#![forbid(unsafe_code)]
//! `cargo xtask` — the v1 tree's only cross-cutting entrypoint (#1020).
//!
//! Rule two of this repository is "never compromise on tooling", and v1 is
//! three languages. Anything that has to hold across all of them cannot live in
//! any one of them, so it lives here: `cargo xtask gate --profile <local|pr|
//! nightly>` covers the shared checks. The fourth profile, `mobile-jvm`, runs the Kotlin/Gradle JVM
//! suites; it is not a superset of any other and is not charged to `pr`
//! (#1020, D-1020-B2-3). No profile is failed for taking long: the wall-clock
//! budgets were removed by the owner's ruling of 2026-11-04. See
//! `crates/xtask/README.md` for the profiles and where failure artifacts land.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

mod artifact;
mod assist_drift;
mod ci;
mod ddl_rules;
mod design_boards;
#[cfg(test)]
mod design_checks;
mod design_emit;
mod design_icon;
mod design_render;
mod design_site;
mod design_structure;
mod design_words;
mod dev_paths;
mod doc_links;
mod gate;
mod lists;
mod model_fake;
mod model_pin;
mod native_rules;
mod release;
mod rules;
mod screens_catalog;
#[cfg(test)]
mod testing;

#[derive(Parser)]
#[command(
    name = "xtask",
    about = "Centraid v1 cross-cutting tasks (#1020)",
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a gate profile: every step, buffered, with a timing table.
    Gate {
        /// Which profile to run.
        #[arg(long, value_enum)]
        profile: Profile,
        /// Run only one named step. An unknown name fails.
        #[arg(long)]
        lane: Option<String>,
    },
    /// Run only the structural rules (the cheap half of every profile).
    Rules,
    /// Serve the real gateway under one named condition so a phone, emulator or simulator can be
    /// shown a Backup or Restore screen state a healthy gateway never causes (`healthy`, `too-old`,
    /// `too-large`, `full`, `moved-on`, `failed`, `damaged`, `restore-newer`, `restore-none`,
    /// `restore-older`, `restore-records`, `restore-photos`, `rolled-back`). Arguments after the
    /// condition go to the gateway; `--help` lists them. Test tooling, never built into the shipped gateway:
    /// `.agents/skills/backup/harness.md`.
    #[command(trailing_var_arg = true, allow_hyphen_values = true)]
    BackupFake {
        /// The condition, then its options.
        args: Vec<String>,
    },
    /// Release management tasks (classify, matrix, prepare, publish, restamp, sync-versions, verify-secrets, notes).
    Release {
        #[command(subcommand)]
        sub: release::ReleaseCommand,
    },
    /// Check that every relative markdown link and in-repo anchor resolves —
    /// the `doc-links` step on its own. See `crates/xtask/src/doc_links.rs`
    /// for what it checks, what it skips and why.
    DocLinks,
    /// Write the Rust catalogue of every app's actions and queries from the
    /// manifests (`crates/screens/src/catalog.rs`), or with `--check` fail
    /// when the committed file is stale (#1135).
    ScreensCatalog {
        /// Compare instead of write.
        #[arg(long)]
        check: bool,
    },
    /// Generate every design artifact from `design/tokens.toml` (#1173): the
    /// iOS Swift tables and colour sets, the Android Kotlin tables and
    /// resources, the kit's words, the fonts, the home site's token sheet, the
    /// boards' `tokens.css` and their part regions.
    /// With `--check`, regenerate into memory and fail listing every file that
    /// differs, and every authored site file that names a face, theme or
    /// custom property the sheet does not have.
    /// The gate's `design` step is that check. `--check --render` also loads
    /// every light board in headless Chrome (the gate's `design-render` step);
    /// `render` draws boards to PNGs.
    #[command(args_conflicts_with_subcommands = true)]
    Design {
        #[command(subcommand)]
        action: Option<DesignAction>,
        /// Compare instead of write.
        #[arg(long)]
        check: bool,
        /// With `--check`, also load each light board headless and fail on overlapping
        /// header or band controls, a sheet off the frame, clipped text or a band off the foot.
        #[arg(long, requires = "check")]
        render: bool,
        /// Compare each board that names a room snapshot in `design/board-rooms.toml` with
        /// that snapshot (blocks, order, fixed copy, fields), for the boards named or all of
        /// them; exits non-zero on a finding (#1301).
        #[arg(long, num_args = 0.., value_name = "BOARD", conflicts_with_all = ["check", "render"])]
        structure: Option<Vec<String>>,
    },
    /// Generate vault lookups, the edge fixture and palette keys from SQL and design tokens.
    Lists {
        /// Compare instead of write.
        #[arg(long)]
        check: bool,
    },
    /// Write the v0 unified bundle manifest (`crates/assist/model.json`): base, mmproj,
    /// and optional LoRA adapter with embedded GGUF lineage, validated against `PROTOCOL_HASH`.
    /// Nothing is fetched or uploaded.
    ModelPin(Box<ModelPinArgs>),
    /// Stage what a debug build needs to draw Chat's `update` (ChatModelUpdate) or `needed`
    /// (ChatUpdateNeeded) model board on a real phone. Nothing is served.
    ModelFake {
        /// `update` or `needed`.
        condition: String,
        /// Where to write (default `target/model-fake/<condition>`).
        #[arg(long)]
        out: Option<PathBuf>,
        /// The size the newer bundle declares, in bytes.
        #[arg(long, default_value_t = 604_000_000)]
        bytes: u64,
    },
    /// Compare live `centraid_assist::manifest::{PROTOCOL_HASH, CATALOG_HASH}` against
    /// `crates/assist/model.json` and print zero-shot vs trained/drifted status.
    AssistDrift {
        /// Fail with non-zero exit when a pinned adapter's `trained_catalog_hash` differs from
        /// the live `CATALOG_HASH`.
        #[arg(long)]
        strict: bool,
    },
    /// Print the repository root every path-based rule will scan.
    ///
    /// One line, and it exists because the root was once baked in at compile
    /// time: with a shared `CARGO_TARGET_DIR` the cached binary scanned
    /// whichever worktree built it last and reported clean over a tree nobody
    /// asked about (#1020 wave 3). A root you cannot print is a root you cannot
    /// check, so `crates/xtask/tests/repo_root.rs` runs this from a second
    /// checkout and asserts the answer is the cwd's.
    RepoRoot,
    /// Print the prebuilt core's cache key for a target triple (#1020,
    /// D-1020-G2). The exact rule is in `src/artifact.rs`.
    ArtifactKey {
        /// The target triple the artifact is for.
        #[arg(long)]
        triple: String,
        /// Cargo features, comma-separated. Order does not matter; the list is
        /// sorted before it is hashed.
        #[arg(long, value_delimiter = ',')]
        features: Vec<String>,
        /// The cargo profile.
        #[arg(long, default_value = "release")]
        profile: String,
        /// Print the per-input digests on stderr, so a moved key can be
        /// attributed to one of the five inputs instead of guessed at.
        #[arg(long)]
        explain: bool,
    },
}

#[derive(clap::Args)]
struct ModelPinArgs {
    /// Base GGUF commit-pinned Hugging Face URL.
    #[arg(long, requires = "file")]
    url: Option<String>,
    /// Local copy of the base GGUF file.
    #[arg(long, requires = "url")]
    file: Option<PathBuf>,
    /// Vision projector (mmproj) commit-pinned Hugging Face URL.
    #[arg(long, requires = "mmproj_file")]
    mmproj_url: Option<String>,
    /// Local copy of the mmproj GGUF file.
    #[arg(long, requires = "mmproj_url")]
    mmproj_file: Option<PathBuf>,
    /// LoRA adapter commit-pinned Hugging Face URL.
    #[arg(long, requires = "adapter_file")]
    adapter_url: Option<String>,
    /// Local copy of the adapter GGUF file.
    #[arg(long, requires = "adapter_url")]
    adapter_file: Option<PathBuf>,
    /// Override `dataset_tag` (otherwise read from GGUF `centraid.dataset_tag`).
    #[arg(long, requires = "adapter_url")]
    dataset_tag: Option<String>,
    /// Override `dataset_sha256` (otherwise read from GGUF `centraid.dataset_sha256`).
    #[arg(long, requires = "adapter_url")]
    dataset_sha256: Option<String>,
    /// Override `heldout_tag` (otherwise read from GGUF `centraid.heldout_tag`).
    #[arg(long, requires = "adapter_url")]
    heldout_tag: Option<String>,
    /// Override `trained_catalog_hash` (otherwise read from GGUF or live `CATALOG_HASH`).
    #[arg(long, requires = "adapter_url")]
    trained_catalog_hash: Option<String>,
    /// Override `git_commit` (otherwise read from GGUF `centraid.git_commit`).
    #[arg(long, requires = "adapter_url")]
    git_commit: Option<String>,
    /// Override training seed (otherwise read from GGUF `centraid.seed`).
    #[arg(long, requires = "adapter_url")]
    seed: Option<u64>,
    /// Optional eval ID exact-match score (0..=1).
    #[arg(long, requires_all = ["adapter_url", "eval_unseen_em", "eval_schema_mutation_em"])]
    eval_id_em: Option<f64>,
    /// Optional eval unseen exact-match score (0..=1).
    #[arg(long, requires_all = ["adapter_url", "eval_id_em", "eval_schema_mutation_em"])]
    eval_unseen_em: Option<f64>,
    /// Optional eval zero-retrain schema-mutation exact-match score (0..=1).
    #[arg(long, requires_all = ["adapter_url", "eval_id_em", "eval_unseen_em"])]
    eval_schema_mutation_em: Option<f64>,
    /// Remove the adapter: ship base + mmproj zero-shot.
    #[arg(long, conflicts_with = "adapter_url")]
    no_adapter: bool,
    /// Retain the standing `current` bundle in `compatible` when rotating base weights.
    #[arg(long, requires = "url")]
    keep_compatible: bool,
}

#[derive(Subcommand)]
enum DesignAction {
    /// Draw light boards at full height to `target/design-render/<Name>.png`:
    /// every light board but the Android ones, or the ones named.
    Render {
        /// Only these boards (`Calendar` or `Calendar.dc.html`).
        #[arg(long, num_args = 1.., value_name = "NAME")]
        only: Vec<String>,
        /// Draw them in dark (`data-theme="dark"` on the board) to `<Name>.dark.png`.
        #[arg(long)]
        dark: bool,
    },
}

fn run_design(
    root: &std::path::Path,
    action: Option<DesignAction>,
    check: bool,
    render: bool,
    structure: Option<Vec<String>>,
) -> anyhow::Result<()> {
    if let Some(only) = structure {
        return design_structure::run(root, &only);
    }
    if let Some(DesignAction::Render { only, dark }) = action {
        let written = design_render::render(root, &only, dark)?;
        for path in &written {
            println!("{}", path.display());
        }
        eprintln!("design render: {} board(s)", written.len());
        return Ok(());
    }
    let generated = design_emit::run(root, check);
    if render && let Err(rendered) = design_render::run_check(root) {
        if let Err(error) = &generated {
            eprintln!("xtask: {error:#}");
        }
        return Err(rendered);
    }
    generated
}

/// The gate profiles.
#[derive(Copy, Clone, Eq, PartialEq, ValueEnum)]
pub enum Profile {
    /// The edit-run loop: format, lint, test and structural rules.
    Local,
    /// Full workspace checks, supply chain and site builds.
    Pr,
    /// PR checks plus release FFI, rendering, backup volume and drills.
    Nightly,
    /// The Kotlin/Gradle JVM suite: `:core:jvmTest` — a real ABI round trip
    /// against the real cdylib — and the generated-artifact
    /// drift check. NOT a superset of any other profile and not charged to
    /// `pr`: a different toolchain with a different cold cost (D-1020-B2-3).
    MobileJvm,
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Profile::Local => "local",
            Profile::Pr => "pr",
            Profile::Nightly => "nightly",
            Profile::MobileJvm => "mobile-jvm",
        }
    }
}

/// The repository root — the directory holding the workspace `Cargo.toml`.
///
/// **Resolved AT RUN TIME, from the current directory.** It used to be
/// `env!("CARGO_MANIFEST_DIR")`, which is baked in when the binary is
/// COMPILED — and wave 3's lanes share one `CARGO_TARGET_DIR` because disk is
/// tight, so the cached binary belonged to whichever worktree compiled it last
/// and every path-based rule scanned THAT worktree. `sql-confinement`,
/// `no-listening-socket` and `commonmain-no-platform-import` are all
/// path-based, and the failure direction is **reports clean**, which is the
/// worst one: two lanes saw three different answers from the same command in
/// the same tree (#1020 wave 3, lane E finding 8 and lane F finding 1).
///
/// Three sources, in order, and the third says so out loud:
///
/// 1. `git rev-parse --show-toplevel` from the current directory. Right for a
///    linked worktree, a submodule checkout and a plain clone alike.
/// 2. Walking up from the current directory for the pair only the root carries
///    (`rust-toolchain.toml` and `Cargo.toml`). For a tree exported without
///    `.git`, and for a machine with no `git` on `PATH`.
/// 3. The baked manifest path, **with a warning on stderr**. `cargo run -p
///    xtask` from outside any checkout still works — the case the baked path
///    existed for — and a run that scores another tree can no longer happen
///    without printing the line that says it did.
fn repo_root() -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if let Some(root) = git_toplevel(&cwd).filter(|root| is_repo_root(root)) {
        return root;
    }
    if let Some(root) = walk_up_to_root(&cwd) {
        return root;
    }
    let baked = baked_root();
    eprintln!(
        "xtask: WARNING no repository root at or above {} — falling back to the path baked in at \
         compile time ({}). Every path-based rule scans THAT tree, not this directory (#1020).",
        cwd.display(),
        baked.display()
    );
    baked
}

/// The manifest path cargo baked in, two levels up: `crates/xtask` → the root.
fn baked_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    match manifest.parent().and_then(std::path::Path::parent) {
        Some(root) => root.to_path_buf(),
        None => manifest,
    }
}

/// The two files only the repository root carries together.
fn is_repo_root(dir: &std::path::Path) -> bool {
    dir.join("rust-toolchain.toml").is_file() && dir.join("Cargo.toml").is_file()
}

fn git_toplevel(cwd: &std::path::Path) -> Option<PathBuf> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

fn walk_up_to_root(cwd: &std::path::Path) -> Option<PathBuf> {
    let mut dir = cwd.to_path_buf();
    loop {
        if is_repo_root(&dir) {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let root = repo_root();
    let ok = match cli.command {
        Command::Gate { profile, lane } => match gate::run(profile, &root, lane) {
            Ok(ok) => ok,
            Err(error) => {
                eprintln!("xtask: {error:#}");
                false
            }
        },
        Command::Rules => rules::print_report(&root),
        Command::Release { sub } => match release::run(&root, sub) {
            Ok(ok) => ok,
            Err(error) => {
                eprintln!("xtask: {error:#}");
                false
            }
        },
        Command::ScreensCatalog { check } => match screens_catalog::run(&root, check) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("xtask: {error:#}");
                false
            }
        },
        Command::Lists { check } => match lists::run(&root, check) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("xtask: {error:#}");
                false
            }
        },
        Command::Design {
            action,
            check,
            render,
            structure,
        } => match run_design(&root, action, check, render, structure) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("xtask: {error:#}");
                false
            }
        },
        Command::ModelPin(args) => {
            let ModelPinArgs {
                url,
                file,
                mmproj_url,
                mmproj_file,
                adapter_url,
                adapter_file,
                dataset_tag,
                dataset_sha256,
                heldout_tag,
                trained_catalog_hash,
                git_commit,
                seed,
                eval_id_em,
                eval_unseen_em,
                eval_schema_mutation_em,
                no_adapter,
                keep_compatible,
            } = *args;
            let eval = match (eval_id_em, eval_unseen_em, eval_schema_mutation_em) {
                (Some(id_em), Some(unseen_em), Some(schema_mutation_em)) => {
                    Some(centraid_assist::bundle::AdapterEval {
                        id_em,
                        unseen_em,
                        schema_mutation_em,
                    })
                }
                _ => None,
            };
            match model_pin::run(
                &root,
                &model_pin::Pin {
                    base: match (&url, &file) {
                        (Some(url), Some(file)) => Some(model_pin::AssetInput { url, file }),
                        _ => None,
                    },
                    mmproj: match (&mmproj_url, &mmproj_file) {
                        (Some(url), Some(file)) => Some(model_pin::AssetInput { url, file }),
                        _ => None,
                    },
                    adapter: match (&adapter_url, &adapter_file) {
                        (Some(url), Some(file)) => Some(model_pin::AdapterInput {
                            url,
                            file,
                            dataset_tag: dataset_tag.as_deref(),
                            dataset_sha256: dataset_sha256.as_deref(),
                            heldout_tag: heldout_tag.as_deref(),
                            trained_catalog_hash: trained_catalog_hash.as_deref(),
                            git_commit: git_commit.as_deref(),
                            seed,
                            eval,
                        }),
                        _ => None,
                    },
                    no_adapter,
                    keep_compatible,
                },
            ) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!("xtask: {error:#}");
                    false
                }
            }
        }
        Command::ModelFake {
            condition,
            out,
            bytes,
        } => match model_fake::run(&root, &condition, out, bytes) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("xtask: {error:#}");
                false
            }
        },
        Command::AssistDrift { strict } => match assist_drift::run(&root, strict) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("xtask: {error:#}");
                false
            }
        },
        Command::DocLinks => match doc_links::check(&root) {
            Ok(report) => {
                print!("{}", report.block());
                println!(
                    "doc-links: {} finding(s) over {}",
                    report.findings.len(),
                    report.summary()
                );
                report.findings.is_empty()
            }
            Err(error) => {
                eprintln!("doc-links: {error:#}");
                false
            }
        },
        Command::RepoRoot => {
            println!("{}", root.display());
            true
        }
        Command::BackupFake { args } => {
            std::process::Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
                .current_dir(&root)
                .args([
                    "run",
                    "--quiet",
                    "-p",
                    "centraid-gateway",
                    "--features",
                    "test-harness",
                    "--example",
                    "backup_fake",
                    "--",
                ])
                .args(&args)
                .status()
                .is_ok_and(|status| status.success())
        }
        Command::ArtifactKey {
            triple,
            mut features,
            profile,
            explain,
        } => {
            features.sort();
            features.dedup();
            match artifact::run(
                &root,
                &artifact::KeyInputs {
                    triple,
                    features,
                    profile,
                },
                explain,
            ) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!("xtask: {error:#}");
                    false
                }
            }
        }
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod root_tests {
    use super::*;

    /// A fabricated second checkout is found from inside it, and NOT confused
    /// with the tree this test binary was compiled from.
    #[test]
    fn the_root_is_the_cwds_and_a_bare_directory_is_not_a_root() {
        let scratch =
            std::env::temp_dir().join(format!("xtask-root-{}-{}", std::process::id(), line!()));
        let nested = scratch.join("crates/xtask/src");
        std::fs::create_dir_all(&nested).expect("a scratch tree");
        assert!(
            walk_up_to_root(&nested).is_none(),
            "a directory tree with neither marker is not a repository root"
        );
        std::fs::write(scratch.join("rust-toolchain.toml"), "x").expect("a toolchain file");
        assert!(
            walk_up_to_root(&nested).is_none(),
            "rust-toolchain.toml alone is not the root: `Cargo.toml` is the other half"
        );
        std::fs::write(scratch.join("Cargo.toml"), "[workspace]\n").expect("a manifest");
        assert_eq!(
            walk_up_to_root(&nested).as_deref(),
            Some(scratch.as_path()),
            "the root is resolved by walking UP from the current directory"
        );
        assert_ne!(
            walk_up_to_root(&nested).as_deref(),
            Some(baked_root().as_path()),
            "and it is not the path baked in when this test binary was compiled"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
