use std::collections::BTreeMap;
use std::sync::Mutex;

use centraid_assist::ground::{PreGrounder, ScreenFocus};
use centraid_assist::ir::{ActCall, Handle, IntentIr, QueryCall, SlotValue, parse_ir};
use centraid_assist::manifest::CatalogManifest;
use centraid_assist::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError,
};
use centraid_assist::result::{Card, ChipKind};
use centraid_assist::state::{
    EntityHandle, MAX_CHECKPOINT_BYTES, PendingProposal, SessionState, TurnContextCheckpoint,
    WorkingSet,
};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, TurnEngine, TurnEvent, TurnOutcome, VaultDoor,
};

struct ScriptedModel {
    replies: Mutex<Vec<GenerateOutput>>,
    seen_lora_modes: Mutex<Vec<LoraMode>>,
    calls: Mutex<usize>,
}

impl ScriptedModel {
    fn new(replies: Vec<&str>) -> Self {
        Self {
            replies: Mutex::new(
                replies
                    .into_iter()
                    .map(|s| GenerateOutput {
                        text: s.to_owned(),
                        decision_prob: Some(0.95),
                        tokens_generated: 12,
                    })
                    .collect(),
            ),
            seen_lora_modes: Mutex::new(Vec::new()),
            calls: Mutex::new(0),
        }
    }

    fn call_count(&self) -> usize {
        *self.calls.lock().unwrap()
    }
}

impl Model for ScriptedModel {
    fn generate(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        *self.calls.lock().unwrap() += 1;
        self.seen_lora_modes.lock().unwrap().push(request.lora_mode);
        let mut q = self.replies.lock().unwrap();
        let out = if q.is_empty() {
            GenerateOutput {
                text: "chat".to_owned(),
                decision_prob: Some(0.95),
                tokens_generated: 1,
            }
        } else {
            q.remove(0)
        };
        if request.gbnf_grammar.is_none() {
            on_token(&out.text);
        }
        Ok(out)
    }

    fn has_vision(&self) -> bool {
        true
    }

    fn has_adapter(&self) -> bool {
        true
    }
}

struct StubDoor {
    deleted_ids: Mutex<Vec<String>>,
    page_counter: Mutex<u32>,
    last_preview_calls: Mutex<Vec<ActCall>>,
    last_query: Mutex<Option<QueryCall>>,
}

impl StubDoor {
    fn new() -> Self {
        Self {
            deleted_ids: Mutex::new(Vec::new()),
            page_counter: Mutex::new(0),
            last_preview_calls: Mutex::new(Vec::new()),
            last_query: Mutex::new(None),
        }
    }
}

impl VaultDoor for StubDoor {
    fn dry_run_savepoint(&self, calls: &[ActCall], _tz: &str) -> Result<SavepointPreview, String> {
        *self.last_preview_calls.lock().unwrap() = calls.to_vec();
        Ok(SavepointPreview {
            proposal: PendingProposal {
                pending_id: "p0".to_owned(),
                calls: calls.to_vec(),
                destructive: false,
                pre_images: BTreeMap::new(),
            },
            summary_lines: vec![format!("Preview {}", calls[0].op)],
        })
    }

    fn commit_pending(
        &self,
        proposal: &PendingProposal,
        _tz: &str,
    ) -> Result<CommitOutcome, String> {
        Ok(CommitOutcome::Applied {
            line: format!("Committed {}", proposal.calls[0].op),
            committed_entities: vec![EntityHandle {
                handle: "@e1".to_owned(),
                kind: "task".to_owned(),
                entity_id: "task_new_1".to_owned(),
                title: "Buy milk".to_owned(),
                exact: true,
                last_committed: true,
                deleted: false,
            }],
        })
    }

    fn execute_query(&self, query: &QueryCall, _tz: &str) -> Result<QueryResult, String> {
        *self.last_query.lock().unwrap() = Some(query.clone());
        let mut pg = self.page_counter.lock().unwrap();
        let start = (*pg as usize) * 6;
        *pg += 1;
        let total = 120u64;
        let cards: Vec<Card> = (start..start + 6)
            .map(|i| Card::new("reminders", "task", format!("t{i}"), format!("Task #{i}")))
            .collect();
        let ids: Vec<[u8; 16]> = (0..120u8).map(|b| [b; 16]).collect();
        Ok(QueryResult {
            working_set: WorkingSet {
                handle: "@s1".to_owned(),
                kind: "task".to_owned(),
                predicate: "status='open'".to_owned(),
                sort: "due ASC".to_owned(),
                total_count: total,
                cursor: Some(format!("cur_{}", *pg)),
                entity_ids: ids,
            },
            cards,
            has_more: (start + 6) < (total as usize),
        })
    }

    fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
        let deleted = self.deleted_ids.lock().unwrap();
        for ent in entities {
            if deleted.contains(&ent.entity_id) {
                ent.deleted = true;
            }
        }
    }
}

#[test]
fn working_set_pagination_zero_ms_chip_within_exclude_and_aggregate() {
    let catalog = CatalogManifest::compiled();
    let engine = TurnEngine::new(catalog.clone());
    let model = ScriptedModel::new(vec![
        "query [task(status=open)]",
        "query [task(status=open, within=@s1, exclude=@e2)]",
        "query [aggregate(set=@s1, op=sum, field=amount)]",
    ]);
    let door = StubDoor::new();
    let mut state = SessionState::default();
    let mut events = Vec::new();

    // Turn 1: 120-row query -> returns 6 cards + [Show more] chip + @s1.
    let out1 = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Show my open tasks",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |e| events.push(e),
        )
        .expect("turn 1");
    let TurnOutcome::Answered { cards, chips, .. } = out1 else {
        panic!("expected answered");
    };
    assert_eq!(cards.len(), 6);
    assert_eq!(state.working_sets[0].total_count, 120);
    assert_eq!(state.salience_ring[0].title, "Task #0");
    let show_more = chips
        .iter()
        .find(|c| c.kind == ChipKind::ShowMore)
        .expect("Show more chip")
        .clone();

    // Prompt state for 120-row set stays O(1) (never dumps 120 IDs).
    let rendered_state = state.render_session_state();
    assert!(rendered_state.contains("@s1=task[120,paged]"));
    assert!(rendered_state.len() < 400);

    // 0-ms [Show more] tap advances cursor and refreshes @e1..@e6 with ZERO LLM calls!
    let calls_before = model.call_count();
    let page2 = engine.handle_chip_tap(&show_more, &door, &mut state, "UTC", &mut |_| {});
    assert_eq!(
        model.call_count(),
        calls_before,
        "Show more must not invoke LLM"
    );
    let TurnOutcome::Answered {
        cards: p2_cards, ..
    } = page2
    else {
        panic!("expected page 2");
    };
    assert_eq!(p2_cards[0].title, "Task #6");
    assert_eq!(state.salience_ring[0].title, "Task #6");

    // Turn 2: query with within=@s1, exclude=@e2
    engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Filter that excluding the second one",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .expect("turn 2");
    let q2 = door.last_query.lock().unwrap().clone().expect("q2");
    assert_eq!(q2.within, Some(Handle::Set("@s1".to_owned())));
    assert_eq!(q2.exclude, vec![Handle::Entity("@e2".to_owned())]);

    // Turn 3: aggregate(set=@s1, op=sum, field=amount)
    engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Sum the amounts",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .expect("turn 3");
    let q3 = door.last_query.lock().unwrap().clone().expect("q3");
    assert_eq!(q3.kind, "aggregate");
    assert_eq!(q3.aggregate.as_deref(), Some("sum"));
}

#[test]
fn pending_revision_retraction_confirm_last_committed_undo_and_deleted_guard() {
    let catalog = CatalogManifest::compiled();
    let engine = TurnEngine::new(catalog);
    let model = ScriptedModel::new(vec![
        r#"act [task.add(title="Buy milk")]"#,
        r#"act [task.edit(id=@p0, title="Buy oat milk")]"#,
        "act [proposal.retract(id=@p0)]",
        r#"act [task.add(title="Buy milk")]"#,
        "act [task.complete(id=@e1)]",
    ]);
    let door = StubDoor::new();
    let mut state = SessionState::default();

    // 1. Propose write -> parks @p0
    let out1 = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Add a task to buy milk",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .expect("t1");
    assert!(matches!(
        out1,
        TurnOutcome::Answered {
            pending: Some(_),
            ..
        }
    ));
    assert!(state.pending_proposal.is_some());

    // 2. Revise @p0 in place
    engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Actually make it oat milk",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .expect("t2");
    assert_eq!(
        state.pending_proposal.as_ref().unwrap().calls[0]
            .slots
            .get("title"),
        Some(&SlotValue::Text("Buy oat milk".to_owned()))
    );

    // 3. Retract @p0
    engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Never mind, cancel that",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .expect("t3");
    assert!(state.pending_proposal.is_none());

    // 4. Propose again and confirm -> promotes [LAST_COMMITTED] + @u0
    engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Add buy milk",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .expect("t4");
    let commit = engine
        .confirm_pending(&door, &mut state, "UTC")
        .expect("confirm");
    assert!(matches!(commit, CommitOutcome::Applied { .. }));
    assert!(state.salience_ring[0].last_committed);
    assert!(state.last_undo_summary.is_some());

    // 5. Mark entity deleted -> start-of-turn revalidation refuses write with entity_deleted
    door.deleted_ids
        .lock()
        .unwrap()
        .push("task_new_1".to_owned());
    let out5 = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Complete it",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .expect("t5");
    assert!(matches!(
        out5,
        TurnOutcome::Refused { ref reason, .. } if reason == "entity_deleted"
    ));
}

