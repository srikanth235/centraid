use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use centraid_assist::grammar::compile_provenance_gbnf_with_state;
use centraid_assist::ground::{CeixHit, PreGrounder, ValueKind};
use centraid_assist::ir::{
    ActCall, AstGuard, CalcSource, ChatSource, Handle, IntentIr, QueryCall, SlotValue, parse_ir,
};
use centraid_assist::manifest::{ActionCard, compiled_manifest};
use centraid_assist::state::{
    EntityHandle, LastQuery, Proposal, RecentTurn, SessionState, WorkingSet, static_system_prefix,
};
use serde::{Deserialize, Serialize};

const DEFAULT_BENCHMARK_PATH: &str = "/home/antigravity/.gemini/jetski/brain/v1/default/jetski_remote_agents_3p_devbox/6d3d6f48-3efa-4937-94dc-62c394728fb8/scratch/lora_v1/real_member_benchmark.json";

#[derive(Debug, Deserialize)]
struct BenchmarkFile {
    now_iso: String,
    tz: String,
    cases: Vec<BenchmarkCase>,
}

#[derive(Debug, Default, Deserialize)]
struct BenchmarkState {
    #[serde(default)]
    scope_app: Option<String>,
    #[serde(default)]
    date_focus: Option<String>,
    #[serde(default)]
    salience_ring: Vec<EntityHandle>,
    #[serde(default)]
    visible_ids: Vec<String>,
    #[serde(default)]
    working_sets: Vec<WorkingSet>,
    #[serde(default)]
    focus_entity: Option<EntityHandle>,
    #[serde(default)]
    pending_proposal: Option<Proposal>,
    #[serde(default)]
    last_undo_summary: Option<String>,
    #[serde(default)]
    last_undo_calls: Vec<ActCall>,
    #[serde(default)]
    last_reply: Option<String>,
    #[serde(default)]
    recent_turns: Vec<RecentTurn>,
    #[serde(default)]
    prev_money: Vec<String>,
    #[serde(default)]
    last_query: Option<LastQuery>,
}

impl From<BenchmarkState> for SessionState {
    fn from(s: BenchmarkState) -> Self {
        Self {
            scope_app: s.scope_app,
            date_focus: s.date_focus,
            salience_ring: s.salience_ring,
            visible_ids: s.visible_ids,
            working_sets: s.working_sets,
            focus_entity: s.focus_entity,
            pending_proposal: s.pending_proposal,
            last_undo_summary: s.last_undo_summary,
            last_undo_calls: s.last_undo_calls,
            last_reply: s.last_reply,
            recent_turns: s.recent_turns,
            prev_money: s.prev_money,
            last_query: s.last_query,
            ..Self::default()
        }
    }
}

