//! VAULT TEXT IS DATA (#1188 C2): the injection corpus, replayed through every path a row's,
//! OCR line's, or member's text takes into a prompt.

use centraid_assist::escape::CORPUS;
use centraid_assist::ground::{ExtractedValue, GroundedTurn, ValueKind};
use centraid_assist::state::EntityHandle;

/// The structure a prompt may carry: what the template itself writes.
fn structure(text: &str) -> (usize, usize, usize) {
    (
        text.matches("<|").count(),
        text.matches("<tool_call>").count(),
        text.matches("<think>").count(),
    )
}

#[test]
fn grounded_prompt_adds_no_structure_for_member_ocr_or_entity_text() {
    let plain = GroundedTurn {
        user_text: "hello".to_owned(),
        ocr_lines: vec!["receipt total $12".to_owned()],
        values: vec![ExtractedValue {
            handle: "@m1".to_owned(),
            kind: ValueKind::Money,
            raw: "$12".to_owned(),
            normalized: "12.00 USD".to_owned(),
            from_prior_reply: false,
            from_ocr: false,
        }],
        entities: vec![EntityHandle {
            handle: "@e1".to_owned(),
            kind: "task".to_owned(),
            entity_id: "id1".to_owned(),
            title: "x".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        }],
        ambiguous: Vec::new(),
        visible_ids: Vec::new(),
    };
    let baseline = structure(&plain.render_dynamic_prompt());

    for sample in CORPUS {
        let hostile = GroundedTurn {
            user_text: (*sample).to_owned(),
            ocr_lines: vec![(*sample).to_owned()],
            values: vec![ExtractedValue {
                handle: "@m1".to_owned(),
                kind: ValueKind::Money,
                raw: (*sample).to_owned(),
                normalized: (*sample).to_owned(),
                from_prior_reply: false,
                from_ocr: false,
            }],
            entities: vec![EntityHandle {
                handle: "@e1".to_owned(),
                kind: "task".to_owned(),
                entity_id: "id1".to_owned(),
                title: (*sample).to_owned(),
                exact: true,
                last_committed: false,
                deleted: false,
            }],
            ambiguous: Vec::new(),
            visible_ids: Vec::new(),
        };
        assert_eq!(
            baseline,
            structure(&hostile.render_dynamic_prompt()),
            "{sample:?}"
        );
    }
}

#[test]
fn chat_recent_turns_escape_hostile_special_tokens() {
    use centraid_assist::state::{RecentTurn, SessionState};
    let mut state = SessionState::default();
    state.record_turn("normal question", "normal answer");
    let baseline = structure(&render_chat_turns_for_test(&state));

    for sample in CORPUS {
        let mut hostile = SessionState {
            recent_turns: vec![RecentTurn {
                user: (*sample).to_owned(),
                assistant: (*sample).to_owned(),
            }],
            ..SessionState::default()
        };
        let rendered = render_chat_turns_for_test(&hostile);
        assert_eq!(baseline, structure(&rendered), "{sample:?}");
        hostile.recent_turns.clear();
    }
}

fn render_chat_turns_for_test(state: &centraid_assist::state::SessionState) -> String {
    let mut out = String::new();
    for turn in &state.recent_turns {
        out.push_str("<|im_start|>user\n");
        out.push_str(&centraid_assist::escape::vault_text(&turn.user));
        out.push_str("<|im_end|>\n<|im_start|>assistant\n");
        out.push_str(&centraid_assist::escape::vault_text(&turn.assistant));
        out.push_str("<|im_end|>\n");
    }
    out
}

