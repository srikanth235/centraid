//! A real Core/NativeSession round trip for the assistant's day-only reschedule and Undo.
//! The model is scripted; the reads, parked plan, confirmation, vault commands and inverse all
//! travel through the production Core doors.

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

fn confirm(sample: &common::chat::Sample, session_id: u64, pending_id: String) {
    let result = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id,
        }))
        .expect("the member confirms the parked write");
    let Some(wire::assist_response::Kind::Settled(settled)) = result.kind else {
        panic!("confirm answered {result:?}");
    };
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::Applied as i32,
        "the write applies through the Core door: {settled:?}"
    );
    assert!(!settled.undo.is_empty(), "the successful write is undoable");
}

fn confirm_undo(sample: &common::chat::Sample, session_id: u64, pending_id: String) {
    let result = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id,
        }))
        .expect("member confirms the inverse");
    let Some(wire::assist_response::Kind::Settled(settled)) = result.kind else {
        panic!("undo confirm answered {result:?}");
    };
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::Applied as i32,
        "the inverse applies through Core: {settled:?}"
    );
}

#[test]
fn day_only_task_and_event_moves_keep_their_clock_zone_and_exact_undo_values() {
    let sample = common::chat::sample();
    let task_id = common::command(
        &sample.handle,
        "task.add",
        &serde_json::json!({
            "id": "019a1111-1111-7111-8111-aaaaaaaaaaaa",
            "title": "Timed task for day move",
            "due": "2026-03-07T09:00",
            "zone": "America/Los_Angeles"
        }),
        "seed-day-move-task",
    )["id"]
        .as_str()
        .expect("task id")
        .to_owned();
    let event_id = common::command(
        &sample.handle,
        "event.propose",
        &serde_json::json!({
            "id": "019a1111-1111-7111-8111-bbbbbbbbbbbb",
            "title": "Timed event for day move",
            "starts": "2026-03-07T17:00:00.000Z",
            "ends": "2026-03-07T18:00:00.000Z",
            "timing": "zoned",
            "zone": "America/Los_Angeles"
        }),
        "seed-day-move-event",
    )["id"]
        .as_str()
        .expect("event id")
        .to_owned();

    let script = [
        common::chat::step(
            "plan: find the timed task",
            "find",
            &[("kind", "task"), ("text", "Timed task for day move")],
        ),
        common::chat::step(
            "plan: move the task by day",
            "do",
            &[
                ("verb", "reschedule"),
                ("rows", "@1"),
                ("args", "to: 2026-03-08"),
            ],
        ),
        common::chat::step("plan: undo the task move", "do", &[("verb", "undo")]),
        common::chat::step(
            "plan: find the timed event",
            "find",
            &[("kind", "event"), ("text", "Timed event for day move")],
        ),
        common::chat::step(
            "plan: move the event by day",
            "do",
            &[
                ("verb", "reschedule"),
                ("rows", "@2"),
                ("args", "to: 2026-03-08"),
            ],
        ),
        common::chat::step("plan: undo the event move", "do", &[("verb", "undo")]),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("");

    let task_before = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", &task_id),
        )
        .expect("task reads")
        .rows
        .into_iter()
        .next()
        .expect("task row exists");
    assert_eq!(task_before.due_timing.as_deref(), Some("zoned"));
    assert_eq!(task_before.zone.as_deref(), Some("America/Los_Angeles"));

    let task_turn = send(&sample, session_id, 1, "Move the timed task to March 8.");
    if task_turn
        .outcome
        .as_ref()
        .is_some_and(|outcome| matches!(outcome, wire::assist_sent::Outcome::Answered(answer) if answer.pending.is_none()))
    {
        panic!("task turn had no pending write: {task_turn:?}; events: {:#?}; prompts: {:#?}", sample.drain_assist_events(), model.prompts());
    }
    confirm(&sample, session_id, pending_id(&task_turn));
    let task_moved = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", &task_id),
        )
        .expect("moved task reads")
        .rows
        .into_iter()
        .next()
        .expect("moved task exists");
    assert_eq!(task_moved.due.as_deref(), Some("2026-03-08T16:00:00.000Z"));
    assert_eq!(task_moved.zone, task_before.zone);
    let task_undo = send(&sample, session_id, 2, "Undo that move.");
    let Some(wire::assist_sent::Outcome::Answered(task_undo_answer)) = task_undo.outcome else {
        panic!("task undo turn did not answer: {task_undo:?}");
    };
    let task_undo_pending = task_undo_answer
        .pending
        .as_ref()
        .unwrap_or_else(|| panic!("undo should be a confirmed write: {task_undo_answer:?}"))
        .pending_id
        .clone();
    confirm_undo(&sample, session_id, task_undo_pending);
    let task_restored = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", &task_id),
        )
        .expect("restored task reads")
        .rows
        .into_iter()
        .next()
        .expect("restored task exists");
    assert_eq!(
        task_restored.due,
        task_before.due,
        "undo restores the raw instant; undo answer: {task_undo_answer:?}; events: {:#?}",
        sample.drain_assist_events()
    );
    assert_eq!(task_restored.zone, task_before.zone);

    let event_before = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", &event_id),
        )
        .expect("event reads")
        .rows
        .into_iter()
        .next()
        .expect("event row exists");
    assert_eq!(event_before.timing, "zoned");
    assert_eq!(event_before.zone.as_deref(), Some("America/Los_Angeles"));

    let event_turn = send(&sample, session_id, 3, "Move the timed event to March 8.");
    confirm(&sample, session_id, pending_id(&event_turn));
    let event_moved = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", &event_id),
        )
        .expect("moved event reads")
        .rows
        .into_iter()
        .next()
        .expect("moved event exists");
    assert_eq!(
        event_moved.starts,
        "2026-03-08T16:00:00.000Z",
        "event move did not persist; turn: {event_turn:?}; events: {:#?}; prompts: {:#?}",
        sample.drain_assist_events(),
        model.prompts()
    );
    assert_eq!(
        event_moved.ends.as_deref(),
        Some("2026-03-08T17:00:00.000Z")
    );
    assert_eq!(event_moved.zone, event_before.zone);
    assert_eq!(event_moved.timing, event_before.timing);

    let event_undo = send(&sample, session_id, 4, "Undo that move.");
    let Some(wire::assist_sent::Outcome::Answered(event_undo_answer)) = event_undo.outcome else {
        panic!("event undo turn did not answer: {event_undo:?}");
    };
    let event_undo_pending = event_undo_answer
        .pending
        .as_ref()
        .unwrap_or_else(|| panic!("event undo should be a confirmed write: {event_undo_answer:?}"))
        .pending_id
        .clone();
    confirm_undo(&sample, session_id, event_undo_pending);
    let event_restored = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::calendar::BY_ID,
            &Args::new().text("id", &event_id),
        )
        .expect("restored event reads")
        .rows
        .into_iter()
        .next()
        .expect("restored event exists");
    assert_eq!(
        event_restored.starts, event_before.starts,
        "undo restores raw start"
    );
    assert_eq!(
        event_restored.ends, event_before.ends,
        "undo restores raw end"
    );
    assert_eq!(event_restored.zone, event_before.zone);
    assert_eq!(event_restored.timing, event_before.timing);
}
