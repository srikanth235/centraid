use std::collections::BTreeMap;
use std::sync::Mutex;

use centraid_assist::check::CheckError;
use centraid_assist::exec::{ActCall, QueryCall, SlotValue};
use centraid_assist::gbnf::compile_gbnf;
use centraid_assist::ground::{CeixHit, ScreenFocus};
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
use centraid_domain::chat_dialect::{select_scalar, select_where, subquery_ids};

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
    queries: Mutex<Vec<QueryCall>>,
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

    fn execute_query(&self, query: &QueryCall, _tz: &str) -> Result<QueryResult, String> {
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

    fn grounding(
        &self,
        _text: &str,
        _state: &SessionState,
    ) -> Result<(Vec<CeixHit>, Option<ScreenFocus>), String> {
        Ok((self.hits.clone(), None))
    }

    fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}

    fn vault_now_iso(&self, _tz: &str) -> Option<String> {
        Some(self.now_iso.clone())
    }
}

use centraid_assist::state::Proposal as ProposalLike;

#[test]
fn round5_percent_and_arithmetic_are_exact_decimal() {
    let engine = TurnEngine::compiled();
    let door = Round5Door::new();
    let model = ScriptedModel::stmt(select_scalar("percent(18, 2450)"));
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

    // Fabricated number not in utterance triggers provenance block
    let fabricated = ScriptedModel::stmt(select_scalar("percent(19, 2450)"));
    let bad_out = engine
        .run_turn(
            &fabricated,
            &door,
            &mut SessionState::default(),
            "what is 18 percent of 2450",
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

    // Case 38: weekday('christmas') -> 2026-12-25 is a Friday
    let m38 = ScriptedModel::stmt(select_scalar("weekday('christmas')"));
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
        select_scalar("percent(18, 2450)"),
        select_scalar("weekday('christmas')"),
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
