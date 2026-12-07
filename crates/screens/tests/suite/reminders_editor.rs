//! The reminder editor writes what it was handed: an edit keeps the planned day, the time and
//! the alerts it did not touch, and each field it does touch lands in the vault.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::reminders as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{change_option, change_text_seq, command, reader, room_call, tap};

const TASK: &str = "01900000-0000-7000-8000-000000000722";
const LIST: &str = "01900000-0000-7000-8000-000000000723";

fn phone(dir: &std::path::Path) -> Handle {
    let handle = super::room_support::phone(dir, "reminders-editor");
    command(
        &handle,
        "container.create",
        json!({ "id": LIST, "kind": "task_list", "title": "Home" }),
        "seed-list",
    );
    command(
        &handle,
        "task.add",
        json!({
            "id": TASK, "title": "Send the lease", "due": "2026-11-30T11:00",
            "scheduled_on": "2026-11-29", "reminders": [0]
        }),
        "seed-task",
    );
    handle
}

fn task(handle: &Handle) -> reads::TaskDetail {
    reader(handle)
        .run(&reads::BY_ID, &Args::new().text("id", TASK))
        .expect("task read")
        .rows
        .into_iter()
        .next()
        .expect("the task is there")
}

fn alerts(handle: &Handle) -> Vec<i64> {
    reader(handle)
        .run(&reads::REMINDERS, &Args::new().text("task_id", TASK))
        .expect("alerts read")
        .rows
        .into_iter()
        .map(|row| row.offset_min)
        .collect()
}

fn edit(handle: &Handle) -> u64 {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: format!("reminders/task/{TASK}/edit"),
            tab: "reminders".to_owned(),
            root: true,
            time_zone: "Asia/Kolkata".to_owned(),
            ..Default::default()
        }),
    )
    .shown[0]
        .instance
}

fn flag(handle: &Handle, instance: u64, name: &str, on: bool) {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: format!("field/{name}"),
                    seq: 1,
                    value: Some(wire::room_change::Value::Flag(on)),
                })),
            }),
        }),
    );
}

fn moment(handle: &Handle, instance: u64, name: &str, value: &str) {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: format!("field/{name}"),
                    seq: 1,
                    value: Some(wire::room_change::Value::Moment(value.to_owned())),
                })),
            }),
        }),
    );
}

#[test]
fn an_edit_keeps_the_planned_day_the_time_and_the_alerts_it_did_not_touch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = edit(&handle);
    change_text_seq(&handle, form, "field/title", 5, "Send the signed lease");
    tap(&handle, form, "form/save");

    let saved = task(&handle);
    assert_eq!(saved.title, "Send the signed lease");
    assert_eq!(saved.scheduled_on.as_deref(), Some("2026-11-29"));
    assert_eq!(saved.due_timing.as_deref(), Some("floating"));
    assert_eq!(saved.due.as_deref(), Some("2026-11-30T11:00"));
    assert_eq!(alerts(&handle), vec![0]);
}

#[test]
fn all_day_saves_the_due_as_a_day() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = edit(&handle);
    flag(&handle, form, "all_day", true);
    tap(&handle, form, "form/save");

    let saved = task(&handle);
    assert_eq!(saved.due.as_deref(), Some("2026-11-30"));
    assert_eq!(saved.due_timing.as_deref(), Some("all-day"));
    assert_eq!(saved.scheduled_on.as_deref(), Some("2026-11-29"));
}

#[test]
fn an_edited_reminder_saves_its_repeat_two_alerts_and_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = edit(&handle);
    change_text_seq(&handle, form, "field/title", 1, "Renew passport");
    flag(&handle, form, "all_day", false);
    moment(&handle, form, "due", "2026-12-05T18:00");
    change_option(&handle, form, "field/repeat", "biweekly");
    change_option(&handle, form, "field/alert", "0");
    change_option(&handle, form, "field/alert2", "30");
    change_option(&handle, form, "field/parent_id", LIST);
    tap(&handle, form, "form/save");

    let saved = task(&handle);
    assert_eq!(saved.title, "Renew passport");
    assert_eq!(
        saved.parent_id.as_deref(),
        Some(LIST),
        "the edit moves it to the chosen list"
    );
    assert_eq!(saved.due.as_deref(), Some("2026-12-05T18:00"));
    assert_eq!(saved.rule.as_deref(), Some("FREQ=WEEKLY;INTERVAL=2"));
    assert_eq!(alerts(&handle), vec![0, 30]);
}

#[test]
fn clearing_the_due_clears_the_alerts_instead_of_refusing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = edit(&handle);
    moment(&handle, form, "due", "");
    tap(&handle, form, "form/save");
    assert_eq!(task(&handle).due, None);
    assert!(alerts(&handle).is_empty());
}

#[test]
fn a_new_list_and_an_edited_list_keep_their_colour_and_icon() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let open = |key: &str| {
        room_call(
            &handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: key.to_owned(),
                tab: "reminders".to_owned(),
                root: true,
                ..Default::default()
            }),
        )
        .shown[0]
            .instance
    };
    let form = open("reminders/lists/new");
    change_text_seq(&handle, form, "field/title", 1, "Garden");
    change_option(&handle, form, "field/color", "mustard");
    change_option(&handle, form, "field/glyph", "Plant");
    tap(&handle, form, "form/save");
    let garden = reader(&handle)
        .run(&reads::LISTS, &Args::new())
        .expect("lists read")
        .rows
        .into_iter()
        .find(|row| row.title == "Garden")
        .expect("the list is made");
    assert_eq!(garden.color.as_deref(), Some("mustard"));
    assert_eq!(garden.icon.as_deref(), Some("Plant"));

    let form = open(&format!("reminders/list/{LIST}/style"));
    change_text_seq(&handle, form, "field/title", 5, "House");
    change_option(&handle, form, "field/color", "petrol");
    tap(&handle, form, "form/save");
    let house = reader(&handle)
        .run(&reads::LIST_BY_ID, &Args::new().text("id", LIST))
        .expect("list read")
        .rows
        .into_iter()
        .next()
        .expect("still there");
    assert_eq!(house.title, "House");
    assert_eq!(house.color.as_deref(), Some("petrol"));
}
