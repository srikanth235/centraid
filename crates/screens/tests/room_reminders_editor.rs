//! The reminder editor and list style as their boards draw them (#1214 RE-5, O-14, O-14b):
//! All day, a timed due kept on edit, repeat, two alerts, the list, no Scheduled row, and a
//! list's colour and icon.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::reminders as reads;
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000;
const TASK: &str = "01900000-0000-7000-8000-000000000722";
const LIST: &str = "01900000-0000-7000-8000-000000000723";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("reminders-editor")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    for (name, input) in [
        (
            "container.create",
            json!({ "id": LIST, "kind": "task_list", "title": "Home" }),
        ),
        (
            "task.add",
            json!({
                "id": TASK, "title": "Send the lease", "due": "2026-11-30T11:00",
                "scheduled_on": "2026-11-29", "reminders": [0]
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

fn reader(handle: &Handle) -> Reader {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path).expect("reader")
}

fn task(handle: &Handle, id: &str) -> reads::TaskDetail {
    reader(handle)
        .run(&reads::BY_ID, &Args::new().text("id", id))
        .expect("task read")
        .rows
        .into_iter()
        .next()
        .expect("the task is there")
}

fn alerts(handle: &Handle, id: &str) -> Vec<i64> {
    reader(handle)
        .run(&reads::REMINDERS, &Args::new().text("task_id", id))
        .expect("alerts read")
        .rows
        .into_iter()
        .map(|row| row.offset_min)
        .collect()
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
            tab: "reminders".to_owned(),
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

fn text(name: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    change(
        &format!("field/{name}"),
        seq,
        wire::room_change::Value::Text(value.to_owned()),
    )
}

fn moment(name: &str, value: &str) -> wire::room_event::Kind {
    change(
        &format!("field/{name}"),
        1,
        wire::room_change::Value::Moment(value.to_owned()),
    )
}

fn option(name: &str, value: &str) -> wire::room_event::Kind {
    change(
        &format!("field/{name}"),
        1,
        wire::room_change::Value::Option(value.to_owned()),
    )
}

fn flag(name: &str, on: bool) -> wire::room_event::Kind {
    change(
        &format!("field/{name}"),
        1,
        wire::room_change::Value::Flag(on),
    )
}

fn tap(selector: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector.to_owned(),
    })
}

fn render(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("room"))
}

#[test]
fn an_edit_keeps_the_planned_day_the_time_and_the_alerts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("reminders/task/{TASK}/edit"));
    let _ = send(
        &handle,
        form.instance,
        text("title", 5, "Send the signed lease"),
    );
    let _ = send(&handle, form.instance, tap("form/save"));

    let saved = task(&handle, TASK);
    assert_eq!(saved.title, "Send the signed lease");
    assert_eq!(saved.scheduled_on.as_deref(), Some("2026-11-29"));
    assert_eq!(saved.due_timing.as_deref(), Some("floating"));
    assert_eq!(saved.due.as_deref(), Some("2026-11-30T11:00"));
    assert_eq!(alerts(&handle, TASK), vec![0]);
}

#[test]
fn the_editor_draws_all_day_repeat_alerts_and_list_but_no_scheduled_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    for key in [format!("reminders/task/{TASK}/edit")] {
        let page = render(&open(&handle, &key));
        for field in [
            "#field/all_day",
            "#field/repeat",
            "#field/parent_id",
            "#field/more",
        ] {
            assert!(page.contains(field), "{key}: no {field}\n{page}");
        }
        assert!(
            !page.contains("Scheduled"),
            "{key}: Scheduled is dropped\n{page}"
        );
    }
    let edit = render(&open(&handle, &format!("reminders/task/{TASK}/edit")));
    assert!(
        edit.contains("#field/alert") && edit.contains("#field/alert2"),
        "a reminder with a due offers an alert and, once set, a second\n{edit}"
    );
}

#[test]
fn all_day_saves_the_due_as_a_day() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("reminders/task/{TASK}/edit"));
    let _ = send(&handle, form.instance, flag("all_day", true));
    let _ = send(&handle, form.instance, tap("form/save"));

    let saved = task(&handle, TASK);
    assert_eq!(saved.due.as_deref(), Some("2026-11-30"));
    assert_eq!(saved.due_timing.as_deref(), Some("all-day"));
    assert_eq!(saved.scheduled_on.as_deref(), Some("2026-11-29"));
}

#[test]
fn an_edited_reminder_saves_its_repeat_two_alerts_and_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("reminders/task/{TASK}/edit"));
    let _ = send(&handle, form.instance, text("title", 1, "Renew passport"));
    let _ = send(&handle, form.instance, flag("all_day", false));
    let _ = send(&handle, form.instance, moment("due", "2026-12-05T18:00"));
    let _ = send(&handle, form.instance, option("repeat", "biweekly"));
    let _ = send(&handle, form.instance, option("alert", "0"));
    let _ = send(&handle, form.instance, option("alert2", "30"));
    let _ = send(&handle, form.instance, option("parent_id", LIST));
    let _ = send(&handle, form.instance, tap("form/save"));

    let saved = task(&handle, TASK);
    assert_eq!(saved.title, "Renew passport");
    assert_eq!(saved.parent_id.as_deref(), Some(LIST));
    assert_eq!(saved.due.as_deref(), Some("2026-12-05T18:00"));
    assert_eq!(saved.rule.as_deref(), Some("FREQ=WEEKLY;INTERVAL=2"));
    assert_eq!(alerts(&handle, TASK), vec![0, 30]);
}