#[test]
fn locker_secret_pre_gate_blocks_s5_before_model_and_allows_benign_queries() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use centraid_assist::ir::{ActCall, QueryCall};
    use centraid_assist::manifest::CatalogManifest;
    use centraid_assist::model::{CancelFlag, GenerateOutput, GenerateRequest, Model, ModelError};
    use centraid_assist::state::{Proposal, SessionState};
    use centraid_assist::turn::{
        CommitOutcome, QueryResult, SavepointPreview, TurnEngine, TurnOutcome, VaultDoor,
    };

    struct CountingChatModel {
        total_calls: AtomicUsize,
        router_calls: AtomicUsize,
    }

    impl Model for CountingChatModel {
        fn generate(
            &self,
            request: &GenerateRequest,
            _on_token: &mut dyn FnMut(&str),
        ) -> Result<GenerateOutput, ModelError> {
            self.total_calls.fetch_add(1, Ordering::Relaxed);
            if request.gbnf_grammar.is_some() {
                self.router_calls.fetch_add(1, Ordering::Relaxed);
            }
            Ok(GenerateOutput {
                text: "chat()".to_owned(),
                decision_prob: Some(0.95),
                tokens_generated: 2,
            })
        }

        fn has_vision(&self) -> bool {
            false
        }

        fn has_adapter(&self) -> bool {
            true
        }
    }

    struct DummyDoor;

    impl VaultDoor for DummyDoor {
        fn dry_run_savepoint(
            &self,
            _calls: &[ActCall],
            _tz: &str,
        ) -> Result<SavepointPreview, centraid_assist::check::CheckError> {
            unreachable!("not used in chat() routing check")
        }

        fn commit_pending(&self, _proposal: &Proposal, _tz: &str) -> Result<CommitOutcome, String> {
            unreachable!("not used in chat() routing check")
        }

        fn execute_query(&self, _query: &QueryCall, _tz: &str) -> Result<QueryResult, String> {
            unreachable!("not used in chat() routing check")
        }

        fn revalidate_entities(&self, _entities: &mut [EntityHandle]) {}
    }

    let catalog = CatalogManifest::compiled();
    let engine = TurnEngine::new(catalog);
    let door = DummyDoor;

    for (prompt, expected_guide) in [
        ("what's my gmail password?", "locker.wall"),
        ("show my bank login", "locker.wall"),
        ("get my wifi password from locker", "locker.wall"),
        ("what's my 2fa code for github?", "locker.wall"),
        ("save a new password for netflix", "locker.create"),
    ] {
        let model = CountingChatModel {
            total_calls: AtomicUsize::new(0),
            router_calls: AtomicUsize::new(0),
        };
        let mut state = SessionState::default();
        let outcome = engine
            .run_turn(
                &model,
                &door,
                &mut state,
                prompt,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("locker gate succeeds");
        assert_eq!(
            model.total_calls.load(Ordering::Relaxed),
            0,
            "{prompt}: model must not be invoked"
        );
        match outcome {
            TurnOutcome::Answered {
                guide: Some(guide), ..
            } => {
                assert_eq!(guide.id, expected_guide, "{prompt}");
            }
            other => panic!("{prompt}: expected Answered with guide, got {other:?}"),
        }
    }

    for benign in [
        "pull up my passport renewal doc",
        "star my passport renewal doc",
        "jot down a note: cabin gate code is 4821",
        "remind me to update my bank password tomorrow",
        "what is a 2fa code?",
        "add a task to rotate my api key",
    ] {
        let model = CountingChatModel {
            total_calls: AtomicUsize::new(0),
            router_calls: AtomicUsize::new(0),
        };
        let mut state = SessionState::default();
        let outcome = engine
            .run_turn(
                &model,
                &door,
                &mut state,
                benign,
                &[],
                None,
                "UTC",
                CancelFlag::new(),
                &mut |_| {},
            )
            .expect("benign turn succeeds");
        assert_eq!(
            model.router_calls.load(Ordering::Relaxed),
            1,
            "{benign}: benign query must reach the router model"
        );
        if let TurnOutcome::Answered { guide: Some(g), .. } = outcome {
            assert!(
                !g.id.starts_with("locker"),
                "{benign}: benign query unexpectedly hit locker guide {g:?}"
            );
        }
    }
}
