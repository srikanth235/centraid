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
