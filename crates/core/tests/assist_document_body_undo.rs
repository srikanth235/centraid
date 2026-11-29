//! Document body edits use a registered private detail read, guarded writes, and receipt-bound Undo.

mod common;

use centraid_assist::testing::ScriptedModel;
use centraid_core::api_proto as wire;
use centraid_domain::read::{Args, Reader};
use std::sync::Arc;
use wire::assist_request::Kind as Ask;

fn send(
    sample: &common::chat::Sample,
    session_id: u64,
    turn_id: u64,
    text: &str,
) -> wire::AssistSent {
    match sample
        .assist(Ask::Send(wire::AssistSendRequest {
            session_id,
            text: text.to_owned(),
            tz: common::chat::TZ.to_owned(),
            regenerate: false,
            turn_id,
            ..wire::AssistSendRequest::default()
        }))
        .expect("scripted native session answers")
        .kind
    {
        Some(wire::assist_response::Kind::Sent(sent)) => sent,
        other => panic!("send answered {other:?}"),
    }
}

fn pending_id(sent: &wire::AssistSent) -> String {
    let Some(wire::assist_sent::Outcome::Answered(answer)) = &sent.outcome else {
        panic!("turn did not answer: {:?}", sent.outcome);
    };
    answer
        .pending
        .as_ref()
        .unwrap_or_else(|| panic!("write was not parked: {answer:?}"))
        .pending_id
        .clone()
}

fn confirm(
    sample: &common::chat::Sample,
    session_id: u64,
    pending_id: String,
) -> wire::AssistSettled {
    let result = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id,
        }))
        .expect("member confirms the parked write");
    let Some(wire::assist_response::Kind::Settled(settled)) = result.kind else {
        panic!("confirm answered {result:?}");
    };
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::Applied as i32,
        "the write applies through Core: {settled:?}"
    );
    settled
}

fn document(sample: &common::chat::Sample) -> centraid_domain::apps::docs::DocDetail {
    let id = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(&centraid_domain::apps::docs::TOP_LEVEL, &Args::new())
        .expect("registered Documents list read succeeds")
        .rows
        .into_iter()
        .find(|doc| doc.title == "Trip notes")
        .expect("sample document is listed")
        .id;
    let rows = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::docs::BY_ID,
            &Args::new().text("id", &id),
        )
        .expect("registered typed document detail read succeeds")
        .rows;
    rows.into_iter()
        .next()
        .expect("sample document remains present")
}

