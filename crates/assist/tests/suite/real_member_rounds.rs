use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::check::CheckError;
use centraid_assist::ground::{PreGrounder, ValueKind};
use centraid_assist::ir::{ActCall, Handle, QueryCall};
use centraid_assist::model::{
    CancelFlag, GenerateOutput, GenerateRequest, LoraMode, Model, ModelError,
};
use centraid_assist::result::Card;
use centraid_assist::state::{EntityHandle, SessionState, WorkingSet};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, TurnEngine, TurnOutcome, VaultDoor,
};

struct ScriptedPairModel {
    ir: String,
    prob: Option<f32>,
    alt_ir: Option<String>,
    chat_reply: String,
    chat_calls: std::sync::atomic::AtomicUsize,
}

impl ScriptedPairModel {
    fn ir(ir: &str) -> Self {
        Self {
            ir: ir.to_owned(),
            prob: Some(1.0),
            alt_ir: None,
            chat_reply: "ok".to_owned(),
            chat_calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn beam(ir: &str, prob: f32, alt_ir: &str) -> Self {
        Self {
            ir: ir.to_owned(),
            prob: Some(prob),
            alt_ir: Some(alt_ir.to_owned()),
            chat_reply: "ok".to_owned(),
            chat_calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn with_chat_reply(mut self, reply: &str) -> Self {
        self.chat_reply = reply.to_owned();
        self
    }
}

impl Model for ScriptedPairModel {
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
            self.ir.clone()
        } else {
            self.chat_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.chat_reply.clone()
        };
        on_token(&text);
        Ok(GenerateOutput {
            text,
            tokens_generated: 4,
            decision_prob: self.prob,
        })
    }

    fn alternate(&self, _req: &GenerateRequest) -> Result<Option<GenerateOutput>, ModelError> {
        Ok(self.alt_ir.as_ref().map(|ir| GenerateOutput {
            text: ir.clone(),
            tokens_generated: 4,
            decision_prob: Some(0.25),
        }))
    }
}

struct Round4Door {
    notes: BTreeMap<String, String>,
    cards: BTreeMap<String, Vec<Card>>,
    ceix_hits: Vec<centraid_assist::ground::CeixHit>,
    on_plate_events: Vec<Card>,
    refuse_non_count_calc: bool,
    preview_err: Option<CheckError>,
}

impl Round4Door {
    fn new() -> Self {
        Self {
            notes: BTreeMap::new(),
            cards: BTreeMap::new(),
            ceix_hits: Vec::new(),
            on_plate_events: Vec::new(),
            refuse_non_count_calc: false,
            preview_err: None,
        }
    }
}

impl VaultDoor for Round4Door {
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        _tz: &str,
    ) -> Result<SavepointPreview, CheckError> {
        if let Some(err) = &self.preview_err {
            return Err(err.clone());
        }
        let op = calls.first().map_or_else(String::new, |c| c.op.clone());
        let target = calls
            .first()
            .and_then(|c| c.slots.get("id"))
            .map(|v| format!("{v:?}"))
            .unwrap_or_default();
        Ok(SavepointPreview {
            proposal: centraid_assist::state::Proposal {
                id: "p_round4".to_owned(),
                op: op.clone(),
                calls: calls.to_vec(),
                ready: true,
                destructive: op.contains("trash") || op.contains("cancel"),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                editor_route: None,
                summary_lines: vec![format!("{op} {target}")],
                pre_images: BTreeMap::new(),
            },
            summary_lines: vec![format!("Preview: {op} {target}")],
        })
    }

    fn commit_pending(
        &self,
        _: &centraid_assist::state::Proposal,
        _: &str,
    ) -> Result<CommitOutcome, String> {
        unreachable!()
    }

    fn execute_query(&self, q: &QueryCall, _tz: &str) -> Result<QueryResult, String> {
        let matched: Vec<Card> = if q.kind == "event" && !self.on_plate_events.is_empty() {
            self.on_plate_events.clone()
        } else if q.kind == "aggregate" {
            if self.refuse_non_count_calc && q.aggregate.as_deref() != Some("count") {
                return Err("This aggregate cannot be computed.".to_owned());
            }
            return Ok(QueryResult {
                working_set: WorkingSet {
                    handle: String::new(),
                    kind: "aggregate".to_owned(),
                    predicate: "aggregate".to_owned(),
                    sort: "updated_at DESC".to_owned(),
                    total_count: 1,
                    cursor: None,
                    entity_ids: Vec::new(),
                },
                cards: Vec::new(),
                has_more: false,
                next_page_count: None,
                summary: Some(match q.aggregate.as_deref() {
                    Some("sum") => "18,450 steps".to_owned(),
                    Some("count") => "4 daily figures".to_owned(),
                    _ => "ok".to_owned(),
                }),
            });
        } else {
            self.cards.get(&q.kind).cloned().unwrap_or_default()
        };
        Ok(QueryResult {
            working_set: WorkingSet {
                handle: String::new(),
                kind: q.kind.clone(),
                predicate: q.kind.clone(),
                sort: "updated_at DESC".to_owned(),
                total_count: matched.len() as u64,
                cursor: None,
                entity_ids: matched
                    .iter()
                    .enumerate()
                    .map(|(i, _)| [i as u8 + 1; 16])
                    .collect(),
            },
            cards: matched,
            has_more: false,
            next_page_count: None,
            summary: None,
        })
    }

    fn note_body(&self, id: &str) -> Option<String> {
        self.notes.get(id).cloned()
    }

    fn grounding(
        &self,
        _user_text: &str,
        _state: &SessionState,
    ) -> Result<
        (
            Vec<centraid_assist::ground::CeixHit>,
            Option<centraid_assist::ground::ScreenFocus>,
        ),
        String,
    > {
        Ok((self.ceix_hits.clone(), None))
    }

    fn grounded_cards(
        &self,
        context: &Handle,
        state: &SessionState,
        _: &str,
    ) -> Result<Vec<Card>, String> {
        match context {
            Handle::Entity(id) => Ok(self
                .cards
                .values()
                .flatten()
                .filter(|c| c.id == *id)
                .cloned()
                .collect()),
            Handle::Set(h) => {
                let kind = state
                    .working_set(h)
                    .map_or("account", |ws| ws.kind.as_str());
                Ok(self.cards.get(kind).cloned().unwrap_or_default())
            }
            _ => Ok(Vec::new()),
        }
    }

    fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
}

fn assert_no_member_leaks(text: &str) {
    let lower = text.to_ascii_lowercase();
    for banned in [
        "restore_many",
        "history.",
        "task.edit",
        "alert.snooze",
        "due_timing",
        "expires_on",
        "due_before",
        "start_after",
        "categorys",
        "[[",
        "]]",
    ] {
        assert!(
            !lower.contains(banned),
            "member text leaked `{banned}`: {text}"
        );
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let len = i - start;
            assert!(
                len < 10,
                "member text leaked raw epoch/long digit sequence `{}`: {text}",
                &text[start..i]
            );
        } else {
            i += 1;
        }
    }
}

