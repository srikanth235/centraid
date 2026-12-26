use std::collections::BTreeMap;
use std::sync::Mutex;

use centraid_assist::exec::{ActCall, Handle, ReadPlan, SlotValue};
use centraid_assist::ground::CeixHit;
use centraid_assist::lex::LexedTurn;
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
use centraid_domain::chat_dialect::{SELECT_KW, select_cols, select_where};

struct ScriptedModel {
    replies: Mutex<Vec<GenerateOutput>>,
    seen_lora_modes: Mutex<Vec<LoraMode>>,
    calls: Mutex<usize>,
    requests: Mutex<Vec<GenerateRequest>>,
    alternate: Mutex<Option<GenerateOutput>>,
}

impl ScriptedModel {
    fn new(replies: Vec<String>) -> Self {
        Self {
            replies: Mutex::new(
                replies
                    .into_iter()
                    .map(|text| GenerateOutput {
                        text,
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
                text: "CHAT()".to_owned(),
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
    now_iso: String,
    scalar_times: Mutex<BTreeMap<String, String>>,
    deleted_ids: Mutex<Vec<String>>,
    hits: Mutex<Vec<CeixHit>>,
    committed_ops: Mutex<Vec<Vec<ActCall>>>,
    executed_queries: Mutex<Vec<ReadPlan>>,
    preview_summaries: Mutex<Vec<String>>,
}

impl StubDoor {
    fn new() -> Self {
        Self {
            now_iso: "2026-12-17T10:00:00Z".to_owned(),
            scalar_times: Mutex::new(BTreeMap::new()),
            deleted_ids: Mutex::new(Vec::new()),
            hits: Mutex::new(Vec::new()),
            committed_ops: Mutex::new(Vec::new()),
            executed_queries: Mutex::new(Vec::new()),
            preview_summaries: Mutex::new(Vec::new()),
        }
    }
}

impl VaultDoor for StubDoor {
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        _tz: &str,
    ) -> Result<SavepointPreview, centraid_assist::check::CheckError> {
        let mut summary_lines = self.preview_summaries.lock().unwrap().clone();
        if summary_lines.is_empty() {
            summary_lines = calls
                .iter()
                .map(|c| {
                    let extras: Vec<String> =
                        c.slots.iter().map(|(k, v)| format!("{k}={v:?}")).collect();
                    format!("Will apply {} ({})", c.op, extras.join(", "))
                })
                .collect();
        }
        Ok(SavepointPreview {
            proposal: Proposal {
                id: "savepoint-1".to_owned(),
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
        self.committed_ops
            .lock()
            .unwrap()
            .push(proposal.calls.clone());
        let entity = EntityHandle {
            handle: "@e99".to_owned(),
            kind: "task".to_owned(),
            entity_id: "task-committed-1".to_owned(),
            title: "Committed item".to_owned(),
            exact: true,
            last_committed: true,
            deleted: false,
        };
        Ok(CommitOutcome::Applied {
            line: format!("Applied {}.", proposal.op),
            committed_entities: vec![entity],
        })
    }

    fn execute_query(&self, query: &ReadPlan, _tz: &str) -> Result<QueryResult, String> {
        self.executed_queries.lock().unwrap().push(query.clone());
        if query.kind == "page" {
            let cards = vec![Card::new("reminders", "task", "task-7", "Page two item")];
            return Ok(QueryResult {
                working_set: WorkingSet {
                    handle: String::new(),
                    kind: "task".to_owned(),
                    predicate: "task:open".to_owned(),
                    sort: "due ASC".to_owned(),
                    total_count: 7,
                    cursor: None,
                    entity_ids: Vec::new(),
                },
                cards,
                has_more: false,
                summary: Some("Showing page 2.".to_owned()),
                next_page_count: None,
            });
        }
        let cards = (1..=6)
            .map(|i| {
                Card::new(
                    "reminders",
                    "task",
                    format!("task-{i}"),
                    format!("Task {i}"),
                )
            })
            .collect();
        Ok(QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: query.kind.clone(),
                predicate: "task:open".to_owned(),
                sort: "due ASC".to_owned(),
                total_count: 7,
                cursor: Some("cursor-page-2".to_owned()),
                entity_ids: Vec::new(),
            },
            cards,
            has_more: true,
            summary: None,
            next_page_count: Some(1),
        })
    }

    fn resolve_mention(
        &self,
        surface: &str,
        allowed_kinds: &[&str],
        _state: &SessionState,
    ) -> Vec<CeixHit> {
        let needle = surface.trim().to_ascii_lowercase();
        let hits = self.hits.lock().unwrap();
        let mut out: Vec<CeixHit> = hits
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
            out = hits
                .iter()
                .filter(|h| allowed_kinds.is_empty() || allowed_kinds.contains(&h.kind.as_str()))
                .cloned()
                .collect();
        }
        out
    }

    fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
        let deleted = self.deleted_ids.lock().unwrap();
        for ent in entities {
            if deleted.contains(&ent.entity_id) {
                ent.deleted = true;
            }
        }
    }

    fn vault_now_iso(&self, _tz: &str) -> Option<String> {
        Some(self.now_iso.clone())
    }

    fn read_scalar_time(&self, kind: &str, id: &str) -> Option<String> {
        let map = self.scalar_times.lock().unwrap();
        map.get(&format!("{kind}:{id}")).cloned()
    }
}

#[test]
fn working_set_pagination_zero_ms_chip_and_more() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    let model = ScriptedModel::new(vec![
        select_where("*", "tasks", "status = 'open'"),
        "MORE()".to_owned(),
    ]);
    let mut state = SessionState::default();

    let out1 = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "what reminders are open?",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();

    let show_more_chip = match out1 {
        TurnOutcome::Answered { chips, cards, .. } => {
            assert_eq!(cards.len(), 6);
            chips
                .into_iter()
                .find(|c| c.kind == ChipKind::ShowMore)
                .expect("ShowMore chip offered")
        }
        other => panic!("unexpected: {other:?}"),
    };

    let before_calls = model.call_count();
    let chip_out = engine.handle_chip_tap(&show_more_chip, &door, &mut state, "UTC", &mut |_| {});
    assert_eq!(
        model.call_count(),
        before_calls,
        "chip tap must not invoke model"
    );
    match chip_out {
        TurnOutcome::Answered { cards, text, .. } => {
            assert_eq!(cards.len(), 1);
            assert!(text.contains("Page") || text.contains("page 2"), "{text}");
        }
        other => panic!("unexpected chip outcome: {other:?}"),
    }

    state.active_page = None;
    let out2 = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "show more",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(out2, TurnOutcome::Answered { .. }));
    let reqs = model.requests.lock().unwrap();
    assert!(reqs[1].dynamic_prompt.contains("PREV: "));
    assert!(reqs[1].dynamic_prompt.contains(SELECT_KW));
}

#[test]
fn proposal_pill_edit_cancel_confirm_undo_and_deleted_guard() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    let model = ScriptedModel::new(vec![
        "do(task.add(title='Buy stamps'))".to_owned(),
        "CANCEL()".to_owned(),
        "do(task.add(title='Call dentist'))".to_owned(),
        "UNDO()".to_owned(),
    ]);
    let mut state = SessionState::default();

