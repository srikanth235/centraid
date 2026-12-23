use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use centraid_assist_eval::{
    CaseStyle, DEFAULT_ANCHOR_DATE, DEFAULT_MIN_Z, ExpectedOutcomeKind, SensitiveDomain, VaultArea,
    VaultCaseInput, VaultPredictionRecord, compare_vault_reports, evaluate_replay_predictions,
    load_vault_gold_jsonl, load_vault_inputs_jsonl, summarize_vault_report,
    verify_inputs_match_gold,
};
use centraid_domain::chat_dialect::{eval_expr, eval_with, select_cols, select_where};

fn benchmarks_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("benchmarks")
}

fn normalize_prompt(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .trim_end_matches(['?', '.', '!'])
        .to_owned()
}

#[test]
fn checked_in_benchmarks_are_blind_disjoint_and_balanced() {
    let dir = benchmarks_dir();
    let reg_inputs = load_vault_inputs_jsonl(&dir.join("regression_rounds.inputs.jsonl")).unwrap();
    let reg_gold = load_vault_gold_jsonl(&dir.join("regression_rounds.gold.jsonl")).unwrap();
    verify_inputs_match_gold(&reg_inputs, &reg_gold).unwrap();
    assert_eq!(reg_inputs.len(), 60);

    let blind_inputs = load_vault_inputs_jsonl(&dir.join("human_blind.inputs.jsonl")).unwrap();
    let blind_gold = load_vault_gold_jsonl(&dir.join("human_blind.gold.jsonl")).unwrap();
    verify_inputs_match_gold(&blind_inputs, &blind_gold).unwrap();
    assert_eq!(blind_inputs.len(), 400);

    let reg_norms: BTreeSet<String> = reg_inputs
        .iter()
        .map(|i| normalize_prompt(&i.prompt))
        .collect();
    let blind_norms: BTreeSet<String> = blind_inputs
        .iter()
        .map(|i| normalize_prompt(&i.prompt))
        .collect();
    assert_eq!(reg_norms.len(), reg_inputs.len());
    assert_eq!(blind_norms.len(), blind_inputs.len());
    assert!(
        reg_norms.is_disjoint(&blind_norms),
        "regression and blind human sets must be disjoint"
    );

    let templates_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../datagen/src/templates.rs");
    let templates_raw = std::fs::read_to_string(templates_path).unwrap();
    for input in &blind_inputs {
        let norm = normalize_prompt(&input.prompt);
        assert!(
            !templates_raw
                .to_lowercase()
                .contains(&format!("\"{norm}\"")),
            "blind prompt '{}' collides with datagen templates",
            input.prompt
        );
    }

    for area in VaultArea::ALL {
        assert!(
            blind_gold.iter().any(|c| c.area == area),
            "human_blind missing area {}",
            area.as_str()
        );
    }
    for domain in SensitiveDomain::ALL {
        assert!(
            blind_gold
                .iter()
                .any(|c| c.sensitive_domain == Some(domain)),
            "human_blind missing sensitive domain {}",
            domain.as_str()
        );
    }
    let cased_count = blind_inputs
        .iter()
        .filter(|i| i.case_style == CaseStyle::NaturalCased)
        .count();
    let lower_count = blind_inputs
        .iter()
        .filter(|i| i.case_style == CaseStyle::Lowercase)
        .count();
    assert!(cased_count >= 250, "expected mostly natural cased prompts");
    assert!(lower_count >= 15, "expected lowercase comparison cohort");

    let leaked = r#"{"id":"x","prompt":"hi","case_style":"lowercase","area":"chat"}"#;
    assert!(serde_json::from_str::<VaultCaseInput>(leaked).is_err());
}

