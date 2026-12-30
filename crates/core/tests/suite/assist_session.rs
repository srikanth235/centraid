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
            "CHAT()"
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
fn session_saves_turn_context_and_reopens_thread() {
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
        }))
        .expect("thread reopens");
    let Some(wire::assist_response::Kind::Started(started)) = reopened.kind else {
        panic!("expected Started, got {:?}", reopened.kind);
    };
    assert_eq!(started.thread_id, sent.thread_id);
    assert_eq!(started.scope_app, "reminders");
}

/// Proposes a reminder first, then only talks.
struct ProposesOnce(std::sync::atomic::AtomicBool);

impl Model for ProposesOnce {
    fn generate(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        if request.gbnf_grammar.is_some() && !self.0.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return Ok(GenerateOutput {
                text: "do(task.add(title='Buy lemons'))".to_owned(),
                decision_prob: Some(0.99),
                tokens_generated: 1,
            });
        }
        ChatModel.generate(request, on_token)
    }

    fn has_vision(&self) -> bool {
        true
    }

    fn has_adapter(&self) -> bool {
        true
    }
}

#[test]
fn a_new_answer_dismisses_the_waiting_card_and_is_shown() {
    let sample = common::chat::sample();
    sample.install(Arc::new(ProposesOnce(false.into())));
    let session = sample.start("");
    let answered = |sent: wire::AssistSent| match sent.outcome {
        Some(wire::assist_sent::Outcome::Answered(answer)) => answer,
        other => panic!("expected an answer, got {other:?}"),
    };

    let first = answered(sample.send(session, 1, "add a reminder to buy lemons"));
    let waiting = first.pending.expect("a card waits");

    let second = answered(sample.send(session, 2, "hello"));
    assert_eq!(second.text, "Hello there.");
    assert!(second.pending.is_none());

    let settled = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id: session,
            pending_id: waiting.pending_id,
            left_out: Vec::new(),
        }))
        .expect("a late tap is answered");
    let Some(wire::assist_response::Kind::Settled(settled)) = settled.kind else {
        panic!("expected Settled, got {:?}", settled.kind);
    };
    assert_eq!(settled.outcome(), wire::AssistSettleOutcome::NothingWaiting);
}

#[test]
fn session_locker_scope_is_rejected_on_start_and_suggest() {
    let sample = common::chat::sample();
    assert!(
        sample
            .assist(Ask::Start(wire::AssistStartRequest {
                app: "locker".to_owned(),
                thread_id: String::new(),
            }))
            .is_err()
    );
    assert!(
        sample
            .assist(Ask::Suggest(wire::AssistSuggestRequest {
                app: "locker".to_owned(),
                ..Default::default()
            }))
            .is_err()
    );
}

const NOW: i64 = 1_795_687_200_000;

fn clocked_phone() -> (tempfile::TempDir, centraid_core::Handle, String) {
    use centraid_vault::clock::{FixedClock, SeededIds};
    let dir = tempfile::tempdir().expect("a directory");
    let handle = common::phone_with(dir.path(), |config| {
        config.with_clock(
            Arc::new(FixedClock::at(NOW)),
            Arc::new(SeededIds::new("starters")),
        )
    });
    let day = centraid_vault::clock::format_iso_ms(NOW)[..10].to_owned();
    (dir, handle, day)
}

fn starters(handle: &centraid_core::Handle) -> Vec<wire::AssistStarter> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Assist(wire::AssistRequest {
                kind: Some(Ask::Suggest(wire::AssistSuggestRequest {
                    zone: "UTC".to_owned(),
                    ..Default::default()
                })),
            })),
        })
        .expect("suggestions answer");
    let Some(wire::response::Kind::Assist(assist)) = answer.kind else {
        panic!("expected an assist answer");
    };
    let Some(wire::assist_response::Kind::Suggestions(suggestions)) = assist.kind else {
        panic!("expected suggestions");
    };
    suggestions.starters
}