    let mut events = Vec::new();
    let out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "remind me to buy stamps",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |ev| events.push(ev),
        )
        .unwrap();
    assert!(matches!(
        out,
        TurnOutcome::Answered {
            pending: Some(_),
            ..
        }
    ));
    assert!(events.iter().any(|e| matches!(e, TurnEvent::Pending(_))));

    let before = model.call_count();
    let edited = engine.apply_proposal_field(
        "0:title",
        "Buy postal stamps",
        &door,
        &mut state,
        "UTC",
        &mut |_| {},
    );
    assert_eq!(model.call_count(), before, "0-ms field edit");
    assert!(matches!(
        edited,
        TurnOutcome::Answered {
            pending: Some(_),
            ..
        }
    ));

    let cancelled = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "never mind",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(state.pending_proposal.is_none());
    assert!(matches!(cancelled, TurnOutcome::Answered { .. }));

    let _ = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "remind me to call dentist",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let committed = engine.confirm_pending(&door, &mut state, "UTC").unwrap();
    assert!(matches!(committed, CommitOutcome::Applied { .. }));
    assert!(state.pending_proposal.is_none());
    assert!(state.last_undo_summary.is_some());

    state.last_undo_calls = vec![ActCall {
        op: "entity.trash".to_owned(),
        slots: BTreeMap::from([(
            "id".to_owned(),
            SlotValue::Handle(Handle::Entity("task-committed-1".to_owned())),
        )]),
    }];
    let undo_out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "undo that",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(matches!(
        undo_out,
        TurnOutcome::Answered {
            pending: Some(_),
            ..
        }
    ));

    door.deleted_ids
        .lock()
        .unwrap()
        .push("task-committed-1".to_owned());
    let _ = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "hi",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        state
            .salience_ring
            .iter()
            .find(|e| e.entity_id == "task-committed-1")
            .is_some_and(|e| e.deleted)
    );
}