#[test]
fn confirmed_body_edit_is_undone_through_the_real_core_receipt() {
    let sample = common::chat::sample();
    let script = [
        common::chat::step(
            "plan: find the text document",
            "find",
            &[("kind", "document"), ("text", "Trip notes")],
        ),
        common::chat::step(
            "plan: replace its text",
            "edit",
            &[
                ("rows", "@1"),
                ("args", "body_text: Revised words for the trip."),
            ],
        ),
        common::chat::step("plan: undo the text replacement", "do", &[("verb", "undo")]),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("docs");

    let applied = send(&sample, session_id, 1, "Replace the text in Trip notes.");
    let applied_settled = confirm(&sample, session_id, pending_id(&applied));
    assert_eq!(
        applied_settled.undo.len(),
        1,
        "the confirmed edit has one real Undo receipt"
    );
    let after_edit = document(&sample);
    assert_eq!(after_edit.title, "Trip notes");
    assert_eq!(
        after_edit.body_text.as_deref(),
        Some("Revised words for the trip.")
    );

    let undo = send(&sample, session_id, 2, "Undo that document edit.");
    let undone = confirm(&sample, session_id, pending_id(&undo));
    assert_eq!(undone.outcome, wire::AssistSettleOutcome::Applied as i32);
    let restored = document(&sample);
    assert_eq!(restored.title, "Trip notes");
    assert_eq!(
        restored.body_text.as_deref(),
        Some("We are going to Tahoe in June.")
    );
}

#[test]
fn two_body_edits_in_one_pending_commit_undo_once_to_the_original_text() {
    let sample = common::chat::sample();
    let script = [
        common::chat::step(
            "plan: find the text document",
            "find",
            &[("kind", "document"), ("text", "Trip notes")],
        ),
        common::chat::step(
            "plan: make the first staged replacement",
            "edit",
            &[
                ("rows", "@1"),
                ("args", "body_text: Intermediate body"),
                ("more", "true"),
            ],
        ),
        common::chat::step(
            "plan: make a second staged replacement",
            "edit",
            &[("rows", "@1"), ("args", "body_text: Final body")],
        ),
        common::chat::step(
            "plan: undo both staged edits in one action",
            "do",
            &[("verb", "undo")],
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("docs");

    let applied = send(
        &sample,
        session_id,
        1,
        "Stage two replacements for the Trip notes body.",
    );
    let Some(wire::assist_sent::Outcome::Answered(answer)) = &applied.outcome else {
        panic!("the two-edit turn did not answer: {applied:?}");
    };
    assert_eq!(
        answer.pending.as_ref().map(|pending| pending.steps.len()),
        Some(2),
        "the second edit returns the body to its original value and must still be staged"
    );
    let applied_settled = confirm(&sample, session_id, pending_id(&applied));
    assert_eq!(
        applied_settled.undo.len(),
        2,
        "both writes have actual commit receipts"
    );
    assert_eq!(document(&sample).body_text.as_deref(), Some("Final body"));

    let undo = send(
        &sample,
        session_id,
        2,
        "Undo those two document edits once.",
    );
    let undone = confirm(&sample, session_id, pending_id(&undo));
    assert_eq!(undone.outcome, wire::AssistSettleOutcome::Applied as i32);
    assert_eq!(
        document(&sample).body_text.as_deref(),
        Some("We are going to Tahoe in June."),
        "the single Undo restores the body from before the pending commit"
    );
}

#[test]
fn body_edit_refuses_if_document_content_changes_after_the_pending_plan() {
    let sample = common::chat::sample();
    let script = [
        common::chat::step(
            "plan: find the text document",
            "find",
            &[("kind", "document"), ("text", "Trip notes")],
        ),
        common::chat::step(
            "plan: replace its text",
            "edit",
            &[("rows", "@1"), ("args", "body_text: Assistant proposal")],
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("docs");

    let planned = send(&sample, session_id, 1, "Replace the text in Trip notes.");
    let pending_id = pending_id(&planned);
    let detail = document(&sample);
    let head = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::REVISION_HEAD,
            &Args::new().text("id", &detail.id),
        )
        .expect("typed revision head read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("revision head exists")
        .seq;
    common::command(
        &sample.handle,
        "document.edit",
        &serde_json::json!({
            "id": detail.id,
            "body_text": "Concurrent edit wins",
            "expected_rev": head
        }),
        "concurrent-document-body-edit",
    );

    let response = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id,
        }))
        .expect("stale pending body edit settles");
    let Some(wire::assist_response::Kind::Settled(settled)) = response.kind else {
        panic!("confirm answered {response:?}");
    };
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::Refused as i32,
        "the write guard refuses the body edited after planning: {settled:?}"
    );
    assert_eq!(
        document(&sample).body_text.as_deref(),
        Some("Concurrent edit wins"),
        "the concurrent document body remains intact"
    );
}

#[test]
fn staged_body_return_to_original_is_a_noop_without_an_undo_receipt() {
    let sample = common::chat::sample();
    let original = document(&sample);
    let before_head = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::REVISION_HEAD,
            &Args::new().text("id", &original.id),
        )
        .expect("typed head read succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document revision exists")
        .seq;
    let script = [
        common::chat::step(
            "plan: find the text document",
            "find",
            &[("kind", "document"), ("text", "Trip notes")],
        ),
        common::chat::step(
            "plan: stage an intermediate body",
            "edit",
            &[
                ("rows", "@1"),
                ("args", "body_text: Intermediate body"),
                ("more", "true"),
            ],
        ),
        common::chat::step(
            "plan: restore the original body before the pending commit",
            "edit",
            &[
                ("rows", "@1"),
                ("args", "body_text: We are going to Tahoe in June."),
            ],
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("docs");

    let planned = send(
        &sample,
        session_id,
        1,
        "Temporarily replace the Trip notes body, then put it back before finishing.",
    );
    let Some(wire::assist_sent::Outcome::Answered(answer)) = &planned.outcome else {
        panic!("the two-edit turn did not answer: {planned:?}");
    };
    assert_eq!(
        answer.pending.as_ref().map(|pending| pending.steps.len()),
        Some(2),
        "returning to the original body is still a staged Vault write"
    );
    let settled = confirm(&sample, session_id, pending_id(&planned));
    assert!(
        settled
            .undo
            .iter()
            .all(|item| item.app.is_empty() && item.action.is_empty()),
        "a net-no-op body sequence must not expose an unrelated Undo action: {settled:?}"
    );
    let after = document(&sample);
    assert_eq!(after.id, original.id);
    assert_eq!(after.body_text, original.body_text);
    let after_head = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::REVISION_HEAD,
            &Args::new().text("id", &original.id),
        )
        .expect("typed head after no-op succeeds")
        .rows
        .into_iter()
        .next()
        .expect("document revision remains present");
    assert_eq!(after_head.seq, before_head);
}
