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
    let settled = settle(
        s,
        wire::assist_request::Kind::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id: pending.pending_id.clone(),
        }),
    );
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::Applied as i32,
        "{settled:?}"
    );
    settled
}
fn settle(s: &Sample, request: wire::assist_request::Kind) -> wire::AssistSettled {
    match s.assist(request).unwrap().kind {
        Some(wire::assist_response::Kind::Settled(settled)) => settled,
        other => panic!("expected settlement: {other:?}"),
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
    let _model = install(&sample, &[r#"do(task.add(title='Buy tea'))"#, "UNDO()"]);
    let id = sample.start("reminders");
    let first = sample.send(id, 1, "Add a task titled Buy tea");
    let staged = answer(&first).pending.as_ref().unwrap();
    assert!(staged.ready);
    assert!(staged.steps[0].changes.contains("Buy tea"), "{staged:?}");
    assert_eq!(title_count(&sample, "Buy tea"), 0);

    let revised = sample
        .assist(wire::assist_request::Kind::ChipTap(
            wire::AssistChipTapRequest {
                session_id: id,
                turn_id: 2,
                chip_id: String::new(),
                tz: "UTC".into(),
                field_name: "title".into(),
                value: "Buy coffee".into(),
            },
        ))
        .unwrap();
    let Some(wire::assist_response::Kind::Sent(revised)) = revised.kind else {
        panic!("expected Sent");
    };
    let proposal = answer(&revised).pending.as_ref().unwrap();
    assert!(proposal.ready);
    assert!(
        proposal.steps[0].changes.contains("Buy coffee"),
        "{proposal:?}"
    );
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
                thread_id: first.thread_id,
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
fn checklist_reads_past_the_card_excerpt_without_expanding_the_card() {
    let s = common::chat::sample();
    let q = centraid_domain::chat_dialect::select_where("*", "notes", "about('Packing list')");
    install(&s, &[&q]);
    let id = s.start("notes");
    let body = format!("{}- [ ] Passport", "- [x] Socks\n".repeat(60));
    s.handle
        .command(
            "note.create",
            &serde_json::json!({"title":"Packing list", "body":body}),
            "long-packing-list",
        )
        .unwrap();
    let sent = s.send(id, 1, "What do I still need to pack?");
    let reply = answer(&sent);
    assert_eq!(reply.cards.len(), 1);
    assert!(!reply.cards[0].subtitle.contains("Passport"));
}

#[test]
fn filtered_keyset_survives_insertion_and_scopes_exclusions() {
    let s = common::chat::sample();
    let q1 = centraid_domain::chat_dialect::select_where("*", "notes", "about('Orchard')");
    let q2 = centraid_domain::chat_dialect::select_where("*", "notes", "about('Orchard')");
    let q3 = centraid_domain::chat_dialect::select_where("count(*)", "notes", "about('Orchard')");
    let m = install(&s, &[&q1, &q2, &q3]);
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
                field_name: String::new(),
                value: String::new(),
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
    let narrowed = s.send(id, 3, "Show those Orchard notes again");
    assert!(!answer(&narrowed).cards.is_empty());
    let count = s.send(id, 4, "How many Orchard notes do I have?");
    assert!(answer(&count).text.contains("9 notes"), "{count:?}");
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
    let q1 = centraid_domain::chat_dialect::select_where(
        "*",
        "transactions",
        "about('Perfume') AND during('2026-03-02')",
    );
    let q2 = centraid_domain::chat_dialect::select_where(
        "sum(amount)",
        "transactions",
        "about('Perfume') AND during('2026-03-02')",
    );
    let q3 = centraid_domain::chat_dialect::select_where(
        "avg(amount)",
        "transactions",
        "about('Perfume') AND during('2026-03-02')",
    );
    install(&s, &[&q1, &q2, &q3]);
    let id = s.start("money");
    assert_eq!(
        answer(&s.send(id, 1, "Find all Perfume receipt transactions on 2026-03-02"))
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
    let q1 = centraid_domain::chat_dialect::select_where("*", "transactions", "about('Window')");
    let q2 = centraid_domain::chat_dialect::select_where(
        "sum(amount)",
        "transactions",
        "about('Window')",
    );
    install(&s, &[&q1, &q2]);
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
    let q = centraid_domain::chat_dialect::select_cols("*", "daily_figures");
    install(&s, &[&q]);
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
    let q1 = centraid_domain::chat_dialect::select_where("*", "notes", "about('Compass')");
    let q2 = centraid_domain::chat_dialect::select_where("count(*)", "notes", "about('Compass')");
    let model = install(&s, &[&q1, &q2]);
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
    let thread = s
        .handle
        .with_vault(|v| Ok(v.chat_thread(&first.thread_id)?.unwrap()))
        .unwrap();
    let combined_history: String = thread
        .messages
        .iter()
        .map(|m| m.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(combined_history.matches("PineMarker").count(), 1);
    assert!(model.prompts.lock().unwrap()[1].contains("PREV:"));
}

#[test]
fn unified_proposal_card_incomplete_pill_edit_to_ready_and_confirm() {
    let s = common::chat::sample();
    install(&s, &["do(task.add(due=at('tomorrow')))"]);
    let id = s.start("reminders");

    let first = s.send(id, 1, "Add a reminder");
    let incomplete = answer(&first)
        .pending
        .as_ref()
        .expect("incomplete proposal emits AssistPending");
    assert!(!incomplete.ready);
    assert_eq!(incomplete.op, "task.add");
    assert!(
        incomplete
            .fields
            .iter()
            .any(|f| f.name == "title" && f.missing)
    );

    let filled = s
        .assist(wire::assist_request::Kind::ChipTap(
            wire::AssistChipTapRequest {
                session_id: id,
                turn_id: 2,
                chip_id: String::new(),
                tz: "UTC".into(),
                field_name: "title".into(),
                value: "Water plants".into(),
            },
        ))
        .unwrap();
    let Some(wire::assist_response::Kind::Sent(sent)) = filled.kind else {
        panic!("expected Sent");
    };
    let ready = answer(&sent)
        .pending
        .as_ref()
        .expect("ready proposal emitted after 0-ms pill edit");
    assert!(ready.ready);
    assert_eq!(title_count(&s, "Water plants"), 0);

    confirm(&s, id, ready);
    assert_eq!(title_count(&s, "Water plants"), 1);
}

#[test]
fn composable_bulk_do_find_calc_find_chat_find_and_open_locker_wall() {
    let s = common::chat::sample();
    let account = s
        .handle
        .command(
            "account.add",
            &serde_json::json!({"title":"Wallet","type":"checking","currency":"USD"}),
            "acct-composable",
        )
        .unwrap();
    let acct_id = &account.output["id"];
    for (idx, amount) in [1200, 1800].into_iter().enumerate() {
        s.handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": acct_id,
                    "posted_on": "2026-03-02",
                    "amount_minor": amount,
                    "title": format!("Coffee {idx}")
                }),
                &format!("txn-composable-{idx}"),
            )
            .unwrap();
    }
    for i in 1..=3 {
        s.handle
            .command(
                "task.add",
                &serde_json::json!({"title": format!("Overdue {i}"), "due": "2026-01-01"}),
                &format!("task-overdue-{i}"),
            )
            .unwrap();
    }

    let bulk_do = format!(
        "do(task.complete(id={}))",
        centraid_domain::chat_dialect::subquery_ids(
            "tasks",
            Some("about('Overdue') AND status = 'open'")
        )
    );
    let coffee_sum = centraid_domain::chat_dialect::select_where(
        "sum(amount)",
        "transactions",
        "about('Coffee') AND during('2026-03-02')",
    );
    install(
        &s,
        &[&bulk_do, &coffee_sum, "CHAT()", r#"OPEN("locker.wall")"#],
    );
    let id = s.start("");

    let bulk = s.send(id, 1, "Complete all my open tasks");
    let pending = answer(&bulk)
        .pending
        .as_ref()
        .expect("bulk proposal parked");
    assert!(pending.ready);
    assert_eq!(pending.steps.len(), 3);
    confirm(&s, id, pending);

    let total = s.send(id, 2, "How much did I spend on Coffee on 2026-03-02?");
    assert!(answer(&total).text.contains("$30.00"), "{total:?}");

    let chatted = s.send(id, 3, "Summarize that briefly");
    assert_eq!(answer(&chatted).text, "A short answer.");

    let locker = s.send(id, 4, "Show my passwords");
    let locker_ans = answer(&locker);
    assert_eq!(
        locker_ans.guide.as_ref().map(|g| g.id.as_str()),
        Some("locker.wall")
    );
    assert!(locker_ans.pending.is_none());
}

#[test]
fn stale_cancelled_and_replayed_chat_actions_only_affect_confirmed_reminders() {
    use centraid_domain::{
        apps::reminders,
        read::{Args, Reader},
    };
    use serde_json::json;
    use wire::AssistSettleOutcome as O;
    use wire::assist_request::Kind;

    let s = common::chat::sample();
    let add = |n| {
        common::command(
            &s.handle,
            "task.add",
            &json!({"title":format!("Harborrun {n}"),"due":"2026-01-01"}),
            &format!("task-{n}"),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let a = add(1);
    let b = add(2);
    let status = |id: &str| {
        Reader::open(s.handle.path())
            .unwrap()
            .run(&reminders::BY_ID, &Args::new().text("id", id))
            .unwrap()
            .rows
            .remove(0)
            .status
    };
    let decision = format!(
        "do(task.complete(id={}))",
        centraid_domain::chat_dialect::subquery_ids(
            "tasks",
            Some("about('Harborrun') AND status = 'open'")
        )
    );
    install(&s, &[&decision, &decision, &decision, "UNDO()"]);
    let session_id = s.start("");
    let propose = |turn| {
        let sent = s.send(session_id, turn, "Complete all my open Harborrun tasks");
        let pending = answer(&sent)
            .pending
            .clone()
            .expect("review before writing");
        assert!(pending.ready);
        pending
    };
    let try_confirm = |pending: &wire::AssistPending| {
        settle(
            &s,
            Kind::Confirm(wire::AssistConfirmRequest {
                session_id,
                pending_id: pending.pending_id.clone(),
            }),
        )
        .outcome
    };
    let one = propose(1);
    assert_eq!(one.steps.len(), 2);
    common::command(
        &s.handle,
        "task.edit",
        &json!({"id":b,"description":"Updated from another screen"}),
        "outside-edit",
    );
    assert_eq!(try_confirm(&one), O::Stale as i32);
    assert_eq!(status(&a), "open");
    assert_eq!(status(&b), "open");
    let two = propose(2);
    assert_eq!(
        settle(
            &s,
            Kind::Dismiss(wire::AssistDismissRequest {
                session_id,
                pending_id: two.pending_id.clone()
            })
        )
        .outcome,
        O::Dismissed as i32
    );
    assert_eq!(try_confirm(&two), O::NothingWaiting as i32);
    assert_eq!(status(&a), "open");
    assert_eq!(status(&b), "open");
    let confirmed = propose(3);
    assert_eq!(confirmed.steps.len(), 2);
    let later = add(3);
    confirm(&s, session_id, &confirmed);
    assert_eq!(try_confirm(&confirmed), O::NothingWaiting as i32);
    assert_eq!(status(&a), "done");
    assert_eq!(status(&b), "done");
    assert_eq!(status(&later), "open");
    let undo = s.send(session_id, 4, "Undo the last completion");
    let reverse = answer(&undo).pending.as_ref().unwrap();
    confirm(&s, session_id, reverse);
    assert_eq!(status(&a), "open");
    assert_eq!(status(&b), "open");
    assert_eq!(status(&later), "open");
}

#[test]
fn reopened_thread_show_more_chip_appends_next_page() {
    let s = common::chat::sample();
    for i in 1..=8 {
        s.handle
            .command(
                "task.add",
                &serde_json::json!({"title": format!("Paged task {i}")}),
                &format!("paged-task-{i}"),
            )
            .unwrap();
    }
    let paged = centraid_domain::chat_dialect::select_where(
        "*",
        "tasks",
        "about('Paged task') AND status = 'open'",
    );
    install(&s, &[&paged]);
    let session1 = s.start("");
    let sent = s.send(session1, 1, "What tasks are open?");
    let first_ans = answer(&sent);
    assert_eq!(first_ans.cards.len(), 6);
    assert_eq!(first_ans.chips.len(), 1);
    let chip_id = first_ans.chips[0].id.clone();
    let thread_id = sent.thread_id.clone();

    let opened = s
        .assist(wire::assist_request::Kind::Start(
            wire::AssistStartRequest {
                thread_id: thread_id.clone(),
                ..Default::default()
            },
        ))
        .unwrap();
    let Some(wire::assist_response::Kind::Started(opened)) = opened.kind else {
        panic!("reopen")
    };
    let tap_resp = s
        .assist(wire::assist_request::Kind::ChipTap(
            wire::AssistChipTapRequest {
                session_id: opened.session_id,
                turn_id: 1,
                chip_id,
                tz: "UTC".to_owned(),
                field_name: String::new(),
                value: String::new(),
            },
        ))
        .unwrap();
    let Some(wire::assist_response::Kind::Sent(next_sent)) = tap_resp.kind else {
        panic!("expected chip tap answer");
    };
    let next_ans = answer(&next_sent);
    assert_eq!(next_ans.cards.len(), 2);
    assert!(next_ans.chips.is_empty());

    let resumed = s
        .handle
        .with_vault(|v| Ok(v.resume_thread(&thread_id)?))
        .unwrap()
        .unwrap();
    assert!(
        centraid_core::assist::store::stored_show_more_chip(resumed.turn_context.as_deref(), 8)
            .is_none()
    );
}

#[test]
fn a_category_is_found_by_its_key_as_well_as_its_title() {
    let s = common::chat::sample();
    let account = s
        .handle
        .command(
            "account.add",
            &serde_json::json!({"title":"Travel card","type":"checking","currency":"USD"}),
            "account-keys",
        )
        .unwrap();
    for (title, category) in [
        ("Metro pass", "category:transport.transit"),
        ("Lunch", "category:food.dining"),
    ] {
        let row = s
            .handle
            .command(
                "txn.add",
                &serde_json::json!({
                    "account_id": account.output["id"],
                    "posted_on": "2026-03-02",
                    "amount_minor": -450,
                    "title": title,
                    "category_id": category,
                }),
                &format!("txn-{title}"),
            )
            .unwrap();
        assert_eq!(
            row.status,
            centraid_core::CommandStatus::Executed,
            "{row:?}"
        );
    }
    let about = centraid_domain::chat_dialect::select_where(
        "*",
        "transactions",
        "about('transport') AND during('2026-03-02')",
    );
    let column = centraid_domain::chat_dialect::select_where(
        "*",
        "transactions",
        "category = 'transport' AND during('2026-03-02')",
    );
    install(&s, &[&about, &column]);
    let id = s.start("money");
    for (turn, question) in [
        (1, "Any transport payments on 2026-03-02?"),
        (2, "Filed under transport on 2026-03-02?"),
    ] {
        let sent = s.send(id, turn, question);
        let cards = &answer(&sent).cards;
        assert_eq!(cards.len(), 1, "{sent:?}");
        assert_eq!(cards[0].title, "Metro pass", "{sent:?}");
    }
}