#[test]
fn turn_100_checkpoint_bound_and_prior_money_lexing() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    let replies: Vec<String> = (0..100)
        .map(|i| {
            if i % 3 == 0 {
                select_cols("count(*)", "tasks")
            } else {
                "CHAT()".to_owned()
            }
        })
        .collect();
    let model = ScriptedModel::new(replies);
    let mut state = SessionState::default();

    for i in 0..100 {
        let out = engine
            .run_turn(
                &model,
                &door,
                &mut state,
                &format!("turn {i} check"),
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert!(matches!(out, TurnOutcome::Answered { .. }));
        let cp: TurnContextCheckpoint = state.to_checkpoint();
        let bytes = cp.to_json_bytes().unwrap();
        assert!(
            bytes.len() <= MAX_CHECKPOINT_BYTES,
            "turn {i} checkpoint {} > {MAX_CHECKPOINT_BYTES}",
            bytes.len()
        );
        let restored =
            SessionState::from_checkpoint(TurnContextCheckpoint::from_json_bytes(&bytes).unwrap());
        assert_eq!(restored.prev_stmt, state.prev_stmt);
    }

    let lexed = LexedTurn::extract("add 15% tax to that", &["$250".to_owned()], None);
    assert!(lexed.contains_number("15"));
    assert!(lexed.money.iter().any(|m| m.contains("250")));

    let _ = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "describe this image",
            &[],
            Some(VisionInput {
                bytes: vec![0x89, 0x50, 0x4E, 0x47],
                mime: "image/png".to_owned(),
            }),
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let modes = model.seen_lora_modes.lock().unwrap();
    assert!(modes.contains(&LoraMode::On));
    assert!(modes.contains(&LoraMode::Off));
}

#[test]
fn ambiguous_ref_offers_kind_labels_and_resolves_to_savepoint() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    *door.hits.lock().unwrap() = vec![
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t-dry".to_owned(),
            title: "Pick up dry cleaning".to_owned(),
            exact: false,
            line: None,
        },
        CeixHit {
            kind: "event".to_owned(),
            entity_id: "e-dry".to_owned(),
            title: "Pick up dry cleaning".to_owned(),
            exact: false,
            line: None,
        },
    ];
    let model = ScriptedModel::new(vec![
        "do(entity.trash(id=ref('pick up dry cleaning')))".to_owned(),
    ]);
    let mut state = SessionState::default();

    let out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "remove pick up dry cleaning",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let chips = match out {
        TurnOutcome::Answered {
            chips,
            pending: Some(p),
            ..
        } => {
            assert!(!p.ready);
            assert!(chips.iter().any(|c| c.label.contains("(Reminder)")));
            assert!(chips.iter().any(|c| c.label.contains("(Event)")));
            chips
        }
        other => panic!("expected ambiguity choice, got {other:?}"),
    };

    let picked = chips
        .iter()
        .find(|c| c.label.contains("(Reminder)"))
        .unwrap();
    let resolved = engine.handle_chip_tap(picked, &door, &mut state, "UTC", &mut |_| {});
    match resolved {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert!(p.ready);
            assert_eq!(p.calls[0].op, "entity.trash");
            assert_eq!(
                p.calls[0].slots.get("id"),
                Some(&SlotValue::Handle(Handle::Entity("t-dry".to_owned())))
            );
        }
        other => panic!("expected ready savepoint, got {other:?}"),
    }
}