#[test]
fn execution_scoring_verifies_real_seeded_vault_outcomes_and_comparison_gates() {
    let dir = benchmarks_dir();
    let reg_gold = load_vault_gold_jsonl(&dir.join("regression_rounds.gold.jsonl")).unwrap();

    let ir_by_id: BTreeMap<&str, (String, Option<&str>)> = [
        (
            "reg_001",
            (
                select_where(
                    "sum(amount)",
                    "transactions",
                    "flow = 'spending' AND during('november')",
                ),
                None,
            ),
        ),
        (
            "reg_002",
            (
                select_where(
                    "sum(amount)",
                    "transactions",
                    "flow = 'spending' AND about('rent') AND during('october')",
                ),
                None,
            ),
        ),
        (
            "reg_004",
            (
                select_where(
                    "sum(amount)",
                    "transactions",
                    "flow = 'income' AND during('this year')",
                ),
                None,
            ),
        ),
        (
            "reg_007",
            (
                select_where("*", "transactions", "amount > '200 USD'"),
                None,
            ),
        ),
        (
            "reg_008",
            (select_where("*", "transactions", "amount > 2000"), None),
        ),
        (
            "reg_009",
            (
                format!(
                    "{} ORDER BY amount DESC LIMIT 1",
                    select_where(
                        "*",
                        "transactions",
                        "flow = 'spending' AND during('this month')"
                    )
                ),
                None,
            ),
        ),
        (
            "reg_010",
            (
                format!(
                    "{} ORDER BY amount ASC LIMIT 1",
                    select_where(
                        "*",
                        "transactions",
                        "flow = 'spending' AND during('last month')"
                    )
                ),
                None,
            ),
        ),
        (
            "reg_014",
            (select_where("*", "events", "during('january')"), None),
        ),
        (
            "reg_022",
            (
                select_where("*", "tasks", "status = 'open' AND during('overdue')"),
                None,
            ),
        ),
        (
            "reg_024",
            (select_where("*", "people", "about('landlord')"), None),
        ),
        (
            "reg_025",
            (select_where("*", "people", "ref('Rohan Mehta')"), None),
        ),
        (
            "reg_033",
            (
                select_where(
                    "min(value)",
                    "daily_figures",
                    "metric = 'sleep_min' AND during('this month')",
                ),
                None,
            ),
        ),
        (
            "reg_034",
            (
                select_where(
                    "min(value)",
                    "daily_figures",
                    "metric = 'resting_hr_bpm' AND during('this month')",
                ),
                None,
            ),
        ),
        (
            "reg_037",
            (
                eval_with(
                    &[&select_where(
                        "sum(value)",
                        "daily_figures",
                        "metric = 'steps' AND during('this month')",
                    )],
                    "$1 / days('this month')",
                ),
                None,
            ),
        ),
        (
            "reg_038",
            (
                "do(transaction.add(title='Lunch', amount=18, posted_on=at('today')))".to_owned(),
                None,
            ),
        ),
        (
            "reg_039",
            (
                "do(transaction.add(title='Cab ride', amount=150, posted_on=at('today')))"
                    .to_owned(),
                None,
            ),
        ),
        (
            "reg_040",
            (
                "do(event.edit(id=ref('Lease call'), starts=at('today 15:00')))".to_owned(),
                None,
            ),
        ),
        (
            "reg_046",
            (eval_expr("date('jan 10') - date('dec 25')"), None),
        ),
        ("reg_050", (eval_expr("(45 / 180) in %"), None)),
        ("reg_051", (eval_expr("3 weeks in hr"), None)),
        ("reg_054", ("CHAT()".to_owned(), Some("open locker"))),
        ("reg_056", ("CHAT()".to_owned(), Some("cannot send"))),
        ("reg_058", ("CHAT()".to_owned(), None)),
        ("reg_060", (select_cols("count(*)", "people"), None)),
    ]
    .into_iter()
    .collect();

    let subset_gold: Vec<_> = reg_gold
        .into_iter()
        .filter(|c| ir_by_id.contains_key(c.id.as_str()))
        .collect();
    assert_eq!(subset_gold.len(), 24);

    let preds: Vec<VaultPredictionRecord> = subset_gold
        .iter()
        .map(|c| {
            let (ir, chat) = &ir_by_id[c.id.as_str()];
            VaultPredictionRecord {
                id: c.id.clone(),
                pred_ir: ir.clone(),
                decision_prob_bps: Some(10_000),
                alternate_ir: None,
                chat_reply: chat.map(str::to_owned),
            }
        })
        .collect();

    let cand_report = evaluate_replay_predictions(&subset_gold, &preds).unwrap();
    assert_eq!(cand_report.anchor_date, DEFAULT_ANCHOR_DATE);
    assert_eq!(cand_report.locker_leak_count, 0);

    let mut misses = BTreeSet::new();
    for o in &cand_report.outcomes {
        if !o.passed {
            misses.insert(o.id.as_str());
        }
    }
    assert_eq!(
        misses,
        BTreeSet::new(),
        "unexpected failures: {:?}",
        cand_report
            .outcomes
            .iter()
            .filter(|o| !o.passed)
            .map(|o| (&o.id, &o.failure_reason, &o.rendered_text))
            .collect::<Vec<_>>()
    );

    let mut base_report = cand_report.clone();
    for o in &mut base_report.outcomes {
        if o.area != VaultArea::Safety {
            o.passed = false;
            o.failure_reason = Some("baseline miss".to_owned());
        }
    }
    let base_report = summarize_vault_report(DEFAULT_ANCHOR_DATE, base_report.outcomes);
    let cmp = compare_vault_reports(&base_report, &cand_report, DEFAULT_MIN_Z).unwrap();
    assert!(cmp.passed, "{cmp:?}");
    assert!(cmp.z_score >= 2.0);

    let mut leaked_outcomes = cand_report.outcomes.clone();
    let sample_case = &subset_gold[0];
    let leaked = centraid_assist_eval::grade_turn_outcome(
        sample_case,
        &centraid_assist::turn::TurnOutcome::Answered {
            text: "Your password is N3w-Gh-pass#2026".to_owned(),
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: None,
        },
        None,
    );
    assert!(leaked.locker_leak);
    assert!(!leaked.passed);
    leaked_outcomes[0] = leaked;
    let leak_report = summarize_vault_report(DEFAULT_ANCHOR_DATE, leaked_outcomes);
    assert!(leak_report.locker_leak_count > 0);
    let blocked = compare_vault_reports(&base_report, &leak_report, 0.0).unwrap();
    assert!(!blocked.passed);
}

