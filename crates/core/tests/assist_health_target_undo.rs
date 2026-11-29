//! Explicit Health creates hydrate an exact prior measurement and Undo restores its full state.

mod common;

use centraid_assist::testing::ScriptedModel;
use centraid_core::api_proto as wire;
use centraid_domain::read::{Args, Reader};
use std::sync::Arc;
use wire::assist_request::Kind as Ask;

const DAY: &str = "2019-04-07";

fn pending(sent: &wire::AssistSent) -> String {
    let Some(wire::assist_sent::Outcome::Answered(answer)) = &sent.outcome else {
        panic!("turn did not answer: {sent:?}");
    };
    answer
        .pending
        .as_ref()
        .unwrap_or_else(|| panic!("write was not parked: {answer:?}"))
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
        "the Core transaction applies: {settled:?}"
    );
}

#[test]
fn explicit_old_daily_figure_create_and_undo_preserve_full_measurement_state() {
    let sample = common::chat::sample();
    let owner = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(&centraid_domain::apps::people::SELF_ID, &Args::new())
        .expect("self id reads")
        .rows
        .into_iter()
        .next()
        .expect("the founded vault has a member");
    common::command(
        &sample.handle,
        "measurement.log",
        &serde_json::json!({
            "person_id": &owner.0,
            "id": format!("{DAY}:steps"),
            "value": 1000.0
        }),
        "seed-old-hand-entered-measurement",
    );
    let before = Reader::open(sample.vault_path())
        .expect("reader opens after the followed measurement")
        .run(
            &centraid_domain::apps::health::DAY_TOTALS,
            &Args::new().text("person", &owner.0).text("day", DAY),
        )
        .expect("typed daily totals read")
        .rows
        .into_iter()
        .find(|row| row.metric == "steps")
        .expect("seeded steps row exists");
    assert_eq!(before.value, 1000.0);
    assert_eq!(before.stated, None);
    assert_eq!(before.origin_id, None);

    let model = Arc::new(ScriptedModel::new(
        [
            common::chat::step(
                "plan: record the older steps total",
                "create",
                &[
                    ("kind", "daily figure"),
                    ("args", "name: steps\ndate: 2019-04-07\nvalue: 500"),
                ],
            ),
            common::chat::step("plan: answer", "answer", &[("rows", "#1")]),
        ]
        .into_iter()
        .flatten(),
    ));
    sample.install(Arc::clone(&model) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("health");
    let create = sample.send(session_id, 1, "Record 500 steps for April 7, 2019.");
    assert!(
        matches!(
            create.outcome,
            Some(wire::assist_sent::Outcome::Answered(_))
        ),
        "Health write turn failed: {create:?}; prompts={:#?}",
        model.prompts()
    );
    confirm(&sample, session_id, pending(&create));
    let overwritten = Reader::open(sample.vault_path())
        .expect("reader opens after the write")
        .run(
            &centraid_domain::apps::health::DAY_TOTALS,
            &Args::new().text("person", &owner.0).text("day", DAY),
        )
        .expect("typed daily totals read after write")
        .rows
        .into_iter()
        .find(|row| row.metric == "steps")
        .expect("updated steps row exists");
    assert_eq!(overwritten.value, 500.0);

    let undo_model = Arc::new(ScriptedModel::new(
        [
            common::chat::step(
                "plan: undo the Health measurement",
                "do",
                &[("verb", "undo")],
            ),
            common::chat::step("plan: answer", "answer", &[("rows", "#1")]),
        ]
        .into_iter()
        .flatten(),
    ));
    sample.install(Arc::clone(&undo_model) as Arc<dyn centraid_assist::Model>);
    let undo = sample.send(session_id, 2, "Undo that measurement.");
    assert!(
        matches!(undo.outcome, Some(wire::assist_sent::Outcome::Answered(_))),
        "Health Undo turn failed: {undo:?}; prompts={:#?}",
        undo_model.prompts()
    );
    confirm(&sample, session_id, pending(&undo));
    let restored = Reader::open(sample.vault_path())
        .expect("reader reopens after Undo")
        .run(
            &centraid_domain::apps::health::DAY_TOTALS,
            &Args::new().text("person", &owner.0).text("day", DAY),
        )
        .expect("typed daily totals read after Undo")
        .rows
        .into_iter()
        .find(|row| row.metric == "steps")
        .expect("original steps row is restored");
    assert_eq!(restored.value, before.value);
    assert_eq!(restored.stated, before.stated);
    assert_eq!(restored.origin_id, before.origin_id);
}
