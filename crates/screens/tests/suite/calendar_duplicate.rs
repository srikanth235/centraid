//! A new event filled from one the member has.

use centraid_core::Handle;
use centraid_domain::apps::calendar as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, tap, text_change,
};
use super::room_support::key_of;

fn made(handle: &Handle, input: Value, key: &str) -> String {
    command(handle, "event.add", input, key)["id"]
        .as_str()
        .expect("an event")
        .to_owned()
}

fn event(handle: &Handle, id: &str) -> reads::EventDetail {
    read(handle, &reads::BY_ID, &Args::new().text("id", id)).remove(0)
}

/// The one-off events of that title, earliest first.
fn titled(handle: &Handle, title: &str) -> Vec<String> {
    let range = Args::new()
        .text("low", "2026-10-01")
        .text("high", "2026-12-31");
    read(handle, &reads::RANGE_SHORT, &range)
        .into_iter()
        .filter(|event| event.title == title)
        .map(|event| event.id)
        .collect()
}

#[test]
fn copies_preserve_the_actual_availability_and_only_the_unchanged_venue() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "duplicate-venue");
    let place = command(
        &h,
        "place.add",
        json!({"title":"Studio","lat":51.5,"lon":-0.1}),
        "studio",
    )["id"]
        .clone();
    for (title, availability, venue) in [
        (
            "Venue",
            "tentative",
            json!({"location":"Studio","lat":51.5,"lon":-0.1,"place_id":place}),
        ),
        ("Coordinates", "busy", json!({"lat":51.5,"lon":-0.1})),
        ("Saved", "free", json!({"place_id":place})),
    ] {
        let mut input = json!({"title":title,"starts":"2026-11-11T10:00","timing":"floating","availability":availability});
        input
            .as_object_mut()
            .unwrap()
            .extend(venue.as_object().unwrap().clone());
        let id = made(&h, input, title);
        let source = event(&h, &id);
        assert_eq!(source.availability, availability);
        for change in [false, true] {
            open(&h, "calendar");
            let page = push(&h, &format!("calendar/event/{id}"));
            if availability == "tentative" {
                assert!(rendered(&page).contains("Tentative"));
            }
            let mut form = last(send(&h, &page, tap("menu/duplicate")));
            if change {
                form = last(send(
                    &h,
                    &form,
                    text_change("field/location", 1, "New venue"),
                ));
            }
            let saved = last(send(&h, &form, tap("form/save")));
            let ids = titled(&h, title);
            assert_eq!(ids.len(), 2, "{}", rendered(&saved));
            let copy = event(&h, &ids[1]);
            assert_eq!(copy.availability, availability);
            if change {
                assert_eq!(copy.location.as_deref(), Some("New venue"));
                assert_eq!((copy.lat, copy.lon, copy.place_id), (None, None, None));
            } else {
                assert_eq!(copy.location, source.location);
                assert_eq!((copy.lat, copy.lon), (source.lat, source.lon));
                assert_eq!(copy.place_id, source.place_id);
            }
            send(&h, &saved, tap("status/undo"));
            assert_eq!(titled(&h, title), std::slice::from_ref(&id));
            assert_eq!(event(&h, &id), source);
        }
    }
}

#[test]
fn a_duplicate_is_a_week_later_with_its_details_and_without_its_guests_links_or_repeat() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "duplicate");
    let work = command(
        &handle,
        "container.add",
        json!({ "kind": "calendar", "title": "Work", "color": "indigo" }),
        "work",
    )["id"]
        .clone();
    let id = made(
        &handle,
        json!({
            "title": "Dentist", "starts": "2026-11-11T10:00", "ends": "2026-11-11T10:45",
            "timing": "floating", "location": "Smile Clinic", "lat": 12.97, "lon": 77.64,
            "description": "Bring the scan.", "url": "https://smile.example/visit",
            "parent_id": work, "busy": false, "travel_min": 15, "reminders": [60, 10],
            "guests": [{ "address": "ana@example.org" }],
            "attachments": [{ "url": "https://smile.example/form.pdf", "title": "Form" }],
        }),
        "dentist",
    );
    open(&handle, "calendar");
    let page = push(&handle, &format!("calendar/event/{id}"));
    let form = last(send(&handle, &page, tap("menu/duplicate")));
    let drawn = rendered(&form);
    assert_eq!(key_of(&form), format!("calendar/event/{id}/duplicate"));
    assert!(drawn.contains("Duplicate event"), "{drawn}");
    assert!(drawn.contains("2026-11-18T10:00"), "a week later: {drawn}");
    assert!(
        drawn.contains("Copied without its guests, attachments, links or repeat."),
        "{drawn}"
    );
    for missing in ["field/guest", "field/repeat", "ana@example.org", "form.pdf"] {
        assert!(!drawn.contains(missing), "{missing}: {drawn}");
    }
    assert!(drawn.contains("month_open"), "{drawn}");
    assert!(
        !drawn.contains("save_disabled"),
        "an unchanged copy can be added: {drawn}"
    );
    assert_eq!(
        titled(&handle, "Dentist"),
        std::slice::from_ref(&id),
        "nothing is saved yet"
    );

    let left = last(send(&handle, &form, tap("form/save")));
    assert_eq!(key_of(&left), format!("calendar/event/{id}"));
    let copies = titled(&handle, "Dentist");
    assert_eq!(copies.len(), 2);
    let (first, copy) = (event(&handle, &id), event(&handle, &copies[1]));
    assert_eq!(copy.starts, "2026-11-18T10:00");
    assert_eq!(copy.ends.as_deref(), Some("2026-11-18T10:45"));
    assert_eq!(copy.timing, first.timing);
    assert_eq!(copy.location, first.location);
    assert_eq!((copy.lat, copy.lon), (first.lat, first.lon));
    assert_eq!(copy.description, first.description);
    assert_eq!(copy.url, first.url);
    assert_eq!(copy.parent_id, first.parent_id);
    assert_eq!((copy.busy, copy.travel_min), (false, Some(15)));
    let mut alerts: Vec<i64> = read(
        &handle,
        &reads::REMINDERS,
        &Args::new().text("event_id", &copies[1]),
    )
    .iter()
    .map(|alert| alert.offset_min)
    .collect();
    alerts.sort_unstable();
    assert_eq!(alerts, [10, 60]);
    let copied = Args::new().text("event_id", &copies[1]);
    assert!(read(&handle, &reads::GUESTS, &copied).is_empty());
    assert!(read(&handle, &reads::ATTACHMENTS, &copied).is_empty());

    send(&handle, &left, tap("status/undo"));
    assert_eq!(titled(&handle, "Dentist"), [id]);
}

