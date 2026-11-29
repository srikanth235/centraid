//! Today's measurements stay visible as in-progress and do not enter completed-day aggregates.

mod common;

use centraid_assist::testing::ScriptedModel;
use centraid_core::api_proto as wire;
use centraid_domain::read::{Args, Reader};
use std::sync::Arc;

#[test]
fn today_is_labelled_in_progress_and_excluded_from_completed_day_average() {
    let sample = common::chat::sample();
    let owner = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(&centraid_domain::apps::people::SELF_ID, &Args::new())
        .expect("self id reads")
        .rows
        .into_iter()
        .next()
        .expect("founded vault has a member")
        .0;
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date();
    let yesterday = today
        .checked_sub(jiff::Span::new().days(1))
        .expect("yesterday is representable");
    for (day, value) in [(yesterday, 2000.0), (today, 9000.0)] {
        let day = day.to_string();
        common::command(
            &sample.handle,
            "measurement.log",
            &serde_json::json!({
                "person_id": &owner,
                "id": format!("{day}:steps"),
                "value": value
            }),
            &format!("health-today-seed-{day}"),
        );
    }

    let inspect = Arc::new(ScriptedModel::new(
        [
            common::chat::step(
                "find today's daily figures",
                "find",
                &[
                    ("kind", "daily figure"),
                    ("when", r#"{"unit":"day","rel":0}"#),
                ],
            ),
            common::chat::step("answer with today's row", "answer", &[("rows", "@1")]),
        ]
        .into_iter()
        .flatten(),
    ));
    sample.install(Arc::clone(&inspect) as Arc<dyn centraid_assist::Model>);
    let session_id = sample.start("health");
    let found = sample.send(session_id, 1, "Show today's steps.");
    let Some(wire::assist_sent::Outcome::Answered(_answer)) = found.outcome else {
        panic!(
            "today is readable: {found:?}; prompts={:#?}",
            inspect.prompts()
        );
    };
    assert!(
        inspect
            .prompts()
            .iter()
            .any(|prompt| prompt.contains("in progress")),
        "the model sees the today's row as in progress: {:#?}",
        inspect.prompts()
    );

    let aggregate = Arc::new(ScriptedModel::new(
        [
            common::chat::step(
                "average completed daily steps",
                "compute",
                &[
                    ("op", "avg"),
                    ("kind", "daily figure"),
                    ("field", "value"),
                    ("where", "metric = steps"),
                ],
            ),
            common::chat::step(
                "answer with the completed-day average",
                "answer",
                &[("value", "@3")],
            ),
        ]
        .into_iter()
        .flatten(),
    ));
    sample.install(Arc::clone(&aggregate) as Arc<dyn centraid_assist::Model>);
    let averaged = sample.send(session_id, 2, "Average completed daily steps.");
    let Some(wire::assist_sent::Outcome::Answered(answer)) = averaged.outcome else {
        panic!(
            "completed-day average is readable: {averaged:?}; prompts={:#?}",
            aggregate.prompts()
        );
    };
    assert!(
        answer.text.contains("2000"),
        "today must not enter the average: {answer:?}"
    );

    let explicit_today = Arc::new(ScriptedModel::new(
        [
            common::chat::step(
                "sum today's steps so far",
                "compute",
                &[
                    ("op", "sum"),
                    ("kind", "daily figure"),
                    ("field", "value"),
                    ("where", "metric = steps"),
                    ("when", r#"{"unit":"day","rel":0}"#),
                ],
            ),
            common::chat::step(
                "answer with today's total so far",
                "answer",
                &[("value", "@4")],
            ),
        ]
        .into_iter()
        .flatten(),
    ));
    sample.install(Arc::clone(&explicit_today) as Arc<dyn centraid_assist::Model>);
    let today_sum = sample.send(session_id, 3, "Sum today's steps so far.");
    let Some(wire::assist_sent::Outcome::Answered(answer)) = today_sum.outcome else {
        panic!(
            "explicit Today aggregate is available: {today_sum:?}; prompts={:#?}",
            explicit_today.prompts()
        );
    };
    assert!(answer.text.contains("9000"), "{answer:?}");
    assert!(
        explicit_today
            .prompts()
            .iter()
            .any(|prompt| prompt.contains("includes today's in-progress figures")),
        "the explicit Today aggregate is labelled in the model context: {:#?}",
        explicit_today.prompts()
    );

    let today_read = Reader::open(sample.vault_path())
        .expect("reader opens after session reads")
        .run(
            &centraid_domain::apps::health::DAY_TOTALS,
            &Args::new()
                .text("person", &owner)
                .text("day", today.to_string()),
        )
        .expect("today totals read")
        .rows;
    assert!(
        today_read
            .iter()
            .any(|row| row.metric == "steps" && row.value == 9000.0)
    );
}
