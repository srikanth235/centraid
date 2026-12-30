use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use centraid_assist_eval::{
    DEFAULT_MIN_Z, EvalReport, VaultEvalReport, compare_reports, compare_vault_reports,
    evaluate_replay_predictions_at, load_eval_cases_jsonl, load_predictions_jsonl,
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
        tz: Option<String>,
        #[arg(long)]
        anchor_iso: Option<String>,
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
        tz: Option<String>,
        #[arg(long)]
        anchor_iso: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Measure label-free router stability under reversed MATCHES ordering and casing/punctuation flips.
    #[cfg(feature = "engine")]
    Stability {
        #[arg(long)]
        inputs: PathBuf,
        #[arg(long)]
        model: PathBuf,
        #[arg(long)]
        mmproj: Option<PathBuf>,
        #[arg(long)]
        adapter: Option<PathBuf>,
        #[arg(long, default_value = centraid_assist_eval::DEFAULT_ANCHOR_DATE)]
        anchor_date: String,
        #[arg(long, default_value = centraid_assist_eval::DEFAULT_ANCHOR_TZ)]
        tz: String,
        #[arg(long)]
        anchor_iso: Option<String>,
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
            tz,
            anchor_iso,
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
            let report = match evaluate_replay_predictions_at(
                &gold_cases,
                &pred_records,
                tz.as_deref(),
                anchor_iso.as_deref(),
            ) {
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
            tz,
            anchor_iso,
            out,
        } => match vault_run(
            &inputs,
            &gold,
            model,
            mmproj,
            adapter,
            tz.as_deref(),
            anchor_iso.as_deref(),
            out.as_deref(),
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e:#}");
                ExitCode::FAILURE
            }
        },
        #[cfg(feature = "engine")]
        Command::Stability {
            inputs,
            model,
            mmproj,
            adapter,
            anchor_date,
            tz,
            anchor_iso,
            out,
        } => match stability(
            &inputs,
            model,
            mmproj,
            adapter,
            &anchor_date,
            &tz,
            anchor_iso.as_deref(),
            out.as_deref(),
        ) {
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
    use centraid_assist_llama::{LlamaLoader, wire::Request};
    use std::collections::BTreeSet;
    use std::io::{BufRead, BufReader};

    let paths = BundlePaths {
        base_path,
        mmproj_path,
        adapter_path,
        kv_cache_dir: None,
    };
    let model = LlamaLoader::for_evaluation(eval_config()).load(&paths)?;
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
fn eval_config() -> centraid_assist_llama::Config {
    let mut cfg = centraid_assist_llama::Config::default();
    #[cfg(feature = "cuda")]
    {
        cfg.gpu_layers = 999;
        cfg.chunk = 1024;
    }
    cfg
}

#[cfg(feature = "engine")]
#[allow(clippy::too_many_arguments)]
fn vault_run(
    inputs_path: &std::path::Path,
    gold_path: &std::path::Path,
    base_path: PathBuf,
    mmproj_path: Option<PathBuf>,
    adapter_path: Option<PathBuf>,
    tz: Option<&str>,
    anchor_iso: Option<&str>,
    out_path: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    use centraid_assist::model::{BundlePaths, ModelLoader};
    use centraid_assist_eval::evaluate_with_model_at;
    use centraid_assist_llama::LlamaLoader;

    let inputs = load_vault_inputs_jsonl(inputs_path).map_err(anyhow::Error::msg)?;
    let gold = load_vault_gold_jsonl(gold_path).map_err(anyhow::Error::msg)?;
    let paths = BundlePaths {
        base_path,
        mmproj_path,
        adapter_path,
        kv_cache_dir: None,
    };
    let model = LlamaLoader::for_evaluation(eval_config()).load(&paths)?;
    let report = evaluate_with_model_at(&inputs, &gold, model.as_ref(), tz, anchor_iso)
        .map_err(anyhow::Error::msg)?;
    let json = serde_json::to_string_pretty(&report)?;
    if let Some(out) = out_path {
        fs::write(out, &json)?;
    }
    println!("{json}");
    Ok(())
}

#[cfg(feature = "engine")]
#[derive(Debug, serde::Serialize)]
struct StabilityReport {
    anchor_date: String,
    tz: String,
    anchor_iso: Option<String>,
    total_cases: usize,
    multi_match_cases: usize,
    match_using_cases: usize,
    reversed_match_flips: usize,
    reversed_match_flip_rate: f64,
    casing_cases: usize,
    casing_flips: usize,
    casing_flip_rate: f64,
    casing_head_flips: usize,
    casing_head_flip_rate: f64,
}

#[cfg(feature = "engine")]
#[allow(clippy::too_many_arguments)]
fn stability(
    inputs_path: &std::path::Path,
    base_path: PathBuf,
    mmproj_path: Option<PathBuf>,
    adapter_path: Option<PathBuf>,
    anchor_date: &str,
    tz: &str,
    anchor_iso: Option<&str>,
    out_path: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    use centraid_assist::gbnf::compile_gbnf;
    use centraid_assist::ground::VaultMatch;
    use centraid_assist::lex::LexedTurn;
    use centraid_assist::model::{BundlePaths, CancelFlag, GenerateRequest, LoraMode, ModelLoader};
    use centraid_assist::prompt::{
        PromptContext, render_dynamic_prompt_with_head, render_static_prefix,
    };
    use centraid_assist::state::SessionState;
    use centraid_assist::turn::{TurnEngine, VaultDoor};
    use centraid_assist_eval::{DEFAULT_ANCHOR_TZ, SeededDemoVault};
    use centraid_assist_llama::LlamaLoader;
    use std::collections::BTreeMap;

    let mut inputs = load_vault_inputs_jsonl(inputs_path).map_err(anyhow::Error::msg)?;
    inputs.sort_by(|a, b| {
        (
            a.thread_id.as_deref().unwrap_or(""),
            a.turn_index.unwrap_or(0),
        )
            .cmp(&(
                b.thread_id.as_deref().unwrap_or(""),
                b.turn_index.unwrap_or(0),
            ))
    });

    let vault = SeededDemoVault::open_with_clock(anchor_date, anchor_iso, tz)
        .map_err(anyhow::Error::msg)?;
    let door = vault.assist_door();
    let engine = TurnEngine::compiled();
    let paths = BundlePaths {
        base_path,
        mmproj_path,
        adapter_path,
        kv_cache_dir: None,
    };
    let model = LlamaLoader::for_evaluation(eval_config()).load(&paths)?;
    let lora_mode = if model.has_adapter() {
        LoraMode::On
    } else {
        LoraMode::Off
    };
    let static_prefix = render_static_prefix();

    let run_router = |state: &SessionState,
                      case_tz: &str,
                      user_text: &str,
                      matches: &[VaultMatch]|
     -> anyhow::Result<String> {
        let now = resolve_eval_now(door.vault_now_iso(case_tz).as_deref(), case_tz);
        let today_line = centraid_assist::prompt::format_today_line(now.date());
        let ocr_active = state.active_ocr_lines();
        let lex_lines: Vec<String> = ocr_active
            .iter()
            .chain(state.prev_money.iter())
            .cloned()
            .collect();
        let lexed = LexedTurn::extract(user_text, &lex_lines, state.prev_stmt.as_deref());
        let focus = door.screen_focus(state);
        let active_focus = state
            .focus_entity
            .as_ref()
            .filter(|f| !f.deleted)
            .map(|f| (f.kind.clone(), f.title.clone()))
            .or_else(|| {
                focus.as_ref().and_then(|sf| {
                    sf.entity
                        .as_ref()
                        .map(|e| (e.kind.clone(), e.title.clone()))
                })
            });
        let pending_summary = state
            .pending_ir
            .as_deref()
            .or_else(|| {
                state
                    .pending_proposal
                    .as_ref()
                    .and(state.last_proposal_summary.as_deref())
            })
            .or_else(|| state.pending_proposal.as_ref().map(|p| p.op.as_str()));
        let router_user_text = centraid_assist::prompt::canonicalize_router_input(user_text);
        let ctx = PromptContext {
            today_line: &today_line,
            prev_stmt: state.prev_stmt.as_deref(),
            focus: active_focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
            pending: pending_summary,
            undo: state.last_undo_summary.as_deref(),
            extra_actions: &[],
            matches,
            ocr_lines: &ocr_active,
            user_text: &router_user_text,
            image: false,
            ..PromptContext::default()
        };
        let (dynamic_prompt, prompt_head) = render_dynamic_prompt_with_head(&ctx);
        let gbnf_focus_kind = active_focus.as_ref().map(|(k, _)| k.as_str()).or_else(|| {
            state
                .pending_proposal
                .as_ref()
                .filter(|p| p.ready)
                .and_then(|p| p.op.split('.').next())
        });
        let grammar = compile_gbnf(engine.schema(), &lexed, &[], gbnf_focus_kind, matches);
        let req = GenerateRequest {
            static_prefix: static_prefix.to_owned(),
            dynamic_prompt,
            prompt_head,
            gbnf_grammar: Some(grammar),
            lora_mode,
            kv_cartridge: model.cartridge_key(static_prefix, lora_mode),
            vision: None,
            max_tokens: 160,
            stop: vec!["<|im_end|>".to_owned()],
            cancel: CancelFlag::new(),
        };
        let generated = model.generate(&req, &mut |_| {})?;
        Ok(centraid_assist::escape::unescape(&generated.text))
    };

    let mut thread_states: BTreeMap<String, SessionState> = BTreeMap::new();
    let mut multi_match_cases = 0usize;
    let mut match_using_cases = 0usize;
    let mut reversed_match_flips = 0usize;
    let mut casing_cases = 0usize;
    let mut casing_flips = 0usize;
    let mut casing_head_flips = 0usize;

    for input in &inputs {
        let case_tz = if tz != DEFAULT_ANCHOR_TZ {
            tz
        } else {
            input.tz.as_deref().unwrap_or(tz)
        };
        let mut base_state = match input.thread_id.as_deref() {
            Some(tid) => thread_states.get(tid).cloned().unwrap_or_default(),
            None => SessionState::default(),
        };
        if let Some(app) = input.scope_app.as_deref() {
            base_state.scope_app = Some(app.to_owned());
        }
        let mut probe_state = base_state.clone();
        probe_state.retain_ocr(&input.ocr_lines);
        door.revalidate_entities(&mut probe_state.salience_ring);

        let normalized_prompt = centraid_assist::time_in_digits(&input.prompt);
        let matches = door.ground_matches(&normalized_prompt, &probe_state, case_tz);
        let base_ir = run_router(&probe_state, case_tz, &normalized_prompt, &matches)?;
        let base_canon = canonicalize_stability_ir(&base_ir, &matches, false);

        if matches.len() >= 2 {
            multi_match_cases += 1;
            if contains_match_handle(&base_ir) {
                match_using_cases += 1;
                let mut reversed: Vec<VaultMatch> = matches.iter().rev().cloned().collect();
                for (idx, m) in reversed.iter_mut().enumerate() {
                    m.handle = format!("@m{}", idx + 1);
                }
                let rev_ir = run_router(&probe_state, case_tz, &normalized_prompt, &reversed)?;
                let rev_canon = canonicalize_stability_ir(&rev_ir, &reversed, false);
                if rev_canon != base_canon {
                    reversed_match_flips += 1;
                }
            }
        }

        let toggled = toggle_casing_and_punctuation(&input.prompt);
        if toggled != input.prompt {
            casing_cases += 1;
            let toggled_norm = centraid_assist::time_in_digits(&toggled);
            let toggled_matches = door.ground_matches(&toggled_norm, &probe_state, case_tz);
            let tog_ir = run_router(&probe_state, case_tz, &toggled_norm, &toggled_matches)?;
            let base_ci = canonicalize_stability_ir(&base_ir, &matches, true);
            let tog_ci = canonicalize_stability_ir(&tog_ir, &toggled_matches, true);
            if tog_ci != base_ci {
                casing_flips += 1;
            }
            if statement_head(&base_ir) != statement_head(&tog_ir) {
                casing_head_flips += 1;
            }
        }

        if let Some(tid) = input.thread_id.as_deref() {
            let _ = engine.run_turn(
                model.as_ref(),
                &door,
                &mut base_state,
                &input.prompt,
                &input.ocr_lines,
                None,
                case_tz,
                CancelFlag::new(),
                &mut |_| {},
            );
            base_state.pending_proposal = None;
            base_state.proposal_choices.clear();
            thread_states.insert(tid.to_owned(), base_state);
        }
    }

    let rate = |n: usize, d: usize| if d == 0 { 0.0 } else { n as f64 / d as f64 };
    let report = StabilityReport {
        anchor_date: anchor_date.to_owned(),
        tz: tz.to_owned(),
        anchor_iso: anchor_iso.map(str::to_owned),
        total_cases: inputs.len(),
        multi_match_cases,
        match_using_cases,
        reversed_match_flips,
        reversed_match_flip_rate: rate(reversed_match_flips, match_using_cases),
        casing_cases,
        casing_flips,
        casing_flip_rate: rate(casing_flips, casing_cases),
        casing_head_flips,
        casing_head_flip_rate: rate(casing_head_flips, casing_cases),
    };
    let json = serde_json::to_string_pretty(&report)?;
    if let Some(out) = out_path {
        fs::write(out, &json)?;
    }
    println!("{json}");
    Ok(())
}

#[cfg(feature = "engine")]
fn resolve_eval_now(now_iso: Option<&str>, tz: &str) -> jiff::Zoned {
    let zone = if tz.is_empty() {
        jiff::tz::TimeZone::UTC
    } else {
        jiff::tz::TimeZone::get(tz).unwrap_or(jiff::tz::TimeZone::UTC)
    };
    if let Some(raw) = now_iso {
        if let Ok(z) = raw.parse::<jiff::Zoned>() {
            return z.with_time_zone(zone);
        }
        if let Ok(ts) = raw.parse::<jiff::Timestamp>() {
            return ts.to_zoned(zone);
        }
        if let Ok(dt) = raw.parse::<jiff::civil::DateTime>()
            && let Ok(z) = zone.to_zoned(dt)
        {
            return z;
        }
    }
    jiff::Timestamp::now().to_zoned(zone)
}

#[cfg(any(test, feature = "engine"))]
fn contains_match_handle(ir: &str) -> bool {
    let bytes = ir.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
        if !prev_alnum && bytes[i] == b'@' && bytes[i + 1] == b'm' && bytes[i + 2].is_ascii_digit()
        {
            return true;
        }
    }
    false
}

#[cfg(any(test, feature = "engine"))]
fn canonicalize_stability_ir(
    ir: &str,
    matches: &[centraid_assist::ground::VaultMatch],
    lowercase_literals: bool,
) -> String {
    let bytes = ir.trim().as_bytes();
    let trimmed = ir.trim();
    let mut out = String::with_capacity(trimmed.len());
    let mut in_quote = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' {
            in_quote = !in_quote;
            out.push('\'');
            i += 1;
            continue;
        }
        if !in_quote {
            let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
            if !prev_alnum && b == b'@' && bytes.get(i + 1) == Some(&b'm') {
                let start_digits = i + 2;
                let mut end_digits = start_digits;
                while end_digits < bytes.len() && bytes[end_digits].is_ascii_digit() {
                    end_digits += 1;
                }
                let next_alnum =
                    end_digits < bytes.len() && bytes[end_digits].is_ascii_alphanumeric();
                if end_digits > start_digits
                    && !next_alnum
                    && let Ok(num) = trimmed[start_digits..end_digits].parse::<usize>()
                    && (1..=matches.len()).contains(&num)
                {
                    let m = &matches[num - 1];
                    out.push_str(&format!(
                        "@match({}:{})",
                        m.kind,
                        m.title.trim().to_ascii_lowercase()
                    ));
                    i = end_digits;
                    continue;
                }
            }
        }
        let ch = trimmed[i..].chars().next().unwrap();
        if in_quote && lowercase_literals {
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out
}

#[cfg(any(test, feature = "engine"))]
fn toggle_casing_and_punctuation(prompt: &str) -> String {
    let trimmed = prompt.trim();
    let Some(first) = trimmed.chars().next() else {
        return prompt.to_owned();
    };
    let ends_punct = matches!(trimmed.chars().last(), Some('?' | '.' | '!'));
    if first.is_uppercase() || ends_punct {
        let stripped = trimmed.trim_end_matches(['?', '.', '!']).trim_end();
        let keep_upper =
            stripped.starts_with("I ") || stripped.starts_with("I'") || stripped == "I";
        if keep_upper {
            return stripped.to_owned();
        }
        let mut chars = stripped.chars();
        match chars.next() {
            Some(c) => format!("{}{}", c.to_lowercase(), chars.as_str()),
            None => String::new(),
        }
    } else {
        let mut chars = trimmed.chars();
        match chars.next() {
            Some(c) => format!("{}{}?", c.to_uppercase(), chars.as_str()),
            None => String::new(),
        }
    }
}

#[cfg(any(test, feature = "engine"))]
fn statement_head(ir: &str) -> String {
    use centraid_assist::ast::{SelectStmt, Statement};
    match centraid_assist::parse::parse_statement(ir.trim()) {
        Ok(Statement::Chat) => "CHAT".to_owned(),
        Ok(Statement::Clarify) => "CLARIFY".to_owned(),
        Ok(Statement::Cancel) => "CANCEL".to_owned(),
        Ok(Statement::Undo) => "UNDO".to_owned(),
        Ok(Statement::More) => "MORE".to_owned(),
        Ok(Statement::Open(_)) => "OPEN".to_owned(),
        Ok(Statement::Eval(_)) => "EVAL".to_owned(),
        Ok(Statement::Select(SelectStmt::FreeAt(_))) => "FREE_AT".to_owned(),
        Ok(Statement::Select(SelectStmt::ClashesAt(_))) => "CLASHES_AT".to_owned(),
        Ok(Statement::Select(SelectStmt::Table(t))) => format!("TABLE:{}", t.table),
        Ok(Statement::Do(steps)) => {
            let ops: Vec<&str> = steps.iter().map(|s| s.op.as_str()).collect();
            format!("DO:{}", ops.join(","))
        }
        Err(_) => "ERR".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        canonicalize_stability_ir, contains_match_handle, statement_head,
        toggle_casing_and_punctuation,
    };
    use centraid_assist::ground::VaultMatch;

    #[test]
    fn stability_helpers_canonicalize_matches_and_toggle_surface() {
        let matches = vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "person".to_owned(),
            entity_id: "p1".to_owned(),
            title: "Priya Nair".to_owned(),
            detail: String::new(),
            overlap_words: Vec::new(),
        }];
        let ir = "do(touch.log(people=ref(@m1), notes='Met Priya'))";
        assert!(contains_match_handle(ir));
        assert!(!contains_match_handle("CHAT()"));
        assert_eq!(statement_head(ir), "DO:touch.log");
        assert_eq!(statement_head("CHAT()"), "CHAT");
        assert_eq!(
            canonicalize_stability_ir(ir, &matches, true),
            "do(touch.log(people=ref(@match(person:priya nair)), notes='met priya'))"
        );
        assert_eq!(
            toggle_casing_and_punctuation("what did i spend"),
            "What did i spend?"
        );
        assert_eq!(
            toggle_casing_and_punctuation("What did i spend?"),
            "what did i spend"
        );
        assert_eq!(toggle_casing_and_punctuation("I spent 50."), "I spent 50");
    }
}