#[test]
fn an_edit_moves_the_reminder_to_another_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("reminders/task/{TASK}/edit"));
    let _ = send(&handle, form.instance, option("parent_id", LIST));
    let _ = send(&handle, form.instance, tap("form/save"));
    assert_eq!(task(&handle, TASK).parent_id.as_deref(), Some(LIST));
}

#[test]
fn clearing_the_due_clears_the_alerts_instead_of_refusing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("reminders/task/{TASK}/edit"));
    let _ = send(&handle, form.instance, moment("due", ""));
    let shown = send(&handle, form.instance, tap("form/save"));
    let saved = task(&handle, TASK);
    assert_eq!(saved.due, None, "{}", render(&shown[0]));
    assert!(alerts(&handle, TASK).is_empty());
}

#[test]
fn a_new_list_and_an_edited_list_keep_their_colour_and_icon() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, "reminders/lists/new");
    let page = render(&form);
    assert!(
        page.contains("#field/color") && page.contains("#field/glyph"),
        "{page}"
    );
    let _ = send(&handle, form.instance, text("title", 1, "Garden"));
    let _ = send(&handle, form.instance, option("color", "mustard"));
    let _ = send(&handle, form.instance, option("glyph", "Plant"));
    let _ = send(&handle, form.instance, tap("form/save"));
    let garden = reader(&handle)
        .run(&reads::LISTS, &Args::new())
        .expect("lists read")
        .rows
        .into_iter()
        .find(|row| row.title == "Garden")
        .expect("the list is made");
    assert_eq!(garden.color.as_deref(), Some("mustard"));
    assert_eq!(garden.icon.as_deref(), Some("Plant"));

    let form = open(&handle, &format!("reminders/list/{LIST}/style"));
    assert!(render(&form).contains("\"Home\""), "{}", render(&form));
    let _ = send(&handle, form.instance, text("title", 5, "House"));
    let _ = send(&handle, form.instance, option("color", "petrol"));
    let _ = send(&handle, form.instance, tap("form/save"));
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

#[test]
fn the_detail_reads_as_the_details_board() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let outcome = handle
        .command(
            "task.edit",
            &json!({ "id": TASK, "rule": "FREQ=MONTHLY;BYMONTHDAY=3", "priority": 5 }),
            "task.edit",
        )
        .expect("edit runs");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
    let detail = open(&handle, &format!("reminders/task/{TASK}"));
    let page = render(&detail);
    for part in [
        "\"Date & time\"",
        "\"Organisation\"",
        "#when/date \"Date\"",
        "#when/time \"Time\"",
        "#when/early \"Early reminder\"",
        "\"At due time\"",
        "\"Monthly, on the 3rd\"",
        "#organise/star \"Star\"",
        "\"Medium\"",
    ] {
        assert!(page.contains(part), "no {part}\n{page}");
    }
    assert!(!page.contains("FREQ="), "a rule is never shown raw\n{page}");

    let starred = send(&handle, detail.instance, tap("organise/star")).remove(0);
    assert!(
        task(&handle, TASK).starred_at.is_some(),
        "{}",
        render(&starred)
    );
}

#[test]
fn editor_and_detail_surface_task_location_and_validate_coords() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open(&handle, &format!("reminders/task/{TASK}/edit"));

    let expanded = render(&send(&handle, form.instance, flag("more", true)).remove(0));
    for field in [
        "#field/location_name",
        "#field/location_lat",
        "#field/location_lon",
        "#field/location_radius_m",
        "#field/location_proximity",
    ] {
        assert!(expanded.contains(field), "missing {field}\n{expanded}");
    }

    send(
        &handle,
        form.instance,
        text("location_name", 1, "Hardware Store"),
    );
    send(&handle, form.instance, text("location_lat", 2, "37.7749"));
    let invalid = render(&send(&handle, form.instance, tap("form/save")).remove(0));
    assert!(
        invalid.contains("Enter both latitude and longitude."),
        "{invalid}"
    );

    send(&handle, form.instance, text("location_lon", 3, "-122.4194"));
    send(&handle, form.instance, text("location_radius_m", 4, "150"));
    send(&handle, form.instance, option("location_proximity", "enter"));
    send(&handle, form.instance, tap("form/save"));

    let saved = task(&handle, TASK);
    assert_eq!(saved.location_name.as_deref(), Some("Hardware Store"));
    assert_eq!(saved.location_proximity.as_deref(), Some("enter"));
    assert_eq!(saved.location_radius_m, Some(150.0));

    let detail = render(&open(&handle, &format!("reminders/task/{TASK}")));
    assert!(detail.contains("#when/location \"Place\""), "{detail}");
    assert!(
        detail.contains("Hardware Store · Arriving · 150 m"),
        "{detail}"
    );
}
