use std::collections::BTreeMap;
use std::sync::Mutex;

use centraid_assist::ground::{PreGrounder, ScreenFocus};
use centraid_assist::ir::{ActCall, Handle, IntentIr, QueryCall, SlotValue, parse_ir};
use centraid_assist::manifest::CatalogManifest;
use centraid_assist::model::{
    CancelFlag, GenerateOutput, GenerateRequest, KvCartridgeKey, LoraMode, Model, ModelError,
    VisionInput,
};
use centraid_assist::result::{Card, ChipKind};
use centraid_assist::state::{
    EntityHandle, MAX_CHECKPOINT_BYTES, Proposal, SessionState, TurnContextCheckpoint, WorkingSet,
};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, TurnEngine, TurnEvent, TurnOutcome, VaultDoor,
};

struct ScriptedModel {
    replies: Mutex<Vec<GenerateOutput>>,
    seen_lora_modes: Mutex<Vec<LoraMode>>,
    calls: Mutex<usize>,
    requests: Mutex<Vec<GenerateRequest>>,
    alternate: Mutex<Option<GenerateOutput>>,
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
            requests: Mutex::new(Vec::new()),
            alternate: Mutex::new(None),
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
        self.requests.lock().unwrap().push(request.clone());
        self.seen_lora_modes.lock().unwrap().push(request.lora_mode);
        let mut q = self.replies.lock().unwrap();
        let out = if q.is_empty() {
            GenerateOutput {
                text: "chat()".to_owned(),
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

    fn alternate(&self, _request: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        Ok(self.alternate.lock().unwrap().take())
    }

    fn cartridge_key(&self, prefix: &str, mode: LoraMode) -> Option<KvCartridgeKey> {
        Some(KvCartridgeKey {
            base_sha256: "fixture-base".into(),
            adapter_sha256: (mode == LoraMode::On).then(|| "fixture-adapter".into()),
            protocol_hash: "fixture-protocol".into(),
            prefix_hash: blake3::hash(prefix.as_bytes()).to_hex().to_string(),
        })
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
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        _tz: &str,
    ) -> Result<SavepointPreview, centraid_assist::check::CheckError> {
        *self.last_preview_calls.lock().unwrap() = calls.to_vec();
        let summary_lines = vec![format!("Preview {}", calls[0].op)];
        Ok(SavepointPreview {
            proposal: Proposal {
                id: "p0".to_owned(),
                op: calls[0].op.clone(),
                calls: calls.to_vec(),
                ready: true,
                destructive: false,
                fields: Vec::new(),
                missing_slots: Vec::new(),
                editor_route: None,
                summary_lines: summary_lines.clone(),
                pre_images: BTreeMap::new(),
            },
            summary_lines,
        })
    }

    fn commit_pending(&self, proposal: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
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
            summary: None,
            next_page_count: None,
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

    fn grounded_cards(
        &self,
        handle: &Handle,
        state: &SessionState,
        _tz: &str,
    ) -> Result<Vec<Card>, String> {
        let Handle::Set(h) = handle else {
            return Err("unknown fixture context".to_owned());
        };
        let set = state.working_set(h).ok_or("missing fixture set")?;
        let mut card = Card::new("money", set.kind.clone(), "expense-1", "Pharmacy");
        card.subtitle = "$42.50".to_owned();
        Ok(vec![card])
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
fn working_set_pagination_zero_ms_chip_within_exclude_and_calc() {
    let catalog = CatalogManifest::compiled();
    let engine = TurnEngine::new(catalog.clone());
    let model = ScriptedModel::new(vec![
        "find(task, status=open)",
        "find(task, status=open, within=@s1, exclude=@e2)",
        "calc(@s1, sum, amount)",
    ]);
    let door = StubDoor::new();
    let mut state = SessionState::default();
    let mut events = Vec::new();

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
    let TurnOutcome::Answered {
        text, cards, chips, ..
    } = out1
    else {
        panic!("expected answered");
    };
    assert_eq!(cards.len(), 6);
    assert!(
        text.contains("Task #0"),
        "expected data-rich summary: {text}"
    );
    assert_eq!(state.working_sets[0].total_count, 120);
    assert_eq!(state.salience_ring[0].title, "Task #0");
    let show_more = chips
        .iter()
        .find(|c| c.kind == ChipKind::ShowMore)
        .expect("Show more chip")
        .clone();
    assert_eq!(show_more.label, "Show 6 more results");

    let rendered_state = state.render_session_state();
    assert!(rendered_state.contains("@s1=task[120,paged]"));
    assert!(rendered_state.len() < 400);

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

    let out3 = engine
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
    let TurnOutcome::Answered {
        text: calc_text, ..
    } = out3
    else {
        panic!("expected calc answer");
    };
    assert!(calc_text.contains("sum") && calc_text.contains("amount"));
    let q3 = door.last_query.lock().unwrap().clone().expect("q3");
    assert_eq!(q3.kind, "aggregate");
    assert_eq!(q3.aggregate.as_deref(), Some("sum"));
}

#[test]
fn proposal_pill_edit_cancel_confirm_undo_and_deleted_guard() {
    let catalog = CatalogManifest::compiled();
    let engine = TurnEngine::new(catalog);
    let model = ScriptedModel::new(vec![
        r#"do(task.add(title="Buy milk"))"#,
        "cancel()",
        r#"do(task.add(title="Buy milk"))"#,
        "do(task.complete(id=@e1))",
    ]);
    let door = StubDoor::new();
    let mut state = SessionState::default();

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
    let TurnOutcome::Answered {
        pending: Some(prop),
        ..
    } = out1
    else {
        panic!("expected ready proposal");
    };
    assert!(prop.ready);
    assert_eq!(prop.op, "task.add");
    assert!(prop.editor_route.is_some());
    assert!(
        prop.fields
            .iter()
            .any(|f| f.name == "title" && f.label == "Title")
    );

    let calls_before = model.call_count();
    let edited = engine.apply_proposal_field(
        "title",
        "Buy oat milk",
        &door,
        &mut state,
        "UTC",
        &mut |_| {},
    );
    assert_eq!(model.call_count(), calls_before, "pill edit must be 0 ms");
    assert!(matches!(
        edited,
        TurnOutcome::Answered {
            pending: Some(ref p),
            ..
        } if p.ready
    ));
    assert_eq!(
        state.pending_proposal.as_ref().unwrap().calls[0]
            .slots
            .get("title"),
        Some(&SlotValue::Text("Buy oat milk".to_owned()))
    );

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
        .expect("t2");
    assert!(state.pending_proposal.is_none());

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
        .expect("t3");
    let commit = engine
        .confirm_pending(&door, &mut state, "UTC")
        .expect("confirm");
    assert!(matches!(commit, CommitOutcome::Applied { .. }));
    assert!(state.salience_ring[0].last_committed);
    assert!(state.last_undo_summary.is_some());

    door.deleted_ids
        .lock()
        .unwrap()
        .push("task_new_1".to_owned());
    let out4 = engine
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
        .expect("t4");
    assert!(matches!(
        out4,
        TurnOutcome::Refused { ref reason, .. } if reason == "entity_deleted"
    ));
}

#[test]
fn chat_context_prior_money_handle_lists_d0_and_turn_100_o1_invariance() {
    let catalog = CatalogManifest::compiled();
    let engine = TurnEngine::new(catalog.clone());
    let model = ScriptedModel::new(vec![
        "chat(@s1)",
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
            &["Fixture total $42.50".into()],
            Some(VisionInput {
                bytes: vec![1, 2, 3],
                mime: "image/png".into(),
            }),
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
    let requests = model.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let router = &requests[0];
    let stock = &requests[1];
    assert_eq!(router.max_tokens, 144);
    for req in [router, stock] {
        assert!(
            req.dynamic_prompt
                .starts_with("<|im_start|>user\n<__media__>\n")
        );
        assert_eq!(req.dynamic_prompt.matches("<__media__>").count(), 1);
        assert_eq!(req.vision.as_ref().unwrap().bytes, [1, 2, 3]);
        assert!(req.kv_cartridge.is_some());
    }
    assert_ne!(router.kv_cartridge, stock.kv_cartridge);
    assert!(stock.dynamic_prompt.contains("Pharmacy"));
    assert!(stock.dynamic_prompt.contains("$42.50"));
    assert!(stock.dynamic_prompt.contains("Fixture total"));
    assert_eq!(state.recent_turns.len(), 1);
    drop(requests);
    assert_eq!(
        *model.seen_lora_modes.lock().unwrap(),
        vec![LoraMode::On, LoraMode::Off]
    );
    assert_eq!(
        state.last_reply.as_deref(),
        Some("Your total was $42.50 across those tasks.")
    );
    assert_eq!(state.prev_money, vec!["42.50 USD".to_owned()]);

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
    assert!(
        grounded
            .values
            .iter()
            .any(|v| v.handle.starts_with("@m") && v.from_prior_reply)
    );
    assert!(state.render_session_state().contains("@d0=2026-12-01"));

    let parsed = parse_ir("do(touch.log(kind=in_person, people=[@e1, @e2]))").expect("list");
    let IntentIr::Do(calls) = parsed.ir else {
        panic!("expected do");
    };
    assert_eq!(
        calls[0].slots.get("people"),
        Some(&SlotValue::HandleList(vec![
            Handle::Entity("@e1".to_owned()),
            Handle::Entity("@e2".to_owned()),
        ]))
    );

    let cp = state.to_checkpoint();
    let bytes = cp.to_json_bytes().expect("checkpoint bytes");
    assert!(bytes.len() <= MAX_CHECKPOINT_BYTES);
    let restored = SessionState::from_checkpoint(
        TurnContextCheckpoint::from_json_bytes(&bytes).expect("restore"),
    );
    assert_eq!(restored.date_focus.as_deref(), Some("2026-12-01"));
    assert_eq!(restored.working_sets.len(), 1);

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

#[test]
fn undo_uses_trusted_typed_values_and_composable_bulk_write_expands_find() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    let model = ScriptedModel::new(vec![
        "do(task.edit(id=find(task, status=open, due_before=@d1), due=@d2))",
        "undo()",
    ]);
    let mut state = SessionState::default();
    let out1 = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Move my overdue tasks to Monday",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(
        out1,
        TurnOutcome::Answered {
            pending: Some(ref p),
            ..
        } if p.ready && p.op == "task.edit"
    ));
    let previewed = door.last_preview_calls.lock().unwrap().clone();
    assert!(matches!(
        previewed[0].slots.get("id"),
        Some(SlotValue::HandleList(list)) if list.len() == 6
    ));

    let inverse = vec![ActCall {
        op: "history.restore_many".into(),
        slots: BTreeMap::from([(
            "records".into(),
            SlotValue::Json(serde_json::json!([{"title":null,"revision":2,"ratio":1.5}])),
        )]),
    }];
    state.last_undo_calls = inverse.clone();
    engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Undo my last confirmed change",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(*door.last_preview_calls.lock().unwrap(), inverse);
    assert!(
        model.requests.lock().unwrap()[1]
            .gbnf_grammar
            .as_ref()
            .unwrap()
            .contains("undo()")
    );
}

#[test]
fn a_shared_name_searches_in_a_lookup_and_asks_in_a_change() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    let model = ScriptedModel::new(vec![
        "find(task, id=@?1)",
        "find(task, id=[@?1])",
        "do(task.complete(id=find(task, id=@?1)))",
    ]);
    let mut state = SessionState::default();
    let mut ask = |text: &str| {
        state.salience_ring.clear();
        for (id, kind) in [("n", "note"), ("t", "task"), ("c", "category")] {
            state.push_salient(EntityHandle {
                handle: String::new(),
                kind: kind.into(),
                entity_id: id.into(),
                title: "Groceries".into(),
                exact: false,
                last_committed: false,
                deleted: false,
            });
        }
        let outcome = engine
            .run_turn(
                &model,
                &door,
                &mut state,
                text,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        (outcome, door.last_query.lock().unwrap().take())
    };

    let (_, read) = ask("Groceries related tasks only");
    assert_eq!(
        read.unwrap().filters,
        BTreeMap::from([("query".into(), SlotValue::Text("groceries".into()))])
    );
    let (_, read) = ask("Groceries tasks");
    assert_eq!(
        read.unwrap().filters["id"],
        SlotValue::HandleList(vec![Handle::Entity("t".into())])
    );
    let (change, read) = ask("Complete groceries");
    assert!(read.is_none(), "a change asks before it looks anything up");
    assert!(matches!(
        change,
        TurnOutcome::Answered { ref text, pending: Some(ref p), .. }
            if !p.ready && text == "Which groceries did you mean?"
    ));
}

#[test]
fn due_today_reads_overdue_too_but_a_change_never_reaches_it() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    let model = ScriptedModel::new(vec![
        "find(task, status=open, due=@d1)",
        "find(task, status=open, due=@d1)",
        "do(task.complete(id=find(task, status=open, due=@d1)))",
    ]);
    let mut state = SessionState::default();
    let mut filters = |text: &str| {
        engine
            .run_turn(
                &model,
                &door,
                &mut state,
                text,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        let query = door.last_query.lock().unwrap().take().expect("a lookup");
        query.filters.into_keys().collect::<Vec<_>>()
    };
    assert_eq!(filters("What is due today?"), ["due_before", "status"]);
    assert_eq!(filters("What is due tomorrow?"), ["due", "status"]);
    assert_eq!(filters("Complete what is due today"), ["due", "status"]);
}

#[test]
fn emitted_choices_address_the_original_entity_in_each_list_and_step() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    let model = ScriptedModel::new(vec![
        "do(task.complete(id=@?1), task.complete(id=[@?1, @e1]))",
    ]);
    let mut state = SessionState::default();
    for (id, title) in [("b", "Alex K"), ("a", "Alex J")] {
        state.push_salient(EntityHandle {
            handle: String::new(),
            kind: "task".into(),
            entity_id: id.into(),
            title: title.into(),
            exact: false,
            last_committed: false,
            deleted: false,
        });
    }
    let outcome = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Complete Alex",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered {
        chips,
        pending: Some(prop),
        ..
    } = outcome
    else {
        panic!("incomplete proposal expected")
    };
    assert!(!prop.ready);
    assert!(engine.confirm_pending(&door, &mut state, "UTC").is_err());

    let first = chips
        .iter()
        .find(|c| c.label == "Alex J" && c.payload.starts_with("0:id="))
        .unwrap();
    let second = chips
        .iter()
        .find(|c| c.label == "Alex K" && c.payload.starts_with("1:id[0]="))
        .unwrap();
    state.salience_ring.reverse();
    let mut forged = first.clone();
    forged.payload = "0:id=entity:unoffered".into();
    assert!(matches!(
        engine.handle_chip_tap(&forged, &door, &mut state, "UTC", &mut |_| {}),
        TurnOutcome::Refused { .. }
    ));
    let next = engine.handle_chip_tap(first, &door, &mut state, "UTC", &mut |_| {});
    let TurnOutcome::Answered {
        chips: remaining,
        pending: Some(still_incomplete),
        ..
    } = next
    else {
        panic!("remaining proposal expected")
    };
    assert!(!still_incomplete.ready);
    assert!(remaining.contains(second));
    assert!(matches!(
        engine.handle_chip_tap(second, &door, &mut state, "UTC", &mut |_| {}),
        TurnOutcome::Answered {
            pending: Some(ref ready_prop),
            ..
        } if ready_prop.ready
    ));
    let calls = door.last_preview_calls.lock().unwrap();
    assert_eq!(
        calls[0].slots["id"],
        SlotValue::Handle(Handle::Entity("a".into()))
    );
    assert_eq!(
        calls[1].slots["id"],
        SlotValue::HandleList(vec![Handle::Entity("b".into()), Handle::Entity("a".into())])
    );
    assert_eq!(model.call_count(), 1);
    assert_eq!(state.turn_count, 1);
    assert_eq!(state.recent_turns.len(), 1);
    assert_eq!(state.last_reply.as_deref(), Some("Preview task.complete"));
}

#[test]
fn low_confidence_routing_uses_the_distinct_grounded_alternative() {
    let engine = TurnEngine::compiled();
    let model = ScriptedModel::new(vec!["chat()"]);
    model.replies.lock().unwrap()[0].decision_prob = Some(0.5);
    *model.alternate.lock().unwrap() = Some(GenerateOutput {
        text: "find(task, due=@d1)".into(),
        decision_prob: Some(0.4),
        tokens_generated: 8,
    });
    let mut state = SessionState::default();
    let door = StubDoor::new();
    assert!(matches!(
        engine
            .run_turn(
                &model,
                &door,
                &mut state,
                "What tasks are due tomorrow?",
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {}
            )
            .unwrap(),
        TurnOutcome::Answered { .. }
    ));
    assert_eq!(
        door.last_query.lock().unwrap().as_ref().unwrap().kind,
        "task"
    );
    assert_eq!(model.call_count(), 1);
    let pre = state.clone();
    let cancel = CancelFlag::new();
    cancel.cancel();
    assert!(matches!(
        engine.run_turn(
            &model,
            &door,
            &mut state,
            "new",
            &[],
            None,
            "UTC",
            cancel,
            &mut |_| {}
        ),
        Err(ModelError::Cancelled)
    ));
    assert_eq!(state, pre);
}

#[test]
fn run_chat_splits_open_vs_grounded_prompts_and_uses_native_chatml_history() {
    let engine = TurnEngine::compiled();
    let model = ScriptedModel::new(vec![
        "chat()",
        "A focus block can help.",
        "chat(find(note))",
        "Here is what I found.",
    ]);
    let door = StubDoor::new();
    let mut state = SessionState::default();
    state.record_turn(
        "Remember to buy Ada a birthday card today",
        "Saved to reminders.",
    );

    let open = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Give me one simple tip",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(open, TurnOutcome::Answered { .. }));

    let grounded = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "Summarize my notes",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(grounded, TurnOutcome::Answered { .. }));

    let reqs = model.requests.lock().unwrap();
    assert_eq!(reqs.len(), 4);

    let open_chat_req = &reqs[1];
    assert_eq!(open_chat_req.lora_mode, LoraMode::Off);
    assert!(
        open_chat_req
            .static_prefix
            .contains("no live internet access for current weather")
    );
    assert!(
        !open_chat_req
            .static_prefix
            .contains("using only the supplied vault records")
    );
    assert!(!open_chat_req.dynamic_prompt.contains("SESSION_STATE:"));
    assert!(open_chat_req.dynamic_prompt.starts_with(
        "<|im_start|>user\nRemember to buy Ada a birthday card today<|im_end|>\n<|im_start|>assistant\nSaved to reminders.<|im_end|>\n<|im_start|>user\nGive me one simple tip"
    ));

    let grounded_chat_req = &reqs[3];
    assert_eq!(grounded_chat_req.lora_mode, LoraMode::Off);
    assert!(
        grounded_chat_req
            .static_prefix
            .contains("using only the supplied vault records or image")
    );
    assert!(!grounded_chat_req.dynamic_prompt.contains("SESSION_STATE:"));
}
