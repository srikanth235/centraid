//! Categorizing an uncategorized transaction has a guarded, nullable-category inverse.

mod common;

use centraid_assist::testing::ScriptedModel;
use centraid_core::api_proto as wire;
use centraid_domain::read::{Args, Reader};
use std::sync::Arc;
use wire::assist_request::Kind as Ask;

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

fn confirm(sample: &common::chat::Sample, session_id: u64, pending_id: String) {
    let response = sample
        .assist(Ask::Confirm(wire::AssistConfirmRequest {
            session_id,
            pending_id,
        }))
        .expect("member confirms the write");
    let Some(wire::assist_response::Kind::Settled(settled)) = response.kind else {
        panic!("confirm answered {response:?}");
    };
    assert_eq!(
        settled.outcome,
        wire::AssistSettleOutcome::Applied as i32,
        "{settled:?}"
    );
}

#[test]
fn categorize_then_undo_clears_category_through_the_core_door() {
    let sample = common::chat::sample();
    let account_id = "019a1111-1111-7111-8111-111111111111";
    let category_id = "019a1111-1111-7111-8111-222222222222";
    let txn_id = "019a1111-1111-7111-8111-333333333333";
    for (key, command, input) in [
        (
            "categorize-account",
            "account.add",
            serde_json::json!({"id":account_id,"title":"Undo Test Cash","type":"checking","currency":"USD"}),
        ),
        (
            "categorize-category",
            "category.add",
            serde_json::json!({"id":category_id,"title":"Undo Test Groceries"}),
        ),
        (
            "categorize-transaction",
            "txn.add",
            serde_json::json!({"id":txn_id,"account_id":account_id,"posted_on":"2026-11-28","amount_minor":-1250,"title":"Undo Test Purchase"}),
        ),
    ] {
        let outcome = sample
            .handle
            .command(command, &input, key)
            .unwrap_or_else(|error| panic!("{command} executes: {error}"));
        assert_eq!(
            outcome.status,
            centraid_core::CommandStatus::Executed,
            "{command}: {outcome:?}"
        );
    }

    let script = [
        common::chat::step("find the transaction", "find", &[("kind", "transaction")]),
        common::chat::step(
            "categorize it",
            "do",
            &[
                ("verb", "categorize"),
                ("rows", "@1"),
                ("args", "category: Undo Test Groceries"),
            ],
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("");

    let categorized = sample.send(
        session_id,
        1,
        "Categorize the purchase as Undo Test Groceries.",
    );
    confirm(&sample, session_id, pending(&categorized));
    let categorized_rows = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::TXN_BY_CATEGORY,
            &Args::new().text("category", category_id),
        )
        .expect("typed category read succeeds");
    assert_eq!(categorized_rows.rows.len(), 1, "categorization committed");

    let undo_model = Arc::new(ScriptedModel::new(
        common::chat::step("undo that categorization", "do", &[("verb", "undo")])
            .into_iter()
            .collect::<Vec<_>>(),
    ));
    sample.install(Arc::clone(&undo_model) as Arc<dyn centraid_assist::Model>);
    let undo = sample.send(session_id, 2, "Undo that categorization.");
    confirm(&sample, session_id, pending(&undo));
    let after_undo = Reader::open(sample.vault_path())
        .expect("reader reopens after Undo")
        .run(
            &centraid_domain::apps::money::TXN_BY_CATEGORY,
            &Args::new().text("category", category_id),
        )
        .expect("typed category read after Undo succeeds");
    assert!(
        after_undo.rows.is_empty(),
        "the nullable `category_id: null` inverse removes the category link"
    );
    let transaction = Reader::open(sample.vault_path())
        .expect("reader opens for transaction check")
        .run(
            &centraid_domain::apps::money::TXN_BY_ID,
            &Args::new().text("id", txn_id),
        )
        .expect("typed transaction read succeeds");
    assert_eq!(
        transaction.rows.len(),
        1,
        "Undo leaves the transaction live"
    );
}

#[test]
fn categorize_then_undo_restores_every_split_part_through_the_core_door() {
    let sample = common::chat::sample();
    let account_id = "019a1111-1111-7111-8111-444444444444";
    let first_category = "019a1111-1111-7111-8111-555555555555";
    let second_category = "019a1111-1111-7111-8111-666666666666";
    let target_category = "019a1111-1111-7111-8111-777777777777";
    let txn_id = "019a1111-1111-7111-8111-888888888888";
    for (key, command, input) in [
        (
            "split-categorize-account",
            "account.add",
            serde_json::json!({"id":account_id,"title":"Split Undo Cash","type":"checking","currency":"USD"}),
        ),
        (
            "split-categorize-first-category",
            "category.add",
            serde_json::json!({"id":first_category,"title":"Split Food"}),
        ),
        (
            "split-categorize-second-category",
            "category.add",
            serde_json::json!({"id":second_category,"title":"Split Transit"}),
        ),
        (
            "split-categorize-target-category",
            "category.add",
            serde_json::json!({"id":target_category,"title":"Split Target"}),
        ),
        (
            "split-categorize-transaction",
            "txn.add",
            serde_json::json!({
                "id":txn_id,
                "account_id":account_id,
                "posted_on":"2026-11-28",
                "amount_minor":-1250,
                "title":"Undo Split Purchase",
                "splits":[
                    {"category_id":first_category,"amount_minor":-700,"memo":"lunch"},
                    {"category_id":second_category,"amount_minor":-550,"memo":null}
                ]
            }),
        ),
    ] {
        let outcome = sample
            .handle
            .command(command, &input, key)
            .unwrap_or_else(|error| panic!("{command} executes: {error}"));
        assert_eq!(
            outcome.status,
            centraid_core::CommandStatus::Executed,
            "{command}: {outcome:?}"
        );
    }

    let script = [
        common::chat::step(
            "find the split transaction",
            "find",
            &[("kind", "transaction"), ("text", "Undo Split Purchase")],
        ),
        common::chat::step(
            "categorize it",
            "do",
            &[
                ("verb", "categorize"),
                ("rows", "@1"),
                ("args", "category: Split Target"),
            ],
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let model = Arc::new(ScriptedModel::new(script));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("");

    let categorized = sample.send(
        session_id,
        1,
        "Categorize Undo Split Purchase as Split Target.",
    );
    confirm(&sample, session_id, pending(&categorized));
    let collapsed = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::money::TXN_SPLITS,
            &Args::new().text("txn", txn_id),
        )
        .expect("typed split read succeeds after categorize");
    assert_eq!(
        collapsed.rows.len(),
        1,
        "categorization files all parts as one"
    );
    assert_eq!(collapsed.rows[0].category_id, target_category);
    assert_eq!(collapsed.rows[0].amount_minor, -1250);

    let undo_model = Arc::new(ScriptedModel::new(
        common::chat::step("undo that categorization", "do", &[("verb", "undo")])
            .into_iter()
            .collect::<Vec<_>>(),
    ));
    sample.install(Arc::clone(&undo_model) as Arc<dyn centraid_assist::Model>);
    let undo = sample.send(session_id, 2, "Undo that categorization.");
    confirm(&sample, session_id, pending(&undo));
    let restored = Reader::open(sample.vault_path())
        .expect("reader reopens after Undo")
        .run(
            &centraid_domain::apps::money::TXN_SPLITS,
            &Args::new().text("txn", txn_id),
        )
        .expect("typed split read succeeds after Undo");
    assert_eq!(restored.rows.len(), 2, "Undo restores both split parts");
    assert_eq!(restored.rows[0].category_id, first_category);
    assert_eq!(restored.rows[0].amount_minor, -700);
    assert_eq!(restored.rows[0].memo.as_deref(), Some("lunch"));
    assert_eq!(restored.rows[1].category_id, second_category);
    assert_eq!(restored.rows[1].amount_minor, -550);
    assert_eq!(restored.rows[1].memo, None);
}
