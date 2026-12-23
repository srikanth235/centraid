use centraid_domain::apps::entity as entity_reads;
use centraid_domain::apps::health as health_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    A_SITTING, clock, command, last, open, phone_at, read, rendered, send, tap, text_change,
};

#[test]
fn editing_a_workout_opens_with_its_stored_values_and_an_untouched_save_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = clock();
    let handle = phone_at(dir.path(), "workout-edit", clock.clone());
    command(
        &handle,
        "follow.health",
        json!({
            "origin": {"ref": "store:seed", "label": "Health"},
            "records": [{"external_id": "store:run", "fields": {
                "kind": "run",
                "starts": "2026-11-26T14:00:00.000Z",
                "ends": "2026-11-26T14:34:00.000Z",
                "moving_s": 2040,
                "distance_m": 5300.0,
            }}],
        }),
        "follow-run",
    );
    let id = read(&handle, &health_reads::WORKOUTS, &Args::new())
        .remove(0)
        .id;
    let head = || {
        read(
            &handle,
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &id),
        )[0]
        .seq
    };
    let before = head();

    let form = open(&handle, &format!("health/workout/{id}/edit"));
    let text = rendered(&form);
    assert!(text.contains("\"Title\" \"Afternoon run\""), "{text}");
    assert!(text.contains("5.3") && text.contains("34"), "{text}");

    send(&handle, &form, tap("form/save"));
    assert_eq!(head(), before, "an untouched save writes nothing");
    let changed = last(send(
        &handle,
        &form,
        text_change("field/notes", 1, "Felt good"),
    ));
    send(&handle, &changed, tap("form/save"));
    assert!(head() > before, "Save writes the edit");
    let kept = read(
        &handle,
        &health_reads::WORKOUT_BY_ID,
        &Args::new().text("id", &id),
    )
    .remove(0);
    assert_eq!(
        kept.title, "Run",
        "the title nobody changed is not rewritten"
    );
    assert_eq!((kept.moving_s, kept.distance_m), (Some(2040), Some(5300.0)));

    clock.advance_ms(A_SITTING);
    let again = open(&handle, &format!("health/workout/{id}/edit"));
    let typed = last(send(
        &handle,
        &again,
        text_change("field/distance", 1, "5.2"),
    ));
    send(&handle, &typed, tap("form/save"));
    let detail = rendered(&open(&handle, &format!("health/workout/{id}")));
    assert!(detail.contains("Afternoon run"), "{detail}");
    let versions = rendered(&open(&handle, &format!("health/workout/{id}/versions")));
    assert!(versions.contains("back \"Afternoon run\""), "{versions}");
    assert!(versions.contains("Changed the distance"), "{versions}");
}

#[test]
fn every_day_figure_says_its_unit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = super::room_support::phone(dir.path(), "day-units");
    let drawn = super::room_support::text(&super::room_support::open(
        &handle,
        "health/day/2026-11-26/edit",
        false,
    ));
    for label in [
        "Sleep (minutes)",
        "Active energy (kcal)",
        "Exercise (minutes)",
        "Resting heart rate (bpm)",
    ] {
        assert!(drawn.contains(label), "{label}: {drawn}");
    }
}
