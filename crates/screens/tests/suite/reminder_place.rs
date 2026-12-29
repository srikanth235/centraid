use centraid_api_proto::core_v1::{
    self as wire, LocationAccess as Access, shell_effect::Kind as Asked,
    shell_effect_result::Outcome,
};
use centraid_core::Handle;
use centraid_domain::apps::reminders as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::promise_support::{
    command, last, open, phone, push, read, rendered, send, tap, text_change,
};

const NEW: &str = "reminders/new";

fn notify(handle: &Handle, kind: wire::notify_request::Kind) {
    handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
                kind: Some(kind),
            })),
        })
        .expect("notify answers");
}

fn phone_says(handle: &Handle, location: Access) {
    notify(
        handle,
        wire::notify_request::Kind::Scheduled(wire::NotificationsScheduled {
            permission: wire::NotificationPermission::Granted as i32,
            location: location as i32,
            ..Default::default()
        }),
    );
}

fn choose(selector: &str, option: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector.to_owned(),
        value: Some(wire::room_change::Value::Option(option.to_owned())),
        ..Default::default()
    })
}

fn location(answer: &wire::RoomResponse) -> (u64, wire::ShellCurrentLocation) {
    match answer.effects.as_slice() {
        [
            wire::ShellEffect {
                effect_id,
                kind: Some(Asked::CurrentLocation(request)),
            },
        ] => (*effect_id, *request),
        other => panic!("not one question about the place: {other:?}"),
    }
}

fn answered(effect_id: u64, outcome: Outcome) -> wire::room_event::Kind {
    wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
        effect_id,
        outcome: Some(outcome),
    })
}

fn grant(grant: wire::FollowGrant) -> Outcome {
    Outcome::Grant(wire::ShellGrant {
        grant: grant as i32,
    })
}

fn fix(latitude: f64, longitude: f64, accuracy_m: f64) -> Outcome {
    Outcome::Position(wire::ShellPosition {
        latitude,
        longitude,
        accuracy_m,
        measured_at_ms: 0,
    })
}

fn at_market(handle: &Handle, title: &str, due: Option<&str>) -> String {
    let mut input = json!({
        "title": title, "location_name": "Corner Market", "location_lat": 12.9716,
        "location_lon": 77.5946, "location_radius_m": 150, "location_proximity": "enter",
    });
    if let Some(due) = due {
        input["due"] = json!(due);
    }
    command(handle, "task.add", input, title)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn held(handle: &Handle, title: &str) -> reads::TaskDetail {
    let id = read(handle, &reads::OPEN_UNDATED, &Args::new())
        .into_iter()
        .find(|task| task.title == title)
        .expect("the reminder")
        .id;
    read(handle, &reads::BY_ID, &Args::new().text("id", id)).remove(0)
}

#[test]
fn a_known_place_is_chosen_and_the_phone_is_asked_only_then() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "place-known");
    phone_says(&handle, Access::NotAsked);
    at_market(&handle, "Eggs", None);
    let _: Value = command(
        &handle,
        "event.propose",
        json!({ "title": "Check-up", "starts": "2026-12-02T09:00", "timing": "floating",
                "location": "Dr Shah, 4th Cross", "lat": 12.98, "lon": 77.6 }),
        "event",
    );

    let form = open(&handle, NEW);
    let form = last(send(
        &handle,
        &form,
        text_change("field/title", 1, "Buy milk"),
    ));
    let answer = send(&handle, &form, tap("field/place"));
    assert!(answer.effects.is_empty(), "opening the sheet asks nothing");
    let sheet = last(answer);
    let drawn = rendered(&sheet);
    for said in [
        "When I arrive",
        "Where I am now",
        "Corner Market",
        "1 reminder here",
        "Dr Shah, 4th Cross",
        "From an event",
        "150 metres",
        "never sends where you are anywhere",
    ] {
        assert!(drawn.contains(said), "{said}: {drawn}");
    }
    assert!(!drawn.contains("This will ring once"), "{drawn}");
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/place_search", 1, "market"),
    ));
    assert!(!rendered(&sheet).contains("Dr Shah"));
    let answer = send(&handle, &sheet, tap("place/known/0"));
    let (effect, asked) = location(&answer);
    assert!(asked.ask_permission && asked.precise && !asked.always);
    let sheet = last(answer);
    assert!(rendered(&sheet).contains("This will ring once Centraid may see"));
    phone_says(&handle, Access::Denied);
    let answer = send(
        &handle,
        &sheet,
        answered(effect, grant(wire::FollowGrant::Refused)),
    );
    let sheet = last(answer);
    let drawn = rendered(&sheet);
    assert!(
        drawn.contains("This will not ring.") && drawn.contains("Open Settings"),
        "{drawn}"
    );
    let sheet = last(send(
        &handle,
        &sheet,
        choose("field/place_when/choice", "leave"),
    ));
    let sheet = last(send(
        &handle,
        &sheet,
        choose("field/place_near/choice", "300"),
    ));
    let form = last(send(&handle, &sheet, tap("form/save")));
    let drawn = rendered(&form);
    assert!(
        drawn.contains("Corner Market · When I leave · 300 metres") && drawn.contains("Buy milk"),
        "{drawn}"
    );
    send(&handle, &form, tap("form/save"));

    let task = held(&handle, "Buy milk");
    assert_eq!(task.location_name.as_deref(), Some("Corner Market"));
    assert_eq!(task.location_proximity.as_deref(), Some("leave"));
    assert_eq!(task.location_radius_m, Some(300.0));
    let page = open(&handle, &format!("reminders/task/{}", task.id));
    let drawn = rendered(&page);
    assert!(
        drawn.contains("Corner Market · When I leave · 300 metres")
            && drawn.contains("This will not ring."),
        "{drawn}"
    );
    let answer = send(&handle, &page, tap("place/access"));
    assert!(
        matches!(&answer.effects[0].kind, Some(Asked::OpenSettings(asked)) if asked.system == "location"),
        "{:?}",
        answer.effects
    );
}

