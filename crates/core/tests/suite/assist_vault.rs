//! Script deterministic model decisions through the public request, a real vault and cold thread resume.
use crate::common;

use centraid_assist::model::{GenerateOutput, GenerateRequest, Model, ModelError};
use centraid_core::api_proto as wire;
use common::chat::Sample;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Script {
    decisions: Mutex<VecDeque<String>>,
    prompts: Mutex<Vec<String>>,
}
impl Model for Script {
    fn has_vision(&self) -> bool {
        true
    }
    fn has_adapter(&self) -> bool {
        true
    }
    fn generate(
        &self,
        request: &GenerateRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        let text = if let Some(grammar) = &request.gbnf_grammar {
            assert!(grammar.contains("root"));
            self.prompts
                .lock()
                .unwrap()
                .push(request.dynamic_prompt.clone());
            self.decisions
                .lock()
                .unwrap()
                .pop_front()
                .expect("expected one scripted model decision")
        } else {
            "A short answer.".into()
        };
        on_token(&text);
        Ok(GenerateOutput {
            text,
            decision_prob: Some(0.99),
            tokens_generated: 1,
        })
    }
}
fn install(sample: &Sample, decisions: &[&str]) -> Arc<Script> {
    let model = Arc::new(Script {
        decisions: Mutex::new(decisions.iter().map(|v| (*v).to_owned()).collect()),
        ..Default::default()
    });
    sample.install(model.clone());
    model
}
fn answer(sent: &wire::AssistSent) -> &wire::AssistAnswer {
    match sent.outcome.as_ref() {
        Some(wire::assist_sent::Outcome::Answered(a)) => a,
        other => panic!("expected answer: {other:?}"),
    }
}
fn confirm(s: &Sample, session_id: u64, pending: &wire::AssistPending) -> wire::AssistSettled {
    match s
        .assist(wire::assist_request::Kind::Confirm(
            wire::AssistConfirmRequest {
                session_id,
                pending_id: pending.pending_id.clone(),
            },
        ))
        .unwrap()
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
        other => panic!("expected confirmation: {other:?}"),
    }
}
fn title_count(s: &Sample, title: &str) -> i64 {
    s.handle
        .with_vault(|v| {
            Ok(v.read(|conn| Ok(centraid_vault::testdoor::live_entities_titled(conn, title)))?)
        })
        .unwrap()
}

#[test]
fn revise_confirm_reopen_and_undo_preserve_the_actual_change() {
    let sample = common::chat::sample();
    let model = install(
        &sample,
        &[
            r#"act [task.add(title="Buy tea")]"#,
            r#"act [task.edit(id=@p0, title="Buy coffee")]"#,
            "act [undo(id=@u0)]",
        ],
    );
    let id = sample.start("reminders");
    let first = sample.send(id, 1, "Add a task titled Buy tea");
    let staged = answer(&first).pending.as_ref().unwrap();
    assert!(staged.steps[0].changes.contains("Buy tea"), "{staged:?}");
    assert_eq!(title_count(&sample, "Buy tea"), 0);
    let revised = sample.send(id, 2, "Actually change that task to Buy coffee");
    let proposal = answer(&revised).pending.as_ref().unwrap();
    assert!(
        proposal.steps[0].changes.contains("Buy coffee"),
        "{proposal:?}"
    );
    assert!(model.prompts.lock().unwrap()[1].contains("@p0"));
    let applied = confirm(&sample, id, proposal);
    assert!(
        applied
            .undo
            .iter()
            .any(|u| u.action == "history.restore_many"),
        "{applied:?}"
    );
    assert_eq!(title_count(&sample, "Buy coffee"), 1);
    assert_eq!(title_count(&sample, "Buy tea"), 0);
    let opened = sample
        .assist(wire::assist_request::Kind::Start(
            wire::AssistStartRequest {
                thread_id: revised.thread_id,
                ..Default::default()
            },
        ))
        .unwrap();
    let Some(wire::assist_response::Kind::Started(opened)) = opened.kind else {
        panic!("reopen")
    };
    let undo = sample.send(opened.session_id, 3, "Undo the reminder I just added");
    let pending = answer(&undo).pending.as_ref().unwrap();
    assert_eq!(title_count(&sample, "Buy coffee"), 1);
    confirm(&sample, opened.session_id, pending);
    assert_eq!(title_count(&sample, "Buy coffee"), 0);
}

