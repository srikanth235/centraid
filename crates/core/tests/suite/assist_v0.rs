//! End-to-end v0 assistant integration tests over `Handle::call` (`AssistRequest`).

use crate::common;

use std::sync::Arc;

use centraid_assist::model::{GenerateOutput, GenerateRequest, Model, ModelError};
use centraid_core::api_proto as wire;
use wire::assist_request::Kind as Ask;

struct ChatModel;

impl Model for ChatModel {
    fn generate(
        &self,
        _request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        let reply = if _request.gbnf_grammar.is_some() {
            "chat()"
        } else {
            "Hello there."
        };
        on_token(reply);
        Ok(GenerateOutput {
            text: reply.to_owned(),
            decision_prob: Some(0.95),
            tokens_generated: 1,
        })
    }

    fn has_vision(&self) -> bool {
        true
    }

    fn has_adapter(&self) -> bool {
        true
    }
}

#[test]
fn v0_session_saves_turn_context_and_reopens_thread() {
    let sample = common::chat::sample();
    sample.install(Arc::new(ChatModel));
    let session = sample.start("reminders");

    let sent = sample.send(session, 1, "hello");
    assert!(!sent.thread_id.is_empty(), "turn persisted into a thread");
    assert!(matches!(
        sent.outcome,
        Some(wire::assist_sent::Outcome::Answered(_))
    ));

    let reopened = sample
        .assist(Ask::Start(wire::AssistStartRequest {
            app: String::new(),
            thread_id: sent.thread_id.clone(),
            temporary: false,
        }))
        .expect("thread reopens");
    let Some(wire::assist_response::Kind::Started(started)) = reopened.kind else {
        panic!("expected Started, got {:?}", reopened.kind);
    };
    assert_eq!(started.thread_id, sent.thread_id);
    assert_eq!(started.scope_app, "reminders");
}

#[test]
fn v0_locker_scope_is_rejected_on_start_and_suggest() {
    let sample = common::chat::sample();
    assert!(
        sample
            .assist(Ask::Start(wire::AssistStartRequest {
                app: "locker".to_owned(),
                thread_id: String::new(),
                temporary: false,
            }))
            .is_err()
    );
    assert!(
        sample
            .assist(Ask::Suggest(wire::AssistSuggestRequest {
                app: "locker".to_owned(),
            }))
            .is_err()
    );
}

#[test]
fn temporary_conversation_does_not_make_a_thread() {
    let sample = common::chat::sample();
    sample.install(Arc::new(ChatModel));
    let response = sample
        .assist(Ask::Start(wire::AssistStartRequest {
            temporary: true,
            ..Default::default()
        }))
        .unwrap();
    let Some(wire::assist_response::Kind::Started(started)) = response.kind else {
        panic!("no session")
    };
    for turn in 1..=2 {
        let sent = sample.send(started.session_id, turn, "hello");
        assert!(sent.thread_id.is_empty());
        assert!(matches!(
            sent.outcome,
            Some(wire::assist_sent::Outcome::Answered(_))
        ));
    }
    assert!(
        sample
            .handle
            .with_vault(|vault| Ok(vault.chat_threads(1)?.is_empty()))
            .unwrap()
    );
}