#[test]
fn where_i_am_now_needs_a_sure_place_and_a_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "place-here");
    phone_says(&handle, Access::NotAsked);
    let form = open(&handle, NEW);
    let form = last(send(
        &handle,
        &form,
        text_change("field/title", 1, "Buy milk"),
    ));
    let sheet = last(send(&handle, &form, tap("field/place")));
    let answer = send(&handle, &sheet, tap("place/here"));
    let (effect, asked) = location(&answer);
    assert!(asked.ask_permission && asked.precise);
    let sheet = last(answer);
    assert!(rendered(&sheet).contains("Finding where you are"));
    phone_says(&handle, Access::Granted);
    let answer = send(
        &handle,
        &sheet,
        answered(effect, grant(wire::FollowGrant::Granted)),
    );
    let (effect, asked) = location(&answer);
    assert!(!asked.ask_permission && asked.precise);

    let sheet = last(send(
        &handle,
        &sheet,
        answered(effect, fix(12.9, 77.5, 5_000.0)),
    ));
    let drawn = rendered(&sheet);
    assert!(
        drawn.contains("only said roughly where it is") && !drawn.contains("field/place_name"),
        "{drawn}"
    );
    let (effect, _) = location(&send(&handle, &sheet, tap("place/here")));
    let sheet = last(send(
        &handle,
        &sheet,
        answered(effect, fix(12.9352, 77.6245, 11.4)),
    ));
    assert!(rendered(&sheet).contains("Found, to within 12 metres"));
    let answer = send(&handle, &sheet, tap("form/save"));
    assert!(
        format!("{answer:?}").contains("Give this place a name first."),
        "{answer:?}"
    );
    let sheet = last(send(
        &handle,
        &sheet,
        text_change("field/place_name", 1, "Gym"),
    ));
    let form = last(send(&handle, &sheet, tap("form/save")));
    assert!(rendered(&form).contains("Gym · When I arrive · 150 metres"));
    send(&handle, &form, tap("form/save"));
    let task = held(&handle, "Buy milk");
    assert_eq!(
        (task.location_lat, task.location_lon),
        (Some(12.9352), Some(77.6245))
    );
    assert_eq!(task.location_name.as_deref(), Some("Gym"));
}

#[test]
fn closing_the_sheet_keeps_the_place_and_remove_clears_it_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "place-remove");
    phone_says(&handle, Access::Granted);
    let id = at_market(&handle, "Eggs", None);
    let page = open(&handle, &format!("reminders/task/{id}"));
    let form = push(&handle, &format!("reminders/task/{id}/edit"));
    let sheet = last(send(&handle, &form, tap("field/place")));
    let sheet = last(send(
        &handle,
        &sheet,
        choose("field/place_when/choice", "leave"),
    ));
    let form = last(send(&handle, &sheet, tap("form/cancel")));
    assert!(rendered(&form).contains("Corner Market · When I arrive · 150 metres"));
    let sheet = last(send(&handle, &form, tap("field/place")));
    let form = last(send(&handle, &sheet, tap("place/remove")));
    assert!(!rendered(&form).contains("Corner Market"));
    send(&handle, &form, tap("form/save"));
    let task = held(&handle, "Eggs");
    assert_eq!(
        (
            task.location_name,
            task.location_lat,
            task.location_proximity
        ),
        (None, None, None)
    );
    send(&handle, &page, tap("status/undo"));
    assert_eq!(
        held(&handle, "Eggs").location_name.as_deref(),
        Some("Corner Market")
    );
}

#[test]
fn a_place_past_what_the_phone_watches_says_it_waits_its_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "place-turn");
    let undated = at_market(&handle, "Eggs", None);
    let dated = at_market(&handle, "Bread", Some("2026-12-01"));
    notify(
        &handle,
        wire::notify_request::Kind::Launched(wire::NotifyLaunched {
            zone: "UTC".to_owned(),
            place_cap: 1,
            ..Default::default()
        }),
    );
    phone_says(&handle, Access::Granted);
    let page = |id: &str| rendered(&open(&handle, &format!("reminders/task/{id}")));
    assert!(page(&undated).contains("This one waits its turn."));
    assert!(!page(&dated).contains("waits its turn"));
    command(&handle, "task.complete", json!({ "id": dated }), "done");
    assert!(!page(&undated).contains("waits its turn"));
}

#[test]
fn only_an_android_phone_says_that_an_alert_can_come_late() {
    for (platform, late) in [("ios", false), ("android", true)] {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), "place-late");
        let opened = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                    kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                        key: NEW.to_owned(),
                        platform: platform.to_owned(),
                        ..Default::default()
                    })),
                })),
            })
            .expect("the form opens");
        let Some(wire::response::Kind::Room(form)) = opened.kind else {
            panic!("a room answers");
        };
        let sheet = last(send(&handle, &last(form), tap("field/place")));
        assert_eq!(rendered(&sheet).contains("about every half hour"), late);
    }
}
