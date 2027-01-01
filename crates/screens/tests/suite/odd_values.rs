//! A typed figure nobody can have is refused at its field, and an odd one is asked about before it
//! is saved.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::health as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};

fn error(shown: &wire::RoomShown, name: &str) -> String {
    let Some(wire::room::State::Ready(ready)) = shown.room.as_ref().and_then(|r| r.state.as_ref())
    else {
        panic!("the form is ready");
    };
    ready
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => Some(form),
            _ => None,
        })
        .flat_map(|form| {
            form.fields.iter().chain(
                form.repeats
                    .iter()
                    .flat_map(|repeat| &repeat.rows)
                    .flat_map(|group| &group.fields),
            )
        })
        .find(|field| field.selector_id == format!("field/{name}"))
        .unwrap_or_else(|| panic!("no field {name}: {}", rendered(shown)))
        .error
        .clone()
}

fn owner(handle: &Handle) -> String {
    read(
        handle,
        &centraid_domain::apps::entity::VAULT_INFO,
        &Args::new(),
    )
    .remove(0)
    .self_id
}

fn weights(handle: &Handle) -> Vec<f64> {
    read(
        handle,
        &reads::READINGS_BY_METRIC,
        &Args::new()
            .text("person", owner(handle))
            .text("metric", "weight_kg"),
    )
    .into_iter()
    .map(|row| row.value)
    .collect()
}

fn typed(handle: &Handle, form: &wire::RoomShown, field: &str, value: &str) -> wire::RoomShown {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    send(
        handle,
        form,
        text_change(&format!("field/{field}"), seq, value),
    )
    .shown
    .pop()
    .unwrap_or_else(|| form.clone())
}

#[test]
fn a_weight_far_from_the_last_is_asked_about_and_saved_when_the_member_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "odd-weight");
    command(
        &handle,
        "measurement.add",
        json!({ "metric": "weight_kg", "at": "2026-11-20T07:00:00.000Z", "value": 72.4 }),
        "first",
    );
    let form = open(&handle, "health/reading/new");
    let form = typed(&handle, &form, "value", "250");
    let asked = last(send(&handle, &form, tap("form/save")));
    let text = rendered(&asked);
    assert!(text.contains("Is 250 kg right?"), "{text}");
    assert!(text.contains("Your last weight was 72.4 kg."), "{text}");
    assert_eq!(weights(&handle), [72.4], "nothing is saved while it asks");

    let back = last(send(&handle, &asked, tap("confirm/yes")));
    assert!(rendered(&back).contains("250"), "Change it keeps the text");
    let asked = last(send(&handle, &back, tap("form/save")));
    let dismissed = last(send(
        &handle,
        &asked,
        wire::room_event::Kind::Dismissed(wire::RoomDismissed {}),
    ));
    assert!(rendered(&dismissed).contains("form/save"));
    assert_eq!(
        weights(&handle),
        [72.4],
        "closing the question saves nothing"
    );

    let asked = last(send(&handle, &dismissed, tap("form/save")));
    send(&handle, &asked, tap("confirm/no"));
    assert_eq!(weights(&handle), [250.0, 72.4]);
}

#[test]
fn a_comma_is_the_decimal_mark_and_nought_kilograms_is_refused_at_the_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "comma-weight");
    let form = open(&handle, "health/reading/new");
    let form = typed(&handle, &form, "value", "0");
    let refused = last(send(&handle, &form, tap("form/save")));
    assert_eq!(error(&refused, "value"), "Enter a number more than 0.");
    let form = typed(&handle, &refused, "value", "72,5");
    assert_eq!(error(&form, "value"), "", "typing clears the message");
    send(&handle, &form, tap("form/save"));
    assert_eq!(weights(&handle), [72.5]);
}

#[test]
fn a_day_has_24_hours_and_a_refused_figure_leaves_the_others_unsaved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "day-hours");
    let day = "2026-11-26";
    let totals = || {
        read(
            &handle,
            &reads::DAY_TOTALS,
            &Args::new().text("person", owner(&handle)).day("day", day),
        )
        .into_iter()
        .map(|row| (row.metric, row.value))
        .collect::<Vec<_>>()
    };
    let form = open(&handle, &format!("health/day/{day}/edit"));
    let form = typed(&handle, &form, "steps", "1,250");
    let form = typed(&handle, &form, "sleep_hours", "75");
    let refused = last(send(&handle, &form, tap("form/save")));
    assert_eq!(error(&refused, "sleep_hours"), "A day has 24 hours.");
    assert_eq!(totals(), []);
    let form = typed(&handle, &refused, "sleep_hours", "7");
    let form = typed(&handle, &form, "sleep_minutes", "30");
    send(&handle, &form, tap("form/save"));
    assert_eq!(
        totals(),
        [
            ("sleep_min".to_owned(), 450.0),
            ("steps".to_owned(), 1_250.0)
        ]
    );
}

#[test]
fn a_workout_asks_about_every_odd_figure_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "odd-workout");
    let form = open(&handle, "health/workouts/new");
    let form = typed(&handle, &form, "duration", "4500");
    let form = typed(&handle, &form, "heart", "250");
    let asked = last(send(&handle, &form, tap("form/save")));
    let text = rendered(&asked);
    assert!(text.contains("Are these right?"), "{text}");
    assert!(
        text.contains("Duration: 75 h") && text.contains("Heart rate: 250 bpm"),
        "{text}"
    );
}

#[test]
fn a_short_phone_number_is_told_so_at_its_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "short-phone");
    let form = open(&handle, "people/new");
    let form = typed(&handle, &form, "name", "Ana");
    let form = last(send(&handle, &form, tap("repeat/contacts/add")));
    let form = typed(&handle, &form, "cp_1_val", "12");
    let refused = last(send(&handle, &form, tap("form/save")));
    assert_eq!(error(&refused, "cp_1_val"), "Enter a phone number.");
}
