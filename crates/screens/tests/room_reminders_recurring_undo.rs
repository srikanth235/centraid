use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::reminders as reads;
use centraid_domain::read::{Args, Reader};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000; // 2026-06-15T10:00:00Z
const TASK_ID: &str = "01900000-0000-7000-8000-000000000401";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("reminders-recurring-undo")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    handle
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room request answers")
        .kind
        .expect("response kind");
    match response {
        wire::response::Kind::Room(response) => response,
        other => panic!("not a Room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "reminders".to_owned(),
            root: key == "reminders",
            ..Default::default()
        }),
    )
    .shown
    .remove(0)
}

fn tap(handle: &Handle, instance: u64, selector_id: &str) -> wire::RoomShown {
    let response = call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: selector_id.to_owned(),
                })),
            }),
        }),
    );
    let debug = format!("{response:?}");
    response
        .shown
        .into_iter()
        .last()
        .unwrap_or_else(|| panic!("tap {selector_id} returned no room: {debug}"))
}

fn task_series(
    path: &std::path::Path,
    series_id: &str,
) -> Vec<centraid_domain::apps::reminders::TaskSummary> {
    Reader::open(path)
        .expect("reader opens")
        .run(&reads::SERIES, &Args::new().text("series_id", series_id))
        .expect("series reads")
        .rows
}

fn command(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

#[test]
fn recurring_task_completion_undo_removes_only_the_untouched_successor() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let path = dir.path().join("vault.db");
    let handle = phone(dir.path());
    command(
        &handle,
        "task.add",
        json!({
            "id": TASK_ID,
            "title": "Water the plants",
            "due": "2026-06-15",
            "rule": "FREQ=DAILY"
        }),
        "seed-recurring-task",
    );

    let inbox = open(&handle, "reminders/inbox");
    let completed = tap(
        &handle,
        inbox.instance,
        &format!("inbox-task/{TASK_ID}/check"),
    );
    let undo_selector = completed
        .room
        .as_ref()
        .expect("completion shows a room")
        .status_line
        .as_ref()
        .filter(|status| !status.action_selector_id.is_empty())
        .map(|status| status.action_selector_id.clone())
        .expect("completion exposes its Undo action");

    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(&reads::BY_ID, &Args::new().text("id", TASK_ID))
        .expect("completed source reads")
        .rows
        .into_iter()
        .next()
        .expect("source task remains");
    assert_eq!(detail.status, "done");
    let series_id = detail.series_id.expect("recurring source has a series");
    let after_complete = task_series(&path, &series_id);
    assert_eq!(
        after_complete.len(),
        2,
        "one successor is created: {after_complete:?}"
    );
    assert_eq!(
        after_complete
            .iter()
            .filter(|task| task.status == "open")
            .count(),
        1,
        "completion leaves one open successor: {after_complete:?}"
    );
    let successor = after_complete
        .iter()
        .find(|task| task.id != TASK_ID)
        .expect("successor row");
    assert_eq!(successor.due.as_deref(), Some("2026-06-16"));

    let undone = tap(&handle, completed.instance, &undo_selector);
    assert!(
        undone
            .room
            .as_ref()
            .expect("Undo shows a room")
            .status_line
            .is_some(),
        "Undo result remains visible in the host status line"
    );
    let after_undo = task_series(&path, &series_id);
    assert_eq!(
        after_undo.len(),
        1,
        "Undo removes its untouched successor; status={:?}; rows={after_undo:?}",
        undone
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
    );
    assert_eq!(after_undo[0].id, TASK_ID);
    assert_eq!(after_undo[0].status, "open", "Undo reopens the source");

    let inbox = open(&handle, "reminders/inbox");
    let completed_again = tap(
        &handle,
        inbox.instance,
        &format!("inbox-task/{TASK_ID}/check"),
    );
    let after_repeat = task_series(&path, &series_id);
    assert_eq!(
        after_repeat.len(),
        2,
        "repeat completion does not duplicate the successor"
    );
    assert_eq!(
        after_repeat
            .iter()
            .filter(|task| task.status == "open")
            .count(),
        1,
        "repeat completion leaves exactly one open occurrence: {after_repeat:?}"
    );
    assert!(
        completed_again
            .room
            .as_ref()
            .expect("repeat completion shows a room")
            .status_line
            .is_some()
    );
}

#[test]
fn recurring_task_undo_refuses_atomically_after_successor_edit() {
    let dir = tempfile::tempdir().expect("temporary vault");
    let path = dir.path().join("vault.db");
    let handle = phone(dir.path());
    command(
        &handle,
        "task.add",
        json!({
            "id": TASK_ID,
            "title": "Water the plants",
            "due": "2026-06-15",
            "rule": "FREQ=DAILY"
        }),
        "seed-recurring-task-edited-undo",
    );

    let inbox = open(&handle, "reminders/inbox");
    let completed = tap(
        &handle,
        inbox.instance,
        &format!("inbox-task/{TASK_ID}/check"),
    );
    let undo_selector = completed
        .room
        .as_ref()
        .expect("completion shows a room")
        .status_line
        .as_ref()
        .filter(|status| !status.action_selector_id.is_empty())
        .map(|status| status.action_selector_id.clone())
        .expect("completion exposes its Undo action");
    let detail = Reader::open(&path)
        .expect("reader opens")
        .run(&reads::BY_ID, &Args::new().text("id", TASK_ID))
        .expect("completed source reads")
        .rows
        .into_iter()
        .next()
        .expect("source task remains");
    let series_id = detail.series_id.expect("recurring source has a series");
    let successor = task_series(&path, &series_id)
        .into_iter()
        .find(|task| task.id != TASK_ID)
        .expect("completion created a successor");

    command(
        &handle,
        "task.edit",
        json!({ "id": successor.id, "title": "Water the seedlings" }),
        "edit-recurring-successor-before-undo",
    );
    let refused = tap(&handle, completed.instance, &undo_selector);
    let status = refused
        .room
        .as_ref()
        .expect("refused Undo keeps a room")
        .status_line
        .as_ref()
        .expect("refusal remains visible");
    assert!(
        status.refused,
        "edited successor must refuse Undo: {status:?}"
    );

    let rows = task_series(&path, &series_id);
    let source = rows
        .iter()
        .find(|task| task.id == TASK_ID)
        .expect("source task remains");
    let edited_successor = rows
        .iter()
        .find(|task| task.id == successor.id)
        .expect("edited successor remains");
    assert_eq!(
        source.status, "done",
        "refusal must not partially reopen source"
    );
    assert_eq!(edited_successor.status, "open");
    assert_eq!(edited_successor.title, "Water the seedlings");
}
