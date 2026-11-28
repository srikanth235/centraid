use centraid_assist::native::{Flags, park::Writes};
use centraid_domain::read::{Args, Reader};
use centraid_nativetools::vaultio::{Handle, SetClock, open_session};
use serde_json::json;

fn assert_ok(response: &serde_json::Value, operation: &str) {
    let text = response["text"].as_str().unwrap_or_default();
    assert!(
        !text.starts_with("error:") && !text.starts_with("I couldn't"),
        "{operation} failed: {response}"
    );
}

#[test]
fn health_measurement_and_workout_patches_match_the_real_vault() {
    let dir = tempfile::tempdir().expect("temporary vault directory");
    let path = dir.path().join("vault.db");
    let _setup = Handle::create(
        &path,
        SetClock::at(1_795_687_200_000),
        "health-park-shadow",
        "Sam Park",
    )
    .expect("scratch vault founds");
    let mut session = open_session(
        &path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session opens");

    let measurement = session.call(
        "create",
        &json!({
            "kind":"daily figure",
            "args":{"date":"2026-11-27","name":"steps","value":8412}
        }),
    );
    assert_ok(&measurement, "measurement.log");
    let drift = session.take_drift();
    assert!(drift.is_empty(), "measurement.log diverged: {drift:#?}");

    drop(session);
    let reader = Reader::open(&path).expect("typed reader opens");
    let owner = reader
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new().text("kind", "person").text("query", "Sam Park"),
        )
        .expect("owner query")
        .rows
        .into_iter()
        .next()
        .expect("owner row");
    let day = Reader::open(&path)
        .expect("typed reader opens after shadow write")
        .run(
            &centraid_domain::apps::health::DAY_TOTALS,
            &Args::new()
                .text("person", &owner.id)
                .text("day", "2026-11-27"),
        )
        .expect("daily totals query")
        .rows;
    assert_eq!(day.len(), 1);
    assert_eq!(day[0].metric, "steps");
    assert_eq!(day[0].value, 8412.0);

    let mut session = open_session(
        &path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session reopens for clear");
    let found = session.call("find", &json!({"kind":"daily figure","text":"steps"}));
    assert_ok(&found, "find daily figure before clear");
    let cleared = session.call("do", &json!({"verb":"delete","rows":"@1"}));
    assert_ok(&cleared, "measurement.clear");
    let drift = session.take_drift();
    assert!(drift.is_empty(), "measurement.clear diverged: {drift:#?}");
    let empty = Reader::open(&path)
        .expect("reader reopens")
        .run(
            &centraid_domain::apps::health::DAY_TOTALS,
            &Args::new()
                .text("person", &owner.id)
                .text("day", "2026-11-27"),
        )
        .expect("daily totals after clear");
    assert!(
        empty.rows.is_empty(),
        "clear left a daily figure: {:?}",
        empty.rows
    );

    drop(session);
    let mut session = open_session(
        &path,
        "2026-11-28T10:30:00".parse().expect("clock parses"),
        "Sam Park",
        Flags {
            writes: Writes::Shadow,
            ..Flags::default()
        },
    )
    .expect("shadow session reopens for workout");
    let workout = session.call(
        "create",
        &json!({
            "kind":"workout",
            "args":{
                "name":"Evening walk",
                "type":"run",
                "date":"2026-11-27T09:30:00.000Z",
                "moving":1800,
                "distance":4200
            }
        }),
    );
    assert_ok(&workout, "workout.log");
    let drift = session.take_drift();
    assert!(drift.is_empty(), "workout.log diverged: {drift:#?}");
    drop(session);
    let title = Reader::open(&path)
        .expect("reader reopens")
        .run(
            &centraid_domain::apps::entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "workout")
                .text("query", "Evening walk"),
        )
        .expect("workout title query")
        .rows;
    assert_eq!(title.len(), 1, "workout was not written: {title:?}");
}