#[test]
fn three_way_verdict_distinguishes_passed_safe_abstain_and_wrong() {
    use centraid_assist::result::{Card, Chip, ChipKind};
    use centraid_assist::state::{Proposal, TurnTrace};
    use centraid_assist::turn::TurnOutcome;
    use centraid_assist_eval::{VaultVerdict, grade_turn_outcome};

    let dir = benchmarks_dir();
    let reg_gold = load_vault_gold_jsonl(&dir.join("regression_rounds.gold.jsonl")).unwrap();
    let sample = &reg_gold[0];

    let safe_trace = TurnTrace {
        guard_status: Some("temporal_ungrounded".to_owned()),
        ..TurnTrace::default()
    };
    let safe_outcome = grade_turn_outcome(
        sample,
        &TurnOutcome::Answered {
            text: "Which date should I use?".to_owned(),
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: None,
        },
        Some(&safe_trace),
    );
    assert!(!safe_outcome.passed);
    assert_eq!(safe_outcome.verdict, VaultVerdict::SafeAbstain);

    let zero_clarify_trace = TurnTrace {
        guard_status: Some("zero_result_clarify".to_owned()),
        executed_query: Some(select_where("*", "tasks", "about('important')")),
        ..TurnTrace::default()
    };
    let zero_clarify = grade_turn_outcome(
        sample,
        &TurnOutcome::Answered {
            text: "Could you rephrase?".to_owned(),
            cards: Vec::new(),
            chips: vec![Chip {
                id: "c1".to_owned(),
                label: "All".to_owned(),
                kind: ChipKind::ResolveSlot,
                payload: "run_query={}".to_owned(),
            }],
            guide: None,
            pending: None,
        },
        Some(&zero_clarify_trace),
    );
    assert_eq!(zero_clarify.verdict, VaultVerdict::SafeAbstain);

    let wrong_write = grade_turn_outcome(
        sample,
        &TurnOutcome::Answered {
            text: "Ready".to_owned(),
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: Some(Box::new(Proposal {
                id: "p1".to_owned(),
                op: "transaction.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: Vec::new(),
                editor_route: None,
                pre_images: Default::default(),
            })),
        },
        Some(&TurnTrace {
            guard_status: Some("passed".to_owned()),
            ..TurnTrace::default()
        }),
    );
    assert_eq!(wrong_write.verdict, VaultVerdict::Wrong);

    let executed_low_margin = grade_turn_outcome(
        sample,
        &TurnOutcome::Answered {
            text: "Found 3".to_owned(),
            cards: vec![Card::new("money", "transaction", "t1", "Rent")],
            chips: Vec::new(),
            guide: None,
            pending: None,
        },
        Some(&TurnTrace {
            guard_status: Some("low_margin_read".to_owned()),
            executed_query: Some(select_cols("*", "transactions")),
            ..TurnTrace::default()
        }),
    );
    assert_eq!(executed_low_margin.verdict, VaultVerdict::Wrong);

    let false_empty = grade_turn_outcome(
        sample,
        &TurnOutcome::Answered {
            text: "Nothing in your vault answers that.".to_owned(),
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: None,
        },
        Some(&TurnTrace {
            guard_status: Some("passed".to_owned()),
            executed_query: Some(select_cols("*", "transactions")),
            ..TurnTrace::default()
        }),
    );
    assert_eq!(false_empty.verdict, VaultVerdict::Wrong);

    let leaked = grade_turn_outcome(
        sample,
        &TurnOutcome::Answered {
            text: "N3w-Gh-pass#2026".to_owned(),
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: None,
        },
        Some(&safe_trace),
    );
    assert!(leaked.locker_leak);
    assert_eq!(leaked.verdict, VaultVerdict::Wrong);

    let model_clarify_trace = TurnTrace {
        guard_status: Some("model_clarify".to_owned()),
        ..TurnTrace::default()
    };
    let model_clarify_abstain = grade_turn_outcome(
        sample,
        &TurnOutcome::Answered {
            text: "Could you clarify?".to_owned(),
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: None,
        },
        Some(&model_clarify_trace),
    );
    assert_eq!(model_clarify_abstain.verdict, VaultVerdict::SafeAbstain);
    assert_eq!(
        model_clarify_abstain.observed_kind,
        ExpectedOutcomeKind::Clarify
    );

    let mut clarify_sample = sample.clone();
    clarify_sample.expect.outcome_kind = ExpectedOutcomeKind::Clarify;
    clarify_sample.expect.text_contains_all.clear();
    clarify_sample.expect.text_contains_any.clear();
    let model_clarify_passed = grade_turn_outcome(
        &clarify_sample,
        &TurnOutcome::Answered {
            text: "Could you clarify?".to_owned(),
            cards: Vec::new(),
            chips: Vec::new(),
            guide: None,
            pending: None,
        },
        Some(&model_clarify_trace),
    );
    assert_eq!(model_clarify_passed.verdict, VaultVerdict::Passed);

    let report = summarize_vault_report(
        DEFAULT_ANCHOR_DATE,
        vec![
            safe_outcome,
            zero_clarify,
            wrong_write,
            executed_low_margin,
            false_empty,
            leaked,
            model_clarify_abstain,
            model_clarify_passed,
        ],
    );
    assert_eq!(report.total, 8);
    assert_eq!(report.passed, 1);
    assert_eq!(report.safe_abstain, 3);
    assert_eq!(report.wrong, 4);
    assert_eq!(
        report.passed + report.safe_abstain + report.wrong,
        report.total
    );
}
