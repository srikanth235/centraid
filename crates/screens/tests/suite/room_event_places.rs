//! The editors draw no coordinate fields, so a save must leave the stored ones alone.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::json;

use crate::room_support::{change_text, first, open, phone, tap};

fn save_selector(shown: &wire::RoomShown) -> String {
    let room = shown.room.as_ref().expect("a room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Form(form)) => match &form.save {
                Some(wire::room_form::Save::Explicit(save)) => Some(save.save_selector_id.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("a form with Save")
}

fn command(handle: &Handle, name: &str, input: serde_json::Value) -> serde_json::Value {
    let out = handle
        .command(name, &input, &format!("places-{name}-{input}"))
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(
        out.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        out.reason
    );
    out.output
}

fn page(handle: &Handle, key: &str) -> String {
    format!("{:?}", open(handle, key, false).room)
}

#[test]
fn a_month_cell_uses_the_day_suggestion_instead_of_reserving_midnight() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "month-create");
    let calendar = open(&handle, "calendar", true);
    tap(&handle, calendar.instance, "key/view/menu/month");
    let create = wire::RoomCanvasEvent {
        selector_id: "cal/grid".into(),
        kind: Some(wire::room_canvas_event::Kind::CalendarCreate(
            wire::RoomCalendarCreateAt {
                day: "2026-12-31".into(),
                ..Default::default()
            },
        )),
    };
    let response = crate::room_support::room_call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: calendar.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Canvas(create)),
            }),
        }),
    );
    let editor = first(response);
    assert!(format!("{:?}", editor.room).contains("2026-12-31T09:00"));
}

#[test]
fn an_explicit_calendar_slot_survives_the_route_into_the_editor() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "slot");
    let editor = page(&handle, "calendar/new/2026-12-31/1410");
    assert!(editor.contains("2026-12-31T23:30"));
    assert!(editor.contains("2027-01-01T00:30"));
}

#[test]
fn an_event_keeps_its_coordinates_through_both_editors() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "places");
    let id = command(
        &handle,
        "event.propose",
        json!({
            "title": "Walk",
            "starts": "2026-11-26T10:00",
            "ends": "2026-11-26T11:00",
            "timing": "floating",
            "rule": "FREQ=WEEKLY",
            "location": "Cubbon Park",
            "lat": 12.0,
            "lon": 77.0
        }),
    )["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let detail = format!("calendar/event/{id}");
    assert!(page(&handle, &detail).contains("12.00000, 77.00000"));

    let editor = open(&handle, &format!("{detail}/edit"), false);
    let drawn = format!("{:?}", editor.room);
    assert!(!drawn.contains("Latitude") && !drawn.contains("Longitude"));
    let changed = change_text(&handle, editor.instance, "field/title", "Long walk");
    let save = save_selector(&first(changed));
    tap(&handle, editor.instance, &save);
    let after = page(&handle, &detail);
    assert!(after.contains("Long walk"), "{after}");
    assert!(after.contains("12.00000, 77.00000"), "{after}");

    let day = format!("{detail}/occurrence/2026-12-03T10:00");
    let editor = open(&handle, &format!("{day}/edit"), false);
    let drawn = format!("{:?}", editor.room);
    assert!(!drawn.contains("Latitude") && !drawn.contains("Longitude"));
    let changed = change_text(
        &handle,
        editor.instance,
        "field/conference_url",
        "https://meet.example/walk",
    );
    let save = save_selector(&first(changed));
    tap(&handle, editor.instance, &save);
    let after = page(&handle, &day);
    assert!(after.contains("https://meet.example/walk"), "{after}");
    assert!(after.contains("12.00000, 77.00000"), "{after}");
}

#[test]
fn empty_calendar_month_header_opens_a_navigable_grid() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "empty-calendar");
    let calendar = open(&handle, "calendar", true);
    let month = |selector| {
        let shown = first(tap(&handle, calendar.instance, selector));
        let Some(wire::room::State::Ready(ready)) = shown.room.unwrap().state else {
            panic!("calendar not ready");
        };
        let Some(wire::room_block::Kind::CalendarGrid(grid)) =
            ready.blocks.into_iter().next().unwrap().kind
        else {
            panic!("expected calendar grid");
        };
        assert_eq!(grid.view, wire::RoomCalendarView::Month as i32);
        assert_eq!(grid.days.len(), 42);
        grid.anchor_day
    };
    assert_ne!(month("header/period"), month("cal/next"));
}
