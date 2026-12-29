//! Every time of day a member reads follows the phone's 12 or 24 hour setting (owner ruling
//! 2026-12-18), in the rooms, in the widgets and in the notifications, and changing the setting
//! while the app is open words what is on screen again.

use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use serde_json::{Value, json};

use super::room_support::{NOW, change_text, key_of, open, phone, text};

fn say_environment(handle: &Handle, twelve: bool) {
    say_clock(handle, twelve, "UTC");
}

fn say_clock(handle: &Handle, twelve: bool, zone: &str) {
    handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Screen(Box::new(wire::ScreenRequest {
                kind: Some(wire::screen_request::Kind::Environment(wire::Environment {
                    locale: "en".to_owned(),
                    zone: zone.to_owned(),
                    platform: "android".to_owned(),
                    hour_cycle_12: twelve,
                    ..wire::Environment::default()
                })),
            }))),
        })
        .expect("the environment is heard");
}

fn run(handle: &Handle, name: &str, input: Value) -> Value {
    let out = handle
        .command(name, &input, &format!("hour-{name}-{input}"))
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(
        out.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        out.reason
    );
    out.output
}

fn id_of(output: &Value) -> String {
    output["id"].as_str().expect("an id").to_owned()
}

/// The `HH:MM` a 12-hour phone must never be shown: two digits, a colon, two digits, with no AM
/// or PM after them. A stopwatch (`00:30:00`) is a length, not a time of day, and a `value=` is
/// what a picker sends back, which stays 24-hour.
fn bare_clock_times(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for at in 0..bytes.len().saturating_sub(4) {
        let window = &bytes[at..at + 5];
        let shaped = window[0].is_ascii_digit()
            && window[1].is_ascii_digit()
            && window[2] == b':'
            && window[3].is_ascii_digit()
            && window[4].is_ascii_digit();
        if !shaped {
            continue;
        }
        if at
            .checked_sub(1)
            .is_some_and(|before| bytes[before] == b':')
        {
            continue;
        }
        let token = text[..at]
            .rsplit(char::is_whitespace)
            .next()
            .unwrap_or_default();
        if token.starts_with("value=") {
            continue;
        }
        let rest = &text[at + 5..];
        if rest.starts_with(':') || rest.starts_with(" AM") || rest.starts_with(" PM") {
            continue;
        }
        found.push(text[at..at + 5].to_owned());
    }
    found
}

struct Vault {
    handle: Handle,
    _dir: tempfile::TempDir,
    day: String,
    rooms: Vec<String>,
}

fn seeded() -> Vault {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "hour-cycle");
    handle
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("byte store opens");
    let day = centraid_vault::clock::format_iso_ms(NOW)[..10].to_owned();
    let next = centraid_domain::civil::shift_day(&day, 1).expect("a day");

    let across_noon = id_of(&run(
        &handle,
        "event.propose",
        json!({ "title": "Across noon", "starts": format!("{day}T11:30"), "ends": format!("{day}T13:00"), "timing": "floating" }),
    ));
    run(
        &handle,
        "event.propose",
        json!({ "title": "At midnight", "starts": format!("{day}T00:00"), "ends": format!("{day}T00:45"), "timing": "floating" }),
    );
    run(
        &handle,
        "event.propose",
        json!({ "title": "Late show", "starts": format!("{day}T21:05"), "ends": format!("{next}T00:30"), "timing": "floating" }),
    );
    run(
        &handle,
        "event.edit",
        json!({ "id": across_noon, "title": "Across noon, moved" }),
    );
    let task = id_of(&run(
        &handle,
        "task.add",
        json!({ "title": "Call the dentist", "due": format!("{day}T15:45") }),
    ));
    run(
        &handle,
        "task.edit",
        json!({ "id": task, "title": "Call the dentist back" }),
    );
    let note = id_of(&run(
        &handle,
        "note.create",
        json!({ "title": "Memo", "body": "First draft", "format": "plain" }),
    ));
    run(
        &handle,
        "note.edit",
        json!({ "id": note, "body": "Second draft" }),
    );
    let workout = id_of(&run(
        &handle,
        "workout.log",
        json!({ "type": "run", "starts": format!("{day}T07:00:00.000Z"), "ends": format!("{day}T07:30:00.000Z"), "title": "Morning loop" }),
    ));
    let staged = super::golden_apps::stage_png(&handle);
    let photo = id_of(&run(
        &handle,
        "photo.add",
        json!({ "blob": staged.content_hash, "size": staged.byte_size, "media_type": "image/png", "taken_at": format!("{day}T20:15:00.000Z") }),
    ));
    run(
        &handle,
        "workout.edit",
        json!({ "id": workout, "title": "Morning loop, longer" }),
    );
    let rooms = [
        "calendar".to_owned(),
        format!("calendar/event/{across_noon}"),
        format!("calendar/event/{across_noon}/edit"),
        format!("calendar/event/{across_noon}/versions"),
        "reminders/smart/today".to_owned(),
        format!("reminders/task/{task}"),
        format!("reminders/task/{task}/edit"),
        format!("reminders/task/{task}/versions"),
        format!("notes/note/{note}"),
        format!("notes/note/{note}/versions"),
        format!("health/workout/{workout}"),
        format!("health/workout/{workout}/edit"),
        format!("health/workout/{workout}/versions"),
        format!("photos/photo/{photo}"),
        "home".to_owned(),
    ]
    .to_vec();
    Vault {
        handle,
        _dir: dir,
        day,
        rooms,
    }
}

