//! An Edit form asks "Discard changes?" only when a value differs from what it loaded (#1214
//! S-22): a shell that echoes a value, or a change undone by hand, leaves it clean.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000;
const EVENT: &str = "01900000-0000-7000-8000-000000000621";
const TASK: &str = "01900000-0000-7000-8000-000000000622";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("editor-dirty")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    for (name, input) in [
        (
            "event.propose",
            json!({
                "id": EVENT, "title": "Planning", "timing": "zoned", "zone": "Asia/Kolkata",
                "starts": "2026-12-01T05:45:00.000Z", "ends": "2026-12-01T07:00:00.000Z",
                "location": "Room 2"
            }),
        ),
        (
            "task.add",
            json!({ "id": TASK, "title": "Send the lease", "due": "2026-11-30T11:00" }),
        ),
        (
            "person.save",
            json!({
                "create": true, "title": "Ada Lovelace", "given": "Ada", "family": "Lovelace",
                "role": "Friend", "org": "Analytical", "met": "Maths club, 2019",
                "cadence_days": 14,
                "contacts": [{"kind": "phone", "label": "mobile", "value": "+44 20 7946 0000"}],
                "dates": [{"kind": "birthday", "date": "1815-12-10"}]
            }),
        ),
    ] {
        let outcome = handle.command(name, &input, name).expect("command runs");
        assert_eq!(
            outcome.status,
            centraid_vault::CommandStatus::Executed,
            "{name}: {:?}",
            outcome.reason
        );
    }
    handle
}

fn person_id(handle: &Handle) -> String {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("reader")
        .run(
            &entity_reads::TITLES_BY_KIND_PAGE,
            &Args::new().text("kind", "person"),
        )
        .expect("titles read")
        .rows
        .into_iter()
        .find(|entity| entity.title == "Ada Lovelace")
        .expect("person exists")
        .id
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(response) => response.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root: true,
            time_zone: "Asia/Kolkata".to_owned(),
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> Vec<wire::RoomShown> {
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

fn change(selector: &str, seq: u64, value: wire::room_change::Value) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector.to_owned(),
        seq,
        value: Some(value),
    })
}

fn text(selector: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    change(
        selector,
        seq,
        wire::room_change::Value::Text(value.to_owned()),
    )
}

fn moment(selector: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    change(
        selector,
        seq,
        wire::room_change::Value::Moment(value.to_owned()),
    )
}

fn tap(selector: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector.to_owned(),
    })
}

fn explicit_dirty(shown: &wire::RoomShown) -> bool {
    snapshot::render(shown.room.as_ref().expect("room"))
        .lines()
        .filter(|line| line.contains("explicit save="))
        .any(|line| line.split_whitespace().any(|word| word == "dirty"))
}

fn asks_to_discard(handle: &Handle, form: &wire::RoomShown) -> bool {
    send(handle, form.instance, tap("form/cancel"))
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .any(|room| snapshot::render(room).contains("Discard changes?"))
}

fn untouched_echoed_and_undone_edits_are_clean(
    key: &str,
    echoes: &[wire::room_event::Kind],
    field: &str,
    loaded: &str,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let key = key.replace("{person}", &person_id(&handle));

    let form = open(&handle, &key);
    assert!(!explicit_dirty(&form), "{key}: untouched");
    assert!(!asks_to_discard(&handle, &form), "{key}: untouched");

    let form = open(&handle, &key);
    let mut last = form.clone();
    for echo in echoes {
        last = send(&handle, form.instance, echo.clone()).remove(0);
    }
    assert!(!explicit_dirty(&last), "{key}: echo marks the form dirty");
    assert!(!asks_to_discard(&handle, &form), "{key}: echoed values");

    let form = open(&handle, &key);
    let _ = send(&handle, form.instance, text(field, 50, "Something else"));
    let back = send(&handle, form.instance, text(field, 51, loaded)).remove(0);
    assert!(!explicit_dirty(&back), "{key}: undone change");
    assert!(!asks_to_discard(&handle, &form), "{key}: undone change");

    let form = open(&handle, &key);
    let changed = send(&handle, form.instance, text(field, 50, "Something else")).remove(0);
    assert!(explicit_dirty(&changed), "{key}: a real change");
    assert!(asks_to_discard(&handle, &form), "{key}: a real change");
}

#[test]
fn event_edit_is_clean_until_a_value_differs() {
    untouched_echoed_and_undone_edits_are_clean(
        &format!("calendar/event/{EVENT}/edit"),
        &[
            text("field/title", 1, "Planning"),
            moment("field/starts", 1, "2026-12-01T11:15"),
            moment("field/ends", 1, "2026-12-01T12:30"),
            text("field/location", 1, "Room 2"),
        ],
        "field/title",
        "Planning",
    );
}

#[test]
fn reminder_edit_is_clean_until_a_value_differs() {
    untouched_echoed_and_undone_edits_are_clean(
        &format!("reminders/task/{TASK}/edit"),
        &[
            text("field/title", 1, "Send the lease"),
            moment("field/due", 1, "2026-11-30T11:00"),
            text("field/notes", 1, ""),
        ],
        "field/title",
        "Send the lease",
    );
}

#[test]
fn person_edit_is_clean_until_a_value_differs() {
    untouched_echoed_and_undone_edits_are_clean(
        "person/{person}/edit",
        &[
            text("field/name", 1, "Ada Lovelace"),
            text("field/role", 1, "Friend"),
            text("field/org", 1, "Analytical"),
        ],
        "field/name",
        "Ada Lovelace",
    );
}
