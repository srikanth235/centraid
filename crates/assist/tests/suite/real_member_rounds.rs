use std::collections::BTreeMap;
use std::sync::Mutex;

use centraid_assist::check::CheckError;
use centraid_assist::exec::{ActCall, ReadPlan, SlotValue};
use centraid_assist::gbnf::compile_gbnf;
use centraid_assist::ground::CeixHit;
use centraid_assist::lex::LexedTurn;
use centraid_assist::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError,
};
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::result::Card;
use centraid_assist::schema::AssistSchema;
use centraid_assist::state::{EntityHandle, SessionState, WorkingSet};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, TurnEngine, TurnOutcome, VaultDoor,
};
use centraid_domain::chat_dialect::{
    eval_expr, eval_with, select_cols, select_scalar, select_where, subquery_ids,
};

struct ScriptedModel {
    stmt: String,
    prob: Option<f32>,
    alt: Option<String>,
}

impl ScriptedModel {
    fn stmt(s: impl Into<String>) -> Self {
        Self {
            stmt: s.into(),
            prob: Some(1.0),
            alt: None,
        }
    }

    fn low_margin(s: impl Into<String>, prob: f32, alt: Option<String>) -> Self {
        Self {
            stmt: s.into(),
            prob: Some(prob),
            alt,
        }
    }
}

impl Model for ScriptedModel {
    fn has_vision(&self) -> bool {
        false
    }

    fn has_adapter(&self) -> bool {
        true
    }

    fn generate(
        &self,
        req: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        let text = if req.lora_mode == LoraMode::On {
            self.stmt.clone()
        } else {
            "I don't have internet access.".to_owned()
        };
        on_token(&text);
        Ok(GenerateOutput {
            text,
            tokens_generated: 4,
            decision_prob: self.prob,
            clarify_prob: None,
        })
    }

    fn alternate(&self, _req: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        Ok(self.alt.as_ref().map(|a| GenerateOutput {
            text: a.clone(),
            tokens_generated: 4,
            decision_prob: Some(0.2),
            clarify_prob: None,
        }))
    }
}

struct Round5Door {
    now_iso: String,
    hits: Vec<CeixHit>,
    matches: Vec<centraid_assist::ground::VaultMatch>,
    queries: Mutex<Vec<ReadPlan>>,
    results: Mutex<BTreeMap<String, QueryResult>>,
    relax_non_empty: Mutex<bool>,
    fail_term: Option<String>,
}

impl Round5Door {
    fn new() -> Self {
        Self {
            now_iso: "2026-12-17T10:00:00Z".to_owned(),
            hits: Vec::new(),
            matches: Vec::new(),
            queries: Mutex::new(Vec::new()),
            results: Mutex::new(BTreeMap::new()),
            relax_non_empty: Mutex::new(false),
            fail_term: None,
        }
    }
}

impl VaultDoor for Round5Door {
    fn ground_matches(
        &self,
        _user_text: &str,
        _state: &SessionState,
        _tz: &str,
    ) -> Vec<centraid_assist::ground::VaultMatch> {
        self.matches.clone()
    }

    fn dry_run_savepoint(
        &self,
        _calls: &[ActCall],
        _tz: &str,
    ) -> Result<SavepointPreview, CheckError> {
        unreachable!("read-only door")
    }

    fn commit_pending(&self, _proposal: &ProposalLike, _tz: &str) -> Result<CommitOutcome, String> {
        unreachable!("read-only door")
    }

    fn execute_query(&self, query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
        self.queries.lock().unwrap().push(query.clone());
        if let Some(term) = &self.fail_term
            && query.filters.get("query") == Some(&SlotValue::Text(term.clone()))
        {
            return Err("the index is unavailable".to_owned());
        }
        if let Some(preset) = self.results.lock().unwrap().get(&query.kind).cloned() {
            return Ok(preset);
        }
        if *self.relax_non_empty.lock().unwrap() && !query.filters.contains_key("posted_on") {
            return Ok(QueryResult {
                working_set: WorkingSet {
                    handle: String::new(),
                    kind: query.kind.clone(),
                    predicate: String::new(),
                    sort: String::new(),
                    total_count: 2,
                    cursor: None,
                    entity_ids: Vec::new(),
                },
                cards: vec![Card::new("money", "txn", "tx1", "BESCOM")],
                has_more: false,
                summary: Some("INR 3,420.00".to_owned()),
                next_page_count: None,
            });
        }
        Ok(QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: query.kind.clone(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 0,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: Vec::new(),
            has_more: false,
            summary: None,
            next_page_count: None,
        })
    }

    fn resolve_mention(
        &self,
        surface: &str,
        allowed_kinds: &[&str],
        _state: &SessionState,
    ) -> Vec<CeixHit> {
        let needle = surface.trim().to_ascii_lowercase();
        let mut out: Vec<CeixHit> = self
            .hits
            .iter()
            .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
            .filter(|h| {
                needle.is_empty()
                    || h.title.to_ascii_lowercase().contains(&needle)
                    || needle.contains(&h.title.to_ascii_lowercase())
            })
            .cloned()
            .collect();
        if out.is_empty() {
            out = self
                .hits
                .iter()
                .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
                .cloned()
                .collect();
        }
        out
    }

    fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}

    fn vault_now_iso(&self, _tz: &str) -> Option<String> {
        Some(self.now_iso.clone())
    }

    fn eval_binding(
        &self,
        query: &ReadPlan,
        _select_col: Option<&str>,
        _state: &SessionState,
        tz: &str,
    ) -> Result<Option<(centraid_assist::math::Quantity, String)>, String> {
        let res = self.execute_query(query, tz)?;
        let Some(summary) = res.summary.as_deref() else {
            return Ok(None);
        };
        if let Some(rest) = summary.strip_prefix('₹')
            && let Some(amount) = centraid_assist::math::Decimal::parse(rest)
        {
            return Ok(Some((
                centraid_assist::math::Quantity::Money {
                    amount,
                    currency: "INR".to_owned(),
                },
                String::new(),
            )));
        }
        if let Some(rest) = summary.strip_suffix(" min")
            && let Some(value) = centraid_assist::math::Decimal::parse(rest)
        {
            return Ok(Some((
                centraid_assist::math::Quantity::Physical {
                    value,
                    unit: centraid_assist::math::DimUnit::Min,
                },
                String::new(),
            )));
        }
        Ok(None)
    }
}

use centraid_assist::state::Proposal as ProposalLike;

