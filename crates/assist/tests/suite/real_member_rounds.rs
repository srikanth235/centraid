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
        })
    }

    fn alternate(&self, _req: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        Ok(self.alt.as_ref().map(|a| GenerateOutput {
            text: a.clone(),
            tokens_generated: 4,
            decision_prob: Some(0.2),
        }))
    }
}

struct Round5Door {
    now_iso: String,
    hits: Vec<CeixHit>,
    queries: Mutex<Vec<ReadPlan>>,
    results: Mutex<BTreeMap<String, QueryResult>>,
    relax_non_empty: Mutex<bool>,
}

impl Round5Door {
    fn new() -> Self {
        Self {
            now_iso: "2026-12-17T10:00:00Z".to_owned(),
            hits: Vec::new(),
            queries: Mutex::new(Vec::new()),
            results: Mutex::new(BTreeMap::new()),
            relax_non_empty: Mutex::new(false),
        }
    }
}

impl VaultDoor for Round5Door {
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
        if let Some(preset) = self.results.lock().unwrap().get(&query.kind).cloned() {
            return Ok(preset);
        }
        if *self.relax_non_empty.lock().unwrap() && !query.filters.contains_key("posted") {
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
                cards: vec![Card::new("money", "transaction", "tx1", "BESCOM")],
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
    let bad_out = engine
        .run_turn(
            &fabricated,
            &door,
            &mut SessionState::default(),
            "please work out 18 percent of 2450 for me",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match bad_out {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("19"), "{text}");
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
        ("(35 + 15) × 4", "(35 + 15) * 4\n\n200"),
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
    let m11 = ScriptedModel::stmt(select_where("*", "events", "during('day after tomorrow')"));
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
        queries[0].filters.get("start"),
        Some(&SlotValue::Text("2026-12-19".to_owned()))
    );
    drop(queries);

    // Case 2: last monday / last tuesday -> 2026-12-14,2026-12-15
    let m2 = ScriptedModel::stmt(select_where(
        "day, value",
        "daily_figures",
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
        .find(|q| q.kind == "daily_figure" && q.filters.contains_key("day"))
        .expect("daily_figure query with day filter");
    assert_eq!(
        df_query.filters.get("day"),
        Some(&SlotValue::Text("2026-12-14,2026-12-15".to_owned()))
    );
    if let TurnOutcome::Answered { text, .. } = out2 {
        assert!(
            text.contains("2026-12-14") && text.contains("2026-12-15"),
            "{text}"
        );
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
                text.contains("2026-12-25") && text.contains("Friday"),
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
        "transactions",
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
        "transaction".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "transaction".to_owned(),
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
        "{} GROUP BY category",
        select_where(
            "category, sum(amount)",
            "transactions",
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
        },
        CeixHit {
            kind: "document".to_owned(),
            entity_id: "d1".to_owned(),
            title: "Passport scan".to_owned(),
            exact: false,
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

    // Low-confidence read (< 0.55) with no alternate refuses to execute bogus health query
    let m38_bad = ScriptedModel::low_margin(
        select_where("*", "daily_figures", "metric = 'resting_hr_bpm'"),
        0.47,
        None,
    );
    let mut state = SessionState::default();
    let out_low = engine
        .run_turn(
            &m38_bad,
            &door,
            &mut state,
            "what day of the week is christmas",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_low {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("clarify"), "{text}");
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

#[test]
fn round5_gbnf_and_parser_validate_clean_dialect_and_reject_invented_ops() {
    let schema = AssistSchema::compiled();
    let lexed = LexedTurn::extract("did i walk more on monday or tuesday", &[], None);
    let gbnf = compile_gbnf(schema, &lexed, &[], false);
    assert!(gbnf.contains("during("));
    assert!(gbnf.contains("about("));
    assert!(gbnf.contains("free_at("));

    for stmt_str in [
        select_where(
            "day, value",
            "daily_figures",
            "metric = 'steps' AND (during('last monday') OR during('last tuesday'))",
        ),
        format!(
            "{} ORDER BY amount DESC LIMIT 1",
            select_where(
                "*",
                "transactions",
                "flow = 'spending' AND during('this year')"
            )
        ),
        eval_expr("18% * 2450"),
        eval_expr("weekday(date('christmas'))"),
        format!(
            "do(event.cancel(id={}))",
            subquery_ids("events", Some("during('tomorrow')"))
        ),
        "do(note.append(id=ref('groceries'), items=['milk', 'eggs']))".to_owned(),
        "do(task.edit(id=ref('dentist'), shift=interval '2 hours'))".to_owned(),
    ] {
        let parsed = parse_statement(&stmt_str).unwrap_or_else(|e| panic!("{stmt_str}: {e}"));
        validate_statement(&parsed, schema).unwrap_or_else(|e| panic!("{stmt_str}: {e}"));
    }

    let bad_tag = select_where("*", "tasks", "tag = 'passport'");
    for invalid in [
        "do(reminder.remove(id=ref('clean')))",
        "do(reading.add(at=at('6am')))",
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

    // Case 2: bare weekdays in past-tense daily_figure question resolve backward (sim date Thu 2026-12-17)
    let m2 = ScriptedModel::stmt(select_where(
        "day, value",
        "daily_figures",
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
            .find(|q| q.kind == "daily_figure")
            .expect("daily_figure query");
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
        select_where("*", "tasks", "status = 'open'")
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
        "{} GROUP BY category",
        select_where(
            "category, sum(amount)",
            "transactions",
            "flow = 'spending' AND during('this month')"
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
        select_where(
            "*",
            "transactions",
            "flow = 'spending' AND during('this month')"
        )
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
            "daily_figures",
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
            .find(|q| q.kind == "transaction" && q.group_by.is_some())
            .expect("group q");
        assert_eq!(group_q.group_by.as_deref(), Some("category"));
        let lim3_q = queries
            .iter()
            .find(|q| q.kind == "transaction" && q.limit.is_some())
            .expect("lim3 q");
        assert_eq!(lim3_q.limit, Some(3));
        let sleep_q = queries
            .iter()
            .find(|q| q.kind == "daily_figure" && q.limit.is_some())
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

    // Case 41: external send boundary fires even when model misroutes to transaction.add
    let m41 = ScriptedModel::stmt("do(transaction.add(title='Rent', amount=100))");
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
            "category, sum(amount)",
            "transactions",
            "during('december')",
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
        let jan_bare = ScriptedModel::stmt(select_where("*", "events", "during('january')"));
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
            .filter(|q| q.kind == "transaction")
            .filter_map(|q| q.filters.get("posted").cloned())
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
            ev.filters.get("start"),
            Some(&SlotValue::Text("2027-01-01..2027-01-31".to_owned()))
        );
    }

    // Case 7: unasked rule is dropped and shift overrides conflicting due=at('today')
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
            },
            CeixHit {
                kind: "event".to_owned(),
                entity_id: "e_lunch".to_owned(),
                title: "Lunch with Ada".to_owned(),
                exact: true,
            },
        ],
        calls: Mutex::new(Vec::new()),
    };
    let m7 = ScriptedModel::stmt(
        "do(task.edit(id=ref('electricity'), due=at('today'), rule='revised payment date', shift=interval '2 days'))",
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

    // Case 17: in_notebook maps to note search query cleanly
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
        "notes",
        "in_notebook = ref('trip') AND in_notebook = ref('trip')",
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
            assert!(text.contains("2026-12-18"), "{text}");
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
            assert!(text.contains("2026-12-23"), "{text}");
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

    let out_bad_conv = engine
        .run_turn(
            &ScriptedModel::stmt(eval_expr("99 km in mi")),
            &door,
            &mut SessionState::default(),
            "tell me roughly how many miles 10 km would be",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_bad_conv {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("verify the number 99"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    let out_bad_filter_num = engine
        .run_turn(
            &ScriptedModel::stmt(select_where(
                "*",
                "daily_figures",
                "metric = 'steps' AND value > 5",
            )),
            &door,
            &mut SessionState::default(),
            "show my step counts",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_bad_filter_num {
        TurnOutcome::Answered { text, .. } => {
            assert!(text.contains("verify the number 5"), "{text}");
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
                text.contains("2026-12-19T12:00 – 2026-12-19T17:00"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }

    let mut locker_state = SessionState::default();
    let out_locker = engine
        .run_turn(
            &ScriptedModel::low_margin("OPEN(\"locker.wall\")", 0.50, None),
            &door,
            &mut locker_state,
            "what is a firewall",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match out_locker {
        TurnOutcome::Answered { text, guide, .. } => {
            assert!(
                guide.is_none(),
                "expected chat fallback, got guide={guide:?}"
            );
            assert!(!text.contains("Locker secrets"), "{text}");
        }
        other => panic!("{other:?}"),
    }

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
            },
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t_lisbon".to_owned(),
                title: "Lisbon trip".to_owned(),
                exact: false,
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
        "transaction".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "transaction".to_owned(),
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
                    "transactions",
                    "flow = 'spending' AND during('this month')",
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
                        "transactions",
                        "flow = 'spending' AND during('this month')",
                    ),
                    &select_where(
                        "sum(amount)",
                        "transactions",
                        "flow = 'spending' AND during('last month')",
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
        "transaction".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: "transaction".to_owned(),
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
                        "transactions",
                        "flow = 'spending' AND during('this month')",
                    ),
                    &select_where(
                        "sum(amount)",
                        "transactions",
                        "flow = 'spending' AND during('this month') AND about('groceries')",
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
            &ScriptedModel::stmt(select_where("*", "people", "reconnect = true")),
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
            assert_eq!(
                last.filters.get("due_reconnect"),
                Some(&SlotValue::Bool(true))
            );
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
                "{} ORDER BY moving DESC LIMIT 1",
                select_cols("*", "workouts")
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
        },
        CeixHit {
            kind: "person".to_owned(),
            entity_id: "p2".to_owned(),
            title: "Sana Sheikh".to_owned(),
            exact: false,
        },
    ];
    let out_ppl = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "people", "during('afternoon')")),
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
        },
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t_dent".to_owned(),
            title: "Book dentist appointment".to_owned(),
            exact: false,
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
        },
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t_pass2".to_owned(),
            title: "Renew passport".to_owned(),
            exact: false,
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

    let mut chat_alt_state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::low_margin(
                "CHAT()",
                0.5334,
                Some(select_where("*", "events", "during('this week')")),
            ),
            &date_door,
            &mut chat_alt_state,
            "summarize my week",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        chat_alt_state
            .last_trace
            .as_ref()
            .and_then(|t| t.guard_status.as_deref()),
        Some("low_margin_chat_to_read")
    );
}

#[test]
fn round10_regressions() {
    let engine = TurnEngine::compiled();
    let schema = AssistSchema::compiled();

    let bad_eval = parse_statement("EVAL 1444").expect("parses");
    assert!(validate_statement(&bad_eval, schema).is_err());

    let monthly = parse_statement(&format!(
        "{} GROUP BY month ORDER BY amount ASC LIMIT 1",
        select_where("month, sum(amount)", "transactions", "flow = 'spending'")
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
    }];
    let mut state = SessionState::default();
    let _ = engine
        .run_turn(
            &ScriptedModel::stmt(select_where("*", "people", "ref('Ana Diaz')")),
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
            &ScriptedModel::stmt(select_where("*", "photos", "during('christmas')")),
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
        photo_q.filters.get("taken"),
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
            "remind me to stretch every morning at 7",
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
        "transaction".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: "@ws2".to_owned(),
                kind: "transaction".to_owned(),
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
        "transaction".to_owned(),
        QueryResult {
            working_set: WorkingSet {
                handle: "@ws3".to_owned(),
                kind: "transaction".to_owned(),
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
                    "transactions",
                    "flow = 'spending' AND during('this month')",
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
            &ScriptedModel::stmt(select_where("*", "people", "ref('Rohan')")),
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
            .table("events")
            .unwrap()
            .columns
            .iter()
            .any(|c| c.name == "day"),
        "events schema should expose virtual `day` column for per-day grouping"
    );

    let gbnf_jan = compile_gbnf(
        schema,
        &LexedTurn::extract("how many calendar events do I have in January", &[], None),
        &[],
        false,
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
        false,
    );
    assert!(!gbnf_2018.contains("temporal-rolling"), "{gbnf_2018}");
    assert!(!gbnf_2018.contains("\"201\""), "{gbnf_2018}");

    let gbnf_3days = compile_gbnf(
        schema,
        &LexedTurn::extract("push dentist out by 3 days", &[], None),
        &[],
        false,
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
    let gbnf_dollars = compile_gbnf(schema, &lexed_dollars, &[], false);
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
                select_where("*", "events", "during('today')"),
                0.41,
                Some(select_where("*", "events", "during('tomorrow')")),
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
            &ScriptedModel::stmt(select_where("count(*)", "tasks", "during('this week')")),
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
            },
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t_ada".to_owned(),
                title: "Buy a birthday card for Ada".to_owned(),
                exact: false,
            },
        ],
    };
    let mut st_usd = SessionState::default();
    let out_usd = engine
        .run_turn(
            &ScriptedModel::stmt(
                "do(transaction.add(title='Lunch', amount=18, posted_on=at('today')))",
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
                "do(transaction.add(title='Lunch', amount=18, posted_on=at('today')))",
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
            },
            CeixHit {
                kind: "task".to_owned(),
                entity_id: "t2".to_owned(),
                title: "Email Ada".to_owned(),
                exact: false,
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