fn read(vault: &Vault, key: &str) -> String {
    text(&open(&vault.handle, key, false))
}

#[test]
fn a_24_hour_phone_reads_every_time_as_it_did_and_a_12_hour_phone_reads_none_that_way() {
    let vault = seeded();
    say_environment(&vault.handle, false);
    let mut shown_as_24 = 0;
    for key in &vault.rooms {
        let room = read(&vault, key);
        shown_as_24 += usize::from(!bare_clock_times(&room).is_empty());
    }
    assert!(
        shown_as_24 >= 6,
        "the walk must meet times to prove anything: only {shown_as_24} rooms had one"
    );

    say_environment(&vault.handle, true);
    let mut meant = 0;
    for key in &vault.rooms {
        let room = read(&vault, key);
        assert_eq!(
            bare_clock_times(&room),
            Vec::<String>::new(),
            "{key} wrote a 24-hour time on a 12-hour phone:\n{room}"
        );
        meant += usize::from(room.contains(" AM") || room.contains(" PM"));
    }
    assert!(meant >= 6, "only {meant} rooms spoke a 12-hour time");
}

#[test]
fn a_12_hour_day_reads_midnight_noon_and_a_span_across_each() {
    let vault = seeded();
    say_environment(&vault.handle, true);
    let calendar = read(&vault, "calendar");
    for wanted in ["12:00 AM – 12:45 AM", "11:30 AM – 1:00 PM", "9:05 PM"] {
        assert!(calendar.contains(wanted), "{wanted} in\n{calendar}");
    }
    let event_room = vault
        .rooms
        .iter()
        .find(|key| key.starts_with("calendar/event/") && !key.ends_with("versions"))
        .expect("an event room");
    let detail = read(&vault, event_room);
    assert!(detail.contains("11:30 AM–1:00 PM"), "{detail}");
    let today = read(&vault, "reminders/smart/today");
    assert!(today.contains("3:45 PM"), "{today}");
    say_environment(&vault.handle, false);
    let calendar = read(&vault, "calendar");
    assert!(calendar.contains("11:30 – 13:00"), "{calendar}");
    assert!(!calendar.contains(" PM"), "{calendar}");
    assert!(!vault.day.is_empty());
}

fn next_room_for(handle: &Handle, key: &str) -> Option<String> {
    for _ in 0..40 {
        let Ok(Some(event)) = handle.next_event(Duration::from_millis(500)) else {
            return None;
        };
        if let Some(wire::event::Kind::Room(shown)) = event.kind
            && key_of(&shown) == key
        {
            return Some(text(&shown));
        }
    }
    None
}

#[test]
fn changing_zone_updates_the_open_note_and_regroups_history_without_a_restart() {
    use centraid_vault::clock::FixedClock;
    use std::sync::Arc;
    let dir = tempfile::tempdir().expect("dir");
    let clock = Arc::new(FixedClock::at(NOW - 3_600_000));
    let handle = super::room_support::phone_at(dir.path(), "zone-note", clock.clone());
    say_clock(&handle, false, "UTC");
    let id = id_of(&run(
        &handle,
        "note.create",
        json!({"title":"Mint","body":"Leaves"}),
    ));
    clock.set_ms(NOW);
    let key = format!("notes/note/{id}");
    let note = open(&handle, &key, false);
    assert!(text(&note).contains("Edited today"));
    let change = |path: &str, zone: &str| {
        while let Ok(Some(_)) = handle.next_event(Duration::ZERO) {}
        say_clock(&handle, false, zone);
        next_room_for(&handle, path).expect("time zone redrew the open page")
    };
    let west = change(&key, "Pacific/Honolulu");
    assert!(west.contains("Edited yesterday"), "{west}");
    assert!(west.contains("Leaves"), "{west}");
    let versions = format!("{key}/versions");
    let history = text(&open(&handle, &versions, false));
    assert!(
        history.contains("Yesterday") && history.contains("23:00"),
        "{history}"
    );
    let home = change(&versions, "UTC");
    assert!(home.contains("Today") && home.contains("09:00"), "{home}");
    let shifted = change(&versions, "Asia/Kolkata");
    assert!(
        shifted.contains("Today") && shifted.contains("14:30"),
        "{shifted}"
    );
    for zone in ["Asia/Kolkata", "", "Unknown/Zone"] {
        say_clock(&handle, false, zone);
        assert!(next_room_for(&handle, &versions).is_none());
    }
}