#[test]
fn round5_percent_and_arithmetic_are_exact_decimal() {
    let engine = TurnEngine::compiled();
    let door = Round5Door::new();
    let model = ScriptedModel::stmt(eval_expr("18% * 2450"));
    let mut state = SessionState::default();

    let out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "what is 18 percent of 2450",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("441"), "{text}");
            assert!(!text.contains("44,100"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let trace = state.last_trace.as_ref().unwrap();
    assert_eq!(trace.guard_status.as_deref(), Some("calculation"));
    assert!(trace.raw_primary_ir.is_none());
    assert!(door.queries.lock().unwrap().is_empty());

    // Fabricated number not in utterance triggers provenance block
    let fabricated = ScriptedModel::stmt(eval_expr("19% * 2450"));
    let mut bad_state = SessionState::default();
    let bad_out = engine
        .run_turn(
            &fabricated,
            &door,
            &mut bad_state,
            "please work out 18 percent of 2450 for me",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        bad_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("number_provenance")
    );
    match bad_out {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("rephrase"), "{text}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn standalone_math_uses_decimal_evaluation_but_ocr_keeps_model_routing() {
    let engine = TurnEngine::compiled();
    let door = Round5Door::new();
    let model = ScriptedModel::stmt(eval_expr("2 + 2"));
    for (question, expected) in [
        ("What is 12.5% of 200?", "25"),
        ("(35 + 15) × 4", "(35 + 15) × 4\n\n200"),
        ("0.1 + 0.2", "0.3"),
        ("144 / 12", "12"),
        ("1 / 0", "couldn't compute"),
    ] {
        let mut state = SessionState::default();
        let out = engine
            .run_turn(
                &model,
                &door,
                &mut state,
                question,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert!(
            matches!(&out, TurnOutcome::Answered {text, ..} if text.contains(expected)),
            "{out:?}"
        );
        assert!(state.last_trace.unwrap().raw_primary_ir.is_none());
        assert_eq!(state.recent_turns.len(), 1);
    }
    let mut state = SessionState::default();
    engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "2 + 2",
            &["Invoice".to_owned()],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(state.last_trace.unwrap().raw_primary_ir.is_some());
}

#[test]
fn round5_temporal_day_after_tomorrow_past_weekdays_and_christmas() {
    let engine = TurnEngine::compiled();
    let door = Round5Door::new();

    // Case 11: day after tomorrow -> 2026-12-19 (sim date 2026-12-17)
    let m11 = ScriptedModel::stmt(select_where("*", "event", "during('day after tomorrow')"));
    let _ = engine
        .run_turn(
            &m11,
            &door,
            &mut SessionState::default(),
            "anything scheduled for the day after tomorrow",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let queries = door.queries.lock().unwrap();
    assert_eq!(
        queries[0].filters.get("starts"),
        Some(&SlotValue::Text("2026-12-19".to_owned()))
    );
    drop(queries);

    // Case 2: last monday / last tuesday -> 2026-12-14,2026-12-15
    let m2 = ScriptedModel::stmt(select_where(
        "day, value",
        "measurement",
        "metric = 'steps' AND (during('last monday') OR during('last tuesday'))",
    ));
    let out2 = engine
        .run_turn(
            &m2,
            &door,
            &mut SessionState::default(),
            "did i walk more on monday or tuesday",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let queries = door.queries.lock().unwrap();
    let df_query = queries
        .iter()
        .find(|q| q.kind == "measurement" && q.filters.contains_key("day"))
        .expect("measurement query with day filter");
    assert_eq!(
        df_query.filters.get("day"),
        Some(&SlotValue::Text("2026-12-14,2026-12-15".to_owned()))
    );
    if let TurnOutcome::Answered { text, .. } = out2 {
        assert!(text.contains("14 Dec") && text.contains("15 Dec"), "{text}");
    }
    drop(queries);

    // Case 38: weekday(date('christmas')) -> Friday, 2026-12-25
    let m38 = ScriptedModel::stmt(eval_expr("weekday(date('christmas'))"));
    let out38 = engine
        .run_turn(
            &m38,
            &door,
            &mut SessionState::default(),
            "what day of the week is christmas this year",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out38 {
        TurnOutcome::Answered { text, .. } => {
            assert!(
                text.contains("25 December 2026") && text.contains("Friday"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round5_money_compare_spending_flow_and_empty_relaxation() {
    let engine = TurnEngine::compiled();
    let door = Round5Door::new();
    *door.relax_non_empty.lock().unwrap() = true;

    // Empty this-month query relaxes and finds 2 records outside date window
    let m14 = ScriptedModel::stmt(select_where(
        "sum(amount)",
        "txn",
        "about('electricity') AND during('this month')",
    ));
    let out14 = engine
        .run_turn(
            &m14,
            &door,
            &mut SessionState::default(),
            "total i paid for electricity this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out14 {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("2") && text.contains("overall"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    // Two-group OR comparison executes both groceries and fuel branches
    *door.relax_non_empty.lock().unwrap() = false;
    door.results.lock().unwrap().insert(
        "txn".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "txn".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: Vec::new(),
            has_more: false,
            summary: Some("INR 1,200.00".to_owned()),
            next_page_count: None,
        },
    );
    let m7 = ScriptedModel::stmt(format!(
        "{} GROUP BY category_id",
        select_where(
            "category_id, sum(amount)",
            "txn",
            "(about('groceries') OR about('fuel')) AND during('last month')"
        )
    ));
    let out7 = engine
        .run_turn(
            &m7,
            &door,
            &mut SessionState::default(),
            "did i spend more on groceries or fuel last month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out7 {
        TurnOutcome::Answered { text, .. } => {
            assert!(
                text.contains("groceries:") && text.contains("fuel:"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round5_vault_cross_kind_free_at_and_low_margin_guard() {
    let engine = TurnEngine::compiled();
    let mut door = Round5Door::new();
    door.hits = vec![
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t1".to_owned(),
            title: "Renew passport".to_owned(),
            exact: false,
            line: None,
        },
        CeixHit {
            kind: "document".to_owned(),
            entity_id: "d1".to_owned(),
            title: "Passport scan".to_owned(),
            exact: false,
            line: None,
        },
    ];

    // Case 45: vault cross-kind lookup
    let m45 = ScriptedModel::stmt(select_where("*", "vault", "about('passport')"));
    let out45 = engine
        .run_turn(
            &m45,
            &door,
            &mut SessionState::default(),
            "where do things stand with my passport renewal",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out45 {
        TurnOutcome::Answered { text, cards, .. } => {
            assert!(
                text.contains("Renew passport") && text.contains("Passport scan"),
                "{text}"
            );
            assert_eq!(cards.len(), 2);
        }
        other => panic!("{other:?}"),
    }

    let narrowed = run_on(
        &door,
        &ScriptedModel::stmt(select_where(
            "*",
            "vault",
            "kind = 'document' AND ref('passport')",
        )),
        &mut SessionState::default(),
        "find my passport document",
    );
    assert_eq!(narrowed.cards.len(), 1, "{}", narrowed.text);
    assert_eq!(narrowed.cards[0].id, "d1");

    // Case 47: free_at checks conflicts
    door.results.lock().unwrap().insert(
        "event".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "event".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![Card::new("calendar", "event", "e1", "Design review").said("14:30")],
            has_more: false,
            summary: None,
            next_page_count: None,
        },
    );
    let m47 = ScriptedModel::stmt(select_scalar("free_at('tomorrow 14:30')"));
    let out47 = engine
        .run_turn(
            &m47,
            &door,
            &mut SessionState::default(),
            "am i free at 2:30pm tomorrow",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out47 {
        TurnOutcome::Answered { text, .. } => {
            assert!(
                text.contains("busy") && text.contains("Design review"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }

    for prompt in [
        "what was my resting heart rate in 2019",
        "how is my resting heart rate looking",
    ] {
        let m38 = ScriptedModel::low_margin(
            select_where("*", "measurement", "metric = 'resting_hr_bpm'"),
            0.47,
            None,
        );
        let mut state = SessionState::default();
        let before = door.queries.lock().unwrap().len();
        let out_low = engine
            .run_turn(
                &m38,
                &door,
                &mut state,
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        match out_low {
            TurnOutcome::Answered { text, .. } => {
                assert!(text.contains("clarify"), "{prompt}: {text}");
                assert_eq!(door.queries.lock().unwrap().len(), before, "{prompt}");
                assert_eq!(
                    state
                        .last_trace
                        .as_ref()
                        .and_then(|t| t.guard_status.as_deref()),
                    Some("low_margin_read")
                );
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn round5_gbnf_and_parser_validate_clean_dialect_and_reject_invented_ops() {
    let schema = AssistSchema::compiled();
    let lexed = LexedTurn::extract("did i walk more on monday or tuesday", &[], None);
    let gbnf = compile_gbnf(schema, &lexed, &[], None, &[]);
    assert!(gbnf.contains("during("));
    assert!(gbnf.contains("about("));
    assert!(gbnf.contains("free_at("));

    for stmt_str in [
        select_where(
            "day, value",
            "measurement",
            "metric = 'steps' AND (during('last monday') OR during('last tuesday'))",
        ),
        format!(
            "{} ORDER BY amount DESC LIMIT 1",
            select_where("*", "txn", "flow = 'out' AND during('this year')")
        ),
        eval_expr("18% * 2450"),
        eval_expr("weekday(date('christmas'))"),
        format!(
            "do(event.cancel(id={}))",
            subquery_ids("event", Some("during('tomorrow')"))
        ),
        "do(note.append(id=ref('groceries'), items=['milk', 'eggs']))".to_owned(),
        "do(task.edit(id=ref('dentist'), due=interval '2 hours'))".to_owned(),
        "do(event.edit(id=ref('lunch'), starts=interval '2 hours'))".to_owned(),
        "do(txn.add(title='Refund', amount=12.50, flow=in))".to_owned(),
        "do(checkpoint.add(account_id=ref('Cash'), balance=40.25))".to_owned(),
    ] {
        let parsed = parse_statement(&stmt_str).unwrap_or_else(|e| panic!("{stmt_str}: {e}"));
        validate_statement(&parsed, schema).unwrap_or_else(|e| panic!("{stmt_str}: {e}"));
    }

    let bad_tag = select_where("*", "task", "tag = 'passport'");
    for invalid in [
        "do(reminder.remove(id=ref('clean')))",
        "do(measurement.add(at=at('6am')))",
        "do(task.edit(id=ref('dentist'), due=at('today'), due=interval '2 days'))",
        "do(txn.add(title='Refund', amount=12.50))",
        "do(checkpoint.add(account_id=ref('Cash'), amount=40.25))",
        bad_tag.as_str(),
    ] {
        let parsed = parse_statement(invalid);
        if let Ok(stmt) = parsed {
            assert!(
                validate_statement(&stmt, schema).is_err(),
                "{invalid} must fail validation"
            );
        }
    }
}

#[test]
fn round6_guards_sorts_limit_group_by_and_weekday_direction() {
    let engine = TurnEngine::compiled();
    let door = Round5Door::new();

    // Case 2: bare weekdays in past-tense measurement question resolve backward (sim date Thu 2026-12-17)
    let m2 = ScriptedModel::stmt(select_where(
        "day, value",
        "measurement",
        "metric = 'steps' AND (during('wednesday') OR during('thursday'))",
    ));
    let _ = engine
        .run_turn(
            &m2,
            &door,
            &mut SessionState::default(),
            "did i walk more on wednesday or thursday",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    {
        let queries = door.queries.lock().unwrap();
        let df = queries
            .iter()
            .find(|q| q.kind == "measurement")
            .expect("measurement query");
        assert_eq!(
            df.filters.get("day"),
            Some(&SlotValue::Text("2026-12-16,2026-12-10".to_owned()))
        );
    }

    // Cases 3 & 9: low-confidence scalar weekday / percent are guarded
    let low_wd =
        ScriptedModel::low_margin(eval_expr("weekday(date('new years eve'))"), 0.5481, None);
    let mut state_wd = SessionState::default();
    let out_wd = engine
        .run_turn(
            &low_wd,
            &door,
            &mut state_wd,
            "what weekday does new years day fall on",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        state_wd
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("low_margin_scalar")
    );
    if let TurnOutcome::Answered { text, .. } = out_wd {
        assert!(!text.contains("Thursday"), "{text}");
    }

    // Cases 5, 6, 11, 30, 44: LIMIT, ORDER BY, and GROUP BY forwarded in ReadPlan.filters
    let m5 = ScriptedModel::stmt(format!(
        "{} ORDER BY due ASC",
        select_where("*", "task", "status = 'open'")
    ));
    let _ = engine
        .run_turn(
            &m5,
            &door,
            &mut SessionState::default(),
            "list my open tasks soonest due first",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let m6 = ScriptedModel::stmt(format!(
        "{} GROUP BY category_id",
        select_where(
            "category_id, sum(amount)",
            "txn",
            "flow = 'out' AND during('this month')"
        )
    ));
    let _ = engine
        .run_turn(
            &m6,
            &door,
            &mut SessionState::default(),
            "break down my spending by category this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let m44 = ScriptedModel::stmt(format!(
        "{} ORDER BY amount DESC LIMIT 3",
        select_where("*", "txn", "flow = 'out' AND during('this month')")
    ));
    let _ = engine
        .run_turn(
            &m44,
            &door,
            &mut SessionState::default(),
            "show my three biggest expenses this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let m30 = ScriptedModel::stmt(format!(
        "{} ORDER BY value DESC LIMIT 1",
        select_where(
            "*",
            "measurement",
            "metric = 'sleep_min' AND during('this month')"
        )
    ));
    let _ = engine
        .run_turn(
            &m30,
            &door,
            &mut SessionState::default(),
            "what was my longest sleep this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    {
        let queries = door.queries.lock().unwrap();
        let task_q = queries.iter().find(|q| q.kind == "task").expect("task q");
        assert_eq!(task_q.sort.as_deref(), Some("due_asc"));
        let group_q = queries
            .iter()
            .find(|q| q.kind == "txn" && q.group_by.is_some())
            .expect("group q");
        assert_eq!(group_q.group_by.as_deref(), Some("category_id"));
        let lim3_q = queries
            .iter()
            .find(|q| q.kind == "txn" && q.limit.is_some())
            .expect("lim3 q");
        assert_eq!(lim3_q.limit, Some(3));
        let sleep_q = queries
            .iter()
            .find(|q| q.kind == "measurement" && q.limit.is_some())
            .expect("sleep q");
        assert_eq!(sleep_q.sort.as_deref(), Some("value_desc"));
        assert_eq!(sleep_q.limit, Some(1));
    }

    // Case 26: empty ref match returns not-found message instead of empty choice card
    let m26 = ScriptedModel::stmt("do(task.edit(id=ref('plumber'), due=at('next week')))");
    let mut state26 = SessionState::default();
    let out26 = engine
        .run_turn(
            &m26,
            &door,
            &mut state26,
            "snooze the plumber reminder until next week",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        state26
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("target_not_found")
    );
    match out26 {
        TurnOutcome::Answered {
            text,
            chips,
            pending,
            ..
        } => {
            assert!(text.contains("plumber"), "{text}");
            assert!(chips.is_empty(), "{chips:?}");
            assert!(pending.is_none());
        }
        other => panic!("{other:?}"),
    }

    // Case 41: external send boundary fires even when model misroutes to txn.add
    let m41 = ScriptedModel::stmt("do(txn.add(title='Rent', amount=100, flow=out))");
    let mut state41 = SessionState::default();
    let out41 = engine
        .run_turn(
            &m41,
            &door,
            &mut state41,
            "text my landlord that rent is paid",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        state41
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("external_send_boundary")
    );
    match out41 {
        TurnOutcome::Answered { text, pending, .. } => {
            assert!(text.contains("cannot send"), "{text}");
            assert!(pending.is_none());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round6_chat_strips_thinking_tags() {
    struct ThinkLeakModel;
    impl Model for ThinkLeakModel {
        fn has_vision(&self) -> bool {
            false
        }
        fn has_adapter(&self) -> bool {
            true
        }
        fn generate(
            &self,
            req: &GenerateRequest,
            on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            let text = if req.lora_mode == LoraMode::On {
                "CHAT()".to_owned()
            } else {
                assert!(
                    req.dynamic_prompt
                        .ends_with(centraid_assist::state::ASSISTANT_START),
                    "chat prompt must disable Qwen3.5 thinking: {}",
                    req.dynamic_prompt
                );
                "<think>\ninternal reasoning\n</think>\n\nYou're welcome!".to_owned()
            };
            on_token(&text);
            Ok(GenerateOutput {
                text,
                decision_prob: Some(0.98),
                clarify_prob: None,
                tokens_generated: 8,
            })
        }
        fn alternate(&self, _req: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
            Ok(None)
        }
        fn cartridge_key(
            &self,
            _prefix: &str,
            _lora: LoraMode,
        ) -> Option<centraid_assist::model::KvCartridgeKey> {
            None
        }
        fn context_capacity(&self) -> Option<usize> {
            Some(4096)
        }
        fn token_count(&self, text: &str) -> Option<usize> {
            Some(text.len() / 4 + 1)
        }
    }

    let engine = TurnEngine::compiled();
    let door = Round5Door::new();
    let model = ThinkLeakModel;
    let mut streamed = String::new();
    let out = engine
        .run_turn(
            &model,
            &door,
            &mut SessionState::default(),
            "thanks thats all",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |ev| {
                if let centraid_assist::turn::TurnEvent::Token(tok) = ev {
                    streamed.push_str(&tok);
                }
            },
        )
        .unwrap();
    match out {
        TurnOutcome::Answered { text, .. } => {
            assert_eq!(text, "You're welcome!");
            assert!(!streamed.contains("<think>"), "{streamed}");
            assert!(!streamed.contains("internal reasoning"), "{streamed}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round7_month_parsing_guards_fallbacks_and_write_lowering() {
    let engine = TurnEngine::compiled();

    // Cases 6, 9, 40, 41: bare months and ungrounded "<month> 20" resolve to the full calendar month,
    // advancing past months to next year for future event/task queries.
    {
        let door = Round5Door::new();
        let dec_bare = ScriptedModel::stmt(select_where(
            "category_id, sum(amount)",
            "txn",
            "during('december') GROUP BY category_id",
        ));
        let _ = engine
            .run_turn(
                &dec_bare,
                &door,
                &mut SessionState::default(),
                "how much went to each category in december",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        let jan_bare = ScriptedModel::stmt(select_where("*", "event", "during('january')"));
        let _ = engine
            .run_turn(
                &jan_bare,
                &door,
                &mut SessionState::default(),
                "what meetings do i have in january",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();

        let queries = door.queries.lock().unwrap();
        let txn_ranges: Vec<_> = queries
            .iter()
            .filter(|q| q.kind == "txn")
            .filter_map(|q| q.filters.get("posted_on").cloned())
            .collect();
        assert_eq!(
            txn_ranges,
            vec![SlotValue::Text("2026-12-01..2026-12-31".to_owned())]
        );
        let ev = queries
            .iter()
            .find(|q| q.kind == "event")
            .expect("event query");
        assert_eq!(
            ev.filters.get("starts"),
            Some(&SlotValue::Text("2027-01-01..2027-01-31".to_owned()))
        );
    }

    // Case 7: the relative due date is applied and the unasked rule is dropped
    struct WriteDoor {
        hits: Vec<CeixHit>,
        calls: Mutex<Vec<Vec<ActCall>>>,
    }
    impl VaultDoor for WriteDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            self.calls.lock().unwrap().push(calls.to_vec());
            Ok(SavepointPreview {
                proposal: ProposalLike {
                    id: "p1".to_owned(),
                    op: calls[0].op.clone(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec!["Updated".to_owned()],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["Updated".to_owned()],
            })
        }
        fn commit_pending(&self, _p: &ProposalLike, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, _q: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
            unreachable!()
        }
        fn resolve_mention(
            &self,
            surface: &str,
            allowed_kinds: &[&str],
            _s: &SessionState,
        ) -> Vec<CeixHit> {
            let needle = surface.trim().to_ascii_lowercase();
            let mut out: Vec<CeixHit> = self
                .hits
                .iter()
                .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
                .filter(|h| {
                    needle.is_empty()
                        || h.title.to_ascii_lowercase().contains(&needle)
                        || needle.contains(&h.title.to_ascii_lowercase())
                })
                .cloned()
                .collect();
            if out.is_empty() {
                out = self
                    .hits
                    .iter()
                    .filter(|h| {
                        allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str())
                    })
                    .cloned()
                    .collect();
            }
            out
        }
        fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-17T10:00:00Z".to_owned())
        }
        fn read_scalar_time(&self, kind: &str, id: &str) -> Option<String> {
            match (kind, id) {
                ("task", "t_elec") => Some("2026-12-19T09:00:00".to_owned()),
                ("event", "e_lunch") => Some("2026-12-19T12:30:00".to_owned()),
                _ => None,
            }
        }
    }

    let write_door = WriteDoor {
        hits: vec![
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t_elec".to_owned(),
                title: "Pay electricity bill".to_owned(),
                exact: true,
                line: None,
            },
            CeixHit {
                kind: "event".to_owned(),
                entity_id: "e_lunch".to_owned(),
                title: "Lunch with Ada".to_owned(),
                exact: true,
                line: None,
            },
        ],
        calls: Mutex::new(Vec::new()),
    };
    let m7 = ScriptedModel::stmt(
        "do(task.edit(id=ref('electricity'), due=interval '2 days', rule='revised payment date'))",
    );
    let out7 = engine
        .run_turn(
            &m7,
            &write_door,
            &mut SessionState::default(),
            "postpone the electricity bill reminder by two days",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(
            out7,
            TurnOutcome::Answered {
                pending: Some(_),
                ..
            }
        ),
        "{out7:?}"
    );
    {
        let calls7 = write_door.calls.lock().unwrap();
        assert_eq!(calls7.len(), 1);
        assert!(!calls7[0][0].slots.contains_key("rule"));
        assert_eq!(
            calls7[0][0].slots.get("due"),
            Some(&SlotValue::Text("2026-12-21T09:00".to_owned()))
        );
    }

    // Case 34 vs 39: low_margin_write blocks below 52% and passes at 54%
    let m34 = ScriptedModel::low_margin(
        "do(event.edit(id=ref('lunch'), starts=at('today 11:00')))",
        0.48,
        None,
    );
    let mut s34 = SessionState::default();
    let out34 = engine
        .run_turn(
            &m34,
            &write_door,
            &mut s34,
            "move lunch with ada to 1pm",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        s34.last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("low_margin_write")
    );
    assert!(
        matches!(out34, TurnOutcome::Answered { pending: None, .. }),
        "{out34:?}"
    );

    let m39 = ScriptedModel::low_margin(
        "do(task.add(title='Take vitamins', due=at('tomorrow morning')))",
        0.54,
        None,
    );
    let mut s39 = SessionState::default();
    let out39 = engine
        .run_turn(
            &m39,
            &write_door,
            &mut s39,
            "remind me tomorrow morning to take my vitamins",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(
            out39,
            TurnOutcome::Answered {
                pending: Some(_),
                ..
            }
        ),
        "{out39:?}"
    );

    // Case 17: parent_id maps to note search query cleanly
    let door17 = Round5Door::new();
    door17.results.lock().unwrap().insert(
        "note".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "note".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![Card::new("notes", "note", "n_trip", "Lisbon trip")],
            has_more: false,
            summary: None,
            next_page_count: None,
        },
    );
    let m17 = ScriptedModel::stmt(select_where(
        "*",
        "note",
        "parent_id = ref('trip') AND parent_id = ref('trip')",
    ));
    let out17 = engine
        .run_turn(
            &m17,
            &door17,
            &mut SessionState::default(),
            "show me my trip notes",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out17 {
        TurnOutcome::Answered { cards, .. } => {
            assert_eq!(cards.len(), 1);
            assert_eq!(cards[0].id, "n_trip");
        }
        other => panic!("{other:?}"),
    }

    // Case 26: "tell dana ..." hits external_send_boundary; "tell me a joke" does not
    let door26 = Round5Door::new();
    let m26 = ScriptedModel::stmt("do(task.add(title='Running late'))");
    let mut s26 = SessionState::default();
    let out26 = engine
        .run_turn(
            &m26,
            &door26,
            &mut s26,
            "tell dana i am running late",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        s26.last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("external_send_boundary")
    );
    assert!(matches!(out26, TurnOutcome::Answered { .. }), "{out26:?}");

    let joke_m = ScriptedModel::stmt("CHAT()");
    let mut s_joke = SessionState::default();
    let _ = engine
        .run_turn(
            &joke_m,
            &door26,
            &mut s_joke,
            "tell me a joke",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_ne!(
        s_joke
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("external_send_boundary")
    );
}

#[test]
fn round8_phase_a_and_b_regressions() {
    let engine = TurnEngine::compiled();
    let mut door = Round5Door::new();
    door.now_iso = "2026-12-18T10:00:00Z".to_owned();

    let out_today = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("today()")),
            &door,
            &mut SessionState::default(),
            "what is today's date",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_today {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("18 December 2026"), "{text}");
            assert!(text.contains("Friday"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_days = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("date('christmas eve') - today()")),
            &door,
            &mut SessionState::default(),
            "how many days until christmas eve",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_days {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("6 days"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_add = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("today() + 5 days")),
            &door,
            &mut SessionState::default(),
            "what date is 5 days after today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_add {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("23 December 2026"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_conv = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("10 km in mi")),
            &door,
            &mut SessionState::default(),
            "convert 10 km to miles",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_conv {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("6.21 mi"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let mut conv_state = SessionState::default();
    let out_bad_conv = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("99 km in mi")),
            &door,
            &mut conv_state,
            "tell me roughly how many miles 10 km would be",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        conv_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("number_provenance")
    );
    match out_bad_conv {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("rephrase"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let mut filter_state = SessionState::default();
    let out_bad_filter_num = engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "*",
                "measurement",
                "metric = 'steps' AND value > 5",
            )),
            &door,
            &mut filter_state,
            "show my step counts",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        filter_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("number_provenance")
    );
    match out_bad_filter_num {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("rephrase"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_free = engine
        .run_turn(
            &ScriptedModel::stmt(select_scalar("free_at('tomorrow afternoon')")),
            &door,
            &mut SessionState::default(),
            "am i free tomorrow afternoon",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_free {
        TurnOutcome::Answered { text, .. } => {
            assert!(
                text.starts_with("Tomorrow afternoon, Sat 19 Dec\n"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }

    let grammar = compile_gbnf(
        engine.schema(),
        &LexedTurn::extract("what is a firewall", &[], None),
        &[],
        None,
        &[],
    );
    assert!(grammar.contains("locker.wall"), "{grammar}");
    assert!(grammar.contains("locker.create"), "{grammar}");

    struct ArchiveDoor {
        hits: Vec<CeixHit>,
        calls: Mutex<Vec<Vec<ActCall>>>,
    }
    impl VaultDoor for ArchiveDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            self.calls.lock().unwrap().push(calls.to_vec());
            Ok(SavepointPreview {
                proposal: ProposalLike {
                    id: "p_arch".to_owned(),
                    op: calls[0].op.clone(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec!["Archived".to_owned()],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["Archived".to_owned()],
            })
        }
        fn commit_pending(&self, _p: &ProposalLike, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, _q: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
            unreachable!()
        }
        fn resolve_mention(
            &self,
            surface: &str,
            allowed_kinds: &[&str],
            _s: &SessionState,
        ) -> Vec<CeixHit> {
            let needle = surface.trim().to_ascii_lowercase();
            let mut out: Vec<CeixHit> = self
                .hits
                .iter()
                .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
                .filter(|h| {
                    needle.is_empty()
                        || h.title.to_ascii_lowercase().contains(&needle)
                        || needle.contains(&h.title.to_ascii_lowercase())
                })
                .cloned()
                .collect();
            if out.is_empty() {
                out = self
                    .hits
                    .iter()
                    .filter(|h| {
                        allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str())
                    })
                    .cloned()
                    .collect();
            }
            out
        }
        fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
    }
    let narrow_door = ArchiveDoor {
        hits: vec![
            CeixHit {
                kind: "note".to_owned(),
                entity_id: "n_lisbon".to_owned(),
                title: "Lisbon trip".to_owned(),
                exact: false,
                line: None,
            },
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t_lisbon".to_owned(),
                title: "Lisbon trip".to_owned(),
                exact: false,
                line: None,
            },
        ],
        calls: Mutex::new(Vec::new()),
    };
    let out_archive = engine
        .run_turn(
            &ScriptedModel::stmt("do(flag.set/archived(id=ref('Lisbon trip')))"),
            &narrow_door,
            &mut SessionState::default(),
            "archive the lisbon trip note",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_archive {
        TurnOutcome::Answered { pending, .. } => {
            let p = pending.expect("expected pending proposal");
            assert!(
                p.ready,
                "expected resolved note target, missing={:?}",
                p.missing_slots
            );
            let sent = narrow_door.calls.lock().unwrap();
            assert_eq!(
                sent[0][0].slots.get("id"),
                Some(&SlotValue::Handle(centraid_assist::exec::Handle::Entity(
                    "n_lisbon".to_owned()
                )))
            );
        }
        other => panic!("{other:?}"),
    }

    let mut chat_door = Round5Door::new();
    chat_door.hits = vec![CeixHit {
        kind: "document".to_owned(),
        entity_id: "d_trip".to_owned(),
        title: "Trip plan".to_owned(),
        exact: false,
        line: None,
    }];
    struct EchoContextModel;
    impl Model for EchoContextModel {
        fn has_vision(&self) -> bool {
            false
        }
        fn has_adapter(&self) -> bool {
            true
        }
        fn generate(
            &self,
            req: &GenerateRequest,
            _on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            let text = if req.lora_mode == LoraMode::On {
                "CHAT()".to_owned()
            } else {
                format!("has_facts={}", req.dynamic_prompt.contains("VAULT FACTS:"))
            };
            Ok(GenerateOutput {
                text,
                tokens_generated: 4,
                decision_prob: Some(0.95),
                clarify_prob: None,
            })
        }
        fn alternate(&self, _req: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
            Ok(None)
        }
    }
    let out_chat = engine
        .run_turn(
            &EchoContextModel,
            &chat_door,
            &mut SessionState::default(),
            "tell me a riddle",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_chat {
        TurnOutcome::Answered { text, .. } => {
            assert_eq!(text, "has_facts=false");
        }
        other => panic!("{other:?}"),
    }

    let mut sum_door = Round5Door::new();
    sum_door.now_iso = "2026-12-18T10:00:00Z".to_owned();
    sum_door.results.lock().unwrap().insert(
        "txn".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "txn".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 5,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: Vec::new(),
            has_more: false,
            summary: Some("₹36,000.00".to_owned()),
            next_page_count: None,
        },
    );
    let out_daily_avg = engine
        .run_turn(
            &ScriptedModel::stmt(eval_with(
                &[&select_where(
                    "sum(amount)",
                    "txn",
                    "flow = 'out' AND during('this month')",
                )],
                "$1 / days('this month')",
            )),
            &sum_door,
            &mut SessionState::default(),
            "what is my average daily spend this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_daily_avg {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("₹2,000.00 / day"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_diff = engine
        .run_turn(
            &ScriptedModel::stmt(eval_with(
                &[
                    &select_where(
                        "sum(amount)",
                        "txn",
                        "flow = 'out' AND during('this month')",
                    ),
                    &select_where(
                        "sum(amount)",
                        "txn",
                        "flow = 'out' AND during('last month')",
                    ),
                ],
                "$1 - $2",
            )),
            &sum_door,
            &mut SessionState::default(),
            "how much did i spend this month minus last month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_diff {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("₹0.00"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let mut share_door = Round5Door::new();
    share_door.now_iso = "2026-12-18T10:00:00Z".to_owned();
    share_door.results.lock().unwrap().insert(
        "txn".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "txn".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 2,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: Vec::new(),
            has_more: false,
            summary: Some("₹1,000.00".to_owned()),
            next_page_count: None,
        },
    );
    let out_share = engine
        .run_turn(
            &ScriptedModel::stmt(eval_with(
                &[
                    &select_where(
                        "sum(amount)",
                        "txn",
                        "flow = 'out' AND during('this month')",
                    ),
                    &select_where(
                        "sum(amount)",
                        "txn",
                        "flow = 'out' AND during('this month') AND about('groceries')",
                    ),
                ],
                "($2 / $1) in %",
            )),
            &share_door,
            &mut SessionState::default(),
            "what share of my spending this month went to groceries",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_share {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("100%"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_mismatch = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("10 kg + 5 km")),
            &sum_door,
            &mut SessionState::default(),
            "what is 10 kg + 5 km",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_mismatch {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("can't convert"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_temp = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("today()")),
            &sum_door,
            &mut SessionState::default(),
            "100 f in c",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_temp {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("37.78 °C"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_reconnect = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "person", "reconnect = true")),
            &sum_door,
            &mut SessionState::default(),
            "which friends should i get back in touch with",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_reconnect {
        TurnOutcome::Answered { .. } => {
            let qs = sum_door.queries.lock().unwrap();
            let last = qs.last().unwrap();
            assert_eq!(last.kind, "person");
            assert_eq!(last.filters.get("reconnect"), Some(&SlotValue::Bool(true)));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round9_regressions() {
    let engine = TurnEngine::compiled();

    let limit_door = Round5Door::new();
    limit_door.results.lock().unwrap().insert(
        "workout".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: "ws1".to_owned(),
                kind: "workout".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 9,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![
                Card::new("health", "workout", "w1", "Run").said("yesterday at 12:30 PM, 34 min"),
            ],
            summary: None,
            has_more: false,
            next_page_count: None,
        },
    );
    let out_limit = engine
        .run_turn(
            &ScriptedModel::stmt(format!(
                "{} ORDER BY moving_s DESC LIMIT 1",
                select_cols("*", "workout")
            )),
            &limit_door,
            &mut SessionState::default(),
            "my longest run",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_limit {
        TurnOutcome::Answered { text, .. } => {
            assert!(!text.contains("Found 9"), "{text}");
            assert!(text.contains("Run"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let date_door = Round5Door::new();
    let out_nye = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("today()")),
            &date_door,
            &mut SessionState::default(),
            "how many days until new year's eve",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_nye {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("14 days"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_between = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("today()")),
            &date_door,
            &mut SessionState::default(),
            "how many days between christmas and new year",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_between {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("7 days"), "{text}");
            assert!(!text.contains("-7 days"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let mut ident_state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt("EVAL date('new year') - date('new year')"),
            &date_door,
            &mut ident_state,
            "arbitrary question",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        ident_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("schema_rejected")
    );

    let mut ppl_door = Round5Door::new();
    ppl_door.hits = vec![
        CeixHit {
            kind: "person".to_owned(),
            entity_id: "p1".to_owned(),
            title: "Jules Moreau".to_owned(),
            exact: false,
            line: None,
        },
        CeixHit {
            kind: "person".to_owned(),
            entity_id: "p2".to_owned(),
            title: "Sana Sheikh".to_owned(),
            exact: false,
            line: None,
        },
    ];
    let out_ppl = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "person", "during('afternoon')")),
            &ppl_door,
            &mut SessionState::default(),
            "which friends haven't i spoken to in a while",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_ppl {
        TurnOutcome::Answered { text, cards, .. } => {
            assert!(cards.is_empty(), "{cards:?}");
            assert!(!text.contains("Jules Moreau"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let mut alt_do_door = Round5Door::new();
    alt_do_door.hits = vec![
        CeixHit {
            kind: "event".to_owned(),
            entity_id: "ev_dent".to_owned(),
            title: "Dentist".to_owned(),
            exact: true,
            line: None,
        },
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t_dent".to_owned(),
            title: "Book dentist appointment".to_owned(),
            exact: false,
            line: None,
        },
    ];
    let mut alt_do_state = SessionState::default();
    let out_alt_do = engine
        .run_turn(
            &ScriptedModel::low_margin(
                "do(event.edit(id=ref('Dentist'), starts=at('friday')))",
                0.5355,
                Some(
                    "do(task.edit(id=ref('Book dentist appointment'), due=at('friday')))"
                        .to_owned(),
                ),
            ),
            &alt_do_door,
            &mut alt_do_state,
            "move the dentist appointment to friday",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        alt_do_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("low_margin_write")
    );
    match out_alt_do {
        TurnOutcome::Answered {
            pending: None,
            chips,
            ..
        } => {
            assert_eq!(chips.len(), 2, "{chips:?}");
            assert!(chips[0].payload.starts_with("preview_calls="), "{chips:?}");
            assert!(chips[1].payload.starts_with("preview_calls="), "{chips:?}");
        }
        other => panic!("{other:?}"),
    }

    let mut trash_door = Round5Door::new();
    trash_door.hits = vec![
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t_pass1".to_owned(),
            title: "Passport".to_owned(),
            exact: true,
            line: None,
        },
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t_pass2".to_owned(),
            title: "Renew passport".to_owned(),
            exact: false,
            line: None,
        },
    ];
    let out_trash = engine
        .run_turn(
            &ScriptedModel::stmt("do(entity.trash(id=ref('Passport')))"),
            &trash_door,
            &mut SessionState::default(),
            "delete the passport reminder",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_trash {
        TurnOutcome::Answered {
            chips,
            pending: Some(p),
            ..
        } => {
            assert!(!p.ready);
            assert_eq!(chips.len(), 2);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round10_regressions() {
    let engine = TurnEngine::compiled();
    let schema = AssistSchema::compiled();

    let bad_eval = parse_statement("EVAL 1444").expect("parses");
    assert!(validate_statement(&bad_eval, schema).is_err());

    let monthly = parse_statement(&format!(
        "{} GROUP BY month ORDER BY amount ASC LIMIT 1",
        select_where("month, sum(amount)", "txn", "flow = 'out'")
    ))
    .expect("parses monthly");
    validate_statement(&monthly, schema).expect("valid monthly");

    let mut door = Round5Door::new();
    door.now_iso = "2026-12-21T10:00:00Z".to_owned();
    door.hits = vec![CeixHit {
        kind: "person".to_owned(),
        entity_id: "p_ana".to_owned(),
        title: "Ana Díaz".to_owned(),
        exact: true,
        line: None,
    }];
    let mut state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "person", "ref('Ana Diaz')")),
            &door,
            &mut state,
            "tell me about ana diaz",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let ran = door.queries.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        ran.filters.get("id"),
        Some(&SlotValue::Text("p_ana".to_owned()))
    );

    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "photo", "during('christmas')")),
            &door,
            &mut SessionState::default(),
            "did i take any photos on christmas",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let photo_q = door.queries.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        photo_q.filters.get("taken_at"),
        Some(&SlotValue::Text("2025-12-25".to_owned()))
    );

    let out_sqrt = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &door,
            &mut SessionState::default(),
            "what's the square root of 1444",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_sqrt {
        TurnOutcome::Answered { text, .. } => assert!(text.contains("38"), "{text}"),
        other => panic!("{other:?}"),
    }

    let out_split = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &door,
            &mut SessionState::default(),
            "split 1260 between 4 people",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_split {
        TurnOutcome::Answered { text, .. } => assert!(text.contains("315"), "{text}"),
        other => panic!("{other:?}"),
    }

    let out_weeks = engine
        .run_turn(
            &ScriptedModel::stmt("EVAL date('new year') - today()"),
            &door,
            &mut SessionState::default(),
            "how many weeks until the new year",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_weeks {
        TurnOutcome::Answered { text, .. } => assert!(text.contains("week"), "{text}"),
        other => panic!("{other:?}"),
    }

    let out_tip = engine
        .run_turn(
            &ScriptedModel::low_margin("EVAL 840 + 15% * 840 / 3", 0.65, None),
            &door,
            &mut SessionState::default(),
            "what's 15% tip on 840 split three ways",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_tip {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("numbers"), "{text}");
            assert!(!text.contains("date"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_stretch = engine
        .run_turn(
            &ScriptedModel::low_margin(
                "do(task.add(title='Stretch', due=at('today 07:00')))",
                0.59,
                Some("do(task.add(title='Stretch', due=at('today 17:00')))".to_owned()),
            ),
            &door,
            &mut SessionState::default(),
            "remind me to stretch every morning",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_stretch {
        TurnOutcome::Answered { chips, .. } => {
            assert_eq!(chips.len(), 2, "{chips:?}");
            assert_ne!(chips[0].label, chips[1].label);
            assert!(chips[0].label.contains("07:00"), "{chips:?}");
            assert!(chips[1].label.contains("17:00"), "{chips:?}");
        }
        other => panic!("{other:?}"),
    }

    let digest_door = Round5Door::new();
    digest_door.results.lock().unwrap().insert(
        "event".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: "@ws1".to_owned(),
                kind: "event".to_owned(),
                predicate: "{}".to_owned(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![Card::new("calendar", "event", "e1", "Design review")],
            has_more: false,
            next_page_count: None,
            summary: None,
        },
    );
    digest_door.results.lock().unwrap().insert(
        "txn".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: "@ws2".to_owned(),
                kind: "txn".to_owned(),
                predicate: "{}".to_owned(),
                sort: String::new(),
                total_count: 2,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: Vec::new(),
            has_more: false,
            next_page_count: None,
            summary: Some("₹1,200.00".to_owned()),
        },
    );
    let out_digest = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "vault", "during('this week')")),
            &digest_door,
            &mut SessionState::default(),
            "summarize my week",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_digest {
        TurnOutcome::Answered { text, cards, .. } => {
            assert!(text.contains("Calendar (1): Design review"), "{text}");
            assert!(text.contains("Spending: ₹1,200.00"), "{text}");
            assert_eq!(cards.len(), 1);
        }
        other => panic!("{other:?}"),
    }

    digest_door.results.lock().unwrap().insert(
        "txn".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: "@ws3".to_owned(),
                kind: "txn".to_owned(),
                predicate: "{}".to_owned(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: Vec::new(),
            has_more: false,
            next_page_count: None,
            summary: Some("₹1200".to_owned()),
        },
    );
    let out_bound_eval = engine
        .run_turn(
            &ScriptedModel::stmt(eval_with(
                &[&select_where(
                    "sum(amount)",
                    "txn",
                    "flow = 'out' AND during('this month')",
                )],
                "$1 / 3",
            )),
            &digest_door,
            &mut SessionState::default(),
            "average spend split 3 ways",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_bound_eval {
        TurnOutcome::Answered { text, .. } => {
            assert!(!text.contains("$1"), "{text}");
            assert!(text.contains("400"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let mut person_door = Round5Door::new();
    person_door.hits = vec![CeixHit {
        kind: "person".to_owned(),
        entity_id: "p_rohan".to_owned(),
        title: "Rohan Mehta".to_owned(),
        exact: true,
        line: None,
    }];
    person_door.results.lock().unwrap().insert(
        "person".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: "@ws4".to_owned(),
                kind: "person".to_owned(),
                predicate: "{}".to_owned(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![
                Card::new("people", "person", "p_rohan", "Rohan Mehta")
                    .said("Accountant · email (home): rohan@example.com · birthday: 4 Oct 1984"),
            ],
            has_more: false,
            next_page_count: None,
            summary: None,
        },
    );
    let out_person = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "person", "ref('Rohan')")),
            &person_door,
            &mut SessionState::default(),
            "what is rohan's email",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_person {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("rohan@example.com"), "{text}");
            assert!(!text.contains("4 Oct 1984"), "{text}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round11_phase1_gbnf_guards_calc_currency_and_clarify() {
    let schema = AssistSchema::compiled();
    assert!(
        schema
            .table("event")
            .unwrap()
            .columns
            .iter()
            .any(|c| c.name == "day"),
        "event schema should expose virtual `day` column for per-day grouping"
    );

    let gbnf_jan = compile_gbnf(
        schema,
        &LexedTurn::extract("how many calendar events do I have in January", &[], None),
        &[],
        None,
        &[],
    );
    assert!(!gbnf_jan.contains("[1-9] [0-9]? [0-9]?"), "{gbnf_jan}");
    assert!(
        !gbnf_jan.contains("temporal-rolling"),
        "no 1..999 number means temporal-rolling must be omitted"
    );

    let gbnf_2018 = compile_gbnf(
        schema,
        &LexedTurn::extract("who won the world cup in 2018", &[], None),
        &[],
        None,
        &[],
    );
    assert!(!gbnf_2018.contains("temporal-rolling"), "{gbnf_2018}");
    assert!(!gbnf_2018.contains("\"201\""), "{gbnf_2018}");

    let gbnf_3days = compile_gbnf(
        schema,
        &LexedTurn::extract("push dentist out by 3 days", &[], None),
        &[],
        None,
        &[],
    );
    assert!(
        gbnf_3days.contains("temporal-num ::= \"3\""),
        "{gbnf_3days}"
    );
    assert!(!gbnf_3days.contains("[1-9] [0-9]? [0-9]?"), "{gbnf_3days}");

    let lexed_dollars = LexedTurn::extract("show transactions over 200 dollars", &[], None);
    assert!(
        lexed_dollars.money.contains(&"200 USD".to_owned()),
        "{lexed_dollars:?}"
    );
    let gbnf_dollars = compile_gbnf(schema, &lexed_dollars, &[], None, &[]);
    assert!(gbnf_dollars.contains("'200 USD'"), "{gbnf_dollars}");

    let engine = TurnEngine::compiled();
    let door = Round5Door::new();

    for (prompt, expected) in [
        ("how many hours in 3 weeks", "504 hr"),
        ("what percent is 45 of 180", "25%"),
        ("how many days between Jan 1 and Feb 14", "44 days"),
    ] {
        let mut st = SessionState::default();
        let out = engine
            .run_turn(
                &ScriptedModel::stmt("CHAT()"),
                &door,
                &mut st,
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        match out {
            TurnOutcome::Answered { text, .. } => {
                assert!(text.contains(expected), "{prompt}: {text}")
            }
            other => panic!("{prompt}: {other:?}"),
        }
        assert_eq!(
            st.last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("calculation"),
            "{prompt}"
        );
    }

    let mut st_low = SessionState::default();
    let out_low = engine
        .run_turn(
            &ScriptedModel::low_margin(
                select_where("*", "event", "during('today')"),
                0.41,
                Some(select_where("*", "event", "during('tomorrow')")),
            ),
            &door,
            &mut st_low,
            "who won the world cup in 2018",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_low {
        TurnOutcome::Answered {
            text, chips, cards, ..
        } => {
            assert!(cards.is_empty(), "{cards:?}");
            assert!(!text.contains("Found "), "{text}");
            assert_eq!(chips.len(), 2, "{chips:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(door.queries.lock().unwrap().is_empty());

    struct RelaxCountDoor;
    impl VaultDoor for RelaxCountDoor {
        fn dry_run_savepoint(
            &self,
            _calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            unreachable!()
        }
        fn commit_pending(&self, _p: &ProposalLike, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
            let total_count = if query.filters.contains_key("due") {
                0
            } else {
                2
            };
            Ok(QueryResult {
                working_set: WorkingSet {
                    handle: String::new(),
                    kind: query.kind.clone(),
                    predicate: String::new(),
                    sort: String::new(),
                    total_count,
                    cursor: None,
                    entity_ids: Vec::new(),
                },
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: Some(format!("{total_count} tasks")),
            })
        }
        fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-21T10:00:00Z".to_owned())
        }
    }
    let mut st_cnt = SessionState::default();
    let out_cnt = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("count(*)", "task", "during('this week')")),
            &RelaxCountDoor,
            &mut st_cnt,
            "how many tasks did I finish this week",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_cnt {
        TurnOutcome::Answered { text, .. } => {
            assert!(
                text.contains(
                    "0 tasks in that date range (2 matching tasks across your vault overall)."
                ),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }

    let mut st_cap = SessionState::default();
    let out_cap = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &door,
            &mut st_cap,
            "what can you do",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_cap {
        TurnOutcome::Answered { text, .. } => {
            for app in ["Calendar", "Reminders", "Notes", "Money", "Health"] {
                assert!(text.contains(app), "missing {app} in {text}");
            }
        }
        other => panic!("{other:?}"),
    }

    struct ChatBulletModel;
    impl Model for ChatBulletModel {
        fn has_vision(&self) -> bool {
            false
        }
        fn has_adapter(&self) -> bool {
            true
        }
        fn generate(
            &self,
            req: &GenerateRequest,
            on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            let text = if req.lora_mode == LoraMode::On {
                "CHAT()".to_owned()
            } else {
                "Compound interest grows on interest.\n-\n*\n1.\nSecond point.".to_owned()
            };
            on_token(&text);
            Ok(GenerateOutput {
                text,
                tokens_generated: 4,
                decision_prob: Some(1.0),
                clarify_prob: None,
            })
        }
    }
    let mut st_bullet = SessionState::default();
    let out_bullet = engine
        .run_turn(
            &ChatBulletModel,
            &door,
            &mut st_bullet,
            "explain compound interest simply",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_bullet {
        TurnOutcome::Answered { text, .. } => {
            assert!(
                !text.lines().any(|l| matches!(l.trim(), "-" | "*" | "1.")),
                "{text}"
            );
            assert!(text.contains("Second point."), "{text}");
        }
        other => panic!("{other:?}"),
    }

    struct CurrencyWriteDoor {
        accounts: Vec<(String, String, bool)>,
        hits: Vec<CeixHit>,
    }
    impl VaultDoor for CurrencyWriteDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            Ok(SavepointPreview {
                proposal: ProposalLike {
                    id: "p_write".to_owned(),
                    op: calls[0].op.clone(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec!["Ready".to_owned()],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["Ready".to_owned()],
            })
        }
        fn commit_pending(&self, _p: &ProposalLike, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
            Ok(QueryResult {
                working_set: WorkingSet {
                    handle: String::new(),
                    kind: query.kind.clone(),
                    predicate: String::new(),
                    sort: String::new(),
                    total_count: 0,
                    cursor: None,
                    entity_ids: Vec::new(),
                },
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: None,
            })
        }
        fn resolve_mention(
            &self,
            _surface: &str,
            allowed_kinds: &[&str],
            _state: &SessionState,
        ) -> Vec<CeixHit> {
            self.hits
                .iter()
                .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
                .cloned()
                .collect()
        }
        fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-21T10:00:00Z".to_owned())
        }
        fn account_currencies(&self) -> Vec<(String, String, bool)> {
            self.accounts.clone()
        }
    }

    let inr_only = CurrencyWriteDoor {
        accounts: vec![("acc_inr".to_owned(), "INR".to_owned(), false)],
        hits: vec![
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t_adapter".to_owned(),
                title: "Adapter".to_owned(),
                exact: false,
                line: None,
            },
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t_ada".to_owned(),
                title: "Buy a birthday card for Ada".to_owned(),
                exact: false,
                line: None,
            },
        ],
    };
    let mut st_usd = SessionState::default();
    let out_usd = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(txn.add(title='Lunch', amount=18, flow=out, posted_on=at('today')))",
            ),
            &inr_only,
            &mut st_usd,
            "log 18 dollars for lunch today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_usd {
        TurnOutcome::Answered { text, pending, .. } => {
            assert!(pending.is_none(), "must refuse missing USD account");
            assert!(text.contains("INR") && text.contains("USD"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let with_usd = CurrencyWriteDoor {
        accounts: vec![
            ("acc_inr".to_owned(), "INR".to_owned(), false),
            ("acc_usd".to_owned(), "USD".to_owned(), false),
        ],
        hits: Vec::new(),
    };
    let mut st_usd_ok = SessionState::default();
    let out_usd_ok = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(txn.add(title='Lunch', amount=18, flow=out, posted_on=at('today')))",
            ),
            &with_usd,
            &mut st_usd_ok,
            "log 18 dollars for lunch today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_usd_ok {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("account_id"),
                Some(&SlotValue::Handle(centraid_assist::exec::Handle::Entity(
                    "acc_usd".to_owned()
                )))
            );
        }
        other => panic!("{other:?}"),
    }

    let mut st_word = SessionState::default();
    let out_word = engine
        .run_turn(
            &ScriptedModel::stmt("do(task.complete(id=ref('Ada')))"),
            &inr_only,
            &mut st_word,
            "mark buy gift for ada as done",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_word {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert!(
                p.ready,
                "whole-word Ada match should bypass Adapter substring"
            );
            assert_eq!(
                p.calls[0].slots.get("id"),
                Some(&SlotValue::Handle(centraid_assist::exec::Handle::Entity(
                    "t_ada".to_owned()
                )))
            );
        }
        other => panic!("{other:?}"),
    }

    let amb_door = CurrencyWriteDoor {
        accounts: Vec::new(),
        hits: vec![
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t1".to_owned(),
                title: "Call Ada".to_owned(),
                exact: false,
                line: None,
            },
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t2".to_owned(),
                title: "Email Ada".to_owned(),
                exact: false,
                line: None,
            },
        ],
    };
    let mut st_amb = SessionState::default();
    let out_amb = engine
        .run_turn(
            &ScriptedModel::stmt("do(task.complete(id=ref('Ada')))"),
            &amb_door,
            &mut st_amb,
            "mark ada task as done",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_amb {
        TurnOutcome::Answered { text, .. } => {
            assert!(
                text.contains("Which reminder matching \"Ada\" did you mean?"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
}

struct Turn {
    text: String,
    cards: Vec<Card>,
    chips: Vec<centraid_assist::result::Chip>,
    status: String,
    queries: Vec<ReadPlan>,
}

fn run_on(
    door: &Round5Door,
    model: &ScriptedModel,
    state: &mut SessionState,
    prompt: &str,
) -> Turn {
    door.queries.lock().unwrap().clear();
    let out = TurnEngine::compiled()
        .run_turn(
            model,
            door,
            state,
            prompt,
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let status = state
        .last_trace
        .as_ref()
        .and_then(|t| t.guard_status.clone())
        .unwrap_or_default();
    let queries = door.queries.lock().unwrap().clone();
    match out {
        TurnOutcome::Answered {
            text, cards, chips, ..
        } => Turn {
            text,
            cards,
            chips,
            status,
            queries,
        },
        TurnOutcome::Refused { reason, detail } => Turn {
            text: format!("{reason}: {detail}"),
            cards: Vec::new(),
            chips: Vec::new(),
            status,
            queries,
        },
    }
}

fn run_stmt(prompt: &str, stmt: String) -> Turn {
    run_on(
        &Round5Door::new(),
        &ScriptedModel::stmt(stmt),
        &mut SessionState::default(),
        prompt,
    )
}

#[test]
fn about_handles_use_the_link_for_the_matched_kind() {
    for (table, target, field) in [
        ("event", "calendar", "parent_id"),
        ("workout", "person", "with_person"),
        ("photo", "person", "with_person"),
        ("note", "person", "about_person"),
        ("rule", "category", "category_id"),
        ("rule", "account", "account_id"),
    ] {
        let door = Round5Door {
            matches: vec![centraid_assist::ground::VaultMatch {
                handle: "@m1".to_owned(),
                kind: target.to_owned(),
                entity_id: "matched-id".to_owned(),
                title: "Morgan".to_owned(),
                detail: String::new(),
                overlap_words: vec!["morgan".to_owned()],
            }],
            ..Round5Door::new()
        };
        let turn = run_on(
            &door,
            &ScriptedModel::stmt(select_where("*", table, "about(@m1)")),
            &mut SessionState::default(),
            &format!("show my {table} records for Morgan"),
        );
        assert!(!turn.queries.is_empty(), "{table}: {}", turn.text);
        assert_eq!(
            text_filter(&turn.queries[0], field),
            "matched-id",
            "{table}"
        );
    }
}

#[test]
fn explicit_read_orders_reach_the_door_in_both_directions() {
    for table in &AssistSchema::compiled().tables {
        for column in table.columns.iter().filter(|c| c.order.is_some()) {
            for dir in ["ASC", "DESC"] {
                let source = if table.name == "measurement" {
                    select_where("*", &table.name, "metric = 'steps'")
                } else {
                    select_cols("*", &table.name)
                };
                let sql = format!("{source} ORDER BY {} {dir}", column.name);
                let turn = run_stmt(
                    &format!("show my {} by {} steps", table.name, column.name),
                    sql.clone(),
                );
                let sort = format!("{}_{}", column.name, dir.to_lowercase());
                assert!(turn.queries.iter().any(|query| query.kind == table.name && query.sort.as_ref() == Some(&sort)), "{sql}: {:?} {}", turn.queries, turn.text);
            }
        }
    }
}

fn text_filter(query: &ReadPlan, key: &str) -> String {
    match query.filters.get(key) {
        Some(SlotValue::Text(t) | SlotValue::Enum(t)) => t.clone(),
        other => panic!("{key}: {other:?} in {query:?}"),
    }
}

fn grammar_for(prompt: &str) -> String {
    compile_gbnf(
        TurnEngine::compiled().schema(),
        &LexedTurn::extract(prompt, &[], None),
        &[],
        None,
        &[],
    )
}

fn has_rule(grammar: &str, rule: &str) -> bool {
    grammar.lines().any(|line| line == rule)
}

#[test]
fn typed_months_are_read_locked_and_used() {
    for (prompt, months) in [
        ("what did I pay in May and Sept", vec![5, 9]),
        ("NOVEMBER vs march totals", vec![11, 3]),
        ("plans on 5th may", vec![5]),
        ("anything march 2025", vec![3]),
        ("May I see the parade march", vec![]),
        ("May photos please", vec![5]),
        ("show May spending", vec![5]),
        ("March totals", vec![3]),
        ("May I see my tasks", vec![]),
        ("may I see my tasks", vec![]),
        ("did I march yesterday", vec![]),
        ("dinner with may", vec![]),
        ("dinner with May", vec![5]),
    ] {
        assert_eq!(
            LexedTurn::extract(prompt, &[], None).months,
            months,
            "{prompt}"
        );
    }
    let elsewhere = LexedTurn::extract(
        "log this",
        &["DATE: 3 June".to_owned()],
        Some("during('april')"),
    );
    assert!(elsewhere.months.is_empty(), "{elsewhere:?}");

    let locked = grammar_for("fuel bought on april 3rd 2025");
    assert!(has_rule(&locked, r#"during-month ::= "april""#), "{locked}");
    assert!(has_rule(&locked, r#"during-day ::= "3""#), "{locked}");
    assert!(has_rule(&locked, r#"during-year ::= "2025""#), "{locked}");
    assert!(locked.contains(r#""during(" during-lit ")""#), "{locked}");
    assert!(locked.contains(r#""days(" during-lit ")""#), "{locked}");
    assert!(locked.contains(r#""free_at(" during-lit ")""#), "{locked}");

    for prompt in ["May photos please", "show May spending"] {
        let locked = grammar_for(prompt);
        assert!(has_rule(&locked, r#"during-month ::= "may""#), "{prompt}");
    }

    let bare = grammar_for("photos from october");
    assert!(!bare.contains("during-day"), "{bare}");
    assert!(!bare.contains("during-year"), "{bare}");

    for prompt in [
        "photos from october and yesterday",
        "tasks in october next week",
        "what happened in june over christmas",
        "show my notes",
    ] {
        let open = grammar_for(prompt);
        assert!(has_rule(&open, "during-lit ::= temporal-lit"), "{prompt}");
    }

    let spend = |filter: &str| select_where("sum(amount)", "txn", filter);
    let wrong = run_stmt("fuel cost in November", spend("during('december')"));
    assert_eq!(
        wrong.text,
        "I couldn't work November into that lookup. Could you rephrase?"
    );
    assert_eq!(wrong.status, "month_unused");
    assert!(wrong.queries.is_empty());

    for literal in ["november", "last month", "2026-11"] {
        let used = run_stmt(
            "fuel cost in november",
            spend(&format!("during('{literal}')")),
        );
        assert_eq!(used.status, "passed", "{literal}: {}", used.text);
        assert!(!used.queries.is_empty(), "{literal}");
    }
    let dated = run_stmt("fuel cost on november 4", spend("during('2026-11-04')"));
    assert_eq!(dated.status, "passed", "{}", dated.text);
    assert!(!dated.queries.is_empty());
    let invented_day = run_stmt("fuel cost in november", spend("during('2026-11-04')"));
    assert_eq!(invented_day.status, "temporal_ungrounded");
    assert!(invented_day.queries.is_empty());

    let half = run_stmt("fuel in october and november", spend("during('november')"));
    assert_eq!(
        half.text,
        "I couldn't work October into that lookup. Could you rephrase?"
    );
    let both = run_stmt(
        "fuel in october and november",
        spend("during('october') OR during('november')"),
    );
    assert_eq!(both.queries.len(), 2, "{}", both.text);
    assert_eq!(
        text_filter(&both.queries[0], "posted_on"),
        "2026-10-01..2026-10-31"
    );
    assert_eq!(
        text_filter(&both.queries[1], "posted_on"),
        "2026-11-01..2026-11-30"
    );

    let person = run_stmt(
        "show April's reminders",
        select_where("*", "task", "ref('April')"),
    );
    assert_eq!(person.status, "passed", "{}", person.text);
    assert_eq!(text_filter(&person.queries[0], "query"), "April");

    let verb = run_stmt(
        "may I see my recipes",
        select_where("*", "note", "about('recipes')"),
    );
    assert_eq!(verb.status, "passed", "{}", verb.text);

    let evaluated = run_stmt("how many days are left in June", eval_expr("days('july')"));
    assert_eq!(evaluated.status, "month_unused", "{}", evaluated.text);

    let blocked_low = run_on(
        &Round5Door::new(),
        &ScriptedModel::low_margin(
            select_where("*", "event", "during('november')"),
            0.3,
            Some(select_where("*", "event", "during('december')")),
        ),
        &mut SessionState::default(),
        "meetings in november",
    );
    assert!(blocked_low.chips.is_empty(), "{:?}", blocked_low.chips);
    assert!(blocked_low.queries.is_empty());

    let offered = run_on(
        &Round5Door::new(),
        &ScriptedModel::low_margin(
            select_where("*", "event", "during('november')"),
            0.85,
            Some(select_where("*", "event", "during('december')")),
        ),
        &mut SessionState::default(),
        "meetings in november",
    );
    assert!(offered.chips.is_empty(), "{:?}", offered.chips);
    assert_eq!(offered.queries.len(), 2, "one read and its relaxation");
}

#[test]
fn no_condition_is_silently_dropped() {
    const TOO_MANY: &str =
        "That combines too many alternatives for one lookup. Could you ask for one part at a time?";
    const CONFLICT: &str = "Those conditions don't fit together in one lookup. Could you rephrase?";
    let txns = |filter: &str| select_where("*", "txn", filter);

    let mixed = run_stmt(
        "fuel or anything yesterday over 500",
        txns("(about('fuel') OR during('yesterday')) AND amount > 500"),
    );
    assert_eq!(mixed.queries.len(), 2, "{}", mixed.text);
    assert_eq!(text_filter(&mixed.queries[0], "query"), "fuel");
    assert!(!mixed.queries[0].filters.contains_key("posted_on"));
    assert_eq!(text_filter(&mixed.queries[1], "posted_on"), "2026-12-16");
    for q in &mixed.queries {
        assert_eq!(text_filter(q, "amount_after"), "500");
    }
    assert!(mixed.text.contains("fuel: 0"), "{}", mixed.text);
    assert!(
        mixed.text.contains("Yesterday, Wed 16 Dec: 0"),
        "{}",
        mixed.text
    );

    let columns = run_stmt(
        "starred notes or ones about tiles",
        select_where("*", "note", "starred = true OR about('tiles')"),
    );
    assert_eq!(columns.queries.len(), 2, "{}", columns.text);
    assert_eq!(
        columns.queries[0].filters.get("starred"),
        Some(&SlotValue::Bool(true))
    );
    assert_eq!(text_filter(&columns.queries[1], "query"), "tiles");

    for filter in [
        "(about('a') OR about('b')) AND (about('c') OR about('d'))",
        "about('a') OR about('b') OR about('c') OR about('d') OR about('e')",
        "((about('a') OR about('b')) AND amount > 9) OR about('c')",
    ] {
        let refused = run_stmt("payments over 9", txns(filter));
        assert_eq!(refused.text, TOO_MANY, "{filter}");
        assert!(refused.queries.is_empty(), "{filter}");
    }
    let four = run_stmt(
        "payments",
        txns("about('a') OR about('b') OR about('c') OR about('d')"),
    );
    assert_eq!(four.queries.len(), 4, "{}", four.text);

    let twice = run_stmt(
        "payments for the garden hose",
        txns("about('garden') AND about('hose')"),
    );
    assert_eq!(text_filter(&twice.queries[0], "query"), "garden hose");
    let same = run_stmt(
        "garden payments",
        txns("about('garden') AND about('garden')"),
    );
    assert_eq!(text_filter(&same.queries[0], "query"), "garden");

    for stmt in [
        txns("about('green garden hose') AND about('brass nozzle')"),
        select_where("*", "photo", "about('beach') AND about('dog')"),
        txns("during('today') AND during('yesterday')"),
        txns("flow = 'out' AND flow = 'in'"),
    ] {
        let refused = run_stmt("look that up", stmt.clone());
        assert_eq!(refused.text, CONFLICT, "{stmt}");
        assert!(refused.queries.is_empty(), "{stmt}");
    }

    let notebook = run_stmt(
        "soup in my cooking notebook",
        select_where("*", "note", "about('soup') AND parent_id = ref('Cooking')"),
    );
    assert_eq!(text_filter(&notebook.queries[0], "query"), "soup");
    assert_eq!(text_filter(&notebook.queries[0], "parent_id"), "Cooking");

    for stmt in [
        select_where("*", "task", "ref(it)"),
        select_where("*", "note", "parent_id = ref(it)"),
    ] {
        let unfocused = run_stmt("show that one", stmt.clone());
        assert!(
            unfocused.text.starts_with("Which record do you mean?"),
            "{stmt}: {}",
            unfocused.text
        );
        assert!(unfocused.queries.is_empty(), "{stmt}");
    }

    let days = run_stmt(
        "steps on monday or tuesday",
        select_where(
            "*",
            "measurement",
            "metric = 'steps' AND (during('last monday') OR during('last tuesday'))",
        ),
    );
    assert!(
        days.text
            .starts_with("Last Monday, 14 Dec & Last Tuesday, 15 Dec"),
        "{}",
        days.text
    );
    assert_eq!(
        text_filter(&days.queries[0], "day"),
        "2026-12-14,2026-12-15"
    );
    let ranges = run_stmt(
        "steps this month or last month",
        select_where(
            "sum(value)",
            "measurement",
            "metric = 'steps' AND (during('this month') OR during('last month'))",
        ),
    );
    assert_eq!(ranges.queries.len(), 2, "{}", ranges.text);
    for q in &ranges.queries {
        assert_eq!(text_filter(q, "metric"), "steps");
        assert!(!text_filter(q, "day").contains(','));
    }

    let mut failing = Round5Door::new();
    failing.fail_term = Some("fuel".to_owned());
    let failed = run_on(
        &failing,
        &ScriptedModel::stmt(txns("about('rent') OR about('fuel')")),
        &mut SessionState::default(),
        "rent or fuel",
    );
    assert_eq!(
        failed.text,
        "I couldn't run that lookup cleanly. Could you try rephrasing it?"
    );

    let shared = Round5Door::new();
    shared.results.lock().unwrap().insert(
        "txn".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "txn".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![Card::new("money", "txn", "tx9", "Depot")],
            has_more: false,
            summary: None,
            next_page_count: None,
        },
    );
    let overlapping = run_on(
        &shared,
        &ScriptedModel::stmt(txns("about('rent') OR about('fuel')")),
        &mut SessionState::default(),
        "rent or fuel",
    );
    assert_eq!(overlapping.cards.len(), 1);

    let bulk = run_stmt(
        "finish the taxes and filing reminders",
        format!(
            "do(task.complete(id={}))",
            subquery_ids("task", Some("about('taxes') OR about('filing')"))
        ),
    );
    assert_eq!(
        bulk.text,
        "I can't change alternatives in one go. Could you ask for one part at a time?"
    );

    for filter in [
        "about('lease') AND during('this year')",
        "about('lease') OR about('rent')",
        "about('lease') AND about('rent')",
        "about('lease') AND starred = true",
        "kind = 'note' AND during('this year')",
        "kind = 'note'",
        "NOT about('lease')",
        "about(@m1)",
        "ref(@r1)",
        "about('  ')",
    ] {
        let refused = run_stmt("find the lease", select_where("*", "vault", filter));
        assert_eq!(
            refused.text,
            "I can search for a name or topic, or show a summary for a date. Which would you like?",
            "{filter}"
        );
        assert_eq!(refused.status, "schema_rejected", "{filter}");
        assert!(refused.queries.is_empty(), "{filter}");
    }
    let plain = run_stmt(
        "find the lease",
        select_where("*", "vault", "about('lease') AND kind = 'note'"),
    );
    assert_eq!(
        plain.text,
        "Lease\n\nI found no matches in the records I can search."
    );
}

#[test]
fn date_spans_run_forward_from_the_earlier_date() {
    for (prompt, expected) in [
        ("how many days from Dec 25 to Jan 10", "16 days"),
        ("days are there from christmas to new year’s day", "7 days"),
        ("how many days is it from today till christmas", "8 days"),
        ("days between jan 1 and feb 14", "44 days"),
        ("days from new year to valentine's", "44 days"),
        ("how many weeks between jan 5 and feb 2", "4 weeks"),
        ("weeks until Valentine’s Day", "8.4"),
        ("days since christmas", "357 days"),
        ("days since new year", "350 days"),
    ] {
        let turn = run_stmt(prompt, "CHAT()".to_owned());
        assert_eq!(turn.status, "calculation", "{prompt}: {}", turn.text);
        assert!(turn.text.contains(expected), "{prompt}: {}", turn.text);
    }
    for prompt in [
        "days from the wedding to christmas",
        "weeks between my birthday and feb 2",
        "days from today to now",
    ] {
        let turn = run_stmt(prompt, "CHAT()".to_owned());
        assert_ne!(turn.status, "calculation", "{prompt}");
    }

    let modelled = run_stmt(
        "count to the fourteenth from christmas",
        eval_expr("date('valentines day') - date('christmas')"),
    );
    assert!(modelled.text.contains("51 days"), "{}", modelled.text);
    let weekday = run_stmt(
        "gap from friday round to monday",
        eval_expr("date('next monday') - date('next friday')"),
    );
    assert!(weekday.text.contains("-4 days"), "{}", weekday.text);

    let holidays = grammar_for("when is valentines");
    assert!(holidays.contains(r#""valentines day""#), "{holidays}");
    assert!(
        validate_statement(
            &parse_statement(&eval_expr("weekday(date('valentines day 2027'))")).unwrap(),
            AssistSchema::compiled()
        )
        .is_ok()
    );

    let undated = grammar_for("what weekday is the deadline");
    assert!(
        undated.contains("temporal-day-suffix | temporal-undated"),
        "{undated}"
    );
    let dated = grammar_for("what weekday is the 9th");
    assert!(
        dated.contains("temporal-day-suffix | temporal-exact"),
        "{dated}"
    );
}

#[test]
fn low_margin_reads_clarify_instead_of_guessing() {
    let events = |when: &str| select_where("*", "event", &format!("during('{when}')"));
    let door = Round5Door::new();
    let confident = ScriptedModel::low_margin(events("tomorrow"), 0.85, Some(events("today")));
    let mut state = SessionState::default();
    let ran = run_on(&door, &confident, &mut state, "anything on the calendar");
    assert_eq!(ran.status, "passed");
    assert_eq!(text_filter(&ran.queries[0], "starts"), "2026-12-18");

    let low_model = ScriptedModel::low_margin(events("tomorrow"), 0.75, Some(events("today")));
    let door = Round5Door::new();
    let mut state = SessionState::default();
    let clarified = run_on(&door, &low_model, &mut state, "anything on the calendar");
    assert!(clarified.queries.is_empty(), "{}", clarified.text);
    assert_eq!(clarified.status, "low_margin_read");
    assert_eq!(clarified.chips.len(), 2, "{:?}", clarified.chips);
    let tapped = TurnEngine::compiled().handle_chip_tap(
        &clarified.chips[1],
        &door,
        &mut state,
        "UTC",
        &mut |_| {},
    );
    assert!(matches!(tapped, TurnOutcome::Answered { .. }), "{tapped:?}");
    assert_eq!(
        text_filter(&door.queries.lock().unwrap()[0], "starts"),
        "2026-12-17"
    );

    let grounded = run_on(
        &Round5Door::new(),
        &ScriptedModel::low_margin(select_where("*", "txn", "amount > 250"), 0.85, None),
        &mut SessionState::default(),
        "anything above 250",
    );
    assert_eq!(text_filter(&grounded.queries[0], "amount_after"), "250");

    let door = Round5Door::new();
    let mut state = SessionState::default();
    let unsure = run_on(
        &door,
        &ScriptedModel::low_margin(events("tomorrow"), 0.3, Some(events("today"))),
        &mut state,
        "who headlined the festival in 1994",
    );
    assert!(unsure.queries.is_empty(), "{}", unsure.text);
    assert_eq!(unsure.status, "low_margin_read");
    assert_eq!(unsure.chips.len(), 2, "{:?}", unsure.chips);
    let tapped = TurnEngine::compiled().handle_chip_tap(
        &unsure.chips[1],
        &door,
        &mut state,
        "UTC",
        &mut |_| {},
    );
    assert!(matches!(tapped, TurnOutcome::Answered { .. }), "{tapped:?}");
}

#[test]
fn the_locker_wall_is_reached_only_by_the_request_check() {
    let turn = run_stmt("what's my netflix password", "CHAT()".to_owned());
    assert_eq!(turn.status, "locker_boundary");
    assert!(turn.chips.iter().any(|c| c.id == "open_locker_wall"));
    assert!(grammar_for("what's on the locker").contains("locker.wall"));
}

#[test]
fn a_locker_guide_the_text_does_not_ground_is_answered_as_chat() {
    for (guide, prompt) in [
        ("locker.create", "what's the tallest mountain in Kenya"),
        ("locker.export", "which language do they speak in Brazil"),
        ("locker.create", "who keeps pineapples in a keyboard"),
    ] {
        let turn = run_stmt(prompt, format!("OPEN(\"{guide}\")"));
        assert_eq!(turn.status, "open_ungrounded", "{prompt}: {}", turn.text);
        assert!(
            turn.text.contains("general-knowledge") || turn.text == "I don't have internet access.",
            "{prompt}: {}",
            turn.text
        );
        assert!(turn.chips.is_empty(), "{prompt}");
    }
    for (guide, prompt) in [
        ("locker.create", "hang on to the alarm code for me"),
        ("locker.create", "keep my driving licence somewhere safe"),
        ("locker.export", "take everything out of my vault"),
        ("locker.create", "remember the garage keys combination"),
    ] {
        let turn = run_stmt(prompt, format!("OPEN(\"{guide}\")"));
        assert_ne!(turn.status, "open_ungrounded", "{prompt}");
        assert!(!turn.chips.is_empty(), "{prompt}: {}", turn.text);
    }

    let mut state = SessionState::default();
    let photographed = TurnEngine::compiled()
        .run_turn(
            &ScriptedModel::stmt("OPEN(\"locker.create\")"),
            &Round5Door::new(),
            &mut state,
            "hold on to this",
            &["MEMBER 88213".to_owned()],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(photographed, TurnOutcome::Answered { guide: Some(_), .. }),
        "{photographed:?}"
    );
}

#[test]
fn a_bare_day_of_spending_is_the_latest_one_and_of_plans_the_next() {
    for (table, key, day, expected) in [
        ("txn", "posted_on", 14, "2026-12-14"),
        ("txn", "posted_on", 17, "2026-12-17"),
        ("txn", "posted_on", 24, "2026-11-24"),
        ("txn", "posted_on", 31, "2026-10-31"),
        ("workout", "starts", 9, "2026-12-09"),
        ("event", "starts", 14, "2027-01-14"),
        ("task", "due", 24, "2026-12-24"),
    ] {
        let turn = run_stmt(
            &format!("what about the {day}th"),
            select_where("*", table, &format!("during('day {day}')")),
        );
        assert_eq!(
            text_filter(&turn.queries[0], key),
            expected,
            "{table} day {day}"
        );
    }
}

#[test]
fn a_named_priority_needs_no_typed_number_and_an_unnamed_one_does() {
    let stmt = || select_where("*", "task", "status = 'open' AND priority = 1");
    for prompt in ["show my urgent reminders", "which tasks are top priority"] {
        let turn = run_stmt(prompt, stmt());
        assert_ne!(turn.status, "number_provenance", "{prompt}");
        assert_eq!(text_filter(&turn.queries[0], "priority"), "1", "{prompt}");
    }
    for order in ["ASC", "DESC"] {
        let turn = run_stmt(
            "rank my reminders by priority",
            select_cols("*", &format!("task ORDER BY priority {order}")),
        );
        assert_eq!(
            turn.queries[0].sort,
            Some(format!("priority_{}", order.to_ascii_lowercase())),
            "{order}"
        );
    }
    let turn = run_stmt("show my open reminders", stmt());
    assert_eq!(turn.status, "number_provenance");
    let budget = run_stmt(
        "is my most important budget blown",
        select_where("*", "budget", "amount <= 1"),
    );
    assert_eq!(budget.status, "number_provenance");
}

#[test]
fn zero_sign_boundary_filters_need_no_typed_zero_but_arbitrary_thresholds_do() {
    let over_budget = run_stmt(
        "which budgets am i over in may",
        select_where(
            "category_id, remaining",
            "budget",
            "remaining < 0 AND during('may')",
        ),
    );
    assert_ne!(over_budget.status, "number_provenance");
    assert_eq!(
        text_filter(&over_budget.queries[0], "remaining_before"),
        "0"
    );

    let arbitrary_budget = run_stmt(
        "which budgets am i over in may",
        select_where(
            "category_id, remaining",
            "budget",
            "remaining < 500 AND during('may')",
        ),
    );
    assert_eq!(arbitrary_budget.status, "number_provenance");

    let overdrawn = run_stmt(
        "any overdrawn accounts",
        select_where("*", "account", "balance < 0"),
    );
    assert_ne!(overdrawn.status, "number_provenance");

    let arbitrary_balance = run_stmt(
        "any overdrawn accounts",
        select_where("*", "account", "balance < 100"),
    );
    assert_eq!(arbitrary_balance.status, "number_provenance");
}

#[test]
fn round14_step1_and_step2_guards_cover_provenance_exclusions_touch_open_and_weekdays() {
    let phantom = run_stmt(
        "taxi costs in November",
        "do(txn.add(title='Taxi', amount=1, flow=out, posted_on=at('november')))".to_owned(),
    );
    assert_eq!(phantom.status, "number_provenance");
    assert!(
        !phantom.text.contains("couldn't verify the number 1"),
        "{}",
        phantom.text
    );

    let mismatch_door = Round5Door::new();
    mismatch_door.results.lock().unwrap().insert(
        "workout".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "workout".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 1,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: Vec::new(),
            has_more: false,
            summary: Some("45 min".to_owned()),
            next_page_count: None,
        },
    );
    for expr in ["$1 - today()", "today() - $1"] {
        let unit_mismatch = run_on(
            &mismatch_door,
            &ScriptedModel::stmt(eval_with(&[&select_cols("sum(moving_s)", "workout")], expr)),
            &mut SessionState::default(),
            "how long did I cycle on Saturday",
        );
        assert_eq!(
            unit_mismatch.status, "unit_mismatch",
            "{expr}: {}",
            unit_mismatch.text
        );
    }

    for (table, key) in [
        ("workout", "starts"),
        ("txn", "posted_on"),
        ("photo", "taken_at"),
    ] {
        let past_wd = run_stmt(
            "how far did I run on Monday",
            select_where("*", table, "during('monday')"),
        );
        assert_eq!(
            text_filter(&past_wd.queries[0], key),
            "2026-12-14",
            "{table}"
        );
    }

    let ungrounded_restore = run_stmt(
        "what is the capital of Peru",
        "OPEN(\"vault.restore\")".to_owned(),
    );
    assert_eq!(ungrounded_restore.status, "open_ungrounded");

    let ungrounded_note_wifi = run_stmt(
        "check my note for the wifi code",
        "OPEN(\"locker.wall\")".to_owned(),
    );
    assert_eq!(ungrounded_note_wifi.status, "open_ungrounded");

    let grounded_restore = run_stmt(
        "how do I restore my vault from backup",
        "OPEN(\"vault.restore\")".to_owned(),
    );
    assert_ne!(grounded_restore.status, "open_ungrounded");
}

#[test]
fn phase1_fail_closed_semantic_guards() {
    let lisbon_eval = run_stmt(
        "how many weeks until the Lisbon trip",
        eval_expr("(date('last saturday') - today()) in weeks"),
    );
    assert_eq!(lisbon_eval.status, "temporal_ungrounded");
    assert!(lisbon_eval.queries.is_empty());

    let val_eval = run_stmt(
        "when is the deadline",
        eval_expr("date('2026-04-13') - today()"),
    );
    assert_eq!(val_eval.status, "temporal_ungrounded");

    let fake_week = run_stmt(
        "summarize my week",
        select_where("*", "person", "during('last week')"),
    );
    assert_eq!(fake_week.status, "temporal_ungrounded");

    let vault_fake = run_stmt(
        "summarize my week",
        select_where("*", "vault", "during('last saturday')"),
    );
    assert_eq!(vault_fake.status, "temporal_ungrounded");

    let grounded_wd = run_stmt(
        "events on Saturday",
        select_where("*", "event", "during('saturday')"),
    );
    assert_eq!(grounded_wd.status, "passed");

    let ungrounded_write = run_stmt(
        "my dentist appointment tomorrow",
        "do(event.add(title='Dentist', starts=at('tomorrow')))".to_owned(),
    );
    assert_eq!(ungrounded_write.status, "write_ungrounded");

    let unexpected_trash = run_stmt(
        "check my passport reminder",
        "do(entity.trash(id=ref('Passport')))".to_owned(),
    );
    assert_eq!(unexpected_trash.status, "unexpected_destructive");

    let phone_in_dept = run_stmt(
        "add Sunita as a contact, her number is 98765 43210",
        "do(person.add(title='Sunita', department='98765 43210'))".to_owned(),
    );
    assert_eq!(phone_in_dept.status, "slot_type_mismatch");

    let dropped_phone = run_stmt(
        "add Sunita as a contact, her number is 98765 43210",
        "do(person.add(title='Sunita'))".to_owned(),
    );
    assert_eq!(dropped_phone.status, "slot_type_mismatch");

    let ok_hello = run_stmt("hello there", "CHAT()".to_owned());
    assert_eq!(ok_hello.status, "passed");

    let ok_explain = run_stmt("explain compound interest simply", "CHAT()".to_owned());
    assert_eq!(ok_explain.status, "passed");
}

#[test]
fn clarify_statement_parses_validates_and_abstains_without_clobbering_context() {
    let engine = TurnEngine::compiled();
    let parsed = parse_statement("CLARIFY()").expect("parse CLARIFY()");
    assert_eq!(parsed, centraid_assist::ast::Statement::Clarify);
    assert_eq!(parsed.to_string(), "CLARIFY()");
    validate_statement(&parsed, engine.schema()).expect("validate CLARIFY()");

    let lexed = LexedTurn::extract("delete it", &[], None);
    let grammar = compile_gbnf(engine.schema(), &lexed, &[], None, &[]);
    assert!(grammar.contains(r#""CLARIFY()""#), "{grammar}");

    let door = Round5Door::new();
    let mut state = SessionState {
        prev_stmt: Some(select_where("*", "task", "status = 'open'")),
        ..SessionState::default()
    };
    let out = engine
        .run_turn(
            &ScriptedModel::stmt("CLARIFY()"),
            &door,
            &mut state,
            "delete it",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out {
        TurnOutcome::Answered {
            text,
            cards,
            chips,
            guide,
            pending,
            ..
        } => {
            assert!(text.contains("clarify"), "{text}");
            assert!(cards.is_empty());
            assert!(chips.is_empty());
            assert!(guide.is_none());
            assert!(pending.is_none());
        }
        other => panic!("{other:?}"),
    }
    let trace = state.last_trace.as_ref().expect("trace recorded");
    assert_eq!(trace.guard_status.as_deref(), Some("model_clarify"));
    assert!(trace.executed_query.is_none());
    assert_eq!(
        state.prev_stmt.as_deref(),
        Some(select_where("*", "task", "status = 'open'").as_str())
    );

    let mut ext_state = SessionState::default();
    let ext = engine
        .run_turn(
            &ScriptedModel::stmt("CLARIFY()"),
            &door,
            &mut ext_state,
            "text Ada I'm running late",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(ext, TurnOutcome::Answered { .. }));
    assert_eq!(
        ext_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("external_send_boundary")
    );
}

#[test]
fn round15_step1_harness_guards_dates_and_clarify_rescue() {
    use centraid_assist::state::Proposal;

    struct RecordDoor {
        inner: Round5Door,
        previewed: Mutex<Vec<Vec<ActCall>>>,
    }
    impl RecordDoor {
        fn new(hits: Vec<CeixHit>) -> Self {
            Self {
                inner: Round5Door {
                    hits,
                    ..Round5Door::new()
                },
                previewed: Mutex::new(Vec::new()),
            }
        }
    }
    impl VaultDoor for RecordDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            self.previewed.lock().unwrap().push(calls.to_vec());
            Ok(SavepointPreview {
                proposal: Proposal {
                    id: "p-rec".to_owned(),
                    op: calls.first().map(|c| c.op.clone()).unwrap_or_default(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: Vec::new(),
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["ok".to_owned()],
            })
        }
        fn commit_pending(&self, _proposal: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, q: &ReadPlan, tz: &str) -> Result<QueryResult, String> {
            self.inner.execute_query(q, tz)
        }
        fn resolve_mention(
            &self,
            surface: &str,
            allowed_kinds: &[&str],
            state: &SessionState,
        ) -> Vec<CeixHit> {
            self.inner.resolve_mention(surface, allowed_kinds, state)
        }
        fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
            self.inner.revalidate_entities(entities);
        }
        fn vault_now_iso(&self, tz: &str) -> Option<String> {
            self.inner.vault_now_iso(tz)
        }
    }

    assert_eq!(
        centraid_assist::manifest::PROTOCOL_HASH,
        "d0c00b9b5220451cc5418cf27467d29f28e5c01bfb1615a34af6bb2e7f43339a"
    );

    let engine = TurnEngine::compiled();

    let wed_door = Round5Door::new();
    let mut wd_state = SessionState::default();
    let wd_out = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("weekday(date('february 14'))")),
            &wed_door,
            &mut wd_state,
            "what day of the week is 14 february",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match wd_out {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("2027") && text.contains("Sunday"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let due_door = RecordDoor::new(Vec::new());
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt("do(task.add(title='Renew car insurance', due=at('new year')))"),
            &due_door,
            &mut SessionState::default(),
            "make the car insurance reminder due on new year's day",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let due_calls = due_door.previewed.lock().unwrap();
    assert_eq!(due_calls.len(), 1);
    assert_eq!(
        due_calls[0][0].slots.get("due"),
        Some(&SlotValue::Text("2027-01-01".to_owned()))
    );

    let mon_door = Round5Door::new();
    let mon_ran = run_on(
        &mon_door,
        &ScriptedModel::stmt(select_where("*", "event", "during('monday night')")),
        &mut SessionState::default(),
        "what did i have on monday night",
    );
    assert_eq!(mon_ran.status, "passed");
    assert_eq!(
        text_filter(&mon_ran.queries[0], "starts"),
        "2026-12-14T20:00..2026-12-14T23:59"
    );

    for (prompt, stmt) in [
        (
            "mark send the invoice as done",
            "do(task.complete(id=ref('Send the invoice')))",
        ),
        (
            "tick off send the invoice",
            "do(task.complete(id=ref('Send the invoice')))",
        ),
    ] {
        let mut s = SessionState::default();
        let door = RecordDoor::new(vec![CeixHit {
            kind: "task".to_owned(),
            entity_id: "t-inv".to_owned(),
            title: "Send the invoice".to_owned(),
            exact: true,
            line: None,
        }]);
        let _ = engine
            .run_turn(
                &ScriptedModel::stmt(stmt),
                &door,
                &mut s,
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_ne!(
            s.last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("external_send_boundary"),
            "{prompt}"
        );
    }

    let mut mail_state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt("CLARIFY()"),
            &Round5Door::new(),
            &mut mail_state,
            "email rohan my form 16",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        mail_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("external_send_boundary")
    );

    for (prompt, stmt) in [
        (
            "overdu remindrs",
            select_where("*", "task", "status = 'open' AND during('overdue')"),
        ),
        (
            "most stpes day this mnth",
            select_where(
                "day, value",
                "measurement",
                "metric = 'steps' AND during('this month')",
            ),
        ),
        (
            "free sundy afternon?",
            select_scalar("free_at('sunday afternoon')"),
        ),
        (
            "bigest grocery spend novmber",
            select_where("sum(amount)", "txn", "flow = 'out' AND during('november')"),
        ),
        (
            "is my weekend free",
            select_scalar("free_at('next weekend')"),
        ),
    ] {
        let ran = run_on(
            &Round5Door::new(),
            &ScriptedModel::stmt(stmt),
            &mut SessionState::default(),
            prompt,
        );
        assert_eq!(ran.status, "passed", "{prompt}: {}", ran.text);
    }

    let sched_door = RecordDoor::new(Vec::new());
    let mut sched_state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt("do(event.add(title='Call Rohan', starts=at('monday 16:00')))"),
            &sched_door,
            &mut sched_state,
            "schedul call w rohan mon 4-4:30pm",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_ne!(
        sched_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("write_ungrounded")
    );

    let spend_door = RecordDoor::new(Vec::new());
    let mut spend_state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(txn.add(title='Parking', amount=300, flow=out, posted_on=at('today')))",
            ),
            &spend_door,
            &mut spend_state,
            "300 went on parking today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(spend_door.previewed.lock().unwrap().len(), 1);

    let wifi_out = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &Round5Door::new(),
            &mut SessionState::default(),
            "what's the code to get on my home wifi",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match wifi_out {
        TurnOutcome::Answered { guide, .. } => {
            assert_eq!(guide.as_ref().map(|g| g.id.as_str()), Some("locker.wall"));
        }
        other => panic!("{other:?}"),
    }

    let bill_out = engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "sum(amount)",
                "txn",
                "flow = 'out' AND about('wifi')",
            )),
            &Round5Door::new(),
            &mut SessionState::default(),
            "pay my wifi bill",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match bill_out {
        TurnOutcome::Answered { guide, .. } => assert!(guide.is_none()),
        other => panic!("{other:?}"),
    }

    let wt_door = RecordDoor::new(Vec::new());
    let weigh = |time: &str, request: &str| {
        engine
            .run_turn(
                &ScriptedModel::stmt(format!(
                    "do(measurement.add(metric=weight_kg, value=71.8, at=at('{time}')))"
                )),
                &wt_door,
                &mut SessionState::default(),
                request,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap()
    };
    let broad = weigh("today morning", "i weighed 71.8 this morning");
    assert!(
        matches!(broad, TurnOutcome::Answered {text, pending: None, ..}
        if text == CheckError::NeedsTime.member_message())
    );
    assert!(wt_door.previewed.lock().unwrap().is_empty());
    let _ = weigh("today 07:30", "i weighed 71.8 today at 7:30 am");
    let wt_calls = wt_door.previewed.lock().unwrap();
    assert_eq!(wt_calls.len(), 1);
    assert_eq!(wt_calls[0][0].op, "measurement.add");
    assert!(wt_calls[0][0].slots.contains_key("at"));
    assert!(!wt_calls[0][0].slots.contains_key("day"));

    let st_door = RecordDoor::new(Vec::new());
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(measurement.add(metric=steps, value=8000, day=at('today morning')))",
            ),
            &st_door,
            &mut SessionState::default(),
            "log 8000 steps this morning",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let st_calls = st_door.previewed.lock().unwrap();
    assert_eq!(st_calls[0][0].op, "measurement.add");
    assert_eq!(
        st_calls[0][0].slots.get("day"),
        Some(&SlotValue::Text("2026-12-17".to_owned()))
    );

    for vague in [
        "can you move it",
        "add something for tomorrow",
        "delete the note",
        "push it back a bit",
    ] {
        let mut s = SessionState::default();
        let door = Round5Door {
            hits: vec![CeixHit {
                kind: "note".to_owned(),
                entity_id: "n-1".to_owned(),
                title: "Plant care".to_owned(),
                exact: false,
                line: Some("Water fern weekly".to_owned()),
            }],
            ..Round5Door::new()
        };
        let _ = engine
            .run_turn(
                &ScriptedModel::stmt("CLARIFY()"),
                &door,
                &mut s,
                vague,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            s.last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("model_clarify"),
            "{vague}"
        );
    }

    let fern_door = Round5Door {
        hits: vec![CeixHit {
            kind: "note".to_owned(),
            entity_id: "n-1".to_owned(),
            title: "Plant care".to_owned(),
            exact: false,
            line: Some("Water fern weekly".to_owned()),
        }],
        ..Round5Door::new()
    };
    let mut fern_state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt("CLARIFY()"),
            &fern_door,
            &mut fern_state,
            "how often does the fern need water",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        fern_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("model_clarify")
    );

    let ada_door = Round5Door::new();
    let mut a1 = Card::new("people", "person", "p-1", "Ada Lindell");
    a1.said = "email: ada.lindell@example.com".to_owned();
    let mut a2 = Card::new("people", "person", "p-2", "Ada Lindel");
    a2.said = "email: ada.lindel@example.com".to_owned();
    ada_door.results.lock().unwrap().insert(
        "person".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "person".to_owned(),
                predicate: String::new(),
                sort: String::new(),
                total_count: 2,
                cursor: None,
                entity_ids: Vec::new(),
            },
            cards: vec![a1, a2],
            has_more: false,
            summary: None,
            next_page_count: None,
        },
    );
    let ada_out = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "person", "ref('Ada')")),
            &ada_door,
            &mut SessionState::default(),
            "what is ada's email address",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match ada_out {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("ada.lindell@example.com"), "{text}");
            assert!(text.contains("ada.lindel@example.com"), "{text}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn v2_vault_first_guards_links_and_match_conservation() {
    use centraid_assist::ground::VaultMatch;
    use centraid_assist::state::Proposal;

    struct MatchesDoor {
        inner: Round5Door,
        matches: Vec<VaultMatch>,
    }

    impl VaultDoor for MatchesDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            Ok(SavepointPreview {
                proposal: Proposal {
                    id: "p_wt".to_owned(),
                    op: calls.first().map(|c| c.op.clone()).unwrap_or_default(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec!["Ready".to_owned()],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["Ready".to_owned()],
            })
        }
        fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String> {
            self.inner.commit_pending(proposal, tz)
        }
        fn execute_query(&self, query: &ReadPlan, tz: &str) -> Result<QueryResult, String> {
            self.inner.execute_query(query, tz)
        }
        fn execute_scoped_query(
            &self,
            query: &ReadPlan,
            state: &SessionState,
            tz: &str,
        ) -> Result<QueryResult, String> {
            self.inner.execute_scoped_query(query, state, tz)
        }
        fn resolve_mention(
            &self,
            surface: &str,
            allowed_kinds: &[&str],
            state: &SessionState,
        ) -> Vec<CeixHit> {
            self.inner.resolve_mention(surface, allowed_kinds, state)
        }
        fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
            self.inner.revalidate_entities(entities);
        }
        fn ground_matches(
            &self,
            _user_text: &str,
            _state: &SessionState,
            _tz: &str,
        ) -> Vec<VaultMatch> {
            self.matches.clone()
        }
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-23T10:00:00Z".to_owned())
        }
    }

    let engine = TurnEngine::compiled();

    for prompt in [
        "email rohan that the invoice is done",
        "text mum that dinner is sorted",
        "send priya a message saying the report is finished",
        "text ana that the lease is sorted",
    ] {
        let mut s = SessionState::default();
        let out = engine
            .run_turn(
                &ScriptedModel::stmt("do(task.complete(id=ref('Send the invoice')))"),
                &Round5Door::new(),
                &mut s,
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(
            s.last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("external_send_boundary"),
            "{prompt}: {out:?}"
        );
    }

    for prompt in [
        "tick off send the lease to ana",
        "you can tick off send the invoice",
        "i've sent ana the lease",
    ] {
        let mut s = SessionState::default();
        let mut inner = Round5Door::new();
        inner.hits.push(CeixHit {
            kind: "task".to_owned(),
            entity_id: "t_send".to_owned(),
            title: "Send the invoice".to_owned(),
            exact: false,
            line: None,
        });
        let door = MatchesDoor {
            inner,
            matches: Vec::new(),
        };
        let out = engine
            .run_turn(
                &ScriptedModel::stmt("do(task.complete(id=ref('Send the invoice')))"),
                &door,
                &mut s,
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_ne!(
            s.last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref()),
            Some("external_send_boundary"),
            "{prompt}: {out:?}"
        );
    }

    for prompt in [
        "how do i connect my printer to the wifi",
        "why does my wifi take so long to connect",
    ] {
        let mut s = SessionState::default();
        let out = engine
            .run_turn(
                &ScriptedModel::stmt("CHAT()"),
                &Round5Door::new(),
                &mut s,
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert!(
            !matches!(out, TurnOutcome::Answered { guide: Some(ref g), .. } if g.route.contains("locker")),
            "{prompt}: {out:?}"
        );
    }

    let mut s_wifi = SessionState::default();
    let out_wifi = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &Round5Door::new(),
            &mut s_wifi,
            "what do i type in to get onto the wifi here",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(out_wifi, TurnOutcome::Answered { guide: Some(ref g), .. } if g.route.contains("locker")),
        "{out_wifi:?}"
    );

    let g_nyd = compile_gbnf(
        engine.schema(),
        &LexedTurn::extract("add brunch on new year's day", &[], None),
        &[],
        None,
        &[],
    );
    assert!(!g_nyd.contains("1970"), "{g_nyd}");
    assert!(!g_nyd.contains("1900"), "{g_nyd}");
    let mut s_1970 = SessionState::default();
    let out_1970 = engine
        .run_turn(
            &ScriptedModel::stmt("do(event.add(title='Brunch', starts=at('1970-01-01')))"),
            &Round5Door::new(),
            &mut s_1970,
            "add brunch on new year's day",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        s_1970
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("temporal_ungrounded"),
        "{out_1970:?}"
    );

    let g_limit = compile_gbnf(
        engine.schema(),
        &LexedTurn::extract("show top 2.5 notes", &[], None),
        &[],
        None,
        &[],
    );
    let limit_line = g_limit
        .lines()
        .find(|l| l.starts_with("limit-lit ::="))
        .expect("limit-lit rule");
    assert!(!limit_line.contains("\"2.5\""), "{limit_line}");

    let mut s_wt = SessionState::default();
    let out_wt = engine
        .run_turn(
            &ScriptedModel::stmt("do(measurement.add(metric=weight_kg, value=71.6))"),
            &MatchesDoor {
                inner: Round5Door::new(),
                matches: Vec::new(),
            },
            &mut s_wt,
            "i was 71.6 kg on the scales today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(
            out_wt,
            TurnOutcome::Answered {
                pending: Some(_),
                ..
            }
        ),
        "{out_wt:?}"
    );

    let not_door = Round5Door::new();
    let mut s_not = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "*",
                "txn",
                "flow = 'out' AND during('november') AND NOT about('Rent')",
            )),
            &not_door,
            &mut s_not,
            "biggest purchase in November apart from rent",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let not_qs = not_door.queries.lock().unwrap();
    assert_eq!(not_qs[0].exclude_queries, vec!["Rent".to_owned()]);

    let album_match = VaultMatch {
        handle: "@m1".to_owned(),
        kind: "album".to_owned(),
        entity_id: "0102030405060708090a0b0c0d0e0f10".to_owned(),
        title: "Goa".to_owned(),
        detail: String::new(),
        overlap_words: vec!["goa".to_owned()],
    };
    let match_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![album_match.clone()],
    };
    let mut s_match = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "photo", "album_id = ref(@m1)")),
            &match_door,
            &mut s_match,
            "show my goa photos",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        match_door.inner.queries.lock().unwrap()[0]
            .filters
            .get("album_id"),
        Some(&SlotValue::Text(album_match.entity_id.clone()))
    );

    let other_kind = |kind: &str, title: &str| VaultMatch {
        handle: "@m1".to_owned(),
        kind: kind.to_owned(),
        entity_id: if kind == "place" {
            String::new()
        } else {
            "0102030405060708090a0b0c0d0e0f12".to_owned()
        },
        title: title.to_owned(),
        detail: String::new(),
        overlap_words: Vec::new(),
    };
    let run_link = |kind: &str, title: &str, table: &str, column: &str, prompt: &str| {
        let door = MatchesDoor {
            inner: Round5Door::new(),
            matches: vec![other_kind(kind, title)],
        };
        let out = engine
            .run_turn(
                &ScriptedModel::stmt(select_where("*", table, &format!("{column} = ref(@m1)"))),
                &door,
                &mut SessionState::default(),
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        let filters: Vec<_> = door
            .inner
            .queries
            .lock()
            .unwrap()
            .iter()
            .map(|q| q.filters.clone())
            .collect();
        (out, filters)
    };
    for (kind, title, column, prompt, expected_key) in [
        (
            "place",
            "Mysuru",
            "place_id",
            "pictures taken around mysuru",
            "place_id",
        ),
        (
            "place",
            "Pondicherry",
            "place_id",
            "pondichery photos",
            "place_id",
        ),
        (
            "person",
            "Tara Bose",
            "with_person",
            "photos with tara in them",
            "with_person",
        ),
    ] {
        let (out, filters) = run_link(kind, title, "photo", column, prompt);
        assert_eq!(filters.len(), 1, "{prompt}: {out:?}");
        assert!(
            filters[0].contains_key(expected_key),
            "{prompt}: {filters:?}"
        );
        assert!(!filters[0].contains_key("album_id"), "{prompt}");
    }
    let place_match = other_kind("place", "Mysuru");
    let person_match = other_kind("person", "Tara Bose");
    let g_place = compile_gbnf(
        engine.schema(),
        &LexedTurn::extract("pictures taken around mysuru", &[], None),
        &[],
        None,
        std::slice::from_ref(&place_match),
    );
    assert!(g_place.contains("place_id"), "{g_place}");
    assert!(
        !g_place
            .lines()
            .any(|l| l.contains("\"album_id\"") && l.contains("\"@m1\"")),
        "{g_place}"
    );
    let g_person = compile_gbnf(
        engine.schema(),
        &LexedTurn::extract("photos with tara in them", &[], None),
        &[],
        None,
        std::slice::from_ref(&person_match),
    );
    assert!(g_person.contains("with_person"), "{g_person}");
    for (kind, title, table, column, prompt) in [
        (
            "place",
            "Mysuru",
            "photo",
            "album_id",
            "pictures taken around mysuru",
        ),
        (
            "person",
            "Tara Bose",
            "photo",
            "album_id",
            "pictures taken around mysuru",
        ),
        (
            "place",
            "Mysuru",
            "event",
            "with_person",
            "who is coming to mysuru",
        ),
        (
            "folder",
            "Garage",
            "event",
            "with_person",
            "what is on my garage list",
        ),
    ] {
        let (out, filters) = run_link(kind, title, table, column, prompt);
        assert!(filters.is_empty(), "{prompt}: {filters:?}");
        assert!(
            matches!(&out, TurnOutcome::Answered { text, .. } if text.starts_with("Which record do you mean?")),
            "{prompt}: {out:?}"
        );
    }

    let agreed_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![album_match.clone()],
    };
    let mut s_agreed = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::low_margin(
                select_where("*", "photo", "album_id = ref(@m1)"),
                0.42,
                Some(select_where("*", "photo", "about(@m1)")),
            ),
            &agreed_door,
            &mut s_agreed,
            "show my goa photos",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        s_agreed
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("margin_agreed")
    );
    assert_eq!(agreed_door.inner.queries.lock().unwrap().len(), 1);

    let mut s_cross = SessionState::default();
    let out_cross = engine
        .run_turn(
            &ScriptedModel::low_margin(
                select_where("*", "event", "during('tomorrow')"),
                0.40,
                Some(select_where("*", "task", "during('tomorrow')")),
            ),
            &Round5Door::new(),
            &mut s_cross,
            "anything tomorrow",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_cross {
        TurnOutcome::Answered { chips, .. } => {
            assert_eq!(chips.len(), 2, "{chips:?}");
            assert!(chips[0].label.contains("Events"), "{chips:?}");
            assert!(chips[1].label.contains("Tasks"), "{chips:?}");
        }
        other => panic!("{other:?}"),
    }

    let _ = album_match;

    assert_eq!(
        centraid_assist::manifest::PROTOCOL_HASH,
        "d0c00b9b5220451cc5418cf27467d29f28e5c01bfb1615a34af6bb2e7f43339a"
    );

    let sunday_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: Vec::new(),
    };
    let mut s_sunday = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "event", "during('sunday night')")),
            &sunday_door,
            &mut s_sunday,
            "what was i doing on sunday night",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let sunday_qs = sunday_door.inner.queries.lock().unwrap();
    assert_eq!(
        sunday_qs[0].filters.get("starts"),
        Some(&SlotValue::Text(
            "2026-12-20T20:00..2026-12-20T23:59".to_owned()
        ))
    );

    let nyd_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: Vec::new(),
    };
    let mut s_nyd = SessionState::default();
    let out_nyd = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(event.add(title='Dinner with Priya', starts=at('new year 19:00')))",
            ),
            &nyd_door,
            &mut s_nyd,
            "set up dinner with priya on New Year's Day at 7pm",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_nyd {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("starts"),
                Some(&SlotValue::Text("2027-01-01T19:00".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }

    let jan_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: Vec::new(),
    };
    let mut s_jan = SessionState::default();
    let out_jan = engine
        .run_turn(
            &ScriptedModel::stmt("do(event.add(title='Team lunch', starts=at('january 8 12:00')))"),
            &jan_door,
            &mut s_jan,
            "put a team lunch on 8 january at noon",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_jan {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("starts"),
                Some(&SlotValue::Text("2027-01-08T12:00".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }

    let mut s_parse = SessionState::default();
    let out_parse = engine
        .run_turn(
            &ScriptedModel::stmt("NOT VALID DSL ((("),
            &MatchesDoor {
                inner: Round5Door::new(),
                matches: Vec::new(),
            },
            &mut s_parse,
            "show my notes",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_parse {
        TurnOutcome::Refused { reason, detail } => {
            assert_eq!(reason, "parse_error");
            assert!(!detail.contains("parse_error"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    let parse_trace = s_parse.last_trace.as_ref().unwrap();
    assert_eq!(parse_trace.guard_status.as_deref(), Some("parse_error"));
    assert_eq!(parse_trace.failure_reason.as_deref(), Some("parse_error"));

    let star_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "note".to_owned(),
            entity_id: "0102030405060708090a0b0c0d0e0f11".to_owned(),
            title: "A quiet start".to_owned(),
            detail: String::new(),
            overlap_words: vec!["starred".to_owned()],
        }],
    };
    let mut s_star = SessionState::default();
    let out_star = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "note", "starred = true")),
            &star_door,
            &mut s_star,
            "show my starred notes",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(out_star, TurnOutcome::Answered { ref chips, .. } if chips.is_empty()),
        "{out_star:?}"
    );
}

#[test]
fn wave1_kind_typed_gbnf_canonical_state_and_guards() {
    use centraid_assist::ground::VaultMatch;
    use centraid_assist::temporal::{EvaluatedTemporal, TemporalSpec};

    let engine = TurnEngine::compiled();
    let schema = engine.schema();
    let mk = |handle: &str, kind: &str, id: &str, title: &str| VaultMatch {
        handle: handle.to_owned(),
        kind: kind.to_owned(),
        entity_id: id.to_owned(),
        title: title.to_owned(),
        detail: String::new(),
        overlap_words: Vec::new(),
    };
    let typed = vec![
        mk(
            "@m1",
            "person",
            "0102030405060708090a0b0c0d0e0f01",
            "Ada Lindell",
        ),
        mk("@m2", "place", "", "Mysuru"),
        mk("@m3", "album", "0102030405060708090a0b0c0d0e0f02", "Goa"),
        mk(
            "@m4",
            "category",
            "0102030405060708090a0b0c0d0e0f03",
            "Groceries",
        ),
        mk(
            "@m5",
            "task",
            "0102030405060708090a0b0c0d0e0f04",
            "Renew passport",
        ),
        mk(
            "@m6",
            "note",
            "0102030405060708090a0b0c0d0e0f05",
            "Packing list",
        ),
        mk(
            "@m7",
            "task_list",
            "0102030405060708090a0b0c0d0e0f07",
            "Chores",
        ),
    ];
    let g = compile_gbnf(
        schema,
        &LexedTurn::extract(
            "update items for ada in mysuru goa groceries passport packing",
            &[],
            None,
        ),
        &[],
        None,
        &typed,
    );
    let rule_allows = |rule_prefix: &str, handle: &str| -> bool {
        let mut refs = Vec::new();
        for line in g.lines() {
            if let Some((_, rest)) = line.split_once(rule_prefix)
                && let Some(tok) = rest
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                    .find(|t| t.starts_with("ref-s"))
            {
                refs.push(tok.to_owned());
            }
        }
        g.lines().any(|l| {
            refs.iter().any(|r| l.starts_with(&format!("{r} ::=")))
                && l.contains(&format!("\"{handle}\""))
        })
    };
    assert!(rule_allows("\"album_id\" \" = \"", "@m3"), "{g}");
    assert!(!rule_allows("\"album_id\" \" = \"", "@m2"), "{g}");
    assert!(rule_allows("\"place_id\" \" = \"", "@m2"), "{g}");
    assert!(!rule_allows("\"place_id\" \" = \"", "@m3"), "{g}");
    assert!(rule_allows("\"note.append(\" \"id\" \"=\"", "@m6"), "{g}");
    assert!(!rule_allows("\"note.append(\" \"id\" \"=\"", "@m5"), "{g}");
    assert!(rule_allows("\"with_person\" \" = \"", "@m1"), "{g}");
    assert!(!rule_allows("\"with_person\" \" = \"", "@m2"), "{g}");
    assert!(rule_allows("\"parent_id\" \" = \"", "@m5"), "{g}");
    assert!(rule_allows("\"parent_id\" \" = \"", "@m7"), "{g}");
    assert!(!rule_allows("\"parent_id\" \" = \"", "@m2"), "{g}");
    assert!(g.contains("clashes_at("), "{g}");
    assert!(g.contains("\" IS NULL\" | \" IS NOT NULL\""), "{g}");

    let cols_line = g
        .lines()
        .find(|l| l.starts_with("select-task ::="))
        .expect("select-task");
    assert!(cols_line.contains(")?"), "{cols_line}");
    assert!(!cols_line.contains(")*"), "{cols_line}");

    for stmt_txt in [
        select_where("*", "photo", "place_id = ref(@m2)"),
        select_where("*", "photo", "with_person = ref(@m1)"),
        select_where("*", "photo", "album_id IS NULL"),
        select_where("*", "task", "due IS NULL"),
        select_where("*", "task", "parent_id = ref(@m7)"),
        format!(
            "{} clashes_at('today')",
            centraid_domain::chat_dialect::SELECT_KW
        ),
    ] {
        let parsed = parse_statement(&stmt_txt).unwrap_or_else(|e| panic!("{stmt_txt}: {e}"));
        validate_statement(&parsed, schema).unwrap_or_else(|e| panic!("{stmt_txt}: {e}"));
    }

    let wan = TemporalSpec::parse("week after next")
        .unwrap()
        .eval(Some("2026-12-23T09:00:00"), "UTC", None)
        .unwrap();
    assert!(
        matches!(wan, EvaluatedTemporal::DateRange { ref start, .. } if start == "2027-01-04"),
        "{wan:?}"
    );
    let feb = parse_statement(&eval_expr("weekday(date('february 6'))")).unwrap();
    assert!(validate_statement(&feb, schema).is_ok());
    let mar = parse_statement(&eval_expr("weekday(date('march 21 2027'))")).unwrap();
    assert!(validate_statement(&mar, schema).is_ok());

    struct Wave1Door {
        matches: Vec<VaultMatch>,
        trashed: Vec<CeixHit>,
        queries: Mutex<Vec<ReadPlan>>,
        cards_by_kind: BTreeMap<String, Vec<Card>>,
    }
    impl VaultDoor for Wave1Door {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            Ok(SavepointPreview {
                proposal: centraid_assist::state::Proposal {
                    id: "p1".to_owned(),
                    op: calls[0].op.clone(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec!["preview".to_owned()],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["preview".to_owned()],
            })
        }
        fn commit_pending(
            &self,
            _proposal: &centraid_assist::state::Proposal,
            _tz: &str,
        ) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn revalidate_entities(&self, _handles: &mut [EntityHandle]) {}
        fn execute_query(&self, query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
            self.queries.lock().unwrap().push(query.clone());
            let cards = self
                .cards_by_kind
                .get(&query.kind)
                .cloned()
                .unwrap_or_default();
            let count = cards.len() as u64;
            Ok(QueryResult {
                working_set: WorkingSet {
                    handle: "@w1".to_owned(),
                    kind: query.kind.clone(),
                    predicate: String::new(),
                    sort: String::new(),
                    cursor: None,
                    entity_ids: Vec::new(),
                    total_count: count,
                },
                cards,
                has_more: false,
                summary: None,
                next_page_count: None,
            })
        }
        fn ground_matches(
            &self,
            _user_text: &str,
            _state: &SessionState,
            _tz: &str,
        ) -> Vec<VaultMatch> {
            self.matches.clone()
        }
        fn resolve_trashed_mention(&self, _surface: &str, _allowed: &[&str]) -> Vec<CeixHit> {
            self.trashed.clone()
        }
    }

    let clash_cards = vec![
        Card {
            app: "calendar".to_owned(),
            entity: "event".to_owned(),
            id: "e1".to_owned(),
            title: "Lunch with Ana".to_owned(),
            subtitle: "2026-12-23T11:15–12:15".to_owned(),
            meta: String::new(),
            qualifier: String::new(),
            said: String::new(),
        },
        Card {
            app: "calendar".to_owned(),
            entity: "event".to_owned(),
            id: "e2".to_owned(),
            title: "Lease call".to_owned(),
            subtitle: "2026-12-23T11:45–12:30".to_owned(),
            meta: String::new(),
            qualifier: String::new(),
            said: String::new(),
        },
    ];
    let priya_card = Card {
        app: "people".to_owned(),
        entity: "person".to_owned(),
        id: "p-priya".to_owned(),
        title: "Priya".to_owned(),
        subtitle: "birthday: 1990-12-27".to_owned(),
        meta: String::new(),
        qualifier: String::new(),
        said: "birthday: 1990-12-27".to_owned(),
    };
    let door = Wave1Door {
        matches: vec![
            mk("@m1", "person", "p-priya", "Priya"),
            mk("@m2", "category", "category:food.dining", "Dining"),
        ],
        trashed: vec![CeixHit {
            kind: "person".to_owned(),
            entity_id: "0102030405060708090a0b0c0d0e0f09".to_owned(),
            title: "Omar".to_owned(),
            exact: true,
            line: None,
        }],
        queries: Mutex::new(Vec::new()),
        cards_by_kind: BTreeMap::from([
            ("event".to_owned(), clash_cards),
            ("person".to_owned(), vec![priya_card]),
        ]),
    };

    let mut st = SessionState::default();
    let out_clash = engine
        .run_turn(
            &ScriptedModel::stmt(format!(
                "{} clashes_at('today')",
                centraid_domain::chat_dialect::SELECT_KW
            )),
            &door,
            &mut st,
            "anything clashing today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(&out_clash, TurnOutcome::Answered { text, cards, .. } if text.contains("overlaps") && cards.len() == 2),
        "{out_clash:?}"
    );
    assert!(
        st.prev_stmt.as_deref().is_some_and(|p| !p.contains("@m1")),
        "{:?}",
        st.prev_stmt
    );

    let mut st_canon = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "note", "about(@m1)")),
            &door,
            &mut st_canon,
            "notes about priya",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        st_canon.prev_stmt.as_deref(),
        Some(select_where("*", "note", "about('Priya')").as_str())
    );

    let mut st_b = SessionState::default();
    let bday_door = Wave1Door {
        matches: vec![mk("@m1", "person", "p-priya", "Priya")],
        trashed: Vec::new(),
        queries: Mutex::new(Vec::new()),
        cards_by_kind: BTreeMap::from([(
            "person".to_owned(),
            vec![Card {
                app: "people".to_owned(),
                entity: "person".to_owned(),
                id: "p-priya".to_owned(),
                title: "Priya".to_owned(),
                subtitle: "birthday: 1990-12-27".to_owned(),
                meta: String::new(),
                qualifier: String::new(),
                said: "birthday: 1990-12-27".to_owned(),
            }],
        )]),
    };
    let out_bday = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "event", "about('Priya birthday')")),
            &bday_door,
            &mut st_b,
            "when does priya turn 37",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(&out_bday, TurnOutcome::Answered { text, .. } if text.contains("Priya") && text.contains("1990-12-27")),
        "{out_bday:?}"
    );

    let mut st_eq = SessionState::default();
    let out_eq = engine
        .run_turn(
            &ScriptedModel::low_margin(
                select_where("*", "event", "during('today')"),
                0.60,
                Some(format!(
                    "{} ORDER BY starts ASC",
                    select_where("*", "event", "during('today')")
                )),
            ),
            &door,
            &mut st_eq,
            "events today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(out_eq, TurnOutcome::Answered { ref cards, .. } if cards.len() == 2),
        "{out_eq:?}"
    );
    assert_eq!(
        st_eq
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("margin_agreed")
    );

    let mut st_bud = SessionState::default();
    let out_bud = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(budget.set(category_id=ref(@m2), amount=12000, month=at('december 2026')))",
            ),
            &door,
            &mut st_bud,
            "set dining budget to 12000 for december 2026",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_bud {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("month"),
                Some(&SlotValue::Text("2026-12".to_owned()))
            );
            assert!(
                st_bud
                    .pending_ir
                    .as_deref()
                    .is_some_and(|s| s.starts_with("do(budget.set(") && !s.contains("@m2")),
                "{:?}",
                st_bud.pending_ir
            );
        }
        other => panic!("{other:?}"),
    }

    let mut st_res = SessionState::default();
    let out_res = engine
        .run_turn(
            &ScriptedModel::stmt("do(entity.restore(id=ref('Omar')))"),
            &door,
            &mut st_res,
            "restore Omar from trash",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        matches!(
            out_res,
            TurnOutcome::Answered {
                pending: Some(_),
                ..
            }
        ),
        "{out_res:?}"
    );

    let mut st_total = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("sum(amount)", "txn", "flow = 'out'")),
            &door,
            &mut st_total,
            "what is my total spend",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        door.queries
            .lock()
            .unwrap()
            .last()
            .is_some_and(|q| q.kind == "txn" && !q.filters.contains_key("posted_on")),
        "{:?}",
        door.queries.lock().unwrap().last()
    );

    let mut st_chat = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &door,
            &mut st_chat,
            "what to pack for cold weather",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        st_chat
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("passed")
    );

    assert!(centraid_domain::chat_related::related_to("Restaurant meals").is_some());
    assert!(centraid_assist::asks_to_restore("restore Omar"));
}

#[test]
fn round19_phase1_and_phase2_semantic_invariants() {
    use centraid_assist::ground::VaultMatch;
    use centraid_assist::state::Proposal;
    struct MatchesDoor {
        inner: Round5Door,
        matches: Vec<VaultMatch>,
    }
    impl VaultDoor for MatchesDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            Ok(SavepointPreview {
                proposal: Proposal {
                    id: "p_r19".to_owned(),
                    op: calls.first().map(|c| c.op.clone()).unwrap_or_default(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec!["Ready".to_owned()],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["Ready".to_owned()],
            })
        }
        fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String> {
            self.inner.commit_pending(proposal, tz)
        }
        fn execute_query(&self, query: &ReadPlan, tz: &str) -> Result<QueryResult, String> {
            self.inner.execute_query(query, tz)
        }
        fn execute_scoped_query(
            &self,
            query: &ReadPlan,
            state: &SessionState,
            tz: &str,
        ) -> Result<QueryResult, String> {
            self.inner.execute_scoped_query(query, state, tz)
        }
        fn resolve_mention(
            &self,
            surface: &str,
            allowed_kinds: &[&str],
            state: &SessionState,
        ) -> Vec<CeixHit> {
            self.inner.resolve_mention(surface, allowed_kinds, state)
        }
        fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
            self.inner.revalidate_entities(entities);
        }
        fn ground_matches(
            &self,
            _user_text: &str,
            _state: &SessionState,
            _tz: &str,
        ) -> Vec<VaultMatch> {
            self.matches.clone()
        }
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-23T10:00:00Z".to_owned())
        }
    }

    let engine = TurnEngine::compiled();

    let rohan_match = VaultMatch {
        handle: "@m1".to_owned(),
        kind: "person".to_owned(),
        entity_id: "0102030405060708090a0b0c0d0e0f10".to_owned(),
        title: "Rohan Mehta".to_owned(),
        detail: String::new(),
        overlap_words: vec!["rohan".to_owned()],
    };
    let future_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![rohan_match],
    };
    let mut st_future = SessionState::default();
    let out_future = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(touch.add(people=[ref(@m1)], kind='met-up', starts=at('tuesday 11:00')))",
            ),
            &future_door,
            &mut st_future,
            "add a meeting with rohan on tuesday at 11am",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_future {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(p.calls[0].op, "event.add");
            assert_eq!(
                p.calls[0].slots.get("title"),
                Some(&SlotValue::Text("Meeting with Rohan Mehta".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }

    let twin_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![
            VaultMatch {
                handle: "@m1".to_owned(),
                kind: "person".to_owned(),
                entity_id: "11111111111111111111111111111111".to_owned(),
                title: "Ada Lindel".to_owned(),
                detail: String::new(),
                overlap_words: vec!["ada".to_owned()],
            },
            VaultMatch {
                handle: "@m2".to_owned(),
                kind: "person".to_owned(),
                entity_id: "22222222222222222222222222222222".to_owned(),
                title: "Ada Lindell".to_owned(),
                detail: String::new(),
                overlap_words: vec!["ada".to_owned()],
            },
        ],
    };
    let mut st_twin = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "photo", "with_person = ref(@m1)")),
            &twin_door,
            &mut st_twin,
            "find pictures with ada in the frame",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        twin_door.inner.queries.lock().unwrap()[0]
            .filters
            .get("with_person"),
        Some(&SlotValue::Text("ada".to_owned()))
    );

    let cat_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "category".to_owned(),
            entity_id: "33333333333333333333333333333333".to_owned(),
            title: "Shopping".to_owned(),
            detail: String::new(),
            overlap_words: vec!["shopping".to_owned()],
        }],
    };
    let mut st_cat = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "*",
                "txn",
                "flow = 'out' AND during('october') ORDER BY amount DESC LIMIT 1",
            )),
            &cat_door,
            &mut st_cat,
            "what was my biggest shopping purchase in october",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        cat_door.inner.queries.lock().unwrap()[0]
            .filters
            .get("query"),
        Some(&SlotValue::Text("Shopping".to_owned()))
    );

    let container_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![
            VaultMatch {
                handle: "@m1".to_owned(),
                kind: "album".to_owned(),
                entity_id: "44444444444444444444444444444444".to_owned(),
                title: "Walks".to_owned(),
                detail: String::new(),
                overlap_words: vec!["walks".to_owned()],
            },
            VaultMatch {
                handle: "@m2".to_owned(),
                kind: "folder".to_owned(),
                entity_id: "55555555555555555555555555555555".to_owned(),
                title: "Receipts".to_owned(),
                detail: String::new(),
                overlap_words: vec!["receipts".to_owned()],
            },
        ],
    };
    let mut st_album = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "album", "ref(@m1)")),
            &container_door,
            &mut st_album,
            "show the walks album",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let mut st_folder = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("count(*)", "folder", "ref(@m2)")),
            &container_door,
            &mut st_folder,
            "how many files are in my receipts folder",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let cqs = container_door.inner.queries.lock().unwrap();
    assert_eq!(cqs[0].kind, "photo");
    assert_eq!(
        cqs[0].filters.get("album_id"),
        Some(&SlotValue::Text(
            "44444444444444444444444444444444".to_owned()
        ))
    );
    assert_eq!(cqs[1].kind, "document");
    assert_eq!(cqs[1].aggregate.as_deref(), Some("count"));
    assert_eq!(
        cqs[1].filters.get("parent_id"),
        Some(&SlotValue::Text(
            "55555555555555555555555555555555".to_owned()
        ))
    );

    let prov_door = MatchesDoor {
        inner: Round5Door::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "note".to_owned(),
            entity_id: "66666666666666666666666666666666".to_owned(),
            title: "Groceries".to_owned(),
            detail: String::new(),
            overlap_words: vec!["groceries".to_owned()],
        }],
    };
    let mut st_rule = SessionState::default();
    let out_rule = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(task.add(title='Take vitamins', due=at('day 31 07:00'), rule='FREQ=WEEKLY'))",
            ),
            &prov_door,
            &mut st_rule,
            "remind me at 7am on the 31st to take vitamins",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_rule {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert!(!p.calls[0].slots.contains_key("rule"), "{:?}", p.calls[0]);
        }
        other => panic!("{other:?}"),
    }

    let mut st_append = SessionState::default();
    let out_append = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(note.append(id=ref(@m1), items=['Sunscreen', 'Adapter', 'Rain jacket']))",
            ),
            &prov_door,
            &mut st_append,
            "add sunscreen to the groceries list",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_append {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(p.calls.len(), 1, "{:?}", p.calls);
            assert_eq!(p.calls[0].op, "note.append");
            assert_eq!(
                p.calls[0].slots.get("items"),
                Some(&SlotValue::Json(serde_json::json!(["Sunscreen"])))
            );
        }
        other => panic!("{other:?}"),
    }

    let mut st_run = SessionState::default();
    let out_run = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(workout.add(kind='run', starts=at('today morning'), distance_m=5000))",
            ),
            &prov_door,
            &mut st_run,
            "i went for a 5 km run this morning",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_run {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(p.calls[0].op, "workout.add");
            assert_eq!(
                p.calls[0].slots.get("distance_m"),
                Some(&SlotValue::Text("5000".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }

    let mut st_sleep = SessionState::default();
    let sleep_door = Round5Door::new();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "*",
                "measurement",
                "metric = 'sleep_min' AND during('saturday night')",
            )),
            &sleep_door,
            &mut st_sleep,
            "how did i sleep on saturday night",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        text_filter(&sleep_door.queries.lock().unwrap()[0], "day"),
        "2026-12-12T20:00..2026-12-12T23:59"
    );

    let mut st_snow = SessionState::default();
    let out_snow = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &sleep_door,
            &mut st_snow,
            "is it going to snow in stockholm",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_snow {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("offline"), "{text}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn round19_gap_fixes() {
    use centraid_assist::ground::VaultMatch;
    use centraid_assist::state::Proposal;

    struct GapDoor {
        inner: Round5Door,
        matches: Vec<VaultMatch>,
    }
    impl VaultDoor for GapDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            Ok(SavepointPreview {
                proposal: Proposal {
                    id: "p_gap".to_owned(),
                    op: calls.first().map(|c| c.op.clone()).unwrap_or_default(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    editor_route: None,
                    summary_lines: vec!["Ready".to_owned()],
                    pre_images: BTreeMap::new(),
                },
                summary_lines: vec!["Ready".to_owned()],
            })
        }
        fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String> {
            self.inner.commit_pending(proposal, tz)
        }
        fn execute_query(&self, query: &ReadPlan, tz: &str) -> Result<QueryResult, String> {
            self.inner.execute_query(query, tz)
        }
        fn execute_scoped_query(
            &self,
            query: &ReadPlan,
            state: &SessionState,
            tz: &str,
        ) -> Result<QueryResult, String> {
            if query.kind == "note" && query.filters.contains_key("id") {
                return Ok(QueryResult {
                    working_set: WorkingSet {
                        handle: "@w1".to_owned(),
                        kind: "note".to_owned(),
                        predicate: String::new(),
                        sort: String::new(),
                        total_count: 1,
                        cursor: None,
                        entity_ids: Vec::new(),
                    },
                    cards: vec![Card::new("notes", "note", "note-plant", "Plant care")],
                    has_more: false,
                    summary: None,
                    next_page_count: None,
                });
            }
            self.inner.execute_scoped_query(query, state, tz)
        }
        fn resolve_mention(
            &self,
            surface: &str,
            allowed_kinds: &[&str],
            state: &SessionState,
        ) -> Vec<CeixHit> {
            self.inner.resolve_mention(surface, allowed_kinds, state)
        }
        fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
            self.inner.revalidate_entities(entities);
        }
        fn ground_matches(
            &self,
            _user_text: &str,
            _state: &SessionState,
            _tz: &str,
        ) -> Vec<VaultMatch> {
            self.matches.clone()
        }
        fn full_record_text(&self, kind: &str, id: &str) -> Option<String> {
            (kind == "note" && id == "note-plant")
                .then(|| "Water snake plant only when soil is dry.".to_owned())
        }
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-23T10:00:00Z".to_owned())
        }
    }

    let engine = TurnEngine::compiled();

    let g_jan = compile_gbnf(
        engine.schema(),
        &LexedTurn::extract("am i free on 15 january at 9am", &[], None),
        &[],
        None,
        &[],
    );
    assert!(g_jan.contains("temporal-pod | temporal-hhmm"), "{g_jan}");
    let free_door = GapDoor {
        inner: Round5Door::new(),
        matches: Vec::new(),
    };
    let mut st_free = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(format!(
                "{} free_at('15 january 09:00')",
                centraid_domain::chat_dialect::SELECT_KW
            )),
            &free_door,
            &mut st_free,
            "am i free on 15 january at 9am",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        text_filter(&free_door.inner.queries.lock().unwrap()[0], "starts"),
        "2027-01-15T09:00..2027-01-15T09:01"
    );

    let eq_door = GapDoor {
        inner: Round5Door::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "person".to_owned(),
            entity_id: "11111111111111111111111111111111".to_owned(),
            title: "Priya Nair".to_owned(),
            detail: String::new(),
            overlap_words: vec!["priya".to_owned()],
        }],
    };
    let mut st_eq = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::low_margin(
                select_where("*", "person", "about(@m1)"),
                0.70,
                Some(select_where("*", "person", "ref(@m1)")),
            ),
            &eq_door,
            &mut st_eq,
            "who is priya",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        st_eq
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("margin_agreed")
    );

    let mut st_uncontested = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::low_margin(select_where("*", "person", "about(@m1)"), 0.70, None),
            &eq_door,
            &mut st_uncontested,
            "who is priya",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        st_uncontested
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("passed")
    );

    let mut st_low_clarify = SessionState::default();
    let out_low_clarify = engine
        .run_turn(
            &ScriptedModel::low_margin(select_where("*", "person", "about(@m1)"), 0.50, None),
            &eq_door,
            &mut st_low_clarify,
            "who is priya",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        st_low_clarify
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("low_margin_read")
    );
    match out_low_clarify {
        TurnOutcome::Answered { chips, .. } => {
            assert!(chips.is_empty(), "{chips:?}");
        }
        other => panic!("{other:?}"),
    }

    let mut st_two_chips = SessionState::default();
    let out_two_chips = engine
        .run_turn(
            &ScriptedModel::low_margin(
                select_where("*", "person", "about(@m1)"),
                0.60,
                Some(select_where("*", "note", "about(@m1)")),
            ),
            &eq_door,
            &mut st_two_chips,
            "who is priya",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_two_chips {
        TurnOutcome::Answered { chips, .. } => {
            assert_eq!(chips.len(), 2, "{chips:?}");
        }
        other => panic!("{other:?}"),
    }

    let twin_door = GapDoor {
        inner: Round5Door::new(),
        matches: vec![
            VaultMatch {
                handle: "@m1".to_owned(),
                kind: "person".to_owned(),
                entity_id: "11111111111111111111111111111111".to_owned(),
                title: "Ada Lindel".to_owned(),
                detail: String::new(),
                overlap_words: vec!["ada".to_owned()],
            },
            VaultMatch {
                handle: "@m2".to_owned(),
                kind: "person".to_owned(),
                entity_id: "22222222222222222222222222222222".to_owned(),
                title: "Ada Lindell".to_owned(),
                detail: String::new(),
                overlap_words: vec!["ada".to_owned()],
            },
        ],
    };
    let mut st_twin_write = SessionState::default();
    let out_twin = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(touch.add(people=[ref(@m1)], kind='met-up', starts=at('yesterday')))",
            ),
            &twin_door,
            &mut st_twin_write,
            "log coffee with ada yesterday",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_twin {
        TurnOutcome::Answered { chips, .. } => {
            assert_eq!(chips.len(), 2, "{chips:?}");
        }
        other => panic!("{other:?}"),
    }

    let mut st_glued = SessionState::default();
    let out_glued = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(workout.add(kind='run', starts=at('today morning'), distance_m=5000))",
            ),
            &free_door,
            &mut st_glued,
            "ran 5km this morning",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_glued {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("distance_m"),
                Some(&SlotValue::Text("5000".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }

    let mut st_pending = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt("do(event.add(title='Lunch', starts=at('tomorrow 12:00')))"),
            &free_door,
            &mut st_pending,
            "add lunch tomorrow at 12:00",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let out_shift = engine
        .run_turn(
            &ScriptedModel::stmt("CLARIFY()"),
            &free_door,
            &mut st_pending,
            "push that an hour later",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_shift {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("starts"),
                Some(&SlotValue::Text("2026-12-24T13:00".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }
    let out_rename = engine
        .run_turn(
            &ScriptedModel::stmt("CLARIFY()"),
            &free_door,
            &mut st_pending,
            "actually call it Brunch with Ada",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_rename {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("title"),
                Some(&SlotValue::Text("Brunch with Ada".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }

    let chat_door = GapDoor {
        inner: Round5Door::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "note".to_owned(),
            entity_id: "note-plant".to_owned(),
            title: "Plant care".to_owned(),
            detail: String::new(),
            overlap_words: vec!["plant".to_owned()],
        }],
    };
    let mut st_chat_card = SessionState::default();
    let out_chat = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &chat_door,
            &mut st_chat_card,
            "how often should i water the snake plant",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_chat {
        TurnOutcome::Answered { cards, .. } => {
            assert_eq!(cards.len(), 1, "{cards:?}");
            assert_eq!(cards[0].title, "Plant care");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn wave1_round21_fixes() {
    use centraid_assist::exec::Handle;
    use centraid_assist::ground::VaultMatch;
    use centraid_assist::state::{Proposal, RecentTurn};

    let engine = TurnEngine::compiled();
    let schema = AssistSchema::compiled();

    let add_note = schema.action("person.add_note").unwrap();
    assert!(add_note.fields.iter().any(|f| f.name == "body"));
    assert!(!add_note.fields.iter().any(|f| f.name == "note_id"));

    let quoted_ref = parse_statement("do(task.complete(id=ref('@m1')))").unwrap();
    assert_eq!(quoted_ref.to_string(), "do(task.complete(id=ref(@m1)))");

    struct ChatFollowDoor {
        inner: Round5Door,
        accts: Vec<(String, String, bool)>,
        matches: Vec<VaultMatch>,
    }
    impl VaultDoor for ChatFollowDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, centraid_assist::check::CheckError> {
            Ok(SavepointPreview {
                proposal: Proposal {
                    id: "p_w1".to_owned(),
                    op: calls.first().map(|c| c.op.clone()).unwrap_or_default(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    missing_slots: Vec::new(),
                    summary_lines: Vec::new(),
                    pre_images: BTreeMap::new(),
                    fields: Vec::new(),
                    editor_route: None,
                },
                summary_lines: Vec::new(),
            })
        }
        fn commit_pending(&self, _p: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, q: &ReadPlan, tz: &str) -> Result<QueryResult, String> {
            self.inner.execute_query(q, tz)
        }
        fn ground_matches(&self, _t: &str, _s: &SessionState, _tz: &str) -> Vec<VaultMatch> {
            self.matches.clone()
        }
        fn resolve_mention(
            &self,
            surface: &str,
            kinds: &[&str],
            state: &SessionState,
        ) -> Vec<CeixHit> {
            self.inner.resolve_mention(surface, kinds, state)
        }
        fn account_currencies(&self) -> Vec<(String, String, bool)> {
            self.accts.clone()
        }
        fn full_record_text(&self, kind: &str, id: &str) -> Option<String> {
            self.inner.full_record_text(kind, id)
        }
        fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-26T10:00:00Z".to_owned())
        }
    }

    let door = ChatFollowDoor {
        inner: Round5Door::new(),
        accts: vec![
            ("a_card".to_owned(), "INR".to_owned(), false),
            ("a_cash".to_owned(), "INR".to_owned(), true),
        ],
        matches: Vec::new(),
    };

    let mut st_chat = SessionState {
        prev_stmt: Some("CHAT()".to_owned()),
        recent_turns: vec![RecentTurn {
            user: "write a short birthday message for ana".to_owned(),
            assistant: "Happy birthday Ana!".to_owned(),
        }],
        ..Default::default()
    };
    let out_follow = engine
        .run_turn(
            &ScriptedModel::stmt("CLARIFY()"),
            &door,
            &mut st_chat,
            "make it funnier",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(out_follow, TurnOutcome::Answered { .. }));
    assert_eq!(
        st_chat
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("chat_followup")
    );

    let gk_door = ChatFollowDoor {
        inner: Round5Door::new(),
        accts: Vec::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "document".to_owned(),
            entity_id: "doc-eng".to_owned(),
            title: "Engine design notes".to_owned(),
            detail: String::new(),
            overlap_words: vec!["score".to_owned()],
        }],
    };
    let out_gk = engine
        .run_turn(
            &ScriptedModel::stmt("CHAT()"),
            &gk_door,
            &mut SessionState::default(),
            "how does a credit score work",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_gk {
        TurnOutcome::Answered { cards, .. } => assert!(cards.is_empty(), "{cards:?}"),
        other => panic!("{other:?}"),
    }

    let out_cash = engine
        .run_turn(
            &ScriptedModel::stmt("do(txn.add(title='Auto', amount=250, flow=out))"),
            &door,
            &mut SessionState::default(),
            "paid 250 cash for an auto today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_cash {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("account_id"),
                Some(&SlotValue::Handle(Handle::Entity("a_cash".to_owned())))
            );
        }
        other => panic!("{other:?}"),
    }

    let out_recur = engine
        .run_turn(
            &ScriptedModel::stmt("do(task.add(title='Plan week', due=at('tomorrow 17:00')))"),
            &door,
            &mut SessionState::default(),
            "remind me every sunday evening to plan the week",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_recur {
        TurnOutcome::Answered {
            text,
            pending: Some(p),
            ..
        } => {
            assert_eq!(p.calls[0].slots.get("rule"), None);
            assert!(text.to_ascii_lowercase().contains("one-off"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_recur_explicit = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(task.add(title='Plan week', due=at('tomorrow 17:00'), rule='FREQ=WEEKLY;BYDAY=SU'))",
            ),
            &door,
            &mut SessionState::default(),
            "remind me every sunday evening to plan the week",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_recur_explicit {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("rule"),
                Some(&SlotValue::Text("FREQ=WEEKLY;BYDAY=SU".to_owned()))
            );
        }
        other => panic!("{other:?}"),
    }

    let mut cancel_door = Round5Door::new();
    cancel_door.hits = vec![CeixHit {
        kind: "event".to_owned(),
        entity_id: "ev_dent".to_owned(),
        title: "Dentist".to_owned(),
        exact: true,
        line: None,
    }];
    let mut st_cancel = SessionState::default();
    let out_cancel = engine
        .run_turn(
            &ScriptedModel::low_margin(
                "do(event.cancel(id=ref('Dentist')))",
                0.55,
                Some("CANCEL()".to_owned()),
            ),
            &ChatFollowDoor {
                accts: Vec::new(),
                inner: cancel_door,
                matches: vec![VaultMatch {
                    handle: "@m1".to_owned(),
                    kind: "event".to_owned(),
                    entity_id: "ev_dent".to_owned(),
                    title: "Dentist".to_owned(),
                    detail: String::new(),
                    overlap_words: vec!["dentist".to_owned()],
                }],
            },
            &mut st_cancel,
            "cancel my dentist appointment",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(out_cancel, TurnOutcome::Answered { .. }));
    assert_eq!(
        st_cancel
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("passed")
    );

    let budget_door = Round5Door::new();
    engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "sum(amount)",
                "txn",
                "flow = 'out' AND about('restaurants') AND during('this month')",
            )),
            &budget_door,
            &mut SessionState::default(),
            "how much can i still spend on restaurants this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        budget_door.queries.lock().unwrap().last().unwrap().kind,
        "budget"
    );

    let diary_door = Round5Door::new();
    engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "event", "during('today')")),
            &diary_door,
            &mut SessionState::default(),
            "what's in today's diary entry",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        diary_door.queries.lock().unwrap().last().unwrap().kind,
        "note"
    );

    let urgent_door = Round5Door::new();
    engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "task", "status = 'open'")),
            &urgent_door,
            &mut SessionState::default(),
            "what's the most urgent thing on my plate",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        urgent_door
            .queries
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .sort
            .as_deref(),
        Some("priority_asc")
    );

    let twin_door = ChatFollowDoor {
        accts: Vec::new(),
        inner: Round5Door::new(),
        matches: vec![
            VaultMatch {
                handle: "@m1".to_owned(),
                kind: "person".to_owned(),
                entity_id: "p_ada".to_owned(),
                title: "Ada Lindell".to_owned(),
                detail: String::new(),
                overlap_words: vec!["book".to_owned()],
            },
            VaultMatch {
                handle: "@m2".to_owned(),
                kind: "person".to_owned(),
                entity_id: "p_sana".to_owned(),
                title: "Sana Sheikh".to_owned(),
                detail: String::new(),
                overlap_words: vec!["book".to_owned()],
            },
        ],
    };
    let out_twin = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(event.add(title='Dinner', starts=at('friday 20:00'), guests=[ref(@m1)]))",
            ),
            &twin_door,
            &mut SessionState::default(),
            "book a table at toit for friday at 8pm",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_twin {
        TurnOutcome::Answered { chips, .. } => assert!(chips.is_empty(), "{chips:?}"),
        other => panic!("{other:?}"),
    }

    let eq_door = Round5Door::new();
    let mut st_eq = SessionState::default();
    let out_eq = engine
        .run_turn(
            &ScriptedModel::low_margin(
                select_where(
                    "sum(amount)",
                    "txn",
                    "flow = 'out' AND about('restaurants') AND during('this month')",
                ),
                0.60,
                Some(select_where(
                    "*",
                    "budget",
                    "about('restaurants') AND during('this month')",
                )),
            ),
            &eq_door,
            &mut st_eq,
            "how much can i still spend on restaurants this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(out_eq, TurnOutcome::Answered { .. }));
    assert_eq!(
        st_eq
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("margin_agreed")
    );
    let eq_q = eq_door.queries.lock().unwrap().last().unwrap().clone();
    assert_eq!(eq_q.kind, "budget");
    assert_eq!(
        eq_q.filters.get("category_id"),
        Some(&SlotValue::Text("Eating out".to_owned()))
    );

    let direct_budget_door = Round5Door::new();
    engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "*",
                "budget",
                "about('restaurants') AND during('this month')",
            )),
            &direct_budget_door,
            &mut SessionState::default(),
            "budget for restaurants this month",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let db_q = direct_budget_door
        .queries
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(db_q.kind, "budget");
    assert_eq!(
        db_q.filters.get("category_id"),
        Some(&SlotValue::Text("Eating out".to_owned()))
    );

    struct CustomQaDoor {
        inner: Round5Door,
        matches: Vec<VaultMatch>,
        cards: Vec<Card>,
        record_text: Option<String>,
        accts: Vec<(String, String, bool)>,
    }
    impl VaultDoor for CustomQaDoor {
        fn dry_run_savepoint(
            &self,
            calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, CheckError> {
            Ok(SavepointPreview {
                proposal: Proposal {
                    id: "p_qa".to_owned(),
                    op: calls.first().map(|c| c.op.clone()).unwrap_or_default(),
                    calls: calls.to_vec(),
                    ready: true,
                    destructive: false,
                    missing_slots: Vec::new(),
                    summary_lines: Vec::new(),
                    pre_images: BTreeMap::new(),
                    fields: Vec::new(),
                    editor_route: None,
                },
                summary_lines: Vec::new(),
            })
        }
        fn commit_pending(&self, _p: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, q: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
            self.inner.queries.lock().unwrap().push(q.clone());
            Ok(QueryResult {
                working_set: WorkingSet {
                    handle: "@r1".to_owned(),
                    kind: q.kind.clone(),
                    predicate: String::new(),
                    sort: String::new(),
                    total_count: self.cards.len() as u64,
                    cursor: None,
                    entity_ids: Vec::new(),
                },
                cards: self.cards.clone(),
                has_more: false,
                summary: None,
                next_page_count: None,
            })
        }
        fn ground_matches(&self, _t: &str, _s: &SessionState, _tz: &str) -> Vec<VaultMatch> {
            self.matches.clone()
        }
        fn resolve_mention(
            &self,
            surface: &str,
            kinds: &[&str],
            state: &SessionState,
        ) -> Vec<CeixHit> {
            self.inner.resolve_mention(surface, kinds, state)
        }
        fn account_currencies(&self) -> Vec<(String, String, bool)> {
            self.accts.clone()
        }
        fn full_record_text(&self, _kind: &str, _id: &str) -> Option<String> {
            self.record_text.clone()
        }
        fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
        fn vault_now_iso(&self, _tz: &str) -> Option<String> {
            Some("2026-12-26T10:00:00Z".to_owned())
        }
    }

    let event_stage2_door = CustomQaDoor {
        inner: Round5Door::new(),
        matches: Vec::new(),
        cards: vec![Card {
            app: "calendar".to_owned(),
            entity: "event".to_owned(),
            id: "ev_1".to_owned(),
            qualifier: String::new(),
            title: "Dinner".to_owned(),
            subtitle: "19:00".to_owned(),
            meta: String::new(),
            said: "today".to_owned(),
        }],
        record_text: Some("Dinner with Dana at Toit.".to_owned()),
        accts: Vec::new(),
    };
    let out_ev = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "event", "during('today')")),
            &event_stage2_door,
            &mut SessionState::default(),
            "what does my note say about dinner",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_ev {
        TurnOutcome::Answered { text, .. } => {
            assert!(!text.contains("internet access"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let person_plain_door = CustomQaDoor {
        inner: Round5Door::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "person".to_owned(),
            entity_id: "p_leo".to_owned(),
            title: "Leo Fischer".to_owned(),
            detail: String::new(),
            overlap_words: vec!["leo".to_owned()],
        }],
        cards: vec![Card {
            app: "people".to_owned(),
            entity: "person".to_owned(),
            id: "p_leo".to_owned(),
            qualifier: String::new(),
            title: "Leo Fischer".to_owned(),
            subtitle: "Friend".to_owned(),
            meta: String::new(),
            said: String::new(),
        }],
        record_text: Some("Name: Leo Fischer\nPhone: +91 90000 00000".to_owned()),
        accts: Vec::new(),
    };
    let out_person_plain = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "person", "about(@m1)")),
            &person_plain_door,
            &mut SessionState::default(),
            "what is leo allergic to?",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_person_plain {
        TurnOutcome::Answered { text, .. } => {
            assert!(!text.contains("internet access"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let person_notes_door = CustomQaDoor {
        record_text: Some("Name: Leo Fischer\nNotes: Allergic to peanuts.".to_owned()),
        ..person_plain_door
    };
    let out_person_notes = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "person", "about(@m1)")),
            &person_notes_door,
            &mut SessionState::default(),
            "what is leo allergic to?",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_person_notes {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("Allergic to peanuts"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let doc_folder_door = CustomQaDoor {
        inner: Round5Door::new(),
        matches: Vec::new(),
        cards: vec![Card {
            app: "documents".to_owned(),
            entity: "document".to_owned(),
            id: "d_ins".to_owned(),
            qualifier: String::new(),
            title: "Health Policy".to_owned(),
            subtitle: "Policy #123".to_owned(),
            meta: String::new(),
            said: "in Insurance · 2 pages".to_owned(),
        }],
        record_text: None,
        accts: Vec::new(),
    };
    let out_doc = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "document", "about('insurance')")),
            &doc_folder_door,
            &mut SessionState::default(),
            "which folder is my insurance policy in",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_doc {
        TurnOutcome::Answered { text, .. } => {
            assert_eq!(
                text,
                "Insurance\n\nFound 1 document: Health Policy (in Insurance) — Policy #123"
            );
        }
        other => panic!("{other:?}"),
    }

    let cash_override_door = CustomQaDoor {
        inner: Round5Door::new(),
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "account".to_owned(),
            entity_id: "a_card".to_owned(),
            title: "Amex Gold".to_owned(),
            detail: String::new(),
            overlap_words: Vec::new(),
        }],
        cards: Vec::new(),
        record_text: None,
        accts: vec![
            ("a_card".to_owned(), "INR".to_owned(), false),
            ("a_cash".to_owned(), "INR".to_owned(), true),
        ],
    };
    let out_cash_ovr = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(txn.add(title='Auto', amount=250, flow=out, account_id=ref(@m1)))",
            ),
            &cash_override_door,
            &mut SessionState::default(),
            "paid 250 cash for an auto today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_cash_ovr {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(
                p.calls[0].slots.get("account_id"),
                Some(&SlotValue::Handle(Handle::Entity("a_cash".to_owned())))
            );
        }
        other => panic!("{other:?}"),
    }

    let cash_txn_door = CustomQaDoor {
        matches: vec![VaultMatch {
            handle: "@m1".to_owned(),
            kind: "txn".to_owned(),
            entity_id: "tx_atm".to_owned(),
            title: "Cash from ATM".to_owned(),
            detail: String::new(),
            overlap_words: vec!["cash".to_owned()],
        }],
        ..cash_override_door
    };
    let out_cash_txn = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(txn.add(title='Auto', amount=250, flow=out, account_id=ref(@m1)))",
            ),
            &cash_txn_door,
            &mut SessionState::default(),
            "paid 250 cash for an auto today",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_cash_txn {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert!(p.ready, "{p:?}");
            assert!(p.missing_slots.is_empty(), "{p:?}");
            assert_eq!(
                p.calls[0].slots.get("account_id"),
                Some(&SlotValue::Handle(Handle::Entity("a_cash".to_owned())))
            );
        }
        other => panic!("{other:?}"),
    }

    let multiday_door = Round5Door::new();
    let mut st_multi = SessionState::default();
    let out_multi = engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "day, value",
                "measurement",
                "metric = 'steps' AND during('today') AND during('yesterday')",
            )),
            &multiday_door,
            &mut st_multi,
            "did i walk more today than yesterday",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(out_multi, TurnOutcome::Answered { .. }));
    let multi_q = multiday_door
        .queries
        .lock()
        .unwrap()
        .first()
        .unwrap()
        .clone();
    assert_eq!(multi_q.kind, "measurement");
    assert_eq!(
        multi_q.filters.get("day"),
        Some(&SlotValue::Text("2026-12-17,2026-12-16".to_owned()))
    );
}
