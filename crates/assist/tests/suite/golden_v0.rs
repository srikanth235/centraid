use std::collections::BTreeMap;

use centraid_assist::grammar::compile_provenance_gbnf_with_state;
use centraid_assist::ground::PreGrounder;
use centraid_assist::ir::{ActCall, AstGuard, parse_ir};
use centraid_assist::manifest::compiled_manifest;
use centraid_assist::state::{SessionState, WorkingSet};
use serde::Deserialize;

#[path = "../../../datagen/src/gbnf.rs"]
mod gbnf;

#[derive(Debug, Deserialize)]
struct GoldenFile {
    fixtures: Vec<GoldenFixture>,
}

#[derive(Debug, Deserialize)]
struct GoldenFixture {
    id: String,
    user: String,
    #[serde(default)]
    ocr: Vec<String>,
    expected_ir: String,
}

#[test]
fn all_ten_golden_v0_fixtures_parse_pass_ast_guard_and_match_compiled_gbnf() {
    let raw = include_str!("../fixtures/golden_v0.json");
    let golden: GoldenFile = serde_json::from_str(raw).expect("decode golden_v0.json");
    assert_eq!(golden.fixtures.len(), 10);

    let catalog = compiled_manifest();
    let grounder = PreGrounder::new();

    for fixture in &golden.fixtures {
        let mut state = SessionState::default();
        if fixture.id == "g03_more_page" {
            state.register_working_set(WorkingSet {
                handle: "@s1".to_owned(),
                kind: "task".to_owned(),
                predicate: "status='open'".to_owned(),
                sort: "due ASC".to_owned(),
                total_count: 18,
                cursor: Some("c1".to_owned()),
                entity_ids: Vec::new(),
            });
        }
        if fixture.id == "g08_session_undo_cancel" {
            state.last_undo_calls.push(ActCall {
                op: "task.delete".to_owned(),
                slots: BTreeMap::new(),
            });
            state.last_undo_summary = Some("Added task".to_owned());
        }

        let grounded = grounder.ground_with_catalog(
            &fixture.user,
            &fixture.ocr,
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-07T09:00"),
        );

        let parsed = parse_ir(&fixture.expected_ir)
            .unwrap_or_else(|e| panic!("{}: parse_ir failed: {e}", fixture.id));
        AstGuard::check(&parsed.ir)
            .unwrap_or_else(|e| panic!("{}: AstGuard::check failed: {e}", fixture.id));
        AstGuard::check_provenance(&parsed.ir, &grounded, &state).unwrap_or_else(|e| {
            panic!(
                "{}: AstGuard::check_provenance failed: {e} (values={:?})",
                fixture.id, grounded.values
            )
        });

        let gbnf = compile_provenance_gbnf_with_state(&grounded, catalog, &state);
        assert!(
            gbnf::gbnf_accepts(&gbnf, &fixture.expected_ir),
            "{}: compiled GBNF rejected {:?}\nvalues={:?}\nGBNF:\n{gbnf}",
            fixture.id,
            fixture.expected_ir,
            grounded.values
        );
    }
}