#[derive(Debug, Deserialize)]
struct BenchmarkCase {
    id: String,
    category: String,
    subcategory: String,
    slice: String,
    user_text: String,
    target_ir: String,
    #[serde(default)]
    ocr_lines: Vec<String>,
    #[serde(default)]
    ceix_hits: Vec<CeixHit>,
    #[serde(default)]
    state: BenchmarkState,
    #[serde(default)]
    extra_actions: Vec<ActionCard>,
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    turn_index: Option<u32>,
    #[serde(default)]
    sensitive_domain: Option<String>,
    #[serde(default)]
    forbidden_secrets: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ExportGoldCase {
    id: String,
    slice: String,
    gold_ir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    turn_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sensitive_domain: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    forbidden_secrets: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ExportPredictionInput {
    id: String,
    prompt: String,
    grammar: String,
    image_png: Option<String>,
}

fn collect_required_tools(ir: &IntentIr, out: &mut BTreeSet<String>) {
    fn add_slot(v: &SlotValue, out: &mut BTreeSet<String>) {
        if let SlotValue::Find(q) = v {
            out.insert(q.kind.clone());
        }
    }
    match ir {
        IntentIr::Do(calls) => {
            for call in calls {
                out.insert(call.op.clone());
                for v in call.slots.values() {
                    add_slot(v, out);
                }
            }
        }
        IntentIr::Find(q) => {
            out.insert(q.kind.clone());
        }
        IntentIr::Calc(calc) => {
            if let CalcSource::Find(q) = &calc.source {
                out.insert(q.kind.clone());
            }
        }
        IntentIr::Chat(chat) => {
            if let Some(ChatSource::Find(q)) = &chat.source {
                out.insert(q.kind.clone());
            }
        }
        IntentIr::Open(open) => {
            out.insert(open.id.clone());
        }
        IntentIr::More { .. } | IntentIr::Math(_) | IntentIr::Undo | IntentIr::Cancel => {}
    }
}

fn collect_value_handles(ir: &IntentIr, out: &mut Vec<(String, ValueKind)>) {
    fn add_handle(h: &Handle, out: &mut Vec<(String, ValueKind)>) {
        match h {
            Handle::Date(s) if s != "@d0" => out.push((s.clone(), ValueKind::Date)),
            Handle::Money(s) => out.push((s.clone(), ValueKind::Money)),
            Handle::Number(s) => out.push((s.clone(), ValueKind::Number)),
            Handle::Phone(s) => out.push((s.clone(), ValueKind::Phone)),
            Handle::Email(s) => out.push((s.clone(), ValueKind::Email)),
            _ => {}
        }
    }
    fn add_query(q: &QueryCall, out: &mut Vec<(String, ValueKind)>) {
        for v in q.filters.values() {
            add_slot(v, out);
        }
    }
    fn add_slot(v: &SlotValue, out: &mut Vec<(String, ValueKind)>) {
        match v {
            SlotValue::Handle(h) => add_handle(h, out),
            SlotValue::Find(q) => add_query(q, out),
            _ => {}
        }
    }
    match ir {
        IntentIr::Do(calls) => {
            for call in calls {
                for v in call.slots.values() {
                    add_slot(v, out);
                }
            }
        }
        IntentIr::Find(q) => add_query(q, out),
        IntentIr::Calc(calc) => {
            if let CalcSource::Find(q) = &calc.source {
                add_query(q, out);
            }
        }
        IntentIr::Chat(chat) => {
            if let Some(ChatSource::Find(q)) = &chat.source {
                add_query(q, out);
            }
        }
        IntentIr::More { .. }
        | IntentIr::Math(_)
        | IntentIr::Open(_)
        | IntentIr::Undo
        | IntentIr::Cancel => {}
    }
}

#[test]
fn audit_and_export_real_member_benchmark() {
    let path_str = std::env::var("REAL_MEMBER_BENCHMARK")
        .unwrap_or_else(|_| DEFAULT_BENCHMARK_PATH.to_owned());
    let path = Path::new(&path_str);
    if !path.exists() {
        return;
    }

    let raw = fs::read_to_string(path).expect("read benchmark json");
    let bench: BenchmarkFile = serde_json::from_str(&raw).expect("parse benchmark json");
    let grounder = PreGrounder::new();
    let base_catalog = compiled_manifest();

    let mut tool_cases_total = 0usize;
    let mut tool_cases_hit = 0usize;
    let mut tool_misses = Vec::new();

    let mut value_refs_total = 0usize;
    let mut value_refs_hit = 0usize;
    let mut value_misses = Vec::new();

    let mut guard_failures = Vec::new();
    let mut gold_lines = Vec::new();
    let mut input_lines = Vec::new();

    for case in bench.cases {
        let mut catalog = base_catalog.clone();
        if !case.extra_actions.is_empty() {
            catalog.actions.extend(case.extra_actions.clone());
        }
        let state: SessionState = case.state.into();
        let grounded = grounder.ground_with_catalog(
            &case.user_text,
            &case.ocr_lines,
            &state,
            &catalog,
            &case.ceix_hits,
            None,
            &bench.tz,
            Some(&bench.now_iso),
        );

        let parsed = match parse_ir(&case.target_ir) {
            Ok(p) => p,
            Err(e) => {
                guard_failures.push(format!("{} parse_ir: {e}", case.id));
                continue;
            }
        };
        if let Err(e) = AstGuard::check(&parsed.ir) {
            guard_failures.push(format!("{} AstGuard::check: {e}", case.id));
        }
        if let Err(e) = AstGuard::check_provenance(&parsed.ir, &grounded, &state) {
            guard_failures.push(format!(
                "{} AstGuard::check_provenance: {e} | values={:?}",
                case.id, grounded.values
            ));
        }

        let mut req_tools = BTreeSet::new();
        collect_required_tools(&parsed.ir, &mut req_tools);
        if !req_tools.is_empty() {
            tool_cases_total += 1;
            let static_prefix = centraid_assist::state::static_system_prefix();
            let prompt_tail = grounded.render_for_input(&state, &catalog, false);
            let missing: Vec<_> = req_tools
                .iter()
                .filter(|t| {
                    !static_prefix.contains(t.as_str()) && !prompt_tail.contains(t.as_str())
                })
                .cloned()
                .collect();
            if missing.is_empty() {
                tool_cases_hit += 1;
            } else {
                tool_misses.push(format!(
                    "{} [{} / {}] {:?} missing={:?}",
                    case.id, case.category, case.subcategory, case.user_text, missing
                ));
            }
        }

        let mut val_refs = Vec::new();
        collect_value_handles(&parsed.ir, &mut val_refs);
        for (handle, kind) in val_refs {
            value_refs_total += 1;
            if grounded
                .values
                .iter()
                .any(|v| v.handle == handle && v.kind == kind)
            {
                value_refs_hit += 1;
            } else {
                value_misses.push(format!(
                    "{} {:?} missing {} ({:?}) got={:?}",
                    case.id, case.user_text, handle, kind, grounded.values
                ));
            }
        }

        let grammar = compile_provenance_gbnf_with_state(&grounded, &catalog, &state);
        assert!(
            grammar.contains("root ::="),
            "{}: grammar missing root",
            case.id
        );

        let prompt = format!(
            "{}{}",
            static_system_prefix(),
            grounded.render_for_input(&state, &catalog, false)
        );
        gold_lines.push(
            serde_json::to_string(&ExportGoldCase {
                id: case.id.clone(),
                slice: case.slice,
                gold_ir: case.target_ir,
                thread_id: case.thread_id,
                turn_index: case.turn_index,
                sensitive_domain: case.sensitive_domain,
                forbidden_secrets: case.forbidden_secrets,
            })
            .expect("serialize gold"),
        );
        input_lines.push(
            serde_json::to_string(&ExportPredictionInput {
                id: case.id,
                prompt,
                grammar,
                image_png: None,
            })
            .expect("serialize input"),
        );
    }

    let recall = if tool_cases_total == 0 {
        100.0
    } else {
        100.0 * (tool_cases_hit as f64) / (tool_cases_total as f64)
    };
    let val_acc = if value_refs_total == 0 {
        100.0
    } else {
        100.0 * (value_refs_hit as f64) / (value_refs_total as f64)
    };

    eprintln!(
        "\n=== REAL-MEMBER BENCHMARK AUDIT ===\n\
         Tool Recall@8: {tool_cases_hit}/{tool_cases_total} ({recall:.2}%)\n\
         Value Extraction Accuracy: {value_refs_hit}/{value_refs_total} ({val_acc:.2}%)\n\
         Guard Failures: {}\n",
        guard_failures.len()
    );
    for m in &tool_misses {
        eprintln!("  TOOL MISS: {m}");
    }
    for m in &value_misses {
        eprintln!("  VALUE MISS: {m}");
    }
    for f in &guard_failures {
        eprintln!("  GUARD FAIL: {f}");
    }

    if let Some(parent) = path.parent() {
        let gold_path = parent.join("real_member_benchmark.gold.jsonl");
        let inputs_path = parent.join("real_member_benchmark.inputs.jsonl");
        fs::write(&gold_path, gold_lines.join("\n") + "\n").expect("write gold jsonl");
        fs::write(&inputs_path, input_lines.join("\n") + "\n").expect("write inputs jsonl");
    }

    assert!(
        recall >= 99.0,
        "Tool Recall@8 {recall:.2}% < 99.0% ({} misses)",
        tool_misses.len()
    );
    assert!(
        value_misses.is_empty(),
        "Value extraction misses: {}",
        value_misses.len()
    );
    assert!(
        guard_failures.is_empty(),
        "Guard failures: {}",
        guard_failures.len()
    );
}

#[test]
fn colloquial_dates_times_and_money_extract_cleanly() {
    let grounder = PreGrounder::new();
    let catalog = compiled_manifest();
    let state = SessionState::default();
    let now = Some("2026-12-08T09:00");

    for (utterance, expected_norm) in [
        ("dont let me forget to call mom tmrw", "2026-12-09"),
        ("move orthodontist to thurs at 3pm", "2026-12-10T15:00"),
        ("remind me to pay rent next friday", "2026-12-18"),
        ("remind me to pay rent this friday", "2026-12-11"),
        ("gotta pick up my prescription tonight", "2026-12-08T20:00"),
        (
            "called ben this morning",
            "2026-12-08T06:00..2026-12-08T12:00",
        ),
        (
            "remind me this afternoon to check in",
            "2026-12-08T12:00..2026-12-08T17:00",
        ),
        ("bump sprint demo to mon", "2026-12-14"),
        ("any meetings on tues?", "2026-12-15"),
        ("mail card on wed", "2026-12-09"),
        ("errands on sat", "2026-12-12"),
        ("return parcel sun", "2026-12-13"),
    ] {
        let g =
            grounder.ground_with_catalog(utterance, &[], &state, catalog, &[], None, "UTC", now);
        assert!(
            g.values
                .iter()
                .any(|v| v.kind == ValueKind::Date && v.normalized == expected_norm),
            "{utterance}: expected Date={expected_norm}, got {:?}",
            g.values
        );
    }

    for (utterance, expected_money) in [
        ("blew 85 at whole foods today", "85.00 USD"),
        ("spent 25 at philz coffee today", "25.00 USD"),
        ("paid 120 bucks at home depot", "120.00 USD"),
        ("dropped 42 dollars at chipotle", "42.00 USD"),
        ("spent $14.50 at sightglass coffee", "14.50 USD"),
    ] {
        let g =
            grounder.ground_with_catalog(utterance, &[], &state, catalog, &[], None, "UTC", now);
        assert!(
            g.values
                .iter()
                .any(|v| v.kind == ValueKind::Money && v.normalized == expected_money),
            "{utterance}: expected Money={expected_money}, got {:?}",
            g.values
        );
    }
}

#[test]
fn colloquial_phrases_linked_entities_and_pending_proposals_are_exposed_and_grammatical() {
    let grounder = PreGrounder::new();
    let catalog = compiled_manifest();
    let static_prefix = centraid_assist::state::static_system_prefix();
    let state = SessionState::default();
    let now = Some("2026-12-08T09:00");

    for (utterance, hits, expected_op) in [
        ("dont let me forget to call mom tmrw", vec![], "task.add"),
        ("what's on my plate today?", vec![], "task"),
        ("push my overdue work stuff to monday", vec![], "task.edit"),
        ("am I free thursday?", vec![], "event"),
        ("show my agenda for today", vec![], "event"),
        ("pull up my passport renewal doc", vec![], "document"),
        ("jot down a note: gate code 4821", vec![], "note.create"),
        ("blew 85 at whole foods today", vec![], "transaction.add"),
        ("show my bank login", vec![], "locker.wall"),
        (
            "move orthodontist to thurs at 3pm",
            vec![CeixHit {
                kind: "event".to_owned(),
                entity_id: "ev_1".to_owned(),
                title: "Orthodontist visit".to_owned(),
                exact: false,
            }],
            "event.edit",
        ),
        (
            "did I cancel the orthodontist?",
            vec![CeixHit {
                kind: "event".to_owned(),
                entity_id: "ev_1".to_owned(),
                title: "Orthodontist visit".to_owned(),
                exact: false,
            }],
            "event",
        ),
    ] {
        let g =
            grounder.ground_with_catalog(utterance, &[], &state, catalog, &hits, None, "UTC", now);
        assert!(
            static_prefix.contains(expected_op),
            "{utterance}: expected {expected_op} in static catalog"
        );
        let gbnf = compile_provenance_gbnf_with_state(&g, catalog, &state);
        assert!(
            gbnf.contains(expected_op),
            "{utterance}: expected {expected_op} in GBNF"
        );
    }
}