#[test]
fn filtered_keyset_survives_insertion_and_scopes_exclusions() {
    let s = common::chat::sample();
    let m = install(
        &s,
        &[
            r#"query [note(title="Orchard")]"#,
            "query [note(within=@s1, exclude=@e1)]",
            "query [aggregate(set=@s2, op=count)]",
        ],
    );
    let id = s.start("notes");
    for i in 0..20 {
        let title = if i < 8 {
            format!("Orchard {i}")
        } else {
            format!("Other {i}")
        };
        assert_eq!(
            s.handle
                .command(
                    "note.create",
                    &serde_json::json!({"title":title,"body":"Old text"}),
                    &format!("seed-note-{i}")
                )
                .unwrap()
                .status,
            centraid_core::CommandStatus::Executed
        );
    }
    let first = s.send(id, 1, "Show the Orchard notes");
    let thread_id = first.thread_id.clone();
    let first = answer(&first);
    assert_eq!(first.cards.len(), 6);
    let previous = first
        .cards
        .iter()
        .map(|c| c.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let chip = &first.chips[0];
    assert_eq!(chip.label, "Show 2 more results");
    s.handle
        .command(
            "note.create",
            &serde_json::json!({"title":"Orchard newest","body":"New text"}),
            "after-page",
        )
        .unwrap();
    let tapped = s
        .assist(wire::assist_request::Kind::ChipTap(
            wire::AssistChipTapRequest {
                session_id: id,
                turn_id: 2,
                chip_id: chip.id.clone(),
                tz: "UTC".into(),
            },
        ))
        .unwrap();
    let Some(wire::assist_response::Kind::Sent(next)) = tapped.kind else {
        panic!("next page")
    };
    let next = answer(&next);
    assert_eq!(next.cards.len(), 2);
    assert!(next.chips.is_empty());
    let saved = s
        .handle
        .with_vault(|v| Ok(v.chat_thread(&thread_id)?.unwrap()))
        .unwrap();
    assert_eq!(saved.messages.last().unwrap().cards.len(), 8);
    assert_eq!(saved.messages.len(), 2);
    assert!(next.cards.iter().all(|c| c.title.starts_with("Orchard")
        && !previous.contains(&c.id)
        && c.title != "Orchard newest"));
    let narrowed = s.send(id, 3, "From those notes, exclude the first result");
    assert!(
        !answer(&narrowed)
            .cards
            .iter()
            .any(|c| c.id == next.cards[0].id)
    );
    let count = s.send(id, 4, "How many notes are left in that filtered set?");
    assert!(answer(&count).text.contains("8 notes"), "{count:?}");
    assert_eq!(m.prompts.lock().unwrap().len(), 3);
}

#[test]
fn totals_and_means_keep_account_currencies_separate() {
    let s = common::chat::sample();
    for (iso, amounts) in [("USD", [100, 300]), ("JPY", [300, 500])] {
        let created = s
            .handle
            .command(
                "account.add",
                &serde_json::json!({"title":iso,"type":"checking","currency":iso}),
                &format!("account-{iso}"),
            )
            .unwrap();
        let id = &created.output["id"];
        for amount in amounts {
            let row=s.handle.command("txn.add",&serde_json::json!({"account_id":id,"posted_on":"2026-03-02","amount_minor":amount,"title":"Perfume receipt"}),&format!("txn-{iso}-{amount}")).unwrap();
            assert_eq!(row.status, centraid_core::CommandStatus::Executed);
        }
    }
    install(
        &s,
        &[
            r#"query [transaction(title="Perfume", posted="2026-03-02")]"#,
            "query [aggregate(set=@s1, op=sum, field=amount)]",
            "query [aggregate(set=@s1, op=avg, field=amount)]",
        ],
    );
    let id = s.start("money");
    assert_eq!(
        answer(&s.send(id, 1, "Find all Perfume receipt transactions"))
            .cards
            .len(),
        4
    );
    let total = s.send(id, 2, "Total their amounts per currency");
    let avg = s.send(id, 3, "Average those amounts per currency");
    for (result, minor_usd, yen) in [(total, 400, 800), (avg, 200, 400)] {
        for (iso, amount, scale) in [("USD", minor_usd, 2), ("JPY", yen, 0)] {
            let formatted = centraid_domain::money::format(
                &centraid_domain::money::Amount::new(amount, iso, scale),
                "en",
            );
            assert!(answer(&result).text.contains(&formatted), "{result:?}");
        }
        assert!(!answer(&result).found_nothing);
    }
}

#[test]
fn a_money_total_that_names_no_date_is_for_this_month_and_says_so() {
    let s = common::chat::sample();
    let today = centraid_vault::clock::format_iso_ms({
        use centraid_vault::clock::Clock as _;
        centraid_vault::clock::SystemClock.now_ms()
    });
    let account = s
        .handle
        .command(
            "account.add",
            &serde_json::json!({"title":"Cash","type":"checking","currency":"USD"}),
            "account-window",
        )
        .unwrap();
    let id = &account.output["id"];
    for (day, amount) in [(&today[..10], 500), ("2026-03-02", 300)] {
        let row = s
            .handle
            .command(
                "txn.add",
                &serde_json::json!({"account_id":id,"posted_on":day,"amount_minor":amount,"title":"Window receipt"}),
                &format!("txn-window-{day}"),
            )
            .unwrap();
        assert_eq!(row.status, centraid_core::CommandStatus::Executed);
    }
    install(
        &s,
        &[
            r#"query [transaction(title="Window")]"#,
            "query [aggregate(set=@s1, op=sum, field=amount)]",
        ],
    );
    let id = s.start("money");
    s.send(id, 1, "Find the Window receipts");
    let total = answer(&s.send(id, 2, "Total them")).text.clone();
    assert!(total.contains("$5.00"), "{total}");
    assert!(!total.contains("$8.00"), "{total}");
    assert!(total.ends_with("this month"), "{total}");
}

#[test]
fn health_reads_like_any_other_app() {
    let s = common::chat::sample();
    s.handle
        .command(
            "measurement.log",
            &serde_json::json!({"day":"2026-12-01","metric":"steps","value":1234}),
            "health-seed",
        )
        .unwrap();
    install(&s, &["query [daily_figure()]"]);
    let id = s.start("");
    let shown = s.send(id, 1, "Show my daily Health figures");
    assert!(
        answer(&shown)
            .cards
            .iter()
            .any(|c| c.subtitle.contains("1234"))
    );
}

#[test]
fn true_count_exceeds_cached_id_limit_and_history_is_recorded_once() {
    let s = common::chat::sample();
    let model = install(
        &s,
        &[
            r#"query [note(title="Compass")]"#,
            "query [aggregate(set=@s1, op=count)]",
        ],
    );
    s.handle
        .with_vault(|v| {
            v.commit(|tx| {
                centraid_vault::testdoor::add_numbered_notes(tx.connection(), "Compass", 1001)?;
                Ok(())
            })?;
            Ok(())
        })
        .unwrap();
    let id = s.start("notes");
    let first = s.send(
        id,
        1,
        "Find all notes containing Compass. Remember PineMarker.",
    );
    assert_eq!(answer(&first).cards.len(), 6);
    let count = s.send(id, 2, "Count that same set of notes");
    assert!(
        answer(&count).text.contains("more than 1000 notes"),
        "{count:?}"
    );
    assert_eq!(
        model.prompts.lock().unwrap()[1]
            .matches("PineMarker")
            .count(),
        1
    );
}