#[test]
fn round4_case1_mixed_kind_delete_prefers_notes_and_labels_choice_options() {
    use centraid_assist::ground::CeixHit;
    let mut door = Round4Door::new();
    door.ceix_hits = vec![
        CeixHit {
            kind: "note".to_owned(),
            entity_id: "note_lisbon_trip".to_owned(),
            title: "Lisbon trip".to_owned(),
            exact: false,
        },
        CeixHit {
            kind: "note".to_owned(),
            entity_id: "note_lisbon_itinerary".to_owned(),
            title: "Lisbon itinerary".to_owned(),
            exact: false,
        },
        CeixHit {
            kind: "event".to_owned(),
            entity_id: "event_lisbon_trip".to_owned(),
            title: "Lisbon trip".to_owned(),
            exact: false,
        },
        CeixHit {
            kind: "task".to_owned(),
            entity_id: "task_pack_lisbon".to_owned(),
            title: "Pack for Lisbon".to_owned(),
            exact: false,
        },
    ];
    let model = ScriptedPairModel::ir("do(entity.trash(id=@e4))");
    let mut grounded_state = SessionState::default();
    let engine = TurnEngine::compiled();

    let out = engine
        .run_turn(
            &model,
            &door,
            &mut grounded_state,
            "get rid of my lisbon trip notes",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered {
        text,
        chips,
        pending,
        ..
    } = out
    else {
        panic!("expected Answered, got {out:?}");
    };
    assert_no_member_leaks(&text);
    assert!(pending.is_some());
    assert_eq!(chips.len(), 2, "expected 2 note choices, got: {chips:?}");
    let labels: BTreeSet<&str> = chips.iter().map(|c| c.label.as_str()).collect();
    assert!(labels.contains("Lisbon trip") && labels.contains("Lisbon itinerary"));

    // Selecting the first choice finishes with ready SAVEPOINT preview in 0ms.
    let tap_out = engine.handle_chip_tap(
        &chips[0],
        &door,
        &mut grounded_state,
        "Asia/Kolkata",
        &mut |_| {},
    );
    assert!(matches!(
        tap_out,
        TurnOutcome::Answered {
            pending: Some(ref p),
            ..
        } if p.ready
    ));
}

#[test]
fn round4_grounding_ranges_time_day_merge_and_negative_filters() {
    let grounder = PreGrounder::new();
    let state = SessionState::default();
    let mut ceix_empty = Vec::new();

    // #2 next friday from Thursday Dec 17 -> Friday Dec 25, 13:00 + 90 minutes.
    let g2 = grounder.ground_with_catalog(
        "set up lunch with priya next friday at 1pm for 90 minutes",
        &[],
        &state,
        centraid_assist::manifest::compiled_manifest(),
        &ceix_empty,
        None,
        "Asia/Kolkata",
        Some("2026-12-17T09:00:00"),
    );
    let d2: Vec<&str> = g2
        .values
        .iter()
        .filter(|v| v.kind == ValueKind::Date)
        .map(|v| v.normalized.as_str())
        .collect();
    assert_eq!(d2, vec!["2026-12-25T13:00"]);

    // #13 saturday morning -> 06:00..12:00 time window; #14 3pm tomorrow -> single datetime.
    let g14 = grounder.ground_with_catalog(
        "is 3pm tomorrow open on my calendar",
        &[],
        &state,
        centraid_assist::manifest::compiled_manifest(),
        &ceix_empty,
        None,
        "Asia/Kolkata",
        Some("2026-12-17T09:00:00"),
    );
    let d14: Vec<&str> = g14
        .values
        .iter()
        .filter(|v| v.kind == ValueKind::Date)
        .map(|v| v.normalized.as_str())
        .collect();
    assert_eq!(d14, vec!["2026-12-18T15:00"]);

    // #22 past week & #36 this weekend grounded as date ranges.
    for (prompt, expected) in [
        (
            "which weekday did i walk the most steps over the past week",
            "2026-12-11..2026-12-17",
        ),
        ("what's due this weekend", "2026-12-19..2026-12-20"),
    ] {
        ceix_empty.clear();
        let g = grounder.ground_with_catalog(
            prompt,
            &[],
            &state,
            centraid_assist::manifest::compiled_manifest(),
            &ceix_empty,
            None,
            "Asia/Kolkata",
            Some("2026-12-17T09:00:00"),
        );
        let ds: Vec<&str> = g
            .values
            .iter()
            .filter(|v| v.kind == ValueKind::Date)
            .map(|v| v.normalized.as_str())
            .collect();
        assert_eq!(ds, vec![expected], "prompt: {prompt}");
    }
}

#[test]
fn round4_member_ux_cases_plate_next_duplicates_daily_count_caps_and_hallucination_guard() {
    use centraid_assist::ground::CeixHit;
    let engine = TurnEngine::compiled();

    // #4 upcoming next event summary states first event cleanly.
    let mut door = Round4Door::new();
    door.cards.insert(
        "event".to_owned(),
        vec![
            Card::new("calendar", "event", "e1", "Dentist").said("tomorrow 17:30–18:15"),
            Card::new("calendar", "event", "e2", "Yoga with Hana").said("Sat 19 Dec 07:00–08:00"),
        ],
    );
    let mut state = SessionState::default();
    let out4 = engine
        .run_turn(
            &ScriptedPairModel::ir("find(event, status=confirmed)"),
            &door,
            &mut state,
            "what's coming up next on my calendar",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, .. } = out4 else {
        panic!("expected Answered");
    };
    assert!(text.starts_with("Next event: Dentist"), "{text}");
    assert!(text.contains("1 more upcoming"), "{text}");
    assert_no_member_leaks(&text);

    // #24 whats on my plate today combines today's events and open tasks.
    let mut plate_door = Round4Door::new();
    plate_door.on_plate_events =
        vec![Card::new("calendar", "event", "ev1", "Team sync").said("today 11:00–11:30")];
    plate_door.cards.insert(
        "task".to_owned(),
        vec![Card::new("reminders", "task", "t1", "Pay electricity bill").said("due today")],
    );
    let mut st24 = SessionState::default();
    let out24 = engine
        .run_turn(
            &ScriptedPairModel::ir("find(task, status=open, due=@d1)"),
            &plate_door,
            &mut st24,
            "whats on my plate today",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, cards, .. } = out24 else {
        panic!("expected Answered");
    };
    assert!(
        text.contains("1 event") && text.contains("1 task"),
        "{text}"
    );
    assert_eq!(cards.len(), 2);
    assert_no_member_leaks(&text);

    // #27 & #34 duplicate title create offers "Add to the existing one" and "Create new".
    let mut dup_door = Round4Door::new();
    dup_door.ceix_hits = vec![CeixHit {
        kind: "note".to_owned(),
        entity_id: "note_gift".to_owned(),
        title: "Gift ideas".to_owned(),
        exact: true,
    }];
    let mut dup_state = SessionState::default();
    let out34 = engine
        .run_turn(
            &ScriptedPairModel::ir(
                "do(note.create(title=\"gift ideas\", body=\"get leo a book\"))",
            ),
            &dup_door,
            &mut dup_state,
            "make a note called gift ideas with get leo a book",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, chips, .. } = out34 else {
        panic!("expected Answered");
    };
    assert_eq!(chips.len(), 2);
    assert_eq!(chips[0].label, "Add to the existing one");
    assert_eq!(chips[1].label, "Create new");
    assert_no_member_leaks(&text);
    let tapped = engine.handle_chip_tap(
        &chips[0],
        &dup_door,
        &mut dup_state,
        "Asia/Kolkata",
        &mut |_| {},
    );
    assert!(matches!(
        tapped,
        TurnOutcome::Answered {
            pending: Some(ref p),
            ..
        } if p.op == "note.edit"
    ));

    // #32 daily_figure count vs sum offers clickable Sum total / Count days buttons.
    let mut st32 = SessionState::default();
    let mut step_door = Round4Door::new();
    step_door.cards.insert(
        "daily_figure".to_owned(),
        vec![Card::new("health", "daily_figure", "d1", "Steps")],
    );
    let out32 = engine
        .run_turn(
            &ScriptedPairModel::ir("calc(find(daily_figure, metric=steps, day=@d1), count)"),
            &step_door,
            &mut st32,
            "how many steps have i taken this week in total",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { chips, .. } = out32 else {
        panic!("expected Answered");
    };
    assert_eq!(chips.len(), 2);
    assert_eq!(chips[0].label, "Sum total");
    assert_eq!(chips[1].label, "Count days");
    let sum_tap = engine.handle_chip_tap(
        &chips[0],
        &step_door,
        &mut st32,
        "Asia/Kolkata",
        &mut |_| {},
    );
    assert!(matches!(
        sum_tap,
        TurnOutcome::Answered { ref text, .. } if text == "18,450 steps"
    ));

    // #35 low-margin write clarify returns plain English with 2 clickable buttons.
    let mut door35 = Round4Door::new();
    door35.ceix_hits = vec![CeixHit {
        kind: "task".to_owned(),
        entity_id: "t_renew".to_owned(),
        title: "Renew passport".to_owned(),
        exact: true,
    }];
    let mut st35 = SessionState::default();
    let out35 = engine
        .run_turn(
            &ScriptedPairModel::beam(
                "do(task.edit(id=@e1, due=@d1))",
                0.60,
                "do(alert.snooze(entity_id=@e1, until=@d1))",
            ),
            &door35,
            &mut st35,
            "snooze the renew passport reminder until tomorrow",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, chips, .. } = out35 else {
        panic!("expected Answered");
    };
    assert_no_member_leaks(&text);
    assert_eq!(chips.len(), 2);
    assert_eq!(chips[0].label, "Update reminder");
    assert_eq!(chips[1].label, "Snooze alert");

    // #33 non-numeric Calc never falls back to open chat fabricating INR numbers.
    let mut calc_door = Round4Door::new();
    calc_door.refuse_non_count_calc = true;
    calc_door.cards.insert(
        "task".to_owned(),
        vec![Card::new("reminders", "task", "t_bill", "Electricity bill").said("due tomorrow")],
    );
    let mut st33 = SessionState::default();
    let hallucinating_model = ScriptedPairModel::ir("calc(find(task), sum, amount)")
        .with_chat_reply("Your balance is 100,000 INR.");
    let out33 = engine
        .run_turn(
            &hallucinating_model,
            &calc_door,
            &mut st33,
            "what is my total",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, .. } = out33 else {
        panic!("expected Answered");
    };
    assert!(
        !text.contains("100,000"),
        "must never hallucinate numbers: {text}"
    );
    assert_eq!(
        hallucinating_model
            .chat_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );

    // #5 ungrounded personal question never hits open chat hallucinating packing bullets.
    let mut st5 = SessionState::default();
    let mut pack_door = Round4Door::new();
    pack_door.notes.insert(
        "note_pack".to_owned(),
        "- [ ] Sunglasses\n- [x] Rain jacket".to_owned(),
    );
    pack_door.ceix_hits = vec![CeixHit {
        kind: "note".to_owned(),
        entity_id: "note_pack".to_owned(),
        title: "Packing list".to_owned(),
        exact: false,
    }];
    let pack_model =
        ScriptedPairModel::ir("chat()").with_chat_reply("You should pack extra socks!");
    let out5 = engine
        .run_turn(
            &pack_model,
            &pack_door,
            &mut st5,
            "what do i still need to pack for the trip",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, .. } = out5 else {
        panic!("expected Answered");
    };
    assert!(
        text.contains("Sunglasses") && !text.contains("extra socks"),
        "{text}"
    );

    // #42 deterministic capabilities answer never calls open chat model.
    let cap_model = ScriptedPairModel::ir("chat()");
    let out42 = engine
        .run_turn(
            &cap_model,
            &door,
            &mut SessionState::default(),
            "what can you help me with",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, .. } = out42 else {
        panic!("expected Answered");
    };
    assert!(text.contains("Calendar, Reminders, Notes"), "{text}");
    assert_eq!(
        cap_model
            .chat_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );

    // #37 query="due_before" catalog field name rejected cleanly before SQL.
    let mut st37 = SessionState::default();
    let out37 = engine
        .run_turn(
            &ScriptedPairModel::ir("find(task, status=open, query=\"due_before\")"),
            &door,
            &mut st37,
            "which reminder is due first",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { text, .. } = out37 else {
        panic!("expected Answered");
    };
    assert_no_member_leaks(&text);
}

#[test]
fn multi_day_daily_figure_comparison_is_allowed_in_gbnf_and_resolves_comma_days() {
    let catalog = centraid_assist::manifest::compiled_manifest();
    let state = SessionState::default();
    let grounded = PreGrounder::new().ground_with_catalog(
        "did i get more steps in today or yesterday",
        &[],
        &state,
        catalog,
        &[],
        None,
        "Asia/Kolkata",
        Some("2026-12-17T09:00"),
    );
    let gbnf =
        centraid_assist::grammar::compile_provenance_gbnf_with_state(&grounded, catalog, &state);
    assert!(
        gbnf.contains("\"day=\" date-handle-list"),
        "expected date-handle-list for daily_figure.day"
    );

    struct CaptureDoor {
        seen_day: std::sync::Mutex<Option<String>>,
    }
    impl VaultDoor for CaptureDoor {
        fn dry_run_savepoint(
            &self,
            _: &[ActCall],
            _: &str,
        ) -> Result<SavepointPreview, CheckError> {
            Err(CheckError::Other("read-only".into()))
        }
        fn commit_pending(
            &self,
            _: &centraid_assist::state::Proposal,
            _: &str,
        ) -> Result<CommitOutcome, String> {
            unreachable!()
        }
        fn execute_query(&self, q: &QueryCall, _tz: &str) -> Result<QueryResult, String> {
            if let Some(centraid_assist::ir::SlotValue::Text(day)) = q.filters.get("day") {
                *self.seen_day.lock().unwrap() = Some(day.clone());
            }
            let mut c1 = Card::new("health", "daily_figure", "d1", "Steps").subtitle("6,400");
            c1.said = "2026-12-17: 6,400 steps".into();
            let mut c2 = Card::new("health", "daily_figure", "d2", "Steps").subtitle("8,200");
            c2.said = "2026-12-16: 8,200 steps".into();
            Ok(QueryResult {
                working_set: WorkingSet {
                    handle: String::new(),
                    kind: q.kind.clone(),
                    predicate: q.kind.clone(),
                    sort: "day DESC".into(),
                    total_count: 2,
                    cursor: None,
                    entity_ids: vec![[1; 16], [2; 16]],
                },
                cards: vec![c1, c2],
                has_more: false,
                next_page_count: None,
                summary: None,
            })
        }
        fn note_body(&self, _: &str) -> Option<String> {
            None
        }
        fn grounding(
            &self,
            _: &str,
            _: &SessionState,
        ) -> Result<
            (
                Vec<centraid_assist::ground::CeixHit>,
                Option<centraid_assist::ground::ScreenFocus>,
            ),
            String,
        > {
            Ok((Vec::new(), None))
        }
        fn grounded_cards(
            &self,
            _: &Handle,
            _: &SessionState,
            _: &str,
        ) -> Result<Vec<Card>, String> {
            Ok(Vec::new())
        }
        fn revalidate_entities(&self, _: &mut [EntityHandle]) {}
    }

    let door = CaptureDoor {
        seen_day: std::sync::Mutex::new(None),
    };
    let engine = TurnEngine::compiled();
    let mut st = SessionState::default();
    let out = engine
        .run_turn(
            &ScriptedPairModel::ir("find(daily_figure, metric=steps, day=[@d1,@d2])"),
            &door,
            &mut st,
            "did i get more steps on 2026-12-17 or 2026-12-16",
            &[],
            None,
            "Asia/Kolkata",
            CancelFlag::new(),
            &mut |_| {},
        )
        .unwrap();
    let TurnOutcome::Answered { cards, .. } = out else {
        panic!("expected Answered");
    };
    assert_eq!(cards.len(), 2);
    assert_eq!(
        door.seen_day.lock().unwrap().as_deref(),
        Some("2026-12-17,2026-12-16")
    );
}
