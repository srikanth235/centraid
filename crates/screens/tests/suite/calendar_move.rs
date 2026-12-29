//! An event moved in the grid, or a step at a time from its menu.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::calendar as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::promise_support::{command, last, open, phone, push, read, rendered, send, tap};
use super::room_support::status_of;

fn made(handle: &Handle, input: Value, key: &str) -> String {
    command(handle, "event.propose", input, key)["id"]
        .as_str()
        .expect("an event")
        .to_owned()
}

fn event(handle: &Handle, id: &str) -> reads::EventDetail {
    read(handle, &reads::BY_ID, &Args::new().text("id", id)).remove(0)
}

fn dentist(handle: &Handle) -> String {
    made(
        handle,
        json!({ "title": "Dentist", "starts": "2026-11-26T10:00", "ends": "2026-11-26T10:45",
                "timing": "floating", "reminders": [60, 10] }),
        "dentist",
    )
}

fn grid_of(shown: &wire::RoomShown) -> &wire::RoomCalendarGrid {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("a room").state else {
        panic!("not ready: {}", rendered(shown));
    };
    let mut kinds = ready.blocks.iter().filter_map(|block| block.kind.as_ref());
    kinds
        .find_map(|kind| match kind {
            wire::room_block::Kind::CalendarGrid(grid) => Some(grid),
            _ => None,
        })
        .expect("a grid")
}

fn item(shown: &wire::RoomShown, title: &str) -> wire::RoomCalendarItem {
    let mut items = grid_of(shown).days.iter().flat_map(|day| &day.items);
    items
        .find(|item| item.title == title && item.menu.is_some())
        .unwrap_or_else(|| panic!("{title} in {}", rendered(shown)))
        .clone()
}

fn week(handle: &Handle) -> wire::RoomShown {
    let shown = open(handle, "calendar");
    last(send(handle, &shown, tap("key/view/menu/week")))
}

fn drop_at(
    handle: &Handle,
    shown: &wire::RoomShown,
    item: &wire::RoomCalendarItem,
    day: &str,
    minute: u32,
) -> wire::RoomShown {
    let grid = grid_of(shown);
    let moved = wire::RoomCalendarMoved {
        item: item.selector_id.clone(),
        day: day.to_owned(),
        minute,
        from_minute: item.start_minute,
    };
    last(send(
        handle,
        shown,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: grid.create_selector_id.clone(),
            kind: Some(wire::room_canvas_event::Kind::CalendarMove(moved)),
        }),
    ))
}

fn said(shown: &wire::RoomShown) -> String {
    status_of(shown).expect("a status").sentence.clone()
}

#[test]
fn an_event_let_go_of_elsewhere_keeps_its_length_and_alerts_and_has_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-one");
    let id = dentist(&handle);
    let shown = week(&handle);
    let held = item(&shown, "Dentist");
    assert!(held.movable, "{}", rendered(&shown));
    assert_eq!(held.length_minutes, 45);

    let same = drop_at(&handle, &shown, &held, "2026-11-26", 600);
    assert!(status_of(&same).is_none(), "nothing moved, nothing said");

    let after = drop_at(&handle, &same, &held, "2026-11-27", 690);
    let now = event(&handle, &id);
    assert_eq!(now.starts, "2026-11-27T11:30");
    assert_eq!(now.ends.as_deref(), Some("2026-11-27T12:15"));
    assert_eq!(said(&after), "Moved to tomorrow, 11:30");
    let leads = read(
        &handle,
        &reads::REMINDERS,
        &Args::new().text("event_id", &id),
    );
    assert_eq!(leads.len(), 2, "both alerts stay");

    let undo = status_of(&after).expect("undo").action_selector_id.clone();
    send(&handle, &after, tap(&undo));
    assert_eq!(event(&handle, &id).starts, "2026-11-26T10:00");
}

