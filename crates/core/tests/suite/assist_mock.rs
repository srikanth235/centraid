//! The stand-in model (#1217) answers each set prompt through the real turn engine and vault door,
//! and a detached send reports only through events.

use crate::common;

use std::time::Duration;

use centraid_core::api_proto as wire;
use wire::assist_request::Kind as Ask;

fn mocked() -> common::chat::Sample {
    let sample = common::chat::sample();
    sample.handle.assist().use_mock_model();
    sample
}

fn answered(sent: &wire::AssistSent) -> &wire::AssistAnswer {
    match &sent.outcome {
        Some(wire::assist_sent::Outcome::Answered(answer)) => answer,
        other => panic!("expected an answer, got {other:?}"),
    }
}

#[test]
fn the_plan_is_ready_with_no_files_while_the_mock_answers() {
    let sample = mocked();
    let plan = match sample
        .assist(Ask::Plan(wire::AssistPlanRequest {
            models_dir: sample.dir().join("models").to_string_lossy().into_owned(),
            ..wire::AssistPlanRequest::default()
        }))
        .expect("a plan answers")
        .kind
    {
        Some(wire::assist_response::Kind::Plan(plan)) => plan,
        other => panic!("a plan answered {other:?}"),
    };
    assert!(plan.mock);
    assert_eq!(plan.stand(), wire::AssistStand::UseCurrent);
    assert!(plan.fetch.is_empty());
}

#[test]
fn a_plain_question_streams_the_reply_word_by_word() {
    let sample = mocked();
    let session = sample.start("");
    let sent = sample.send(session, 1, "hello there");
    assert_eq!(answered(&sent).text, centraid_core::assist::mock::REPLY);
    let tokens: Vec<String> = sample
        .drain_assist_events()
        .into_iter()
        .filter_map(|event| match event.kind {
            Some(wire::assist_event::Kind::Token(token)) => Some(token.text),
            _ => None,
        })
        .collect();
    assert!(tokens.len() > 3, "streamed in pieces: {tokens:?}");
    assert_eq!(tokens.concat(), centraid_core::assist::mock::REPLY);
}

#[test]
fn a_reminder_request_parks_a_change_card_and_confirm_writes_it() {
    let sample = mocked();
    let session = sample.start("");
    let sent = sample.send(session, 1, "Remind me to buy oat milk");
    let pending = answered(&sent)
        .pending
        .clone()
        .expect("the turn parks a write");
    assert_eq!(pending.steps.len(), 1);
    assert_eq!(pending.steps[0].kind, "task");
    let settled = match sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id: session,
            pending_id: pending.pending_id,
        }))
        .expect("confirm answers")
        .kind
    {
        Some(wire::assist_response::Kind::Settled(settled)) => settled,
        other => panic!("confirm answered {other:?}"),
    };
    assert_eq!(settled.outcome(), wire::AssistSettleOutcome::Applied);
    assert_eq!(settled.undo.len(), 1);
}

#[test]
fn a_read_that_matches_nothing_says_so() {
    let sample = mocked();
    let session = sample.start("");
    let sent = sample.send(session, 1, "When did I last see the plumber?");
    let answer = answered(&sent);
    assert!(answer.found_nothing);
    assert!(answer.cards.is_empty());
    assert!(
        answer.text.contains("Nothing in your vault answers that."),
        "{}",
        answer.text
    );
}

#[test]
fn an_out_of_scope_question_is_refused() {
    let sample = mocked();
    let session = sample.start("");
    let sent = sample.send(session, 1, "What is the weather?");
    assert!(matches!(
        sent.outcome,
        Some(wire::assist_sent::Outcome::Refused(_))
    ));
}

#[test]
fn a_detached_send_answers_at_once_and_ends_as_events() {
    let sample = mocked();
    let session = sample.start("");
    let sent = match sample
        .assist(Ask::Send(wire::AssistSendRequest {
            session_id: session,
            text: "hello".to_owned(),
            turn_id: 1,
            detach: true,
            ..wire::AssistSendRequest::default()
        }))
        .expect("a detached send answers")
        .kind
    {
        Some(wire::assist_response::Kind::Sent(sent)) => sent,
        other => panic!("a send answered {other:?}"),
    };
    assert!(sent.outcome.is_none());
    let mut saved = false;
    let mut answer = None;
    for _ in 0..500 {
        match sample.handle.next_event(Duration::from_secs(5)) {
            Ok(Some(wire::Event {
                kind: Some(wire::event::Kind::Assist(event)),
            })) => match event.kind {
                Some(wire::assist_event::Kind::Saved(_)) => saved = true,
                Some(wire::assist_event::Kind::Answer(done)) => {
                    answer = Some(done);
                    break;
                }
                Some(wire::assist_event::Kind::Failed(failed)) => panic!("failed: {failed:?}"),
                _ => {}
            },
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    assert!(saved, "the turn was stored before its answer");
    assert_eq!(
        answer.expect("the answer arrives").text,
        centraid_core::assist::mock::REPLY
    );
}

#[test]
fn a_chat_is_free_the_moment_its_answer_event_arrives() {
    let sample = mocked();
    let session = sample.start("");
    for turn in 1..=40u64 {
        let detached = turn * 2 - 1;
        match sample
            .assist(Ask::Send(wire::AssistSendRequest {
                session_id: session,
                text: "hello".to_owned(),
                turn_id: detached,
                detach: true,
                ..wire::AssistSendRequest::default()
            }))
            .expect("a detached send answers")
            .kind
        {
            Some(wire::assist_response::Kind::Sent(_)) => {}
            other => panic!("a send answered {other:?}"),
        }
        loop {
            match sample.handle.next_event(Duration::from_secs(30)) {
                Ok(Some(wire::Event {
                    kind: Some(wire::event::Kind::Assist(event)),
                })) if event.turn_id == detached
                    && matches!(event.kind, Some(wire::assist_event::Kind::Answer(_))) =>
                {
                    break;
                }
                Ok(Some(_)) => {}
                other => panic!("the answer never arrived: {other:?}"),
            }
        }
        let next = sample.send(session, turn * 2, "and again");
        assert_eq!(
            answered(&next).text,
            centraid_core::assist::mock::REPLY,
            "turn {turn}: the chat was still busy when its answer arrived"
        );
    }
}
