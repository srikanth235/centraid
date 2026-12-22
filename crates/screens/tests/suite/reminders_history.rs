//! The Earlier versions page of a reminder against board VersionsTask: each line says when it was
//! due, its priority, how long before it sounded and how it repeated.

use centraid_domain::apps::reminders::OPEN_BY_DUE;
use centraid_domain::read::Args;
use serde_json::json;

use crate::promise_support::{command, last, phone, push, read, rendered, send, tap};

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
    for line in [
        "#version/current \"Repeat set to Monthly\"",
        "#version/2 \"Priority removed, Alert removed\"",
        "#version/1 \"Reminder added\"",
    ] {
        assert!(page.contains(line), "{line}: {page}");
    }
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

#[test]
fn a_kept_view_beside_the_pages_own_clear_opens_again_and_clears() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "kept-view");
    command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-11-26T09:00" }),
        "add",
    );
    let filtering = |shown: &centraid_api_proto::core_v1::RoomShown| {
        shown
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref())
            .and_then(|header| header.filter.as_ref())
            .expect("a funnel")
            .filtering
    };
    for key in ["reminders", "reminders/smart/today"] {
        let shown = push(&handle, key);
        let starred = last(send(&handle, &shown, tap("reminders-filter-show-starred")));
        assert!(filtering(&starred), "{key}: {}", rendered(&starred));
        let again = push(&handle, key);
        assert!(filtering(&again), "{key}: {}", rendered(&again));
        let cleared = last(send(&handle, &again, tap("filter/clear")));
        assert!(!filtering(&cleared), "{key}: {}", rendered(&cleared));
    }
}

#[test]
fn complete_all_is_one_step_that_undo_takes_back() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "catch-up-undo");
    for (title, rule) in [("Water plants", None), ("Pay rent", Some("FREQ=MONTHLY"))] {
        command(
            &handle,
            "task.add",
            json!({ "title": title, "due": "2026-11-01T09:00", "rule": rule }),
            title,
        );
    }
    let open_tasks = || {
        read(&handle, &OPEN_BY_DUE, &Args::new())
            .into_iter()
            .map(|task| (task.title, task.due))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = open_tasks();
    let done = last(send(
        &handle,
        &push(&handle, "reminders/catch-up"),
        tap("catch-up/complete-all"),
    ));
    assert_ne!(open_tasks(), before);
    let page = rendered(&done);
    assert!(page.contains("#status/undo"), "{page}");
    send(&handle, &done, tap("status/undo"));
    assert_eq!(open_tasks(), before);
}