#[test]
fn a_day_of_a_series_moves_alone_and_moves_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-day");
    let id = made(
        &handle,
        json!({ "title": "Team standup", "starts": "2026-11-05T09:00", "timing": "floating",
                "ends": "2026-11-05T09:30", "rule": "FREQ=WEEKLY" }),
        "standup",
    );
    let shown = week(&handle);
    let held = item(&shown, "Team standup");
    let after = drop_at(&handle, &shown, &held, "2026-11-25", 615);
    assert_eq!(said(&after), "Moved this day only, to yesterday, 10:15");
    assert_eq!(event(&handle, &id).starts, "2026-11-05T09:00");

    let held = item(&after, "Team standup");
    assert_eq!((held.start_minute, held.end_minute), (615, 645));
    let again = drop_at(&handle, &after, &held, "2026-11-25", 630);
    let held = item(&again, "Team standup");
    assert_eq!((held.start_minute, held.end_minute), (630, 660));
}

#[test]
fn a_stale_move_says_so_and_leaves_the_event_where_it_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-stale");
    let id = dentist(&handle);
    let shown = week(&handle);
    let held = item(&shown, "Dentist");
    command(
        &handle,
        "event.edit",
        json!({ "id": id, "starts": "2026-11-26T14:00", "ends": "2026-11-26T14:45",
                "timing": "floating" }),
        "elsewhere",
    );
    let after = drop_at(&handle, &shown, &held, "2026-11-27", 690);
    assert!(said(&after).contains("changed somewhere else"));
    assert_eq!(event(&handle, &id).starts, "2026-11-26T14:00");
}

#[test]
fn all_day_followed_and_invited_events_stay_where_they_are() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-held");
    made(
        &handle,
        json!({ "title": "Holiday", "starts": "2026-11-26", "timing": "all-day" }),
        "holiday",
    );
    let party = made(
        &handle,
        json!({ "title": "Party", "starts": "2026-11-26T18:00", "ends": "2026-11-26T20:00",
                "timing": "floating",
                "guests": [{ "address": "ana@example.org", "organizer": true }] }),
        "party",
    );
    command(
        &handle,
        "follow.calendar",
        json!({
            "origin": { "ref": "calendar:phone", "label": "Phone", "device_id": "phone" },
            "records": [{ "external_id": "shared", "device_id": "phone", "fields": {
                "title": "Board meeting", "starts": "2026-11-26T12:00", "timing": "floating",
            }}],
            "complete": true
        }),
        "follow",
    );
    let shown = week(&handle);
    for title in ["Holiday", "Party", "Board meeting"] {
        let held = item(&shown, title);
        assert!(!held.movable, "{title}");
        let menu = format!("{:?}", held.menu);
        assert!(!menu.contains("Change time"), "{title}: {menu}");
    }
    let held = item(&shown, "Party");
    let after = drop_at(&handle, &shown, &held, "2026-11-27", 690);
    assert!(said(&after).contains("can’t be moved here"));
    assert_eq!(event(&handle, &party).starts, "2026-11-26T18:00");
}

#[test]
fn the_menu_moves_an_event_a_step_at_a_time_from_the_grid_and_its_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-menu");
    let id = dentist(&handle);
    let shown = week(&handle);
    let at = item(&shown, "Dentist").selector_id;
    let shown = last(send(&handle, &shown, tap(&format!("{at}/menu/time/later"))));
    assert_eq!(event(&handle, &id).starts, "2026-11-26T10:15");
    assert_eq!(said(&shown), "Moved to today, 10:15");

    let page = push(&handle, &format!("calendar/event/{id}"));
    send(&handle, &page, tap("menu/time/day-before"));
    let now = event(&handle, &id);
    assert_eq!(now.starts, "2026-11-25T10:15");
    assert_eq!(now.ends.as_deref(), Some("2026-11-25T11:00"));
}

#[test]
fn a_step_past_midnight_lands_on_the_next_day() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "move-midnight");
    let id = made(
        &handle,
        json!({ "title": "Night train", "starts": "2026-11-26T23:50",
                "ends": "2026-11-27T06:00", "timing": "floating" }),
        "train",
    );
    open(&handle, "calendar");
    let page = push(&handle, &format!("calendar/event/{id}"));
    send(&handle, &page, tap("menu/time/later"));
    let now = event(&handle, &id);
    assert_eq!(now.starts, "2026-11-27T00:05");
    assert_eq!(now.ends.as_deref(), Some("2026-11-27T06:15"));
}
