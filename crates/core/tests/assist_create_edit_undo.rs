//! A task created and edited in one confirmed turn is removed by one Undo.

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
        .expect("session answers")
        .kind
    {
        Some(wire::assist_response::Kind::Sent(sent)) => sent,
        other => panic!("send answered {other:?}"),
    }
}

fn pending(sent: &wire::AssistSent) -> String {
    let Some(wire::assist_sent::Outcome::Answered(answer)) = &sent.outcome else {
        panic!("turn did not answer: {sent:?}");
    };
    answer
        .pending
        .as_ref()
        .unwrap_or_else(|| panic!("turn has no pending write: {answer:?}"))
        .pending_id
        .clone()
}

fn confirm(
    sample: &common::chat::Sample,
    session_id: u64,
    pending_id: String,
) -> wire::AssistSettled {
    match sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id,
        }))
        .expect("member confirms the turn")
        .kind
    {
        Some(wire::assist_response::Kind::Settled(settled)) => {
            assert_eq!(
                settled.outcome,
                wire::AssistSettleOutcome::Applied as i32,
                "{settled:?}"
            );
            settled
        }
        other => panic!("confirm answered {other:?}"),
    }
}

#[test]
fn create_then_edit_is_one_commit_and_one_undo_removes_the_new_task() {
    let sample = common::chat::sample();
    let script = [
        common::chat::step(
            "plan: create a task",
            "create",
            &[
                ("kind", "task"),
                ("args", "name: Atomic created then edited"),
                ("more", "true"),
            ],
        ),
        common::chat::step(
            "plan: edit the created task",
            "edit",
            &[
                ("rows", "#1"),
                ("args", "description: Edited before commit"),
            ],
        ),
        common::chat::step("plan: undo the created task", "do", &[("verb", "undo")]),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("");

    let turn = send(
        &sample,
        session_id,
        1,
        "Create a task and edit its description before finishing.",
    );
    assert!(
        matches!(turn.outcome, Some(wire::assist_sent::Outcome::Answered(_))),
        "turn did not answer: {turn:?}; prompts={:#?}",
        model.prompts()
    );
    let applied = confirm(&sample, session_id, pending(&turn));
    assert_eq!(
        applied.undo.len(),
        2,
        "the create and edit both have guarded inverses in the committed turn"
    );

    let reader = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "task")
                .text("query", "Atomic created then edited"),
        )
        .expect("typed task title read");
    let task_id = reader
        .rows
        .iter()
        .find(|row| row.title == "Atomic created then edited")
        .expect("created task is live")
        .id
        .clone();
    let detail = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", &task_id),
        )
        .expect("typed task read");
    assert_eq!(detail.rows.len(), 1);
    assert_eq!(detail.rows[0].title, "Atomic created then edited");
    assert_eq!(
        detail.rows[0].description.as_deref(),
        Some("Edited before commit")
    );

    let undo = send(&sample, session_id, 2, "Undo creating that task.");
    confirm(&sample, session_id, pending(&undo));
    let after = Reader::open(sample.vault_path())
        .expect("reader opens after Undo")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", &task_id),
        )
        .expect("typed task read after Undo");
    assert!(
        after.rows.is_empty(),
        "trashed task is absent from live reads"
    );
    let trash = Reader::open(sample.vault_path())
        .expect("reader opens after Undo")
        .run(&centraid_domain::apps::reminders::TRASH, &Args::new())
        .expect("typed trash read after Undo");
    assert!(
        trash.rows.iter().any(|row| row.id == task_id),
        "one Undo trashes the newly created task"
    );
}
