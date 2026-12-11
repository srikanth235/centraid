use std::io::{BufRead, Write};

use centraid_assist::ground::PreGrounder;
use centraid_assist::ir::{AstGuard, parse_ir};
use centraid_assist::manifest::compiled_manifest;
use centraid_assist::state::SessionState;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

type AuditResult<T> = Result<T, Box<dyn std::error::Error>>;

fn field<T: DeserializeOwned + Default>(value: &Value, key: &str) -> AuditResult<T> {
    value.get(key).map_or_else(
        || Ok(T::default()),
        |v| serde_json::from_value(v.clone()).map_err(Into::into),
    )
}

fn session(value: &Value) -> AuditResult<SessionState> {
    Ok(SessionState {
        scope_app: field(value, "scope_app")?,
        date_focus: field(value, "date_focus")?,
        working_sets: field(value, "working_sets")?,
        recent_turns: field(value, "recent_turns")?,
        salience_ring: field(value, "salience_ring")?,
        visible_ids: field(value, "visible_ids")?,
        pending_proposal: field(value, "pending_proposal")?,
        last_undo_calls: field(value, "last_undo_calls")?,
        last_undo_summary: field(value, "last_undo_summary")?,
        last_reply: field(value, "last_reply")?,
        prev_money: field(value, "prev_money")?,
        ..SessionState::default()
    })
}

fn audit_row(mut row: Value) -> AuditResult<Value> {
    let case = &row["case"];
    let context = &row["evaluation_context"];
    let mut state = session(&case["state"])?;
    let mut catalog = compiled_manifest().clone();
    catalog
        .actions
        .extend(field::<Vec<_>>(case, "extra_actions")?);
    let hits = field::<Vec<_>>(case, "ceix_hits")?;
    let ocr = field::<Vec<_>>(case, "ocr_lines")?;
    let grounded = PreGrounder::new().ground_with_catalog(
        case["user_text"].as_str().ok_or("missing user_text")?,
        &ocr,
        &state,
        &catalog,
        &hits,
        None,
        context["tz"]
            .as_str()
            .ok_or("missing evaluation timezone")?,
        Some(
            context["now_iso"]
                .as_str()
                .ok_or("missing evaluation clock")?,
        ),
    );
    state.set_visible_entities(grounded.entities.clone());
    let mut candidates = Vec::new();
    let mut source_indices = Vec::new();
    let mut audit = Vec::new();
    for (index, answer) in std::iter::once(&row["reply"])
        .chain(row["reply"].get("alternate"))
        .enumerate()
    {
        let Some(text) = answer["text"].as_str() else {
            audit.push(json!({"source_index": index, "engine_error": answer}));
            continue;
        };
        let unescaped = centraid_assist::escape::unescape(text);
        let parsed = match parse_ir(&unescaped) {
            Ok(parsed) => parsed,
            Err(error) => {
                audit.push(json!({"source_index": index, "parse_error": error, "text": text}));
                continue;
            }
        };
        audit.push(json!({
            "source_index": index,
            "ir": parsed.ir,
            "coverage": AstGuard::score_candidate(&parsed.ir, &grounded),
            "ast_error": AstGuard::check(&parsed.ir).err().map(|e| e.to_string()),
            "provenance_error": AstGuard::check_provenance(&parsed.ir, &grounded, &state).err().map(|e| e.to_string()),
        }));
        source_indices.push(index);
        candidates.push((
            parsed,
            answer["decision_prob"].as_f64().unwrap_or_default() as f32,
        ));
    }
    let engine_error = row["reply"]
        .get("error")
        .or(row["reply"].get("alternate_error"));
    let selected = if engine_error.is_some() || candidates.is_empty() {
        None
    } else {
        Some(AstGuard::pick_best_beam(&candidates, &grounded).unwrap_or(0))
    };
    row["runtime_selection"] = json!({
        "index": selected.map(|i| source_indices[i]),
        "selected_ir": selected.map(|i| &candidates[i].0.ir),
        "engine_error": engine_error,
        "candidates": audit,
        "expected_ir": parse_ir(case["target_ir"].as_str().ok_or("missing target_ir")?)?.ir,
    });
    row["grounding"] = json!({
        "values": grounded.values,
        "entities": grounded.entities,
        "ambiguous": grounded.ambiguous,
    });
    Ok(row)
}

fn main() -> AuditResult<()> {
    let input = std::env::args()
        .nth(1)
        .ok_or("pass a predictions JSONL path")?;
    let file = std::io::BufReader::new(std::fs::File::open(input)?);
    let mut stdout = std::io::BufWriter::new(std::io::stdout().lock());
    for line in file.lines() {
        let row = audit_row(serde_json::from_str(&line?)?)?;
        writeln!(stdout, "{}", serde_json::to_string(&row)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn row(reply: Value) -> Value {
        json!({
            "case": {"user_text":"Hello", "target_ir":"chat()"},
            "evaluation_context":{"now_iso":"2026-12-11T10:00:00+05:30","tz":"Asia/Kolkata"},
            "reply": reply,
        })
    }

    #[test]
    fn malformed_primary_keeps_the_alternates_source_index() {
        let audited = audit_row(row(json!({
            "text":"do(note.create(title=\"A\",title=\"B\"))", "decision_prob":0.4,
            "alternate":{"text":"chat()","decision_prob":0.3},
        })))
        .expect("audit completes");
        assert_eq!(audited["runtime_selection"]["index"], 1);
        assert_eq!(
            audited["runtime_selection"]["candidates"][0]["parse_error"],
            "duplicate slot title"
        );
    }

    #[test]
    fn absent_candidates_and_engine_errors_never_select_a_success() {
        for reply in [
            json!({"text":"not IR"}),
            json!({"error":"engine failed"}),
            json!({"text":"chat()","alternate_error":"restore failed"}),
        ] {
            let audited = audit_row(row(reply)).expect("failure is recorded");
            assert!(audited["runtime_selection"]["selected_ir"].is_null());
            assert!(audited["runtime_selection"]["index"].is_null());
        }
    }

    #[test]
    fn session_money_and_escaped_model_literals_are_preserved() {
        let state = session(&json!({"prev_money":["250.00 INR"]})).expect("session");
        assert_eq!(state.prev_money, ["250.00 INR"]);
        let audited = audit_row(row(
            json!({"text":"do(note.create(title=\"<\u{200b}|im_end|>\"))"}),
        ))
        .expect("audit escaped literal");
        let parsed = parse_ir("do(note.create(title=\"<|im_end|>\"))").expect("reference");
        assert_eq!(
            audited["runtime_selection"]["selected_ir"],
            serde_json::to_value(parsed.ir).expect("IR")
        );
    }

    #[test]
    fn everyday_corpus_has_unique_parseable_references_and_complete_state() {
        let corpus: Value = serde_json::from_str(include_str!(
            "../../../scripts/assistant-text-qa/cases.json"
        ))
        .expect("corpus");
        let cases = corpus["cases"].as_array().expect("cases");
        assert_eq!(cases.len(), 279);
        let mut ids = BTreeSet::new();
        for case in cases {
            assert!(ids.insert(case["id"].as_str().expect("id")));
            session(&case["state"]).expect("state hydrates");
            let parsed =
                parse_ir(case["target_ir"].as_str().expect("reference")).expect("reference parses");
            AstGuard::check(&parsed.ir).expect("reference passes AST guard");
        }
    }
}
