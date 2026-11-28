//! A two-step write to the same entity is one confirmed turn and one Undo.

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

#[test]
fn two_reschedules_of_one_task_commit_together_and_one_undo_restores_original_due() {
    let sample = common::chat::sample();
    let task_id = common::command(
        &sample.handle,
        "task.add",
        &serde_json::json!({
            "id": "019a1111-1111-7111-8111-cccccccccccc",
            "title": "Atomic same-row task",
            "due": "2026-03-07T17:00:00.000Z",
            "zone": "America/Los_Angeles"
        }),
        "seed-atomic-same-row-task",
    )["id"]
        .as_str()
        .expect("task id")
        .to_owned();
    let script = [
        common::chat::step(
            "plan: find the task",
            "find",
            &[("kind", "task"), ("text", "Atomic same-row task")],
        ),
        common::chat::step(
            "plan: first move",
            "do",
            &[
                ("verb", "reschedule"),
                ("rows", "@1"),
                ("args", "to: 2026-03-08"),
                ("more", "true"),
            ],
        ),
        common::chat::step(
            "plan: second move",
            "do",
            &[
                ("verb", "reschedule"),
                ("rows", "@1"),
                ("args", "to: 2026-03-09"),
            ],
        ),
        common::chat::step("plan: undo both moves", "do", &[("verb", "undo")]),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("");

    let read_due = || {
        Reader::open(sample.vault_path())
            .expect("reader opens")
            .run(
                &centraid_domain::apps::reminders::BY_ID,
                &Args::new().text("id", &task_id),
            )
            .expect("task reads")
            .rows
            .into_iter()
            .next()
            .expect("task exists")
    };
    let before = read_due();
    assert_eq!(before.due.as_deref(), Some("2026-03-07T17:00:00.000Z"));

    let turn = send(
        &sample,
        session_id,
        1,
        "Move the task twice, then show me the latest date.",
    );
    let applied = confirm(&sample, session_id, pending(&turn));
    assert_eq!(
        applied.undo.len(),
        2,
        "both changes belong to the same confirmed turn"
    );
    assert_eq!(read_due().due.as_deref(), Some("2026-03-09T16:00:00.000Z"));

    let undo = send(&sample, session_id, 2, "Undo both moves.");
    confirm(&sample, session_id, pending(&undo));
    let after = read_due();
    assert_eq!(
        after.due, before.due,
        "one Undo restores the exact original UTC instant"
    );
    assert_eq!(after.zone, before.zone);
}