#[test]
fn changing_the_setting_while_a_room_is_open_draws_it_again() {
    let vault = seeded();
    say_environment(&vault.handle, false);
    let opened = open(&vault.handle, "reminders/smart/today", false);
    let key = key_of(&opened).to_owned();
    assert!(text(&opened).contains("15:45"));
    while let Ok(Some(_)) = vault.handle.next_event(Duration::ZERO) {}

    say_environment(&vault.handle, true);
    let redrawn = next_room_for(&vault.handle, &key).expect("the open room is shown again");
    assert!(redrawn.contains("3:45 PM"), "{redrawn}");
    assert!(!redrawn.contains("15:45"), "{redrawn}");

    while let Ok(Some(_)) = vault.handle.next_event(Duration::ZERO) {}
    say_environment(&vault.handle, true);
    assert!(
        next_room_for(&vault.handle, &key).is_none(),
        "saying the same setting again draws nothing"
    );
}

#[test]
fn the_widget_and_a_notification_say_the_time_the_phone_keeps() {
    let vault = seeded();
    let handle = &vault.handle;
    let task = run(
        handle,
        "task.add",
        json!({ "title": "Pay rent", "due": format!("{}T18:05", vault.day) }),
    );
    let _ = task;
    let notify = |kind| {
        handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
                    kind: Some(kind),
                })),
            })
            .expect("notify")
    };
    notify(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
        pending_cap: 64,
        button_cap: 4,
        zone: "UTC".to_owned(),
        locale: "en".to_owned(),
        ..Default::default()
    }));
    let widget_lines = || -> Vec<String> {
        let store = handle.device().expect("device store");
        let raw = store
            .get("widget.today")
            .expect("read")
            .expect("a snapshot");
        let snapshot: Value = serde_json::from_str(&raw).expect("json");
        snapshot["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .map(|line| line["time"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    say_environment(handle, false);
    assert!(
        widget_lines().contains(&"18:05".to_owned()),
        "{:?}",
        widget_lines()
    );

    say_environment(handle, true);
    let lines = widget_lines();
    assert!(lines.contains(&"6:05 PM".to_owned()), "{lines:?}");
    assert!(lines.contains(&"12:00 AM".to_owned()), "{lines:?}");
    assert!(
        lines.iter().all(|line| bare_clock_times(line).is_empty()),
        "{lines:?}"
    );

    let pending = wire::NotifyRequest {
        kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
            pending_cap: 64,
            button_cap: 4,
            zone: "UTC".to_owned(),
            locale: "en".to_owned(),
            ..Default::default()
        })),
    };
    let wire::response::Kind::Notify(answer) = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Notify(pending)),
        })
        .expect("launch")
        .kind
        .expect("kind")
    else {
        panic!("a notify answer");
    };
    let set = answer.schedule.expect("the whole set");
    let said: Vec<&str> = set.all.iter().map(|each| each.body.as_str()).collect();
    assert!(
        said.iter().any(|body| body.ends_with("6:05 PM")),
        "{said:?}"
    );
    assert!(
        said.iter().all(|body| bare_clock_times(body).is_empty()),
        "{said:?}"
    );
}

#[test]
fn the_line_under_quick_add_reads_the_time_the_phone_keeps() {
    let vault = seeded();
    say_environment(&vault.handle, true);
    let shown = open(&vault.handle, "reminders/inbox/new", false);
    let typed = change_text(
        &vault.handle,
        shown.instance,
        "field/quick",
        "buy milk tomorrow 9am",
    );
    let line = text(&typed.shown[0]);
    assert!(
        line.contains("9:00 AM") && line.contains("Saved as “buy milk”."),
        "{line}"
    );
    assert!(!line.contains("09:00"), "{line}");
}