#[test]
fn chat_context_reply1_prev_money_handle_lists_dfocus_and_turn_100_o1_invariance() {
    let catalog = CatalogManifest::compiled();
    let engine = TurnEngine::new(catalog.clone());
    let model = ScriptedModel::new(vec![
        "chat(context=@s1)",
        "Your total was $42.50 across those tasks.",
    ]);
    let door = StubDoor::new();
    let mut state = SessionState {
        date_focus: Some("2026-12-01".to_owned()),
        ..SessionState::default()
    };
    state.register_working_set(WorkingSet {
        handle: "@s1".to_owned(),
        kind: "transaction".to_owned(),
        predicate: "month='2026-12'".to_owned(),
        sort: "day DESC".to_owned(),
        total_count: 10,
        cursor: None,
        entity_ids: Vec::new(),
    });

    let mut streamed = Vec::new();
    let out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Summarize these expenses",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |ev| {
                if let TurnEvent::Token(t) = ev {
                    streamed.push(t);
                }
            },
        )
        .expect("chat turn");
    assert!(matches!(out, TurnOutcome::Answered { .. }));
    assert_eq!(streamed.len(), 1);
    assert_eq!(
        *model.seen_lora_modes.lock().unwrap(),
        vec![LoraMode::On, LoraMode::Off]
    );
    assert_eq!(
        state.last_reply.as_deref(),
        Some("Your total was $42.50 across those tasks.")
    );
    assert_eq!(state.prev_money, vec!["42.50 USD".to_owned()]);

    // @d_focus + relative shifts ("that day", "next day", "2 hours later") + @m_prev1
    let focus = ScreenFocus {
        event_start_iso: Some("2026-12-01T14:00".to_owned()),
        ..ScreenFocus::default()
    };
    let grounded = PreGrounder::new().ground_with_catalog(
        "Schedule follow-up that day, then another next day and 2 hours later",
        &[],
        &state,
        &catalog,
        &[],
        Some(&focus),
        "UTC",
        Some("2026-12-01T09:00"),
    );
    let date_vals: Vec<&str> = grounded
        .values
        .iter()
        .map(|v| v.normalized.as_str())
        .collect();
    assert!(date_vals.contains(&"2026-12-01"));
    assert!(date_vals.contains(&"2026-12-02"));
    assert!(date_vals.contains(&"2026-12-01T16:00"));
    assert!(grounded.values.iter().any(|v| v.handle == "@m_prev1"));

    // Handle list [@e1, @e2] parsing
    let parsed = parse_ir("act [touch.log(kind=in_person, people=[@e1, @e2])]").expect("list");
    let IntentIr::Act(calls) = parsed.ir else {
        panic!("expected act");
    };
    assert_eq!(
        calls[0].slots.get("people"),
        Some(&SlotValue::HandleList(vec![
            Handle::Entity("@e1".to_owned()),
            Handle::Entity("@e2".to_owned()),
        ]))
    );

    // Cold resume checkpoint <= 1 KB and Locker-free
    let cp = state.to_checkpoint();
    let bytes = cp.to_json_bytes().expect("checkpoint bytes");
    assert!(bytes.len() <= MAX_CHECKPOINT_BYTES);
    let restored = SessionState::from_checkpoint(
        TurnContextCheckpoint::from_json_bytes(&bytes).expect("restore"),
    );
    assert_eq!(restored.date_focus.as_deref(), Some("2026-12-01"));
    assert_eq!(restored.working_sets.len(), 1);

    // Turn-100 O(1) prompt size invariance
    let mut long_state = SessionState::default();
    let mut turn_3_len = 0usize;
    for i in 1..=100u32 {
        long_state.record_turn(
            &format!("Turn {i} user message with some normal text"),
            &format!("Turn {i} assistant reply with $10.00"),
        );
        if i == 3 {
            turn_3_len = long_state.render_session_state().len();
        }
    }
    let turn_100_len = long_state.render_session_state().len();
    assert!(
        turn_100_len <= turn_3_len + 32,
        "Turn-100 prompt state must stay O(1): turn_3={turn_3_len}, turn_100={turn_100_len}"
    );
}