#[test]
fn duplicating_one_day_of_a_series_copies_that_day_and_does_not_repeat() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "duplicate-day");
    let id = made(
        &handle,
        json!({ "title": "Team standup", "starts": "2026-11-02T09:00", "ends": "2026-11-02T09:30",
                "timing": "floating", "rule": "FREQ=WEEKLY", "location": "Call", "lat":51.0, "lon":1.0 }),
        "standup",
    );
    let day = "2026-11-16T09:00";
    command(
        &handle,
        "event.edit_occurrence",
        json!({ "id": id, "original_start": day, "action": "override", "starts": "2026-11-17T14:00",
                "ends": "2026-11-17T15:00", "title": "Retro", "location": "Studio Nine" }),
        "moved",
    );
    open(&handle, "calendar");
    let page = push(&handle, &format!("calendar/event/{id}/occurrence/{day}"));
    let form = last(send(&handle, &page, tap("menu/duplicate")));
    let drawn = rendered(&form);
    assert!(
        drawn.contains("Retro") && drawn.contains("Studio Nine"),
        "{drawn}"
    );
    assert!(drawn.contains("2026-11-24T14:00"), "{drawn}");
    send(&handle, &form, tap("form/save"));
    let copy = event(&handle, &titled(&handle, "Retro")[0]);
    assert_eq!(copy.starts, "2026-11-24T14:00");
    assert_eq!(copy.ends.as_deref(), Some("2026-11-24T15:00"));
    assert_eq!(copy.rule, None);
    assert_eq!(copy.location.as_deref(), Some("Studio Nine"));
    assert_eq!((copy.lat, copy.lon), (None, None));
}

#[test]
fn a_duplicate_keeps_the_events_own_clock_where_the_clocks_change() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "duplicate-zone");
    let id = made(
        &handle,
        json!({ "title": "Call New York", "starts": "2026-10-28T13:00:00Z",
                "ends": "2026-10-28T14:00:00Z", "timing": "zoned", "zone": "America/New_York" }),
        "call",
    );
    open(&handle, "calendar");
    let form = push(&handle, &format!("calendar/event/{id}/duplicate"));
    send(&handle, &form, tap("form/save"));
    let copy = event(&handle, &titled(&handle, "Call New York")[1]);
    assert_eq!(copy.zone.as_deref(), Some("America/New_York"));
    assert!(
        copy.starts.starts_with("2026-11-04T14:00"),
        "{}",
        copy.starts
    );
}

#[test]
fn a_followed_event_is_copied_into_the_members_own_calendar() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "duplicate-followed");
    let home = command(
        &handle,
        "container.add",
        json!({ "kind": "calendar", "title": "Zebra", "color": "indigo" }),
        "home",
    )["id"]
        .as_str()
        .expect("a calendar")
        .to_owned();
    command(
        &handle,
        "follow.calendar",
        json!({
            "origin": { "ref": "calendar:phone", "label": "Phone", "device_id": "phone" },
            "records": [{ "external_id": "shared", "device_id": "phone", "fields": {
                "title": "Board meeting", "starts": "2026-12-02T09:00", "timing": "floating",
            }}],
            "complete": true
        }),
        "follow",
    );
    let theirs = titled(&handle, "Board meeting").remove(0);
    assert_ne!(
        event(&handle, &theirs).parent_id.as_deref(),
        Some(home.as_str())
    );
    open(&handle, "calendar");
    let form = push(&handle, &format!("calendar/event/{theirs}/duplicate"));
    send(&handle, &form, tap("form/save"));
    let copy = event(&handle, &titled(&handle, "Board meeting")[1]);
    assert_eq!(copy.parent_id, Some(home));
    assert_eq!(copy.starts, "2026-12-09T09:00");
}

#[test]
fn a_duplicate_leaves_a_half_written_new_event_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "duplicate-draft");
    let id = made(
        &handle,
        json!({ "title": "Dentist", "starts": "2026-11-11T10:00", "timing": "floating" }),
        "dentist",
    );
    open(&handle, "calendar");
    let new = push(&handle, "calendar/new");
    send(&handle, &new, text_change("field/title", 1, "Half written"));
    open(&handle, "calendar");
    let form = push(&handle, &format!("calendar/event/{id}/duplicate"));
    assert!(!rendered(&form).contains("Half written"));
    send(
        &handle,
        &form,
        text_change("field/title", 1, "Dentist again"),
    );
    send(&handle, &form, tap("form/save"));
    assert_eq!(titled(&handle, "Dentist again").len(), 1);
    open(&handle, "calendar");
    assert!(rendered(&push(&handle, "calendar/new")).contains("Half written"));
}
