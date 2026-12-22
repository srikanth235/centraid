use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_vault::clock::{FixedClock, format_iso_ms};

use serde_json::json;

use super::room_support::{NOW, background, command, foreground, open, phone_at, shown_at, tap};

fn grid(shown: &wire::RoomShown) -> &wire::RoomCalendarGrid {
    let room = shown.room.as_ref().expect("room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
            _ => None,
        })
        .expect("a calendar grid")
}

#[test]
fn a_calendar_built_before_the_day_is_known_moves_to_today() {
    let dir = tempfile::tempdir().expect("dir");
    let clock = Arc::new(FixedClock::at(0));
    let handle = phone_at(dir.path(), "calendar-today", clock.clone());
    command(
        &handle,
        "event.propose",
        json!({ "title": "Lunch", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
        "event",
    );
    let early = open(&handle, "calendar", true);
    assert_eq!(grid(&early).anchor_day, "1970-01-01");

    clock.set_ms(NOW);
    background(&handle);
    let shown = shown_at(&foreground(&handle), "calendar");
    assert_eq!(grid(&shown).anchor_day, format_iso_ms(NOW)[..10]);
}

#[test]
fn a_day_the_member_chose_stays_when_the_date_changes() {
    let dir = tempfile::tempdir().expect("dir");
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = phone_at(dir.path(), "calendar-chosen", clock.clone());
    command(
        &handle,
        "event.propose",
        json!({ "title": "Lunch", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
        "event",
    );
    let opened = open(&handle, "calendar", true);
    let next = grid(&opened).next_selector_id.clone();
    let chosen = shown_at(&tap(&handle, opened.instance, &next), "calendar");
    let day = grid(&chosen).anchor_day.clone();

    clock.advance_days(3);
    background(&handle);
    let shown = shown_at(&foreground(&handle), "calendar");
    assert_eq!(grid(&shown).anchor_day, day);
}

#[test]
fn an_overdue_reminder_with_a_time_is_not_read_as_all_day() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone_at(
        dir.path(),
        "calendar-overdue",
        Arc::new(FixedClock::at(NOW)),
    );
    command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-11-20T09:00" }),
        "add",
    );
    command(
        &handle,
        "event.propose",
        json!({ "title": "Lunch", "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
        "event",
    );
    let shown = open(&handle, "calendar", true);
    let said = &grid(&shown).overdue[0].a11y_label;
    assert!(said.starts_with("Pay rent, 6 days ago"), "{said}");
    assert!(!said.contains("All day"), "{said}");
}
