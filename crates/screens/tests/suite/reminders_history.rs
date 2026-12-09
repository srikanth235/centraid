//! The Earlier versions page of a reminder against board VersionsTask: each line says when it was
//! due, its priority, how long before it sounded and how it repeated.

use serde_json::json;

use crate::promise_support::{command, phone, push, rendered};

#[test]
fn each_version_of_a_reminder_says_its_priority_its_lead_and_its_repeat() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "history");
    let task = command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-11-03T09:00", "priority": 5, "reminders": [1440] }),
        "add",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    command(
        &handle,
        "task.edit",
        json!({ "id": task, "priority": 0, "reminders": [] }),
        "plain",
    );
    command(
        &handle,
        "task.edit",
        json!({ "id": task, "rule": "FREQ=MONTHLY" }),
        "monthly",
    );
    let page = rendered(&push(&handle, &format!("reminders/task/{task}/versions")));
    assert!(
        page.contains("meta=\"Tue 3 Nov, 09:00 · No priority · Monthly\" trailing=\"Current\""),
        "{page}"
    );
    assert!(
        page.contains("#version/2 \"Today · 10:00\" meta=\"Tue 3 Nov, 09:00 · No priority\""),
        "{page}"
    );
    assert!(
        page.contains(
            "#version/1 \"Today · 10:00\" meta=\"Tue 3 Nov, 09:00 · Medium · 1 day before\""
        ),
        "{page}"
    );
}

#[test]
fn a_reminder_page_draws_no_add_link_row_and_no_empty_linked_heading() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "no-add-link");
    let task = command(&handle, "task.add", json!({ "title": "Pay rent" }), "add")["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let page = rendered(&push(&handle, &format!("reminders/task/{task}")));
    assert!(!page.contains("linked/add"), "{page}");
    assert!(!page.contains("Add a photo, note or person"), "{page}");
    assert!(!page.contains("Linked in your vault"), "{page}");
}