#[test]
fn relative_shift_and_duplicate_note_and_remove_safety() {
    let engine = TurnEngine::compiled();
    let door = StubDoor::new();
    *door.hits.lock().unwrap() = vec![
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "t-dentist".to_owned(),
            title: "Call the dentist".to_owned(),
            exact: true,
            line: None,
        },
        CeixHit {
            kind: "note".to_owned(),
            entity_id: "n-lisbon".to_owned(),
            title: "Lisbon trip".to_owned(),
            exact: true,
            line: None,
        },
        CeixHit {
            kind: "note".to_owned(),
            entity_id: "n-groc".to_owned(),
            title: "Groceries".to_owned(),
            exact: true,
            line: None,
        },
    ];
    door.scalar_times
        .lock()
        .unwrap()
        .insert("task:t-dentist".to_owned(), "2026-12-17T14:00".to_owned());

    let model = ScriptedModel::new(vec![
        "do(task.edit(id=ref('Call the dentist'), shift=interval '2 hours'))".to_owned(),
        "do(note.create(title='Lisbon trip', body='Tomas has the flat key'))".to_owned(),
        "do(note.append(id=ref('Groceries'), items=['milk']), note.remove_item(id=ref('Groceries'), items=['eggs']))".to_owned(),
        "do(task.complete(id=ref('Call the dentist')), task.complete(id=ref('Call the dentist')))".to_owned(),
    ]);
    let mut state = SessionState::default();

    // 1. Relative interval shift computes 16:00
    let shift_out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "push the dentist call back by two hours",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match shift_out {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert!(p.ready);
            assert_eq!(
                p.calls[0].slots.get("due"),
                Some(&SlotValue::Text("2026-12-17T16:00".to_owned()))
            );
        }
        other => panic!("expected shifted proposal, got {other:?}"),
    }

    // 2. Duplicate note title asks Add to existing vs Create new
    let dup_out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "jot down in my lisbon trip note that tomas has the flat key",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let add_chip = match dup_out {
        TurnOutcome::Answered { chips, text, .. } => {
            assert!(text.contains("Lisbon trip"));
            chips
                .into_iter()
                .find(|c| c.label.contains("existing"))
                .expect("Add to existing chip")
        }
        other => panic!("expected duplicate note clarification, got {other:?}"),
    };
    let append_preview = engine.handle_chip_tap(&add_chip, &door, &mut state, "UTC", &mut |_| {});
    match append_preview {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(p.calls[0].op, "note.edit");
            assert_eq!(
                p.calls[0].slots.get("append"),
                Some(&SlotValue::Text("Tomas has the flat key".to_owned()))
            );
        }
        other => panic!("expected note.edit preview, got {other:?}"),
    }

    // 3. Add utterance with bogus note.remove_item blocked
    let rem_out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "add milk and eggs to the groceries note",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match rem_out {
        TurnOutcome::Answered { pending, .. } => {
            assert!(pending.is_none());
            assert_eq!(
                state
                    .last_trace
                    .as_ref()
                    .and_then(|t| t.guard_status.as_deref()),
                Some("unexpected_remove")
            );
        }
        other => panic!("expected unexpected_remove refusal text, got {other:?}"),
    }

    // 4. Duplicate steps deduped
    let dedup_out = engine
        .run_turn(
            &model,
            &door,
            &mut state,
            "tick off call the dentist",
            &[],
            None,
            "UTC",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    match dedup_out {
        TurnOutcome::Answered {
            pending: Some(p), ..
        } => {
            assert_eq!(p.calls.len(), 1);
        }
        other => panic!("expected deduped proposal, got {other:?}"),
    }
}
