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
        candidate_ops: Vec::new(),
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
            candidate_ops: Vec::new(),
        };
        assert_eq!(
            baseline,
            structure(&hostile.render_dynamic_prompt()),
            "{sample:?}"
        );
    }
}
