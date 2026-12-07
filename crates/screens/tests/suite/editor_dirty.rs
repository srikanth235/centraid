//! An Edit form asks "Discard changes?" only when a value differs from what it loaded: a shell
//! that echoes a value, or a change undone by hand, leaves it clean.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{call, command, phone, read, rendered, send_all, tap, text_change};

const EVENT: &str = "01900000-0000-7000-8000-000000000621";
const TASK: &str = "01900000-0000-7000-8000-000000000622";

fn world(dir: &std::path::Path) -> Handle {
    let handle = phone(dir, "editor-dirty");
    command(
        &handle,
        "event.propose",
        json!({
            "id": EVENT, "title": "Planning", "timing": "zoned", "zone": "Asia/Kolkata",
            "starts": "2026-12-01T05:45:00.000Z", "ends": "2026-12-01T07:00:00.000Z",
            "location": "Room 2"
        }),
        "event",
    );
    command(
        &handle,
        "task.add",
        json!({ "id": TASK, "title": "Send the lease", "due": "2026-11-30T11:00" }),
        "task",
    );
    command(
        &handle,
        "person.save",
        json!({
            "create": true, "title": "Ada Lovelace", "given": "Ada", "family": "Lovelace",
            "role": "Friend", "org": "Analytical", "met": "Maths club, 2019",
            "cadence_days": 14,
            "contacts": [{"kind": "phone", "label": "mobile", "value": "+44 20 7946 0000"}],
            "dates": [{"kind": "birthday", "date": "1815-12-10"}]
        }),
        "person",
    );
    handle
}

fn person_id(handle: &Handle) -> String {
    read(
        handle,
        &entity_reads::TITLES_BY_KIND_PAGE,
        &Args::new().text("kind", "person"),
    )
    .into_iter()
    .find(|entity| entity.title == "Ada Lovelace")
    .expect("the person exists")
    .id
}

fn open_form(handle: &Handle, key: &str) -> wire::RoomShown {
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
    .shown
    .remove(0)
}

fn moment(selector: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Moment(value.to_owned())),
    })
}

fn explicit_dirty(shown: &wire::RoomShown) -> bool {
    rendered(shown)
        .lines()
        .filter(|line| line.contains("explicit save="))
        .any(|line| line.split_whitespace().any(|word| word == "dirty"))
}

fn asks_to_discard(handle: &Handle, form: &wire::RoomShown) -> bool {
    send_all(handle, form.instance, tap("form/cancel"))
        .shown
        .iter()
        .filter_map(|shown| shown.room.as_ref())
        .any(|room| centraid_screens::room::snapshot::render(room).contains("Discard changes?"))
}

fn untouched_echoed_and_undone_edits_are_clean(
    key: &str,
    echoes: &[wire::room_event::Kind],
    field: &str,
    loaded: &str,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = world(dir.path());
    let key = key.replace("{person}", &person_id(&handle));

    let form = open_form(&handle, &key);
    assert!(!explicit_dirty(&form), "{key}: untouched");
    assert!(!asks_to_discard(&handle, &form), "{key}: untouched");

    let form = open_form(&handle, &key);
    let mut latest = form.clone();
    for echo in echoes {
        latest = send_all(&handle, form.instance, echo.clone())
            .shown
            .remove(0);
    }
    assert!(
        !explicit_dirty(&latest),
        "{key}: an echo marks the form dirty"
    );
    assert!(!asks_to_discard(&handle, &form), "{key}: echoed values");

    let form = open_form(&handle, &key);
    send_all(
        &handle,
        form.instance,
        text_change(field, 50, "Something else"),
    );
    let back = send_all(&handle, form.instance, text_change(field, 51, loaded))
        .shown
        .remove(0);
    assert!(!explicit_dirty(&back), "{key}: an undone change");
    assert!(!asks_to_discard(&handle, &form), "{key}: an undone change");

    let form = open_form(&handle, &key);
    let changed = send_all(
        &handle,
        form.instance,
        text_change(field, 50, "Something else"),
    )
    .shown
    .remove(0);
    assert!(explicit_dirty(&changed), "{key}: a real change");
    assert!(asks_to_discard(&handle, &form), "{key}: a real change");
}

#[test]
fn an_event_edit_is_clean_until_a_value_differs() {
    untouched_echoed_and_undone_edits_are_clean(
        &format!("calendar/event/{EVENT}/edit"),
        &[
            text_change("field/title", 1, "Planning"),
            moment("field/starts", 1, "2026-12-01T11:15"),
            moment("field/ends", 1, "2026-12-01T12:30"),
            text_change("field/location", 1, "Room 2"),
        ],
        "field/title",
        "Planning",
    );
}

#[test]
fn a_reminder_edit_is_clean_until_a_value_differs() {
    untouched_echoed_and_undone_edits_are_clean(
        &format!("reminders/task/{TASK}/edit"),
        &[
            text_change("field/title", 1, "Send the lease"),
            moment("field/due", 1, "2026-11-30T11:00"),
            text_change("field/notes", 1, ""),
        ],
        "field/title",
        "Send the lease",
    );
}

#[test]
fn a_person_edit_is_clean_until_a_value_differs() {
    untouched_echoed_and_undone_edits_are_clean(
        "person/{person}/edit",
        &[
            text_change("field/name", 1, "Ada Lovelace"),
            text_change("field/role", 1, "Friend"),
            text_change("field/org", 1, "Analytical"),
        ],
        "field/name",
        "Ada Lovelace",
    );
}
