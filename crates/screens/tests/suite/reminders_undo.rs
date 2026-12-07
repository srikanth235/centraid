//! Undo of a recurring reminder's completion: it takes back the successor only while that
//! successor is untouched, and all of it or none.

use centraid_domain::apps::reminders as reads;
use centraid_domain::apps::reminders::TaskSummary;
use centraid_domain::read::Args;
use serde_json::json;

use super::room_support::{command, first, open, phone_at, reader, status_of, tap};

const TASK: &str = "01900000-0000-7000-8000-000000000401";
const JUNE_15: i64 = 1_781_517_600_000;

fn phone(dir: &std::path::Path, ids: &str) -> centraid_core::Handle {
    phone_at(
        dir,
        ids,
        std::sync::Arc::new(centraid_vault::clock::FixedClock::at(JUNE_15)),
    )
}

fn series(handle: &centraid_core::Handle, series_id: &str) -> Vec<TaskSummary> {
    reader(handle)
        .run(&reads::SERIES, &Args::new().text("series_id", series_id))
        .expect("series reads")
        .rows
}

fn seed_recurring(handle: &centraid_core::Handle, key: &str) {
    command(
        handle,
        "task.add",
        json!({
            "id": TASK,
            "title": "Water the plants",
            "due": "2026-06-15",
            "rule": "FREQ=DAILY"
        }),
        key,
    );
}

fn complete(handle: &centraid_core::Handle) -> (centraid_api_proto::core_v1::RoomShown, String) {
    let inbox = open(handle, "reminders/inbox", false);
    let done = first(tap(
        handle,
        inbox.instance,
        &format!("inbox-task/{TASK}/check"),
    ));
    let undo = status_of(&done)
        .filter(|status| !status.action_selector_id.is_empty())
        .map(|status| status.action_selector_id.clone())
        .expect("completion offers Undo");
    (done, undo)
}

fn source_series(handle: &centraid_core::Handle) -> String {
    reader(handle)
        .run(&reads::BY_ID, &Args::new().text("id", TASK))
        .expect("source reads")
        .rows
        .into_iter()
        .next()
        .expect("source task remains")
        .series_id
        .expect("a recurring source has a series")
}

#[test]
fn undoing_a_completion_removes_only_the_untouched_successor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "reminders-recurring-undo");
    seed_recurring(&handle, "seed-recurring-task");

    let (done, undo) = complete(&handle);
    let series_id = source_series(&handle);
    let rows = series(&handle, &series_id);
    assert_eq!(rows.len(), 2, "one successor is created: {rows:?}");
    assert_eq!(rows.iter().filter(|task| task.status == "open").count(), 1);
    let successor = rows.iter().find(|task| task.id != TASK).expect("successor");
    assert_eq!(successor.due.as_deref(), Some("2026-06-16"));

    let undone = first(tap(&handle, done.instance, &undo));
    assert!(
        status_of(&undone).is_some(),
        "the Undo result stays on the status line"
    );
    let rows = series(&handle, &series_id);
    assert_eq!(
        rows.len(),
        1,
        "Undo removes its untouched successor: {rows:?}"
    );
    assert_eq!(rows[0].id, TASK);
    assert_eq!(rows[0].status, "open", "Undo reopens the source");

    complete(&handle);
    let rows = series(&handle, &series_id);
    assert_eq!(
        rows.len(),
        2,
        "completing again does not duplicate the successor"
    );
    assert_eq!(rows.iter().filter(|task| task.status == "open").count(), 1);
}

#[test]
fn undo_is_refused_whole_once_the_successor_was_edited() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "reminders-recurring-undo-edited");
    seed_recurring(&handle, "seed-recurring-task-edited");

    let (done, undo) = complete(&handle);
    let series_id = source_series(&handle);
    let successor = series(&handle, &series_id)
        .into_iter()
        .find(|task| task.id != TASK)
        .expect("completion created a successor");
    command(
        &handle,
        "task.edit",
        json!({ "id": successor.id, "title": "Water the seedlings" }),
        "edit-successor-before-undo",
    );

    let refused = first(tap(&handle, done.instance, &undo));
    assert!(
        status_of(&refused)
            .expect("the refusal stays visible")
            .refused,
        "an edited successor refuses Undo: {:?}",
        status_of(&refused)
    );
    let rows = series(&handle, &series_id);
    let source = rows.iter().find(|task| task.id == TASK).expect("source");
    let edited = rows
        .iter()
        .find(|task| task.id == successor.id)
        .expect("successor");
    assert_eq!(
        source.status, "done",
        "a refusal does not half-reopen the source"
    );
    assert_eq!(edited.status, "open");
    assert_eq!(edited.title, "Water the seedlings");
}