fn tap(handle: &centraid_core::Handle, question: &str) -> wire::assist_sent::Outcome {
    handle.assist().use_mock_model();
    let ask = |kind| {
        centraid_core::assist::answer(handle, &wire::AssistRequest { kind: Some(kind) })
            .unwrap()
            .kind
            .unwrap()
    };
    let wire::assist_response::Kind::Started(start) =
        ask(Ask::Start(wire::AssistStartRequest::default()))
    else {
        panic!("expected a new session")
    };
    let wire::assist_response::Kind::Sent(sent) = ask(Ask::Send(wire::AssistSendRequest {
        session_id: start.session_id,
        turn_id: 1,
        text: question.to_owned(),
        tz: "UTC".into(),
        starter: true,
        ..Default::default()
    })) else {
        panic!("expected a reply")
    };
    sent.outcome.unwrap()
}

/// How many statements the starters ran, counted by the connection.
fn statements_run(handle: &centraid_core::Handle) -> usize {
    use centraid_vault::rusqlite::trace::{TraceEvent, TraceEventCodes};
    use centraid_vault::rusqlite::{Connection, OpenFlags};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("the vault's path");
    let mut connection =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("a reader");
    let seen = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&seen);
    let _ = connection.trace_v2(
        TraceEventCodes::SQLITE_TRACE_STMT,
        Some(move |event: TraceEvent<'_>| {
            if matches!(event, TraceEvent::Stmt(..)) {
                counted.fetch_add(1, Ordering::Relaxed);
            }
        }),
    );
    let _ = centraid_core::assist::starters::starters(
        &connection,
        NOW,
        "UTC",
        false,
        &std::collections::BTreeSet::new(),
    );
    let _ = connection.trace_v2(TraceEventCodes::empty(), None::<fn(TraceEvent<'_>)>);
    seen.load(Ordering::Relaxed)
}

#[test]
fn an_empty_vault_opens_chat_with_four_general_questions_and_never_locker() {
    let (_dir, handle, _) = clocked_phone();
    let opened = starters(&handle);
    assert_eq!(opened.len(), 4);
    for starter in &opened {
        assert_eq!(starter.title, starter.question);
        assert!(!starter.meta.is_empty() && !starter.app.is_empty());
        assert_ne!(starter.app, "locker");
        let answer = tap(&handle, &starter.question);
        assert!(
            matches!(&answer, wire::assist_sent::Outcome::Answered(a) if a.pending.is_none()),
            "{answer:?}"
        );
    }
    assert!(
        statements_run(&handle) <= 6,
        "bounded statements, however full the vault"
    );
    assert!(matches!(
        tap(&handle, "Tell me about a removed event"),
        wire::assist_sent::Outcome::Refused(_)
    ));
}

#[test]
fn hidden_calendars_do_not_surface_in_chat_starters() {
    let (_dir, handle, day) = clocked_phone();
    common::command(
        &handle,
        "event.propose",
        &serde_json::json!({"title":"Lunch with Ana","starts":format!("{day}T15:30:00.000Z"),"timing":"zoned","zone":"UTC"}),
        "lunch",
    );
    let visible = || {
        starters(&handle)
            .iter()
            .any(|row| row.title == "Lunch with Ana")
    };
    let hide = |ids: &[&str]| {
        centraid_core::rooms::RoomCtx::device_core_write(
            &*handle,
            "view.calendar.hidden",
            Some(&serde_json::json!({"v":1, "hidden":ids}).to_string()),
        )
        .unwrap();
    };
    assert!(visible());
    hide(&[centraid_vault::model::DEFAULT_CALENDAR_ID]);
    assert!(!visible());
    hide(&[]);
    assert!(visible());
}

#[test]
fn starters_are_what_the_vault_holds_today_then_the_general_questions() {
    let (_dir, handle, day) = clocked_phone();
    let run = |name: &str, input: serde_json::Value| {
        common::command(&handle, name, &input, &format!("{name}-{input}"))
    };
    run(
        "task.add",
        serde_json::json!({"title":"Pay rent","due":day}),
    );
    run(
        "task.add",
        serde_json::json!({"title":"Call plumber","due":"2026-01-02"}),
    );
    run(
        "event.propose",
        serde_json::json!({"title":"Lunch with Ana","starts":format!("{day}T15:30:00.000Z"),"timing":"zoned","zone":"UTC"}),
    );
    run(
        "measurement.log",
        serde_json::json!({"day":day,"metric":"sleep_min","value":430}),
    );
    run(
        "measurement.log",
        serde_json::json!({"day":centraid_domain::civil::shift_day(&day, -6).unwrap(),"metric":"sleep_min","value":470}),
    );
    let account = run(
        "account.add",
        serde_json::json!({"title":"Cash","type":"checking","currency":"USD"}),
    );
    let category = run("category.add", serde_json::json!({"title":"Eating out"}));
    let other = run(
        "category.add",
        serde_json::json!({"title":"Eating out extras"}),
    );
    run(
        "txn.add",
        serde_json::json!({"account_id":account["id"],"category_id":category["id"],"posted_on":day,"amount_minor":-1200,"title":"Lunch"}),
    );
    run(
        "txn.add",
        serde_json::json!({"account_id":account["id"],"posted_on":day,"amount_minor":-1100,"title":"Lunch with extras",
            "splits":[{"category_id":category["id"], "amount_minor":-800},{"category_id":other["id"], "amount_minor":-300}]}),
    );
    run(
        "locker.add_item",
        serde_json::json!({"item_id":"01900000-0000-7000-8000-0000000000a1","type":"passport","title":"Passport","fields":[{"label":"Number","kind":"text","value":"X123"}]}),
    );
    let opened = starters(&handle);
    let said: Vec<_> = opened
        .iter()
        .map(|s| (s.title.as_str(), s.meta.as_str(), s.app.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("What’s due today?", "2 reminders", "reminders"),
            ("Lunch with Ana", "Today, 15:30", "calendar"),
            ("How did I sleep?", "Last 7 nights", "health"),
            ("Eating out", "This month", "money"),
        ]
    );
    assert_eq!(opened[1].question, "Tell me about Lunch with Ana");
    assert_eq!(
        opened[3].question,
        "How much did I spend on Eating out this month?"
    );
    assert!(
        statements_run(&handle) <= 6,
        "one bounded statement for each part: {}",
        statements_run(&handle)
    );
    for (card, expected) in
        opened
            .iter()
            .zip(["Pay rent", "Lunch with Ana", "7 hr 30 min", "20.00"])
    {
        let outcome = tap(&handle, &card.question);
        let wire::assist_sent::Outcome::Answered(answer) = &outcome else {
            panic!("{outcome:?}")
        };
        assert!(answer.pending.is_none());
        assert!(
            answer.text.contains(expected)
                || answer.cards.iter().any(|c| {
                    handle
                        .with_vault(|v| {
                            let bytes = centraid_vault::id::parse_id_bytes(&c.id)?;
                            Ok(v.read(|conn| {
                                Ok(conn.query_row(
                                    "SELECT title FROM entity WHERE id = ?1",
                                    [bytes],
                                    |r| r.get::<_, String>(0),
                                )?)
                            })?)
                        })
                        .ok()
                        .as_deref()
                        == Some(expected)
                }),
            "{card:?} {answer:?}"
        );
    }
}

#[test]
fn an_app_with_nothing_is_skipped_and_the_general_questions_fill_its_place() {
    let (_dir, handle, day) = clocked_phone();
    common::command(
        &handle,
        "task.add",
        &serde_json::json!({"title":"Pay rent","due":day}),
        "task",
    );
    let opened = starters(&handle);
    assert_eq!(opened.len(), 4);
    assert_eq!(opened[0].app, "reminders");
    assert_eq!(opened[0].meta, "1 reminder");
    assert!(opened[1..].iter().all(|s| s.title == s.question));
    assert!(opened[1..].iter().all(|s| s.app != "locker"), "{opened:?}");
}
